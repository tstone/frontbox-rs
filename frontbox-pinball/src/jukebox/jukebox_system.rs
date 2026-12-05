use std::path::Path;

use frontbox_core::prelude::*;
use frontbox_core::provided::SwitchCombo;
use frontbox_sound::{Music, MusicPriority, MusicSystem, MusicSystemExt, Track};

use crate::MenuProgram;
use crate::jukebox::{Jukebox, JukeboxTrack, JukeboxView};

/// A jukebox: lists every music track ([`Music`]) and plays the one a player picks, one at a time, until they leave.
/// It's a program a player starts from the program menu (see [`menu_program`](Self::menu_program)), and holds the
/// [`MachineProgram`] slot while it runs, so attract mode stops, and no game starts until it's over.
///
/// - `browse_switches` move the highlight through the tracks, going around at either end. The track playing carries
///   on meanwhile.
/// - `play_switch` plays the highlighted track: the start button unless it says otherwise. It's asked of
///   [`MusicSystem`] at [`MusicPriority::OVERRIDE`], and loops as the track does. Pressed on the track that's
///   playing, it stops it.
/// - Holding what `ends_when_held` names ends it, and the music with it. So does [`end`](Self::end). Without one, nothing
///   a player can press ends it, so give it a hold or two they'll try: the play button, and the flipper buttons.
///
/// When something takes the slot over (the operator menu), the track pauses, and picks up where it was when the
/// jukebox has it back.
///
/// It lists the tracks each time it starts, so ones added to the content folder while the game runs are there. A
/// track's title and artist come from its track file ([`Track`]), and one without a title is listed by its file name.
///
/// It draws nothing: it publishes the [`Jukebox`] state, and [`JukeboxScreenSystem`](crate::JukeboxScreenSystem)
/// shows it.
///
/// ```rust,ignore
/// app.system(
///   JukeboxSystem::new()
///     .browse_switches(SwitchQ::name("left_flipper_button"), SwitchQ::name("right_flipper_button"))
///     .play_switch(SwitchQ::name("start").or(SwitchQ::name("action")))
///     .ends_when_held(SwitchQ::name("start"), Duration::from_millis(1250))
///     .ends_when_held(SwitchQ::names(["left_flipper_button", "right_flipper_button"]), Duration::from_secs(1)),
/// );
/// app.system(JukeboxScreenSystem::new());
/// app.system(GameSelectSystem::new("Standard").menu_program(JukeboxSystem::menu_program()));
/// ```
///
/// ## States
/// - `Jukebox` - The tracks, the one highlighted, and the one playing, while it runs.
///
/// ## Requires
/// - `MusicSystem`
pub struct JukeboxSystem {
  previous: Option<SwitchQ>,
  next: Option<SwitchQ>,
  play: SwitchQ,
  /// Each ends the jukebox when it completes
  enders: Vec<SwitchCombo>,
  /// Listed as it starts
  tracks: Vec<JukeboxTrack>,
  highlighted: usize,
  /// Where the track asked for is in `tracks`
  playing: Option<usize>,
  /// It holds the slot
  running: bool,
  /// A play button was down as it started: the press that picked it from the menu. Nothing plays until it's let go.
  play_held: bool,
  handle: SystemHandle,
}

impl JukeboxSystem {
  pub fn new() -> Self {
    Self {
      previous: None,
      next: None,
      play: SwitchQ::name("start"),
      enders: Vec::new(),
      tracks: Vec::new(),
      highlighted: 0,
      playing: None,
      running: false,
      play_held: false,
      handle: SystemHandle::default(),
    }
  }

  /// What the program menu lists it as: "Jukebox", which starts it
  pub fn menu_program() -> MenuProgram {
    MenuProgram::new("Jukebox", |ctx| {
      ctx
        .systems
        .with::<JukeboxSystem, _>(|jukebox| jukebox.start(ctx.into()))
        .unwrap_or(false)
    })
    .description("Play music")
  }

