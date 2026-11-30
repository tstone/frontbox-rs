use frontbox_core::prelude::*;
#[cfg(feature = "sound")]
use frontbox_sound::*;

use crate::*;

const SELECT_SND: &str = bundled_sounds::MENU_FWD;
const INC_SOUND: &str = bundled_sounds::MENU_UP;
const DEC_SOUND: &str = bundled_sounds::MENU_DOWN;
const BACK_SND: &str = bundled_sounds::MENU_BACK;
const MENU_BEGIN_SND: &str = bundled_sounds::DOOR_OPEN;
// frontbox comes with no sound for these two. A game's file at either path is played.
const NOT_ALLOWED_SND: &str = "frontbox/sounds/menu-not-allowed.mp3";
const MENU_END_SND: &str = "frontbox/sounds/menu-end.mp3";
/// How long the volume stays on the door warning after inc or dec changes it
const VOLUME_SHOWN_FOR: Duration = Duration::from_secs(2);

/// The operator menu described by a [`MenuSection`], open while the coin door is. Opening the door shows a warning
/// that the door is open ([`MenuPage::DoorOpen`]). There, inc and dec turn the machine's volume up and down (with the
/// `sound` feature) and show it for a moment, and select opens the menu. The four menu buttons move through it: inc and dec move the selection or change the setting being edited, select opens the selected row, and
/// back returns to where it was opened from, and from the top of the menu to the warning. Closing the door closes it.
///
/// It draws nothing: [`view`](Self::view) says what's open, and a system for the machine's display draws it
/// ([`DmdMenuSystem`](crate::menu::DmdMenuSystem) for a DMD).
///
/// ```rust,ignore
/// app.system(OperatorMenuSystem::new(switches, &MENU));
/// app.system(DmdMenuSystem::new());
/// ```
pub struct OperatorMenuSystem {
  switch_names: MenuSwitches,
  /// Whether the coin door is open
  open: bool,
  active_section: &'static MenuSection,
  /// The sections above the active one, each with the line that was selected in it, so going back selects it again
  parents: Vec<(&'static MenuSection, usize)>,
  /// Index into the active section's [`menu_lines`]
  selected: usize,
  page: MenuPage,
  /// The volume inc or dec set from the door warning, and how much longer it shows there
  volume_shown: Option<(u8, Duration)>,
}

impl OperatorMenuSystem {
  pub fn new(switch_names: MenuSwitches, root: &'static MenuSection) -> Self {
    Self {
      switch_names,
      open: false,
      active_section: root,
      parents: Vec::new(),
      selected: first_selectable(root),
      page: MenuPage::Lines,
      volume_shown: None,
    }
  }

  /// What the menu shows, or `None` while it's closed
  pub fn view(&self) -> Option<MenuView> {
    self.open.then_some(MenuView {
      section: self.active_section,
      page: self.page,
      selected: self.selected,
      volume: self.volume_shown.map(|(volume, _)| volume),
    })
  }

  /// The selected row, or `None` in a section without rows, where only its name is listed
  fn selected_row(&self) -> Option<&'static MenuRow> {
    selected_row(self.active_section, self.selected)
  }

  fn activate_section(&mut self, section: &'static MenuSection, selected: usize) {
    self.active_section = section;
    self.selected = selected;
  }

  pub(super) fn navigate_fwd(&mut self, ctx: &SystemContext) {
    if self.page == MenuPage::DoorOpen {
      ctx.play_sound(SELECT_SND);
      self.page = MenuPage::Lines;
      self.volume_shown = None;
      return;
    }
    let Some(row) = self.selected_row() else {
      return;
    };
    match (self.page, row) {
      (MenuPage::Lines, MenuRow::Heading(_))
      | (MenuPage::Edit | MenuPage::About | MenuPage::DoorOpen, _) => return,
      _ => ctx.play_sound(SELECT_SND),
    }
    match (self.page, row) {
      (MenuPage::Confirm, MenuRow::Action(_, _, action)) => {
        self.page = MenuPage::Lines;
        action(ctx.into());
      }
      (_, MenuRow::Section(section)) => {
        self.parents.push((self.active_section, self.selected));
        self.activate_section(section, first_selectable(section));
      }
      (_, MenuRow::Config(_)) => self.page = MenuPage::Edit,
      (_, MenuRow::Screen(MenuScreen::About)) => self.page = MenuPage::About,
      (_, MenuRow::Action(_, true, _)) => self.page = MenuPage::Confirm,
      (_, MenuRow::Action(_, false, action)) => action(ctx.into()),
      (_, MenuRow::Heading(_)) => {}
    }
  }

