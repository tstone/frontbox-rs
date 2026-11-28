/// Played as the operator's menu opens
pub const DOOR_OPEN: &str = "frontbox/sounds/door-open.mp3";
/// Played for going back, and for a press that's refused
pub const MENU_BACK: &str = "frontbox/sounds/menu-back.mp3";
/// Played for moving down a list, or a value going down
pub const MENU_DOWN: &str = "frontbox/sounds/menu-down.mp3";
/// Played for choosing, or going forward
pub const MENU_FWD: &str = "frontbox/sounds/menu-fwd.mp3";
/// Played for moving up a list, or a value going up
pub const MENU_UP: &str = "frontbox/sounds/menu-up.mp3";

/// The sounds for buttons and menus, by the name a file in a game's content folder replaces each under
const SOUNDS: [(&str, &[u8]); 5] = [
  (DOOR_OPEN, include_bytes!("../assets/sounds/door-open.mp3")),
  (MENU_BACK, include_bytes!("../assets/sounds/menu-back.mp3")),
  (MENU_DOWN, include_bytes!("../assets/sounds/menu-down.mp3")),
  (MENU_FWD, include_bytes!("../assets/sounds/menu-fwd.mp3")),
  (MENU_UP, include_bytes!("../assets/sounds/menu-up.mp3")),
];

/// The sounds this crate comes with, as each one's name and contents
pub(crate) fn sounds() -> impl Iterator<Item = (&'static str, &'static [u8])> {
  SOUNDS.into_iter()
}
