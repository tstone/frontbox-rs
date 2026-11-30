//! Macros: lists of switch changes the console plays into the app, for testing a game without putting a ball in play.
//! Each is a `.macro` file in the content folder, so it's kept with the game it tests.

use frontbox_core::prelude::Resource;
use std::sync::Arc;
use ts_rs::TS;

/// Steps the console plays into the app one after another, such as a ball leaving the trough and reaching the plunger
/// lane. A file of one is RON:
///
/// ```ron
/// (
///   steps: [
///     (after_ms: 0, action: Open(switch: "Trough 1")),
///     (after_ms: 250, action: Close(switch: "Plunger lane")),
///     (after_ms: 0, action: PlayMacro(name: "macros/plunge.macro")),
///   ],
/// )
/// ```
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize, TS)]
pub struct Macro {
  pub steps: Vec<MacroStep>,
}

impl Macro {
  /// The macro in a file's text
  pub fn parse(text: &str) -> Result<Self, String> {
    ron::from_str(text).map_err(|error| error.to_string())
  }

  /// The macro as its file is written
  pub fn file(&self) -> Result<String, String> {
    let config = ron::ser::PrettyConfig::new().indentor("  ");
    ron::ser::to_string_pretty(self, config)
      .map(|ron| ron + "\n")
      .map_err(|error| error.to_string())
  }
}

/// Macros, by their file in the content folder, such as `macros/plunge.macro`
pub struct Macros;

impl Resource for Macros {
  type Item = Arc<Macro>;
  const NAME: &'static str = "macro";
  const EXTENSIONS: &'static [&'static str] = &["macro"];

  fn load(_name: &str, bytes: Vec<u8>) -> Result<Self::Item, String> {
    let text = String::from_utf8(bytes).map_err(|_| "it isn't text".to_string())?;
    Macro::parse(&text).map(Arc::new)
  }
}

/// One step of a macro: a pause, then what it does
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, TS)]
pub struct MacroStep {
  /// Milliseconds after the step before it is done
  #[serde(default)]
  pub after_ms: u64,
  pub action: MacroAction,
}

/// What a step does. Switches and drivers are named as the hardware names them, so a macro still works once they're
/// rewired.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, TS)]
pub enum MacroAction {
  /// Moves the switch away from its initial state (closes most) for `hold_ms`, then back, as a ball rolling over it
  Hit { switch: String, hold_ms: u64 },
  /// Closes the switch, leaving it closed
  Close { switch: String },
  /// Opens the switch, leaving it open
  Open { switch: String },
  /// Waits until the app emits an event, by its type's name without the module path (`BallSaved`,
  /// `RoutineCompleted<TurnStarting>`). An event since the step before this one started counts, as it was likely what
  /// that step caused. The macro stops if none comes within `timeout_ms`.
  WaitForEvent { event: String, timeout_ms: u64 },
  /// Waits until the app fires a driver or turns it on, as `WaitForEvent` waits. Only what the app sends is seen: a
  /// driver the hardware fires itself by a rule, such as a flipper or slingshot, never is.
  WaitForDriver { driver: String, timeout_ms: u64 },
  /// Plays every step of another macro, by its name in the content folder, then carries on with the step after this
  PlayMacro { name: String },
}

/// A Rust type name with every module path dropped, generics included, as `shortName` in `web/src/lib/format.ts` does:
/// `frontbox_core::RoutineCompleted<frontbox_pinball::TurnStarting>` is `RoutineCompleted<TurnStarting>`
pub(crate) fn short_name(type_name: &str) -> String {
  let mut short = String::with_capacity(type_name.len());
  let mut word = String::new();
  let mut chars = type_name.chars().peekable();
  while let Some(c) = chars.next() {
    if c.is_alphanumeric() || c == '_' {
      word.push(c);
    } else if c == ':' && chars.peek() == Some(&':') {
      // a module, which is dropped
      chars.next();
      word.clear();
    } else {
      short.push_str(&word);
      word.clear();
      short.push(c);
    }
  }
  short + &word
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_macro_reads_back_as_written() {
    let written = Macro {
      steps: vec![
        MacroStep {
          after_ms: 0,
          action: MacroAction::Open {
            switch: "Trough 1".into(),
          },
        },
        MacroStep {
          after_ms: 250,
          action: MacroAction::WaitForEvent {
            event: "BallSaved".into(),
            timeout_ms: 5000,
          },
        },
        MacroStep {
          after_ms: 0,
          action: MacroAction::PlayMacro {
            name: "macros/plunge.macro".into(),
          },
        },
      ],
    };
    let file = written.file().unwrap();
    assert_eq!(Macro::parse(&file).unwrap(), written);
  }

  #[test]
  fn a_step_without_a_pause_has_none() {
    let read = Macro::parse("(steps: [(action: Close(switch: \"Start\"))])").unwrap();
    assert_eq!(read.steps[0].after_ms, 0);
  }

  #[test]
  fn short_names_drop_every_module() {
    assert_eq!(
      short_name("frontbox_core::systems::RoutineCompleted<frontbox_pinball::TurnStarting>"),
      "RoutineCompleted<TurnStarting>"
    );
    assert_eq!(short_name("BallSaved"), "BallSaved");
    assert_eq!(short_name("a::B<c::D, e::F>"), "B<D, F>");
  }
}