  /// Move the highlight with these buttons: `previous` to the track before (the left flipper button, say), and `next`
  /// to the one after
  pub fn browse_switches(mut self, previous: SwitchQ, next: SwitchQ) -> Self {
    self.previous = Some(previous);
    self.next = Some(next);
    self
  }

  /// Play the highlighted track with this button, or any of several with `SwitchQ::or`. The start button
  /// (`SwitchQ::name("start")`) unless this says otherwise.
  pub fn play_switch(mut self, play: SwitchQ) -> Self {
    self.play = play;
    self
  }

  /// End the jukebox when every switch in `switches` has been held for `duration`: one button, or several together.
  /// Call it again for another way to end it.
  pub fn ends_when_held(mut self, switches: impl Into<SwitchQ>, duration: Duration) -> Self {
    self
      .enders
      .push(SwitchCombo::new(switches).held_for(duration));
    self
  }

  /// Starts the jukebox with the first track highlighted and nothing playing yet, if nothing else holds the slot and
  /// there's music to play. Returns whether it started.
  pub fn start(&mut self, ctx: &ServiceContext) -> bool {
    let ctx = &ctx.for_system(self.handle);
    let tracks = list_tracks(&ctx.resources);
    if tracks.is_empty() {
      log::warn!(target: "frontbox::jukebox", "There's no music to play, so the jukebox didn't start");
      return false;
    }
    if let Err(held) = ctx.slots.claim::<MachineProgram>() {
      log::info!(target: "frontbox::jukebox", "The jukebox can't start while {} is running", held.holder.name);
      return false;
    }
    log::info!(target: "frontbox::jukebox", "Jukebox started, with {} tracks", tracks.len());
    self.tracks = tracks;
    self.highlighted = 0;
    self.playing = None;
    self.running = true;
    self.play_held = self.is_play_held(ctx, None);
    self.publish(ctx);
    true
  }

  /// Ends the jukebox and its music, and gives up the slot. Does nothing while it isn't running.
  pub fn end(&mut self, ctx: &ServiceContext) {
    let ctx = &ctx.for_system(self.handle);
    if !self.running {
      return;
    }
    log::info!(target: "frontbox::jukebox", "Jukebox ended");
    ctx.release_music();
    self.running = false;
    self.tracks.clear();
    self.playing = None;
    // it's inactive from here, so it publishes now
    self.publish(ctx);
    ctx.slots.release::<MachineProgram>();
  }

  /// What the jukebox shows, or `None` while it isn't running
  fn view(&self) -> Option<JukeboxView> {
    self.running.then(|| JukeboxView {
      tracks: self.tracks.clone(),
      highlighted: self.highlighted,
      playing: self.playing,
    })
  }

  fn publish(&self, ctx: &SystemContext) {
    ctx.states.set(Jukebox(self.view()));
  }

  /// Moves the highlight `by` places through the tracks, going around at either end
  fn move_highlight(&mut self, by: isize, ctx: &SystemContext) {
    if self.tracks.is_empty() {
      return;
    }
    let count = self.tracks.len() as isize;
    self.highlighted = (self.highlighted as isize + by).rem_euclid(count) as usize;
    self.publish(ctx);
  }

  /// Plays the highlighted track, or stops it if it's the one playing
  fn play_or_stop_highlighted(&mut self, ctx: &SystemContext) {
    let Some(track) = self.tracks.get(self.highlighted) else {
      return;
    };
    if self.playing == Some(self.highlighted) {
      log::info!(target: "frontbox::jukebox", "Stopped {}", track.name);
      ctx.release_music();
      self.playing = None;
    } else {
      log::info!(target: "frontbox::jukebox", "Playing {}", track.name);
      ctx.request_music(&track.name, MusicPriority::OVERRIDE);
      self.playing = Some(self.highlighted);
    }
    self.publish(ctx);
  }

