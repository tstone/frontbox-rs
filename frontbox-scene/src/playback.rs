use std::collections::BTreeMap;
use std::sync::Arc;

use frontbox_core::prelude::*;
use frontbox_gfx::animation::{Curve, Lerp};
use frontbox_gfx::scene::{EndBehavior, MusicTime, Value, Variables};

use crate::*;

/// A [`Scene`] being played: the clock, variables, and everything else that's only true while it plays, none of which is
/// written to a file. The [`SceneSystem`] makes one from a [`PlayableScene`] for each scene it's given to play, and
/// systems that draw a kind of layer read them from it.
#[derive(Debug, Clone)]
pub struct Playback {
  scene: Arc<Scene>,
  variables: Variables,
  /// Variables moving toward a value, by name
  easing: BTreeMap<String, Ease>,
  elapsed: Duration,
  /// How much of the scene plays in a second
  speed: f32,
  playback_seed: u32,
  /// Whether the clock is stopped
  paused: bool,
  /// The scene time the clock last started moving from
  played_from: f32,
  /// Where the music being heard is
  music: Option<MusicTime>,
  /// A preview track, where it is at the scene's start, which it follows in place of the music being heard
  preview_track: Option<MusicTime>,
}

impl Playback {
  /// At the start of the scene, with a seed of its own
  pub(crate) fn new<C>(playable: &PlayableScene<C>) -> Self {
    Self {
      scene: playable.scene().clone(),
      variables: playable.variables().clone(),
      easing: BTreeMap::new(),
      elapsed: Duration::ZERO,
      speed: playable.speed(),
      playback_seed: rand::random(),
      paused: false,
      played_from: 0.0,
      music: None,
      preview_track: None,
    }
  }

  /// Puts the clock at `time` into the scene, counting every cycle before it, for something that shows a moment of its
  /// own choosing, such as an editor's preview. It goes on from there unless it's paused. One put past its last cycle
  /// is complete, and is removed like any other unless it holds its last moment.
  pub fn seek(&mut self, time: Duration) {
    self.elapsed = time;
    self.played_from = time.as_secs_f32();
    self.follow_preview_track();
  }

  /// Stops the clock where it is. The playback is still shown. Eased variables keep moving.
  pub fn pause(&mut self) {
    self.paused = true;
  }

  /// Starts the clock again from where it was paused
  pub fn resume(&mut self) {
    if self.paused {
      self.paused = false;
      self.played_from = self.elapsed.as_secs_f32();
    }
  }

  pub fn is_paused(&self) -> bool {
    self.paused
  }

  /// How much of the scene plays in a second: 1.0 at its own pace. A scene with a tempo also plays as much faster or
  /// slower as the music playing is ([`Timing::speed_with_music`](frontbox_gfx::scene::Timing::speed_with_music)).
  pub fn speed(&self) -> f32 {
    let with_music = self.scene.timing.map_or(1.0, |timing| {
      timing.speed_with_music(self.music.as_ref().and_then(|music| music.bpm))
    });
    self.speed * with_music
  }

  /// The scene time the clock last started moving from: the top, or where it was last put with [`Playback::seek`] or
  /// resumed. What plays something as the clock passes it, as sounds are, plays nothing from before this, so a seek
  /// doesn't play everything it skipped.
  pub fn played_from(&self) -> f32 {
    self.played_from
  }

  /// Draws its random choices from `seed`, in place of the seed of its own it started with. Two playbacks of a scene
  /// with the same seed make the same choices.
  pub fn set_seed(&mut self, seed: u32) {
    self.playback_seed = seed;
  }

  /// Sets a variable, taking the place of the scene's default, and of any ease toward another value
  pub(crate) fn set_variable(&mut self, name: impl Into<String>, value: impl Into<Value>) {
    let (name, value) = (name.into(), value.into());
    self.scene.warn_if_missing(&name, &value);
    self.insert_variable(name, value);
  }

  /// [`Playback::set_variable`] for a value that was already checked against the scene
  pub(crate) fn insert_variable(&mut self, name: String, value: Value) {
    self.easing.remove(&name);
    self.variables.insert(name, value);
  }

  /// Moves a variable from where it is now to `to` over `duration`, along `curve`. Where it is now is the value it was
  /// last set or eased to, or else the scene's default. One with neither is set to `to` straight away.
  pub(crate) fn ease_variable(
    &mut self,
    name: impl Into<String>,
    to: impl Into<Value>,
    duration: Duration,
    curve: Curve,
  ) {
    let name = name.into();
    let to = to.into();
    let from = self
      .variables
      .get(&name)
      .or_else(|| self.scene.variables.get(&name))
      .cloned();
    match from {
      Some(from) if !duration.is_zero() => {
        self.easing.insert(
          name,
          Ease {
            from,
            to,
            elapsed: Duration::ZERO,
            duration,
            curve,
          },
        );
      }
      _ => self.set_variable(name, to),
    }
  }

