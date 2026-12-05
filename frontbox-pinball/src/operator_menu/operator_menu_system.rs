use frontbox_core::prelude::*;

use frontbox_display::bundled_sounds;
#[cfg(feature = "sound")]
use frontbox_sound::SoundSystemExt;

use crate::coin_door::{
  CoinDoor, CoinDoorSystem, MenuButton, MenuButtonPressed, MenuButtonReleased,
};
#[cfg(feature = "sound")]
use crate::configs;
use crate::operator_menu::OperatorMenu;

pub(super) const SELECT_SOUND: &str = bundled_sounds::MENU_SELECT;
pub(super) const INC_SOUND: &str = bundled_sounds::MENU_UP;
pub(super) const DEC_SOUND: &str = bundled_sounds::MENU_DOWN;
pub(super) const BACK_SOUND: &str = bundled_sounds::MENU_BACK;
const MENU_BEGIN_SND: &str = bundled_sounds::DOOR_OPEN;
pub(super) const NOT_ALLOWED_SOUND: &str = bundled_sounds::MENU_NOT_ALLOWED;
const MENU_END_SND: &str = bundled_sounds::MENU_END;
/// How long the volume stays on the door warning after inc or dec changes it
const VOLUME_SHOWN_FOR: Duration = Duration::from_secs(2);

/// The operator menu described by a [`MenuSection`], open while the coin door is (the [`CoinDoor`] state). Opening the
/// door shows a warning that the door is open ([`OperatorMenuPage::DoorOpen`]). There, inc and dec turn the machine's volume up and down (with the
/// `sound` feature) and show it for a moment, and select opens the menu. The four menu buttons move through it: inc
/// and dec move the highlight or change the setting being edited, select opens the highlighted row, and back returns to
/// where it was opened from, and from the top of the menu to the warning. Closing the door closes it.
///
/// A setting opened from the menu is edited without changing it: inc and dec step the value shown, both together put
/// it back to the setting's default, select sets the setting to it, and back (or closing the door) leaves the setting
/// as it was. Holding inc or dec repeats it ([`MenuButtonPressed::repeated`]).
///
/// The open menu is what the machine is running: it takes the [`MachineProgram`] slot from whatever has it (a game,
/// whose systems stop until it's given back), and gives it back from the warning or when the door closes. A tool the
/// menu starts takes the slot over from the menu, which draws nothing and leaves it the buttons until the tool gives
/// the slot back. Closing the door ends the menu and any tool with it, and the slot goes back to what the menu took it
/// from.
///
/// It reads no switches. [`CoinDoorSystem`](crate::CoinDoorSystem) sets the state and sends each button press
/// ([`MenuButtonPressed`]), so the menu does nothing without one.
///
/// It draws nothing: it publishes what's open as the [`OperatorMenu`] state, and a system for the machine's display
/// draws it ([`DmdOperatorMenuScreenSystem`](crate::operator_menu::DmdOperatorMenuScreenSystem) for a DMD).
///
/// ```rust,ignore
/// app.system(CoinDoorSystem::new(DOOR).menu_buttons(MenuButtonSwitches { back, select, inc, dec }));
/// app.system(OperatorMenuSystem::new(&MENU));
/// app.system(DmdOperatorMenuScreenSystem::new());
/// ```
pub struct OperatorMenuSystem {
  /// Whether the coin door is open
  open: bool,
  active_section: &'static MenuSection,
  /// The sections above the active one, each with the line that was highlighted in it, so going back highlights it again
  parents: Vec<(&'static MenuSection, usize)>,
  /// Index into the active section's [`menu_lines`]
  highlighted: usize,
  page: OperatorMenuPage,
  /// The volume inc or dec set from the door warning, and how much longer it shows there
  volume_shown: Option<(u8, Duration)>,
  /// The menu took the [`MachineProgram`] slot, and holds it or gets it back when what took it over from the menu
  /// (a tool) releases it
  took_program: bool,
  /// Something the menu started (a tool) has taken the slot over from it. The menu draws nothing and leaves the
  /// buttons to it until it gives the slot back.
  waiting_for_tool: bool,
  /// The value of the setting being edited, set when select keeps it
  editing: Option<ConfigDomainValue>,
  /// The button being handled is held and repeating
  repeating: bool,
  /// Whether inc and dec are held down, so both together restore a setting's default
  inc_held: bool,
  dec_held: bool,
}

impl OperatorMenuSystem {
  pub fn new(root: &'static MenuSection) -> Self {
    Self {
      open: false,
      active_section: root,
      parents: Vec::new(),
      highlighted: first_highlightable(root),
      page: OperatorMenuPage::Lines,
      volume_shown: None,
      took_program: false,
      waiting_for_tool: false,
      editing: None,
      repeating: false,
      inc_held: false,
      dec_held: false,
    }
  }

