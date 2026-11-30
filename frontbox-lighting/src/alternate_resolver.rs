use std::collections::HashMap;

use frontbox_core::prelude::*;
use frontbox_gfx::prelude::*;

use crate::DeclarationIdentifier;

/// Takes turns between the declarations in a conflict, showing each for `alternate_duration`. Its state is kept by which
/// declaration is shown, not by color, so a declaration whose color changes every frame (an animation) keeps its turn.
pub struct AlternateResolver {
  /// The declaration shown on each light's z, and for how long it's been shown
  states: HashMap<(LightAddress, i8), AlternatingEntry>,
  // how much time must pass before we switch to the next system in a conflict
  alternate_duration: Duration,
}

impl AlternateResolver {
  pub fn new() -> Self {
    Self {
      states: HashMap::new(),
      alternate_duration: Duration::from_millis(215), // TODO: make this configurable
    }
  }

  pub fn reset(&mut self) {
    self.states.clear();
  }

  pub fn accumulate(&mut self, delta: Duration) {
    for (_, entry) in self.states.iter_mut() {
      entry.elapsed += delta;
    }
  }

  /// The color shown on `light`'s `z` from `declarations`, the conflicting declarations in the order they were first
  /// made. The one shown keeps its turn while it's still in the conflict, so others joining or leaving don't restart
  /// it; one that leaves while shown hands its turn to the first.
  pub fn resolve(
    &mut self,
    light: &LightAddress,
    z: i8,
    declarations: &[(DeclarationIdentifier, Rgba<u8>)],
  ) -> Rgba<u8> {
    let Some(&(first, first_color)) = declarations.first() else {
      return Rgba::default();
    };
    let Some(entry) = self.states.get_mut(&(light.clone(), z)) else {
      log::trace!(target: "frontbox::lighting", "Creating new alternating state");
      self.states.insert(
        (light.clone(), z),
        AlternatingEntry {
          shown: first,
          elapsed: Duration::ZERO,
        },
      );
      return first_color;
    };

    let Some(position) = declarations.iter().position(|(id, _)| *id == entry.shown) else {
      entry.shown = first;
      entry.elapsed = Duration::ZERO;
      return first_color;
    };

    if entry.elapsed < self.alternate_duration {
      return declarations[position].1;
    }
    let (next, color) = declarations[(position + 1) % declarations.len()];
    entry.shown = next;
    entry.elapsed = Duration::ZERO;
    color
  }
}

struct AlternatingEntry {
  shown: DeclarationIdentifier,
  elapsed: Duration,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn light() -> LightAddress {
    LightAddress::rgb(LedAddress::new(ExpAddress::new(3, None), 0, 1))
  }

  fn id(system_id: u64) -> DeclarationIdentifier {
    DeclarationIdentifier {
      system_id,
      z_index: 0,
    }
  }

  #[test]
  fn takes_turns_between_conflicting_declarations() {
    let mut resolver = AlternateResolver::new();
    let declarations = [(id(1), Rgba::red()), (id(2), Rgba::blue())];
    assert_eq!(resolver.resolve(&light(), 0, &declarations), Rgba::red());
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 0, &declarations), Rgba::blue());
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 0, &declarations), Rgba::red());
  }

  #[test]
  fn an_animated_declaration_keeps_its_turn_while_its_color_changes() {
    let mut resolver = AlternateResolver::new();
    let step = resolver.alternate_duration / 4;
    let mut shown = Vec::new();
    for frame in 0..12u8 {
      // the first declaration's color changes every frame
      let declarations = [(id(1), Rgba([frame, 0, 0, 255])), (id(2), Rgba::blue())];
      shown.push(resolver.resolve(&light(), 0, &declarations));
      resolver.accumulate(step);
    }
    assert!(shown.contains(&Rgba::blue()));
    assert_eq!(shown[1], Rgba([1, 0, 0, 255]));
  }

  #[test]
  fn another_declaration_joining_doesnt_restart_the_turn() {
    let mut resolver = AlternateResolver::new();
    let two = [(id(1), Rgba::red()), (id(2), Rgba::blue())];
    resolver.resolve(&light(), 0, &two);
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 0, &two), Rgba::blue());

    let three = [
      (id(1), Rgba::red()),
      (id(2), Rgba::blue()),
      (id(3), Rgba::green()),
    ];
    assert_eq!(resolver.resolve(&light(), 0, &three), Rgba::blue());
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 0, &three), Rgba::green());
  }

  #[test]
  fn a_shown_declaration_that_leaves_hands_its_turn_to_the_first() {
    let mut resolver = AlternateResolver::new();
    let three = [
      (id(1), Rgba::red()),
      (id(2), Rgba::blue()),
      (id(3), Rgba::green()),
    ];
    resolver.resolve(&light(), 0, &three);
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 0, &three), Rgba::blue());

    let without_blue = [(id(1), Rgba::red()), (id(3), Rgba::green())];
    assert_eq!(resolver.resolve(&light(), 0, &without_blue), Rgba::red());
  }

  #[test]
  fn each_z_takes_turns_on_its_own() {
    let mut resolver = AlternateResolver::new();
    let low = [(id(1), Rgba::red()), (id(2), Rgba::blue())];
    let high = [
      (
        DeclarationIdentifier {
          system_id: 3,
          z_index: 1,
        },
        Rgba::green(),
      ),
      (
        DeclarationIdentifier {
          system_id: 4,
          z_index: 1,
        },
        Rgba::white(),
      ),
    ];
    resolver.resolve(&light(), 0, &low);
    resolver.resolve(&light(), 1, &high);
    resolver.accumulate(resolver.alternate_duration);
    assert_eq!(resolver.resolve(&light(), 1, &high), Rgba::white());
    assert_eq!(resolver.resolve(&light(), 0, &low), Rgba::blue());
  }
}