  /// Whether a play button other than `except` is down
  fn is_play_held(&self, ctx: &SystemContext, except: Option<usize>) -> bool {
    self
      .play
      .query_iter(ctx.into())
      .filter(|switch| Some(switch.id) != except)
      .any(|switch| ctx.switches.is_closed_by_id(switch.id).unwrap_or(false))
  }

  fn on_switch_closed(&mut self, switch: &Switch, ctx: &SystemContext) {
    if self.previous.as_ref().is_some_and(|q| q.matches(switch)) {
      self.move_highlight(-1, ctx);
    } else if self.next.as_ref().is_some_and(|q| q.matches(switch)) {
      self.move_highlight(1, ctx);
    } else if self.play.matches(switch) && !self.play_held {
      self.play_or_stop_highlighted(ctx);
    }
  }
}

impl Default for JukeboxSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for JukeboxSystem {
  fn description() -> Option<&'static str> {
    Some("Plays the music track a player picks, while they run the jukebox")
  }

  fn requires(requires: &mut Requires<Self>) {
    requires.system::<MusicSystem>();
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.slots.holds::<MachineProgram>()
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    self.handle = ctx.handle();
  }

  /// Something took the slot over. `MusicSystem` pauses the track until the jukebox has it back.
  fn on_deactivate(&mut self, ctx: &SystemContext) {
    ctx.states.set(Jukebox(None));
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.publish(ctx);
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    // every ender hears every event, to keep track of its switches, other than the press that started the jukebox:
    // holding on from the menu isn't holding to leave
    let starting_press = self.play_held
      && event
        .downcast_ref::<SwitchClosed>()
        .is_some_and(|closed| self.play.matches(&closed.switch));
    let mut held = false;
    if !starting_press {
      for ender in &mut self.enders {
        held |= ender.on_event(event, ctx);
      }
    }
    if held {
      self.end(ctx.into());
      return;
    }

    if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      self.on_switch_closed(switch, ctx);
    } else if let Some(SwitchOpened { switch }) = event.downcast_ref::<SwitchOpened>()
      && self.play_held
      && self.play.matches(switch)
    {
      self.play_held = self.is_play_held(ctx, Some(switch.id));
    }
  }
}

/// Every music track, in the order of their names
fn list_tracks(resources: &Resources) -> Vec<JukeboxTrack> {
  resources
    .names::<Music>()
    .into_iter()
    .map(|name| {
      let track = Track::of(&name, resources);
      JukeboxTrack {
        title: track.title.clone().unwrap_or_else(|| file_title(&name)),
        artist: track.artist.clone(),
        name,
      }
    })
    .collect()
}