  /// Takes the [`MachineProgram`] slot from whatever has it, which picks up again when the menu gives it back
  fn take_program(&mut self, ctx: &SystemContext) {
    ctx.slots.take_over::<MachineProgram>();
    self.took_program = true;
  }

  /// Gives back the [`MachineProgram`] slot, if the menu took it
  fn give_back_program(&mut self, ctx: &SystemContext) {
    if self.took_program {
      ctx.slots.release::<MachineProgram>();
      self.took_program = false;
    }
    self.waiting_for_tool = false;
  }

  /// The door opened: the warning shows
  pub(super) fn door_opened(&mut self, ctx: &SystemContext) {
    if let Some(problem) = setup_problem(ctx) {
      log::error!(target: "frontbox::coin_door", "{problem}");
    }
    self.open = true;
    self.page = OperatorMenuPage::DoorOpen;
    play_sound(MENU_BEGIN_SND, ctx);
  }

  /// The door closed: the menu closes, and gives the slot back, or its place behind a tool, which ends itself
  pub(super) fn door_closed(&mut self, ctx: &SystemContext) {
    self.open = false;
    self.volume_shown = None;
    self.editing = None;
    self.inc_held = false;
    self.dec_held = false;
    if self.page == OperatorMenuPage::Edit {
      self.page = OperatorMenuPage::Lines;
    }
    self.give_back_program(ctx);
    play_sound(MENU_END_SND, ctx);
  }

  /// What the menu shows, or `None` while it's closed, or while a tool it started runs
  fn view(&self) -> Option<OperatorMenuView> {
    (self.open && !self.waiting_for_tool).then_some(OperatorMenuView {
      section: self.active_section,
      page: self.page,
      highlighted: self.highlighted,
      volume: self.volume_shown.map(|(volume, _)| volume),
      editing: self.editing,
    })
  }

  /// The setting on the edit page, and the value it's being changed to
  fn edited(&self) -> Option<(&'static ConfigDefinition, ConfigDomainValue)> {
    match (self.page, self.highlighted_row(), self.editing) {
      (OperatorMenuPage::Edit, Some(MenuRow::Config(config)), Some(value)) => {
        Some((*config, value))
      }
      _ => None,
    }
  }

  /// The highlighted row, or `None` in a section without rows, where only its name is listed
  fn highlighted_row(&self) -> Option<&'static MenuRow> {
    highlighted_row(self.active_section, self.highlighted)
  }

  /// Sets [`OperatorMenu`] to what the menu shows now. Called after anything that can change it.
  fn publish(&self, ctx: &SystemContext) {
    ctx.states.set(OperatorMenu(self.view()));
  }

  fn activate_section(&mut self, section: &'static MenuSection, highlighted: usize) {
    self.active_section = section;
    self.highlighted = highlighted;
  }