  /// Moves time forward by `delta`. Eased variables keep moving once the scene has completed, and while it's paused.
  pub(crate) fn advance(&mut self, delta: Duration) {
    for (name, ease) in &mut self.easing {
      ease.elapsed = (ease.elapsed + delta).min(ease.duration);
      self.variables.insert(name.clone(), ease.value());
    }
    self.easing.retain(|_, ease| ease.elapsed < ease.duration);

    if !self.paused && !self.is_complete() {
      self.elapsed += delta.mul_f32(self.speed());
    }
    self.follow_preview_track();
  }

  /// Whether the scene has played through. A scene that's static or repeats forever never completes, and plays until
  /// it's stopped.
  pub fn is_complete(&self) -> bool {
    self.scene.is_complete(self.elapsed.as_secs_f32())
  }

  /// Whether there's anything to show: it hasn't completed, or it holds its last moment
  pub fn is_shown(&self) -> bool {
    self
      .scene
      .timing
      .is_some_and(|timing| timing.end == EndBehavior::Hold)
      || !self.is_complete()
  }

  pub fn scene(&self) -> &Scene {
    &self.scene
  }

  /// Where it is now, for sampling the scene's layers with [`Scene::frame`]
  pub fn moment(&self) -> Moment<'_> {
    Moment {
      time: self.elapsed.as_secs_f32(),
      playback_seed: self.playback_seed,
      variables: &self.variables,
      music: self.music.as_ref(),
    }
  }

  /// Where the music being heard is, which [`Self::moment`] gives its layers. The [`SceneSystem`] sets it each tick
  /// from the [`MusicClock`]. One with [preview track](Self::set_preview_track) follows that instead.
  pub fn set_music(&mut self, music: Option<MusicTime>) {
    if self.preview_track.is_some() {
      return;
    }
    self.music = music;
    self.align_to_beats();
  }

  /// A track that plays from the scene's start, given where it is then, as an editor's preview track is: what keeps
  /// time with the music follows it, wherever the scene's clock is, rather than the music the machine is playing. Its
  /// tracks play on without looping. With none, it follows the music being heard again from the next tick.
  ///
  /// The track is taken to be at the scene's clock, second for second. That only holds while the scene plays at its
  /// written speed: the track has no tempo, or the same one as the scene's
  /// ([`Timing::tempo`](frontbox_gfx::scene::Timing::tempo)), which the console's editor keeps it at while a preview
  /// track is chosen. At another tempo the scene plays faster or slower and the track's place here doesn't, so what
  /// follows its beats drifts.
  pub fn set_preview_track(&mut self, music: Option<MusicTime>) {
    self.preview_track = music;
    self.follow_preview_track();
  }

  /// Puts the music where the preview track is at the scene's time
  fn follow_preview_track(&mut self) {
    if let Some(preview) = &self.preview_track {
      self.music = Some(preview.later(self.elapsed.as_secs_f64()));
    }
  }

  /// For a scene aligned to the music's beats, puts its clock where the music is in its cycle, keeping the cycles it's
  /// played. Ahead by a little, it's moved on as the clock moves. A jump, as when it starts or the music changes, is a
  /// seek, so what it skipped isn't played. One that's paused stays where it is.
  fn align_to_beats(&mut self) {
    if self.paused || self.is_complete() {
      return;
    }
    let Some(timing) = self.scene.timing else {
      return;
    };
    let Some(in_cycle) = self
      .music
      .as_ref()
      .and_then(MusicTime::beats)
      .and_then(|beats| timing.aligned_time(beats))
    else {
      return;
    };
    let elapsed = self.elapsed.as_secs_f32();
    let cycle_start = (elapsed / timing.duration).floor() * timing.duration;
    let mut aligned = cycle_start + in_cycle;
    // the music has gone on into the next cycle, or back into the last
    if aligned < elapsed - timing.duration / 2.0 {
      aligned += timing.duration;
    } else if aligned > elapsed + timing.duration / 2.0 && cycle_start > 0.0 {
      aligned -= timing.duration;
    }
    if (aligned - elapsed).abs() > MOST_OFF_BEAT {
      self.seek(Duration::from_secs_f32(aligned));
    } else if aligned > elapsed {
      self.elapsed = Duration::from_secs_f32(aligned);
    }
  }
}

/// Seconds of scene time a scene aligned to beats can be off from the music before it's moved there with a seek. Less
/// is how far the two clocks move apart between ticks, which it's moved on by, or waits out.
const MOST_OFF_BEAT: f32 = 0.03;

