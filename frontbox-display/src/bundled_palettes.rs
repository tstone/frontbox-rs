/// The palette the editor suggests for a game that has none: saturated colors all around the hue circle, which suit
/// LEDs, with a ramp of dark blues for the DMD
pub const DEFAULT_PALETTE: &str = "frontbox/palettes/jehkoba32.hex";

/// Palettes from Lospec to start from, by the name a file in a game's content folder replaces each under. Each file
/// says who made it.
const PALETTES: [(&str, &str); 5] = [
  (
    DEFAULT_PALETTE,
    include_str!("../assets/palettes/jehkoba32.hex"),
  ),
  (
    "frontbox/palettes/nanner-32.hex",
    include_str!("../assets/palettes/nanner-32.hex"),
  ),
  (
    "frontbox/palettes/overworld-32.hex",
    include_str!("../assets/palettes/overworld-32.hex"),
  ),
  (
    "frontbox/palettes/calm-48.hex",
    include_str!("../assets/palettes/calm-48.hex"),
  ),
  (
    "frontbox/palettes/the-perfect-palette-20.hex",
    include_str!("../assets/palettes/the-perfect-palette-20.hex"),
  ),
];

/// The palettes this crate comes with, as each one's name and file
pub(crate) fn palettes() -> impl Iterator<Item = (&'static str, &'static str)> {
  PALETTES.into_iter()
}