  pub(super) fn navigate_fwd(&mut self, ctx: &SystemContext) {
    if self.page == OperatorMenuPage::DoorOpen {
      play_sound(SELECT_SOUND, ctx);
      self.take_program(ctx);
      self.page = OperatorMenuPage::Lines;
      self.volume_shown = None;
      return;
    }
    if let Some((config, value)) = self.edited() {
      play_sound(SELECT_SOUND, ctx);
      ctx.config.set_value(config, value);
      log::info!(target: "frontbox::config", "{} set to {} from the operator menu", config.label, config.format(value));
      self.editing = None;
      self.page = OperatorMenuPage::Lines;
      return;
    }
    let Some(row) = self.highlighted_row() else {
      return;
    };
    match (self.page, row) {
      (OperatorMenuPage::Lines, MenuRow::Heading(_))
      | (OperatorMenuPage::Edit | OperatorMenuPage::About | OperatorMenuPage::DoorOpen, _) => {
        return;
      }
      _ => play_sound(SELECT_SOUND, ctx),
    }
    match (self.page, row) {
      (OperatorMenuPage::Confirm, MenuRow::Action(_, _, action)) => {
        self.page = OperatorMenuPage::Lines;
        action(ctx);
      }
      (_, MenuRow::Section(section)) => {
        self.parents.push((self.active_section, self.highlighted));
        self.activate_section(section, first_highlightable(section));
      }
      (_, MenuRow::Config(config)) => {
        self.editing = Some(ctx.config.inspect(config));
        self.page = OperatorMenuPage::Edit;
      }
      (_, MenuRow::Screen(MenuScreen::About)) => self.page = OperatorMenuPage::About,
      (_, MenuRow::Action(_, true, _)) => self.page = OperatorMenuPage::Confirm,
      (_, MenuRow::Action(_, false, action)) => action(ctx),
      (_, MenuRow::Heading(_)) => {}
    }
  }

  pub(super) fn navigate_back(&mut self, ctx: &SystemContext) {
    match self.page {
      OperatorMenuPage::DoorOpen => play_sound(NOT_ALLOWED_SOUND, ctx),
      OperatorMenuPage::Lines => {
        play_sound(BACK_SOUND, ctx);
        match self.parents.pop() {
          Some((parent, highlighted)) => self.activate_section(parent, highlighted),
          None => {
            self.page = OperatorMenuPage::DoorOpen;
            self.give_back_program(ctx);
          }
        }
      }
      OperatorMenuPage::Edit | OperatorMenuPage::About | OperatorMenuPage::Confirm => {
        play_sound(BACK_SOUND, ctx);
        // a setting being edited keeps the value it had
        self.editing = None;
        self.page = OperatorMenuPage::Lines;
      }
    }
  }

  pub(super) fn navigate_inc(&mut self, ctx: &SystemContext) {
    if let Some((config, value)) = self.edited() {
      let stepped = config.domain.inc(value);
      self.editing = Some(stepped);
      self.play_step(stepped != value, INC_SOUND, ctx);
      return;
    }
    match (self.page, self.highlighted_row()) {
      (OperatorMenuPage::DoorOpen, _) if self.change_volume(true, ctx) => {
        play_sound(INC_SOUND, ctx)
      }
      (OperatorMenuPage::Lines, _) => {
        let lines = menu_lines(self.active_section);
        let next = (self.highlighted + 1..lines.len()).find(|&i| lines[i].can_be_highlighted());
        if let Some(next) = next {
          self.highlighted = next;
        }
        self.play_step(next.is_some(), INC_SOUND, ctx);
      }
      _ => {}
    }
  }

  pub(super) fn navigate_dec(&mut self, ctx: &SystemContext) {
    if let Some((config, value)) = self.edited() {
      let stepped = config.domain.dec(value);
      self.editing = Some(stepped);
      self.play_step(stepped != value, DEC_SOUND, ctx);
      return;
    }
    match (self.page, self.highlighted_row()) {
      (OperatorMenuPage::DoorOpen, _) if self.change_volume(false, ctx) => {
        play_sound(DEC_SOUND, ctx)
      }
      (OperatorMenuPage::Lines, _) => {
        let lines = menu_lines(self.active_section);
        let prev = (0..self.highlighted)
          .rev()
          .find(|&i| lines[i].can_be_highlighted());
        if let Some(prev) = prev {
          self.highlighted = prev;
        }
        self.play_step(prev.is_some(), DEC_SOUND, ctx);
      }
      _ => {}
    }
  }

  /// Plays `sound` for a step that moved, or the not-allowed sound for one stopped at the end of a list or a setting's
  /// limit. A held button stays quiet there, rather than repeating it.
  fn play_step(&self, moved: bool, sound: &str, ctx: &SystemContext) {
    if moved {
      play_sound(sound, ctx);
    } else if !self.repeating {
      play_sound(NOT_ALLOWED_SOUND, ctx);
    }
  }