/// A variable moving from one value to another
#[derive(Debug, Clone)]
struct Ease {
  from: Value,
  to: Value,
  elapsed: Duration,
  duration: Duration,
  curve: Curve,
}

impl Ease {
  fn value(&self) -> Value {
    let phase = self.elapsed.as_secs_f32() / self.duration.as_secs_f32();
    self.from.interpolate(&self.to, self.curve.sample(phase))
  }
}

#[cfg(test)]
mod tests {
  use frontbox_gfx::animation::Cycle;
  use frontbox_gfx::scene::Timing;

  use super::*;

  fn timed(duration: f32, cycle: Cycle) -> PlayableScene {
    PlayableScene::new(Scene::new(vec![]).timing(Timing::new(duration, cycle)))
  }

  fn float(playback: &Playback, name: &str) -> Option<f32> {
    match playback.moment().variables.get(name) {
      Some(Value::Float(value)) => Some(*value),
      _ => None,
    }
  }

  #[test]
  fn time_moves_at_the_speed_its_played_at() {
    let mut playback = Playback::new(&timed(1.0, Cycle::Once).over(Duration::from_secs(2)));
    playback.advance(Duration::from_millis(500));
    assert_eq!(playback.moment().time, 0.25);
  }

  #[test]
  fn a_scene_with_a_tempo_keeps_time_with_the_music() {
    let at_120 = PlayableScene::new(
      Scene::new(vec![]).timing(Timing::new(4.0, Cycle::Forever).tempo(120.0)),
    );
    let mut playback = Playback::new(&at_120);
    playback.advance(Duration::from_millis(500));
    assert_eq!(playback.moment().time, 0.5, "as written without music");

    let music = |bpm| MusicTime {
      track: "music/test.mp3".into(),
      position: 0.0,
      bpm,
      first_beat: 0.0,
      heard: Vec::new(),
    };
    playback.set_music(Some(music(Some(180.0))));
    assert_eq!(playback.speed(), 1.5);
    playback.advance(Duration::from_millis(500));
    assert_eq!(playback.moment().time, 1.25);

    // music without a tempo leaves it as written
    playback.set_music(Some(music(None)));
    assert_eq!(playback.speed(), 1.0);
  }

  fn at_beat(beats: f64) -> MusicTime {
    // at 120, a beat is half a second
    MusicTime {
      track: "music/test.mp3".into(),
      position: 1.0 + beats / 2.0,
      bpm: Some(120.0),
      first_beat: 1.0,
      heard: Vec::new(),
    }
  }

  fn aligned(cycle: Cycle) -> Playback {
    // 8 beats at 120
    Playback::new(&PlayableScene::new(
      Scene::new(vec![]).timing(Timing::new(4.0, cycle).tempo(120.0).aligned_to_beats()),
    ))
  }

  #[test]
  fn a_scene_aligned_to_beats_joins_its_cycle_where_the_music_is() {
    let mut playback = aligned(Cycle::Forever);
    playback.set_music(Some(at_beat(19.0)));
    assert_eq!(playback.moment().time, 1.5, "3 beats into a cycle of 8");
    assert_eq!(playback.played_from(), 1.5, "what it skipped isn't played");

    // the music goes on into the next cycle, and so does the scene
    playback.advance(Duration::from_millis(2500));
    playback.set_music(Some(at_beat(24.04)));
    assert!((playback.moment().time - 4.02).abs() < 1e-4, "{}", playback.moment().time);
    assert_eq!(playback.played_from(), 1.5, "a little behind, it's moved on rather than sought");

    // the music jumps, as a track changing does
    playback.set_music(Some(at_beat(27.0)));
    assert!((playback.moment().time - 5.5).abs() < 1e-4, "{}", playback.moment().time);
    assert!((playback.played_from() - 5.5).abs() < 1e-4);
  }

  #[test]
  fn a_scene_aligned_to_beats_plays_from_its_start_without_music_or_while_paused() {
    let mut playback = aligned(Cycle::Forever);
    playback.set_music(None);
    assert_eq!(playback.moment().time, 0.0);

    playback.pause();
    playback.set_music(Some(at_beat(3.0)));
    assert_eq!(playback.moment().time, 0.0);
  }

  #[test]
  fn preview_track_is_where_the_scenes_clock_is() {
    let mut playback = aligned(Cycle::Forever);
    playback.set_preview_track(Some(at_beat(0.0)));
    playback.seek(Duration::from_secs(3));
    assert_eq!(playback.moment().music.unwrap().position, 4.0, "the first beat is 1s in");
    playback.advance(Duration::from_millis(500));
    assert_eq!(playback.moment().music.unwrap().position, 4.5);

    // the music being heard is left out, and the scene isn't moved to it
    playback.set_music(Some(at_beat(1.0)));
    assert_eq!(playback.moment().music.unwrap().position, 4.5);
    assert_eq!(playback.moment().time, 3.5);
  }

