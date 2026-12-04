//! Which of the admin palette's data hues each category is charted in, so the console and the DMD agree. The hues
//! themselves, and their values on each display, are in `doc/admin-colors.md`.

/// Frontbox's own categories, each with the hue it's always shown in, counting from 1
const FIXED: [(&str, u8); 5] = [
  ("Switches", 1),        // blue, as switches are elsewhere in the console
  ("Drivers", 2),         // orange, as drivers are elsewhere in the console
  ("Ball Management", 3), // aqua
  ("Machine", 4),         // yellow
  ("Games", 6),           // green
];

/// The hues a game's own categories take, unused ones first. Red (8) is left out, as it reads as something wrong.
const OTHERS: [u8; 7] = [5, 7, 3, 6, 4, 1, 2];

/// The hue for each of `categories`, in the same order. `None` is the counters with no category. Frontbox's own keep
/// theirs, and a game's own take the rest in order of their names.
pub(crate) fn category_hues(categories: &[Option<&str>]) -> Vec<u8> {
  let fixed = |category: Option<&str>| {
    FIXED
      .iter()
      .find(|(name, _)| Some(*name) == category)
      .map(|(_, hue)| *hue)
  };
  let mut others: Vec<Option<&str>> = categories
    .iter()
    .copied()
    .filter(|category| fixed(*category).is_none())
    .collect();
  // no category sorts last, as it's listed last
  others.sort_by_key(|category| (category.is_none(), *category));
  others.dedup();
  categories
    .iter()
    .map(|category| {
      fixed(*category).unwrap_or_else(|| {
        let index = others
          .iter()
          .position(|other| other == category)
          .unwrap_or(0);
        OTHERS[index % OTHERS.len()]
      })
    })
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn frontbox_categories_keep_their_hues_and_a_games_take_the_rest_by_name() {
    let hues = category_hues(&[
      Some("Switches"),
      Some("Modes"),
      Some("Drivers"),
      Some("Bonuses"),
      None,
    ]);
    // Bonuses before Modes by name, then no category
    assert_eq!(hues, [1, 7, 2, 5, 3]);
  }
}