  fn set_held(&mut self, button: MenuButton, held: bool) {
    match button {
      MenuButton::Inc => self.inc_held = held,
      MenuButton::Dec => self.dec_held = held,
      MenuButton::Back | MenuButton::Select => {}
    }
  }

  /// Inc and dec held together: the setting being edited goes back to its default. Returns whether there's one.
  fn restore_default(&mut self, ctx: &SystemContext) -> bool {
    let Some((config, _)) = self.edited() else {
      return false;
    };
    self.editing = Some(config.default);
    play_sound(SELECT_SOUND, ctx);
    true
  }

  /// Turns the volume up or down a step from the door warning, and shows it there for a while. Returns whether there
  /// is a volume to change: without the `sound` feature, there isn't.
  fn change_volume(&mut self, up: bool, ctx: &SystemContext) -> bool {
    #[cfg(feature = "sound")]
    {
      let config = configs::VOLUME.display();
      match up {
        true => ctx.config.inc(config),
        false => ctx.config.dec(config),
      };
      let volume = ctx.config.get(&configs::VOLUME);
      log::debug!(target: "frontbox::display", "Volume set to {volume} from the door warning");
      self.volume_shown = Some((volume, VOLUME_SHOWN_FOR));
      true
    }
    #[cfg(not(feature = "sound"))]
    {
      let _ = (up, ctx);
      false
    }
  }
}

impl System for OperatorMenuSystem {
  fn requires(requires: &mut Requires<Self>) {
    requires.system::<CoinDoorSystem>();
  }

  fn description() -> Option<&'static str> {
    Some("Runs the operator menu while the coin door is open")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx.states.is(CoinDoor::Open)
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    // the door may already be open when the system starts
    if ctx.states.is(CoinDoor::Open) {
      self.door_opened(ctx);
      self.publish(ctx);
    }
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.door_opened(ctx);
    self.publish(ctx);
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.door_closed(ctx);
    self.publish(ctx);
  }

  fn on_tick(&mut self, delta: Duration, ctx: &SystemContext) {
    if let Some((_, left)) = &mut self.volume_shown {
      *left = left.saturating_sub(delta);
      if left.is_zero() {
        self.volume_shown = None;
        self.publish(ctx);
      }
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(changed) = event.downcast_ref::<SlotChanged<MachineProgram>>() {
      // a tool took the slot over from the menu, or gave it back
      self.waiting_for_tool =
        self.took_program && changed.to.is_none_or(|holder| holder.id != ctx.id());
      self.publish(ctx);
      return;
    }
    if let Some(released) = event.downcast_ref::<MenuButtonReleased>() {
      self.set_held(released.button, false);
      return;
    }
    if let Some(pressed) = event.downcast_ref::<MenuButtonPressed>()
      && self.open
      && !self.waiting_for_tool
    {
      if !pressed.repeated {
        self.set_held(pressed.button, true);
      }
      self.repeating = pressed.repeated;
      let both_held = self.inc_held && self.dec_held;
      match pressed.button {
        MenuButton::Back => self.navigate_back(ctx),
        MenuButton::Select => self.navigate_fwd(ctx),
        MenuButton::Inc | MenuButton::Dec if both_held && self.restore_default(ctx) => {}
        MenuButton::Inc => self.navigate_inc(ctx),
        MenuButton::Dec => self.navigate_dec(ctx),
      }
      self.publish(ctx);
    }
  }
}

/// What's missing for the menu to work, if anything: the [`CoinDoorSystem`] it relies on has no buttons named. Checked
/// when the door opens, as a system added after the menu isn't there yet when the menu spawns. A missing
/// `CoinDoorSystem` is reported as a missing dependency (see `requires`).
fn setup_problem(ctx: &SystemContext) -> Option<&'static str> {
  let door = ctx.systems.get::<CoinDoorSystem>()?;
  (!door.has_menu_buttons())
    .then_some("The operator menu has no buttons: name them with CoinDoorSystem::menu_buttons")
}

/// Plays `name` from the app's resources. A game's file at the same path replaces the one frontbox comes with.
pub(super) fn play_sound(name: &str, ctx: &SystemContext) {
  #[cfg(feature = "sound")]
  ctx.play_sound(name);
  #[cfg(not(feature = "sound"))]
  let _ = (name, ctx);
}