  pub(super) fn navigate_back(&mut self, ctx: &SystemContext) {
    match self.page {
      MenuPage::DoorOpen => ctx.play_sound(NOT_ALLOWED_SND),
      MenuPage::Lines => {
        ctx.play_sound(BACK_SND);
        match self.parents.pop() {
          Some((parent, selected)) => self.activate_section(parent, selected),
          None => self.page = MenuPage::DoorOpen,
        }
      }
      MenuPage::Edit | MenuPage::About | MenuPage::Confirm => {
        ctx.play_sound(BACK_SND);
        self.page = MenuPage::Lines;
      }
    }
  }

  pub(super) fn navigate_inc(&mut self, ctx: &SystemContext) {
    match (self.page, self.selected_row()) {
      (MenuPage::Edit, Some(MenuRow::Config(config))) => {
        let value = ctx.config.inc(config);
        log::debug!(target: "frontbox::display", "increment: {}", config.format(value));
      }
      (MenuPage::DoorOpen, _) if self.change_volume(true, ctx) => {}
      (MenuPage::Lines, _) => {
        let lines = menu_lines(self.active_section);
        let next = (self.selected + 1..lines.len()).find(|&i| lines[i].selectable());
        if let Some(next) = next {
          self.selected = next;
        }
      }
      _ => return,
    }
    ctx.play_sound(INC_SOUND);
  }

  pub(super) fn navigate_dec(&mut self, ctx: &SystemContext) {
    match (self.page, self.selected_row()) {
      (MenuPage::Edit, Some(MenuRow::Config(config))) => {
        ctx.config.dec(config);
      }
      (MenuPage::DoorOpen, _) if self.change_volume(false, ctx) => {}
      (MenuPage::Lines, _) => {
        let lines = menu_lines(self.active_section);
        let prev = (0..self.selected).rev().find(|&i| lines[i].selectable());
        if let Some(prev) = prev {
          self.selected = prev;
        }
      }
      _ => return,
    }
    ctx.play_sound(DEC_SOUND);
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
  fn description() -> Option<&'static str> {
    Some("Runs the operator menu while the coin door is open")
  }

  fn is_active(&self, ctx: &SystemContext) -> bool {
    ctx
      .switches
      .is_open(self.switch_names.coin_door)
      .unwrap_or(false)
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    // catch the case where the coin door may already be open when the system starts
    if self.is_active(ctx) {
      self.on_reactivate(ctx);
    }
  }

  fn on_reactivate(&mut self, ctx: &SystemContext) {
    self.open = true;
    self.page = MenuPage::DoorOpen;
    ctx.play_sound(MENU_BEGIN_SND);
  }

  fn on_deactivate(&mut self, ctx: &SystemContext) {
    self.open = false;
    self.volume_shown = None;
    ctx.play_sound(MENU_END_SND);
  }

  fn on_tick(&mut self, delta: Duration, _ctx: &SystemContext) {
    if let Some((_, left)) = &mut self.volume_shown {
      *left = left.saturating_sub(delta);
      if left.is_zero() {
        self.volume_shown = None;
      }
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if let Some(event) = event.downcast_ref::<SwitchClosed>() {
      if event.switch.name == self.switch_names.back_btn {
        self.navigate_back(ctx);
      } else if event.switch.name == self.switch_names.select_btn {
        self.navigate_fwd(ctx);
      } else if event.switch.name == self.switch_names.inc_btn {
        self.navigate_inc(ctx);
      } else if event.switch.name == self.switch_names.dec_btn {
        self.navigate_dec(ctx);
      }
    }
  }
}

pub struct MenuSwitches {
  pub coin_door: &'static str,
  pub back_btn: &'static str,
  pub select_btn: &'static str,
  pub inc_btn: &'static str,
  pub dec_btn: &'static str,
}

/// What the open operator menu shows, from [`OperatorMenuSystem::view`]
#[derive(Clone, Copy)]
pub struct MenuView {
  /// The section the operator is in
  pub section: &'static MenuSection,
  pub page: MenuPage,
  /// Index into the section's [`lines`](Self::lines)
  pub selected: usize,
  /// The volume, while it shows on the door warning after inc or dec changed it
  pub volume: Option<u8>,
}

impl MenuView {
  /// The section's name, then its rows
  pub fn lines(&self) -> Vec<MenuLine> {
    menu_lines(self.section)
  }

  /// The selected row, or `None` in a section without rows, where only its name is listed
  pub fn selected_row(&self) -> Option<&'static MenuRow> {
    selected_row(self.section, self.selected)
  }
}

impl PartialEq for MenuView {
  fn eq(&self, other: &Self) -> bool {
    std::ptr::eq(self.section, other.section)
      && self.page == other.page
      && self.selected == other.selected
      && self.volume == other.volume
  }
}

