//! # Widgets
//!
//! <div class="warning">Stability Level: Low</div>
//!
//! Pieces of a screen that more than one system shows, each drawn from a scene a game can replace. A widget isn't a
//! system: the system that draws a screen owns one, and tells it what to show.
//!
//! - [`Carousel`] -- Pages side by side round a turning prism on a display, with an arrow at each edge, for choosing
//!   between screens with the flippers

mod carousel;

pub use carousel::*;