/// What the open operator menu shows, in the [`OperatorMenu`] state
#[derive(Clone, Copy, Serialize)]
pub struct OperatorMenuView {
  /// The section the operator is in. Serialized as its name.
  #[serde(serialize_with = "section_name")]
  pub section: &'static MenuSection,
  pub page: OperatorMenuPage,
  /// Index into the section's [`lines`](Self::lines)
  pub highlighted: usize,
  /// The volume, while it shows on the door warning after inc or dec changed it
  pub volume: Option<u8>,
  /// On the edit page, the value the setting is being changed to. The setting keeps its own until select sets this.
  pub editing: Option<ConfigDomainValue>,
}

impl OperatorMenuView {
  /// The section's name, then its rows
  pub fn lines(&self) -> Vec<OperatorMenuLine> {
    menu_lines(self.section)
  }

  /// The highlighted row, or `None` in a section without rows, where only its name is listed
  pub fn highlighted_row(&self) -> Option<&'static MenuRow> {
    highlighted_row(self.section, self.highlighted)
  }
}

impl PartialEq for OperatorMenuView {
  fn eq(&self, other: &Self) -> bool {
    std::ptr::eq(self.section, other.section)
      && self.page == other.page
      && self.highlighted == other.highlighted
      && self.volume == other.volume
      && self.editing == other.editing
  }
}

fn section_name<S: serde::Serializer>(
  section: &&'static MenuSection,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  serializer.serialize_str(&section.name)
}

/// What takes the display: the warning shown when the door opens, the lines of the section, or a page for the highlighted
/// row
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OperatorMenuPage {
  /// The door is open and the menu isn't yet: high voltage is off, and select opens the menu
  DoorOpen,
  /// The section's name and rows
  Lines,
  /// Editing the highlighted setting, whose new value is [`OperatorMenuView::editing`]
  Edit,
  About,
  /// Asking to confirm the highlighted action
  Confirm,
}

/// A line in the list a section shows
#[derive(Clone, Copy)]
pub enum OperatorMenuLine {
  /// The section's name, as a heading above its rows
  Name(&'static str),
  Row(&'static MenuRow),
}

impl OperatorMenuLine {
  /// Whether the highlight can be put on it: anything but a heading
  pub fn can_be_highlighted(&self) -> bool {
    !matches!(
      self,
      OperatorMenuLine::Name(_) | OperatorMenuLine::Row(MenuRow::Heading(_))
    )
  }
}

/// The section's name, then its rows
fn menu_lines(section: &'static MenuSection) -> Vec<OperatorMenuLine> {
  std::iter::once(OperatorMenuLine::Name(&section.name))
    .chain(section.rows.iter().map(OperatorMenuLine::Row))
    .collect()
}

fn first_highlightable(section: &'static MenuSection) -> usize {
  menu_lines(section)
    .iter()
    .position(OperatorMenuLine::can_be_highlighted)
    .unwrap_or(0)
}

/// The row at line `highlighted` of `section`. The first line is the section's name.
fn highlighted_row(section: &'static MenuSection, highlighted: usize) -> Option<&'static MenuRow> {
  highlighted
    .checked_sub(1)
    .and_then(|index| section.rows.get(index))
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The door opened, showing the warning
  fn door_opened(root: MenuSection, context: &TestContext) -> OperatorMenuSystem {
    let mut menu = OperatorMenuSystem::new(Box::leak(Box::new(root)));
    menu.door_opened(&context.sys_ctx());
    menu
  }

  /// The door opened, and select pressed to open the menu
  fn opened(root: MenuSection, context: &TestContext) -> OperatorMenuSystem {
    let mut menu = door_opened(root, context);
    menu.navigate_fwd(&context.sys_ctx());
    menu
  }

  fn root() -> MenuSection {
    MenuSection::root()
      .section(MenuSection::new("Audio"))
      .section(MenuSection::new("Lights"))
      .about()
  }

  #[test]
  fn it_reports_a_coin_door_system_without_menu_buttons() {
    let mut context = TestContext::default();
    context.insert_system(CoinDoorSystem::new("door"));
    assert!(
      setup_problem(&context.sys_ctx())
        .unwrap()
        .contains("no buttons")
    );

    let mut context = TestContext::default();
    context.insert_system(
      CoinDoorSystem::new("door").menu_buttons(crate::MenuButtonSwitches {
        back: "back",
        select: "select",
        inc: "inc",
        dec: "dec",
      }),
    );
    assert_eq!(setup_problem(&context.sys_ctx()), None);
  }

  #[test]
  fn the_menu_has_no_view_while_its_closed() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    assert!(menu.view().is_some());
    menu.door_closed(&context.sys_ctx());
    assert!(menu.view().is_none());
  }

  #[test]
  fn what_the_menu_shows_is_published_after_a_press_and_cleared_when_the_door_closes() {
    let mut context = TestContext::default();
    // a state is set by a system that's been spawned, which this stands in for
    let owner = context.insert_system(Other);
    let mut menu = door_opened(root(), &context);
    menu.on_event(&select_pressed(), &context.svc_ctx().for_system(owner));
    context.apply_states();
    let shown = context.sys_ctx().states.get::<OperatorMenu>().0;
    assert_eq!(shown.map(|view| view.page), Some(OperatorMenuPage::Lines));

    menu.on_deactivate(&context.svc_ctx().for_system(owner));
    context.apply_states();
    assert!(context.sys_ctx().states.get::<OperatorMenu>().0.is_none());
  }

  #[test]
  fn opening_the_door_shows_the_warning_until_select_is_pressed() {
    let context = TestContext::default();
    let mut menu = door_opened(root(), &context);
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::DoorOpen);
    for navigate in [
      OperatorMenuSystem::navigate_inc,
      OperatorMenuSystem::navigate_dec,
      OperatorMenuSystem::navigate_back,
    ] {
      navigate(&mut menu, &context.sys_ctx());
      assert_eq!(menu.view().unwrap().page, OperatorMenuPage::DoorOpen);
    }
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Lines);
  }