  #[test]
  fn a_scene_that_isnt_aligned_starts_at_its_start() {
    let mut playback = Playback::new(&PlayableScene::new(
      Scene::new(vec![]).timing(Timing::new(4.0, Cycle::Forever).tempo(120.0)),
    ));
    playback.set_music(Some(at_beat(3.0)));
    assert_eq!(playback.moment().time, 0.0);
  }

  #[test]
  fn it_completes_once_every_cycle_has_played() {
    let mut playback = Playback::new(&timed(0.5, Cycle::Times(2)));
    playback.advance(Duration::from_millis(900));
    assert!(!playback.is_complete());
    playback.advance(Duration::from_millis(200));
    assert!(playback.is_complete());
    assert!(!playback.is_shown());
  }

  #[test]
  fn one_that_holds_is_still_shown_once_complete() {
    let mut playback = Playback::new(&PlayableScene::new(
      Scene::new(vec![]).timing(Timing::new(0.5, Cycle::Once).end(EndBehavior::Hold)),
    ));
    playback.advance(Duration::from_secs(1));
    assert!(playback.is_complete() && playback.is_shown());
  }

  #[test]
  fn each_one_has_a_seed_of_its_own() {
    let playable = timed(0.5, Cycle::Once);
    let seeds: Vec<_> = (0..8)
      .map(|_| Playback::new(&playable).moment().playback_seed)
      .collect();
    assert!(seeds.iter().any(|seed| *seed != seeds[0]), "{seeds:?}");
  }

  #[test]
  fn a_paused_one_keeps_its_time_until_resumed() {
    let mut playback = Playback::new(&timed(1.0, Cycle::Once));
    playback.advance(Duration::from_millis(250));
    playback.pause();
    playback.advance(Duration::from_millis(250));
    assert_eq!(playback.moment().time, 0.25);
    assert!(playback.is_shown());

    playback.resume();
    playback.advance(Duration::from_millis(250));
    assert_eq!(playback.moment().time, 0.5);
    assert_eq!(playback.played_from(), 0.25);
  }

  #[test]
  fn seeking_puts_the_clock_there_and_it_goes_on() {
    let mut playback = Playback::new(&timed(1.0, Cycle::Times(3)));
    playback.seek(Duration::from_millis(1500));
    assert_eq!(playback.moment().time, 1.5);
    assert_eq!(playback.played_from(), 1.5);
    playback.advance(Duration::from_millis(250));
    assert_eq!(playback.moment().time, 1.75);

    playback.seek(Duration::from_secs(3));
    assert!(playback.is_complete());
  }

  #[test]
  fn a_seed_can_be_given() {
    let mut playback = Playback::new(&timed(0.5, Cycle::Once));
    playback.set_seed(7);
    assert_eq!(playback.moment().playback_seed, 7);
  }

  #[test]
  fn an_eased_param_moves_from_where_it_was() {
    let mut playback = Playback::new(&PlayableScene::new(Scene::new(vec![])).variable("y", 0.0));
    playback.ease_variable("y", 10.0, Duration::from_secs(1), Curve::Linear);
    playback.advance(Duration::from_millis(250));
    assert_eq!(float(&playback, "y"), Some(2.5));
    playback.advance(Duration::from_secs(2));
    assert_eq!(float(&playback, "y"), Some(10.0));
  }

  #[test]
  fn an_eased_param_starts_from_the_scenes_default() {
    let mut scene = Scene::new(vec![]);
    scene.variables.insert("y".into(), Value::Float(4.0));
    let mut playback = Playback::new(&PlayableScene::new(scene));
    playback.ease_variable("y", 8.0, Duration::from_secs(1), Curve::Linear);
    playback.advance(Duration::from_millis(500));
    assert_eq!(float(&playback, "y"), Some(6.0));
  }

  #[test]
  fn setting_an_eased_param_ends_the_ease() {
    let mut playback = Playback::new(&PlayableScene::new(Scene::new(vec![])).variable("y", 0.0));
    playback.ease_variable("y", 10.0, Duration::from_secs(1), Curve::Linear);
    playback.set_variable("y", 3.0);
    playback.advance(Duration::from_millis(500));
    assert_eq!(float(&playback, "y"), Some(3.0));
  }

  #[test]
  fn a_param_with_nowhere_to_ease_from_is_set() {
    let mut playback = Playback::new(&PlayableScene::new(Scene::new(vec![])));
    playback.ease_variable("y", 10.0, Duration::from_secs(1), Curve::Linear);
    assert_eq!(float(&playback, "y"), Some(10.0));
  }
}