/// What takes the display: the warning shown when the door opens, the lines of the section, or a page for the selected
/// row
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuPage {
  /// The door is open and the menu isn't yet: high voltage is off, and select opens the menu
  DoorOpen,
  /// The section's name and rows
  Lines,
  /// Editing the selected setting
  Edit,
  About,
  /// Asking to confirm the selected action
  Confirm,
}

/// A line in the list a section shows
#[derive(Clone, Copy)]
pub enum MenuLine {
  /// The section's name, as a heading above its rows
  Name(&'static str),
  Row(&'static MenuRow),
}

impl MenuLine {
  /// Whether the selection can be put on it: anything but a heading
  pub fn selectable(&self) -> bool {
    !matches!(self, MenuLine::Name(_) | MenuLine::Row(MenuRow::Heading(_)))
  }
}

/// The section's name, then its rows
fn menu_lines(section: &'static MenuSection) -> Vec<MenuLine> {
  std::iter::once(MenuLine::Name(&section.name))
    .chain(section.rows.iter().map(MenuLine::Row))
    .collect()
}

fn first_selectable(section: &'static MenuSection) -> usize {
  menu_lines(section)
    .iter()
    .position(MenuLine::selectable)
    .unwrap_or(0)
}

/// The row at line `selected` of `section`. The first line is the section's name.
fn selected_row(section: &'static MenuSection, selected: usize) -> Option<&'static MenuRow> {
  selected
    .checked_sub(1)
    .and_then(|index| section.rows.get(index))
}

#[cfg(test)]
mod tests {
  use super::*;

  const SWITCHES: MenuSwitches = MenuSwitches {
    coin_door: "door",
    back_btn: "back",
    select_btn: "select",
    inc_btn: "inc",
    dec_btn: "dec",
  };

  /// The door opened, showing the warning
  fn door_opened(root: MenuSection, context: &TestContext) -> OperatorMenuSystem {
    let mut menu = OperatorMenuSystem::new(SWITCHES, Box::leak(Box::new(root)));
    menu.on_reactivate(&context.sys_ctx());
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
  fn the_menu_has_no_view_while_its_closed() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    assert!(menu.view().is_some());
    menu.on_deactivate(&context.sys_ctx());
    assert!(menu.view().is_none());
  }

  #[test]
  fn opening_the_door_shows_the_warning_until_select_is_pressed() {
    let context = TestContext::default();
    let mut menu = door_opened(root(), &context);
    assert_eq!(menu.view().unwrap().page, MenuPage::DoorOpen);
    for navigate in [
      OperatorMenuSystem::navigate_inc,
      OperatorMenuSystem::navigate_dec,
      OperatorMenuSystem::navigate_back,
    ] {
      navigate(&mut menu, &context.sys_ctx());
      assert_eq!(menu.view().unwrap().page, MenuPage::DoorOpen);
    }
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, MenuPage::Lines);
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
    assert_eq!(menu.view().unwrap().page, MenuPage::DoorOpen);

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
    assert_eq!(menu.view().unwrap().page, MenuPage::Lines);
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, MenuPage::DoorOpen);
  }

  #[test]
  fn opening_the_door_again_shows_the_warning() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.on_deactivate(&context.sys_ctx());
    menu.on_reactivate(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, MenuPage::DoorOpen);
  }

  #[test]
  fn the_selection_starts_below_the_sections_name() {
    let context = TestContext::default();
    let menu = opened(root(), &context);
    let view = menu.view().unwrap();
    assert_eq!(view.selected, 1);
    assert!(
      matches!(view.selected_row(), Some(MenuRow::Section(section)) if section.name == "Audio")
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
    assert!(view.selected_row().is_none());
  }

  #[test]
  fn going_back_selects_the_section_it_came_from() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    menu.navigate_inc(&context.sys_ctx());
    let lights = menu.selected;
    menu.navigate_fwd(&context.sys_ctx());
    assert_ne!(menu.selected, lights);
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.selected, lights);
  }

  #[test]
  fn a_screen_of_its_own_takes_the_place_of_the_lines() {
    let context = TestContext::default();
    let mut menu = opened(root(), &context);
    // About is last, after the two sections
    menu.navigate_inc(&context.sys_ctx());
    menu.navigate_inc(&context.sys_ctx());
    menu.navigate_fwd(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, MenuPage::About);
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
    assert_eq!(menu.view().unwrap().page, MenuPage::Confirm);
    assert!(!ran.load(Ordering::Relaxed));

    // back cancels
    menu.navigate_back(&context.sys_ctx());
    assert_eq!(menu.view().unwrap().page, MenuPage::Lines);
    assert!(!ran.load(Ordering::Relaxed));

    menu.navigate_fwd(&context.sys_ctx());
    menu.navigate_fwd(&context.sys_ctx());
    assert!(ran.load(Ordering::Relaxed));
  }
}