  #[cfg(feature = "sound")]
  #[test]
  fn inc_and_dec_on_the_warning_change_the_volume_and_show_it_for_a_while() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    let mut menu = door_opened(root(), &context);
    assert_eq!(menu.view().unwrap().volume, None);

    menu.navigate_dec(&ctx);
    menu.navigate_dec(&ctx);
    assert_eq!(ctx.config.get(&configs::VOLUME), configs::MAX_VOLUME - 2);
    assert_eq!(menu.view().unwrap().volume, Some(configs::MAX_VOLUME - 2));
    menu.navigate_inc(&ctx);
    assert_eq!(menu.view().unwrap().volume, Some(configs::MAX_VOLUME - 1));
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::DoorOpen);

    menu.on_tick(VOLUME_SHOWN_FOR - Duration::from_millis(1), &ctx);
    assert!(menu.view().unwrap().volume.is_some());
    menu.on_tick(Duration::from_millis(1), &ctx);
    assert_eq!(menu.view().unwrap().volume, None);
  }

  #[cfg(feature = "sound")]
  #[test]
  fn opening_the_menu_stops_showing_the_volume() {
    let context = TestContext::default();
    let mut menu = door_opened(root(), &context);
    menu.navigate_dec(&context.sys_ctx());
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().volume, None);
  }

  #[test]
  fn going_back_from_the_top_of_the_menu_shows_the_warning() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.navigate_fwd(&context.sys_ctx());
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Lines);
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::DoorOpen);
  }

  #[test]
  fn opening_the_door_again_shows_the_warning() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.door_closed(&context.sys_ctx());
    menu.door_opened(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::DoorOpen);
  }

  /// Another system, holding the slot or taking it over
  struct Other;
  impl System for Other {}

  #[test]
  fn opening_the_menu_takes_the_program_and_going_back_to_the_warning_gives_it_back() {
    let mut context = TestContext::default();
    let other = context.insert_system(Other);
    let other = context.svc_ctx().for_system(other);
    other.slots.claim::<MachineProgram>().unwrap();

    let mut menu = opened(root(), &context);
    let ctx = context.sys_ctx();
    assert!(ctx.slots.holds::<MachineProgram>(), "the menu has it");
    menu.navigate_back(&ctx);
    assert!(other.slots.holds::<MachineProgram>(), "given back");
  }

  #[test]
  fn closing_the_door_gives_the_program_back() {
    let mut context = TestContext::default();
    let other = context.insert_system(Other);
    context
      .svc_ctx()
      .for_system(other)
      .slots
      .claim::<MachineProgram>()
      .unwrap();

    let mut menu = opened(root(), &context);
    let ctx = context.sys_ctx();
    menu.door_closed(&ctx);
    assert!(
      context
        .svc_ctx()
        .for_system(other)
        .slots
        .holds::<MachineProgram>()
    );
  }

  /// Hands the menu the events broadcast since the last call, as the run loop would
  fn deliver(menu: &mut OperatorMenuSystem, context: &mut TestContext) {
    for event in context.events_emitted() {
      menu.on_event(event.event.as_ref(), &context.sys_ctx());
    }
  }

  #[test]
  fn the_menu_waits_while_a_tool_it_started_has_the_program() {
    let mut context = TestContext::default();
    let tool = context.insert_system(Other);
    let mut menu = opened(root(), &context);
    deliver(&mut menu, &mut context);

    context
      .svc_ctx()
      .for_system(tool)
      .slots
      .take_over::<MachineProgram>();
    deliver(&mut menu, &mut context);
    assert!(menu.view().is_none(), "the tool draws");
    menu.on_event(&select_pressed(), &context.sys_ctx());
    assert!(menu.view().is_none(), "and takes the buttons");

    context
      .svc_ctx()
      .for_system(tool)
      .slots
      .release::<MachineProgram>();
    deliver(&mut menu, &mut context);
    assert_eq!(
      menu.view().unwrap().page,
      OperatorMenuPage::Lines,
      "back where it was"
    );
  }

  /// The game holds the slot, the menu took it, and a tool took it over from the menu
  fn tool_running(context: &mut TestContext) -> (OperatorMenuSystem, SystemHandle, SystemHandle) {
    let game = context.insert_system(Other);
    context
      .svc_ctx()
      .for_system(game)
      .slots
      .claim::<MachineProgram>()
      .unwrap();
    let tool = context.insert_system(Numbered::<1>);
    let mut menu = opened(root(), context);
    context
      .svc_ctx()
      .for_system(tool)
      .slots
      .take_over::<MachineProgram>();
    deliver(&mut menu, context);
    (menu, game, tool)
  }

  #[test]
  fn closing_the_door_under_a_tool_gives_up_the_menus_place() {
    let mut context = TestContext::default();
    let (mut menu, game, tool) = tool_running(&mut context);

    menu.door_closed(&context.sys_ctx());
    // the tool ends itself when the door closes
    context
      .svc_ctx()
      .for_system(tool)
      .slots
      .release::<MachineProgram>();
    assert!(
      context
        .svc_ctx()
        .for_system(game)
        .slots
        .holds::<MachineProgram>()
    );
  }

  /// The select button pressed
  fn select_pressed() -> MenuButtonPressed {
    pressed(MenuButton::Select)
  }

  fn pressed(button: MenuButton) -> MenuButtonPressed {
    MenuButtonPressed {
      button,
      repeated: false,
    }
  }

  static TURNS: std::sync::LazyLock<Config<u8>> = std::sync::LazyLock::new(|| {
    Config::new("Turns", "Turns per game", 3, Ranges::u8(1, 5)).key("menu_test_turns")
  });

  /// The menu open on the edit page of [`TURNS`]
  fn editing_turns(context: &TestContext) -> OperatorMenuSystem {
    let mut menu = opened(MenuSection::root().configs(vec![TURNS.display()]), context);
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Edit);
    menu
  }

  #[test]
  fn an_edited_setting_changes_only_when_select_sets_it() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    let mut menu = editing_turns(&context);
    menu.navigate_inc(&ctx);
    menu.navigate_inc(&ctx);
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(5))
    );
    assert_eq!(ctx.config.get(&TURNS), 3);

    menu.navigate_fwd(&ctx);
    assert_eq!(ctx.config.get(&TURNS), 5);
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Lines);
    assert_eq!(menu.view().unwrap().editing, None);
  }

  #[test]
  fn back_leaves_an_edited_setting_as_it_was() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    let mut menu = editing_turns(&context);
    menu.navigate_dec(&ctx);
    menu.navigate_back(&ctx);
    assert_eq!(ctx.config.get(&TURNS), 3);
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Lines);

    // opened again, it starts from the setting's value
    menu.navigate_fwd(&ctx);
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(3))
    );
  }

  #[test]
  fn closing_the_door_leaves_an_edited_setting_as_it_was() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    let mut menu = editing_turns(&context);
    menu.navigate_inc(&ctx);
    menu.door_closed(&ctx);
    assert_eq!(ctx.config.get(&TURNS), 3);
  }

  #[test]
  fn inc_and_dec_together_restore_the_default() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    ctx.config.set(&TURNS, 5);
    let mut menu = editing_turns(&context);
    menu.on_event(&pressed(MenuButton::Dec), &ctx);
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(4))
    );
    menu.on_event(&pressed(MenuButton::Inc), &ctx);
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(3))
    );

    // let go of one, and the other steps again
    menu.on_event(
      &MenuButtonReleased {
        button: MenuButton::Dec,
      },
      &ctx,
    );
    menu.on_event(&pressed(MenuButton::Inc), &ctx);
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(4))
    );
  }

  #[test]
  fn a_repeated_press_steps_like_a_press() {
    let context = TestContext::default();
    let ctx = context.sys_ctx();
    let mut menu = editing_turns(&context);
    menu.on_event(&pressed(MenuButton::Dec), &ctx);
    menu.on_event(
      &MenuButtonPressed {
        button: MenuButton::Dec,
        repeated: true,
      },
      &ctx,
    );
    assert_eq!(
      menu.view().unwrap().editing,
      Some(ConfigDomainValue::Int(1))
    );
  }

  struct Numbered<const N: usize>;
  impl<const N: usize> System for Numbered<N> {}

  #[test]
  fn the_highlight_starts_below_the_sections_name() {
    let context = TestContext::default();
    let menu = opened(root(), &context);
    let view = menu.view().unwrap();
    assert_eq!(view.highlighted, 1);
    assert!(
      matches!(view.highlighted_row(), Some(MenuRow::Section(section)) if section.name == "Audio")
    );
  }

  #[test]
  fn a_section_without_rows_lists_only_its_name() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.navigate_fwd(&context.sys_ctx());
    for navigate in [
      OperatorMenuSystem::navigate_inc,
      OperatorMenuSystem::navigate_dec,
      OperatorMenuSystem::navigate_fwd,
    ] {
      navigate(&mut menu, &context.sys_ctx());
    }
    let view = menu.view().unwrap();
    assert_eq!(view.section.name, "Audio");
    assert_eq!(view.lines().len(), 1);
    assert!(view.highlighted_row().is_none());
  }

  #[test]
  fn going_back_selects_the_section_it_came_from() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.navigate_inc(&context.sys_ctx());
    let lights = menu.highlighted;
    menu.navigate_fwd(&context.sys_ctx());
    assert_ne!(menu.highlighted, lights);
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.highlighted, lights);
  }

  #[test]
  fn a_screen_of_its_own_takes_the_place_of_the_lines() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    // About is last, after the two sections
    menu.navigate_inc(&context.sys_ctx());
    menu.navigate_inc(&context.sys_ctx());
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::About);
  }

  #[test]
  fn an_action_with_confirm_runs_only_once_confirmed() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let ran = Arc::new(AtomicBool::new(false));
    let root = MenuSection::root().action_with_confirm("Reset", {
      let ran = ran.clone();
      move |_| ran.store(true, Ordering::Relaxed)
    });
    let context = TestContext::default();
    let mut menu = opened(root, &context);

    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Confirm);
    assert!(!ran.load(Ordering::Relaxed));

    // back cancels
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, OperatorMenuPage::Lines);
    assert!(!ran.load(Ordering::Relaxed));

    menu.navigate_fwd(&context.sys_ctx());
    menu.navigate_fwd(&context.sys_ctx());
    assert!(ran.load(Ordering::Relaxed));
  }
}