/// `music/district.mp3` as `district`
fn file_title(name: &str) -> String {
  Path::new(name)
    .file_stem()
    .map(|stem| stem.to_string_lossy().into_owned())
    .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  const START: &str = "start";
  const LEFT: &str = "left_flipper_button";
  const RIGHT: &str = "right_flipper_button";

  /// A jukebox and a music system, on a content folder of their own with three tracks, one of them with a track file
  fn context() -> (TestContext, SystemHandle) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("frontbox-jukebox-{}-{id}", std::process::id()));
    std::fs::create_dir_all(folder.join("music")).unwrap();
    for name in ["music/a.mp3", "music/b.mp3", "music/c.mp3"] {
      std::fs::write(folder.join(name), b"").unwrap();
    }
    std::fs::write(
      folder.join("music/b.track"),
      "Track(title: \"District\", artist: \"Someone\")",
    )
    .unwrap();

    let mut context = TestContext::default();
    context.set_resources(Resources::new(&folder));
    context.insert_system(MusicSystem::new());
    let handle = context.insert_system(
      JukeboxSystem::new()
        .browse_switches(SwitchQ::name(LEFT), SwitchQ::name(RIGHT))
        .play_switch(SwitchQ::name(START)),
    );
    with_jukebox(&context, handle, |jukebox, ctx| jukebox.on_spawn(ctx));
    (context, handle)
  }

  fn with_jukebox(
    context: &TestContext,
    handle: SystemHandle,
    f: impl FnOnce(&mut JukeboxSystem, &SystemContext),
  ) {
    let ctx = context.svc_ctx().for_system(handle);
    let mut jukebox = ctx.systems.expect::<JukeboxSystem>();
    f(&mut jukebox, &ctx);
  }

  fn press(context: &TestContext, handle: SystemHandle, name: &'static str) {
    let switch = Switch {
      name,
      ..Default::default()
    };
    with_jukebox(context, handle, |jukebox, ctx| {
      jukebox.on_event(&SwitchClosed::new(switch.clone()), ctx);
      jukebox.on_event(&SwitchOpened::new(switch), ctx);
    });
  }

  fn view(context: &TestContext, handle: SystemHandle) -> Option<JukeboxView> {
    let mut view = None;
    with_jukebox(context, handle, |jukebox, _| view = jukebox.view());
    view
  }

  fn start(context: &TestContext, handle: SystemHandle) -> bool {
    let mut started = false;
    with_jukebox(context, handle, |jukebox, ctx| {
      started = jukebox.start(ctx.into())
    });
    started
  }

  #[test]
  fn it_lists_every_track_by_title_or_file_name() {
    let (context, handle) = context();
    assert!(start(&context, handle));
    let view = view(&context, handle).unwrap();
    let titles: Vec<_> = view
      .tracks
      .iter()
      .map(|track| track.title.as_str())
      .collect();
    assert_eq!(titles, ["a", "District", "c"]);
    assert_eq!(view.tracks[1].artist.as_deref(), Some("Someone"));
    assert_eq!(view.tracks[1].name, "music/b.mp3");
    assert_eq!((view.highlighted, view.playing), (0, None));
  }

  #[test]
  fn starting_holds_the_program_and_ending_gives_it_back() {
    let (context, handle) = context();
    start(&context, handle);
    let ctx = context.svc_ctx().for_system(handle);
    assert!(ctx.slots.holds::<MachineProgram>());

    with_jukebox(&context, handle, |jukebox, ctx| jukebox.end(ctx.into()));
    assert!(!ctx.slots.holds::<MachineProgram>());
    assert_eq!(view(&context, handle), None);
  }

  #[test]
  fn it_doesnt_start_while_something_else_holds_the_program() {
    let (mut context, handle) = context();
    let other = context.insert_system(MusicSystem::new());
    context
      .svc_ctx()
      .for_system(other)
      .slots
      .claim::<MachineProgram>()
      .unwrap();
    assert!(!start(&context, handle));
    assert_eq!(view(&context, handle), None);
  }

  #[test]
  fn it_doesnt_start_without_music() {
    let mut context = TestContext::default();
    context.set_resources(Resources::without_folder());
    let handle = context.insert_system(JukeboxSystem::new());
    with_jukebox(&context, handle, |jukebox, ctx| jukebox.on_spawn(ctx));
    assert!(!start(&context, handle));
  }

  #[test]
  fn the_flippers_move_the_highlight_around_and_start_plays_it() {
    let (context, handle) = context();
    start(&context, handle);

    press(&context, handle, LEFT);
    assert_eq!(view(&context, handle).unwrap().highlighted, 2);
    press(&context, handle, RIGHT);
    press(&context, handle, RIGHT);
    let view_now = view(&context, handle).unwrap();
    assert_eq!((view_now.highlighted, view_now.playing), (1, None));

    press(&context, handle, START);
    assert_eq!(view(&context, handle).unwrap().playing, Some(1));

    // browsing leaves the track playing
    press(&context, handle, RIGHT);
    let view_now = view(&context, handle).unwrap();
    assert_eq!((view_now.highlighted, view_now.playing), (2, Some(1)));
  }
}
