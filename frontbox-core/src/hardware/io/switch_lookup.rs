use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};

use crate::prelude::*;
use fast_protocol::SwitchState;

#[derive(Clone, Default, serde::Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SwitchLookup {
  by_id: HashMap<usize, Switch>,
  pub(crate) by_name: HashMap<&'static str, Switch>,
  is_closed: HashMap<usize, bool>,
  configs: HashMap<usize, SwitchConfig>,
  /// Each switch's expected state at boot, for those that have one. See `SwitchDefinition::initial_state`.
  initial_states: HashMap<usize, SwitchState>,
  #[serde(skip)]
  #[cfg_attr(feature = "ts", ts(skip))]
  hit_counters: HashMap<usize, Counter>,
  /// Switches not hit in most games. See `SwitchDefinition::infrequently_hit`.
  #[serde(skip)]
  #[cfg_attr(feature = "ts", ts(skip))]
  infrequently_hit: HashSet<usize>,
}

impl SwitchLookup {
  pub fn new(
    addressed: Vec<IoAddressed<SwitchDefinition>>,
    initial_state: Vec<SwitchState>,
  ) -> Self {
    let mut by_id = HashMap::new();
    let mut by_name = HashMap::new();
    let mut is_closed = HashMap::new();
    let mut configs = HashMap::new();
    let mut initial_states = HashMap::new();
    let mut hit_counters = HashMap::new();
    let mut infrequently_hit = HashSet::new();
    for addressed in addressed {
      let switch = Switch {
        id: addressed.id,
        name: addressed.definition.name,
        assignment: addressed.assignment.clone(),
        tags: addressed.definition.tags.clone(),
        location: addressed.definition.location,
      };

      by_id.insert(addressed.id, switch.clone());
      by_name.insert(addressed.definition.name, switch);

      if let Some(config) = &addressed.definition.config {
        configs.insert(addressed.id, config.clone());
      }

      if let Some(state) = addressed.definition.initial_state {
        initial_states.insert(addressed.id, state);
      }

      hit_counters.insert(addressed.id, addressed.definition.hits_counter());
      if addressed.definition.infrequently_hit {
        infrequently_hit.insert(addressed.id);
      }

      // Actual state is populated below from initial report
      is_closed.insert(addressed.id, false);
    }

    let mut context = Self {
      by_id,
      by_name,
      is_closed,
      configs,
      initial_states,
      hit_counters,
      infrequently_hit,
    };

    // set initial states
    context.update_switch_states(initial_state);
    context
  }

  pub fn is_open_by_id(&self, switch_id: usize) -> Option<bool> {
    self.is_closed.get(&switch_id).map(|closed| !closed)
  }

  pub fn is_closed_by_id(&self, switch_id: usize) -> Option<bool> {
    self.is_closed.get(&switch_id).copied()
  }

  pub fn is_closed(&self, switch_name: &str) -> Option<bool> {
    self
      .by_name
      .get(switch_name)
      .and_then(|switch| self.is_closed_by_id(switch.id))
  }

  pub fn is_open(&self, switch_name: &str) -> Option<bool> {
    self
      .by_name
      .get(switch_name)
      .and_then(|switch| self.is_open_by_id(switch.id))
  }

  pub fn by_id(&self, switch_id: &usize) -> Option<&Switch> {
    self.by_id.get(switch_id)
  }

  /// Counts the switch's closings. Only switches wired at boot have one.
  pub(crate) fn hits_counter(&self, switch_id: usize) -> Option<&Counter> {
    self.hit_counters.get(&switch_id)
  }

  /// Each switch expected to be hit in most games (not `SwitchDefinition::infrequently_hit`), with the key of the
  /// counter of its hits, by name
  pub fn regularly_hit(&self) -> Vec<(&Switch, &'static str)> {
    let mut switches: Vec<_> = self
      .by_id
      .values()
      .filter(|switch| !self.infrequently_hit.contains(&switch.id))
      .filter_map(|switch| {
        let hits = self.hit_counters.get(&switch.id)?;
        Some((switch, hits.definition().key))
      })
      .collect();
    switches.sort_by_key(|(switch, _)| switch.name);
    switches
  }

  pub fn by_id_mut(&mut self, switch_id: &usize) -> Option<&mut Switch> {
    self.by_id.get_mut(switch_id)
  }

  pub fn by_name(&self, switch_name: &str) -> Option<&Switch> {
    self.by_name.get(switch_name)
  }

  pub fn by_name_mut(&mut self, switch_name: &str) -> Option<&mut Switch> {
    self.by_name.get_mut(switch_name)
  }

  pub fn by_tag<T: Tag + 'static>(&self) -> Vec<&Switch> {
    self
      .by_id
      .values()
      .filter(|switch| {
        switch
          .tags
          .iter()
          .any(|tag| <dyn Tag>::as_any(tag.as_ref()).is::<T>())
      })
      .collect()
  }

  pub fn query_iter<'a>(&'a self, query: &SwitchQ) -> impl Iterator<Item = &'a Switch> {
    self.by_id.values().filter(|switch| query.matches(switch))
  }

  /// Used by tests to register a switch outside of the boot-time wiring
  #[allow(unused)]
  pub(crate) fn insert_switch(&mut self, switch: Switch) {
    self.by_id.insert(switch.id, switch.clone());
    self.by_name.insert(switch.name, switch);
  }

  /// Used internally to update switch state via switch events
  pub(crate) fn update_switch_state(&mut self, switch_id: usize, state: SwitchState) {
    let is_closed = matches!(state, SwitchState::Closed);
    self.is_closed.insert(switch_id, is_closed);
  }

  pub fn config(&self, name: &'static str) -> Option<&SwitchConfig> {
    self
      .by_name
      .get(name)
      .and_then(|switch| self.configs.get(&switch.id))
  }

  /// The switch's expected state at boot, if it has one. See `SwitchDefinition::initial_state`.
  pub fn initial_state(&self, switch_id: usize) -> Option<SwitchState> {
    self.initial_states.get(&switch_id).copied()
  }

  /// Switches not in their expected state at boot, each with the state expected
  pub fn misaligned(&self) -> Vec<(&Switch, SwitchState)> {
    self
      .initial_states
      .iter()
      .filter_map(|(id, &expected)| {
        let closed = *self.is_closed.get(id)?;
        let switch = self.by_id.get(id)?;
        (closed != (expected == SwitchState::Closed)).then_some((switch, expected))
      })
      .collect()
  }

  #[allow(unused)]
  pub(crate) fn update_switch_config(&mut self, switch_id: usize, config: SwitchConfig) {
    self.configs.insert(switch_id, config);
  }

  /// Used internally to update all switch states based on a switch report
  pub(crate) fn update_switch_states(&mut self, states: Vec<SwitchState>) {
    for (switch_id, state) in states.into_iter().enumerate() {
      // Switch report does not account for switch config inversion
      // https://fastpinball.com/fast-serial-protocol/net/sa/
      let mut invert = false;
      if let Some(config) = self.configs.get(&switch_id) {
        invert = config.inverted;
      }

      let adjusted_state = if invert {
        match state {
          SwitchState::Open => SwitchState::Closed,
          SwitchState::Closed => SwitchState::Open,
        }
      } else {
        state
      };

      self.update_switch_state(switch_id, adjusted_state);
    }
  }
}

impl Deref for SwitchLookup {
  type Target = HashMap<&'static str, Switch>;
  fn deref(&self) -> &Self::Target {
    &self.by_name
  }
}

impl DerefMut for SwitchLookup {
  fn deref_mut(&mut self) -> &mut Self::Target {
    &mut self.by_name
  }
}

/// Represents a hardware switch
#[derive(serde::Serialize, Event, Debug, Clone, Default)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Switch {
  pub name: &'static str,
  /// The original wiring assignment
  pub assignment: IoAddress,
  /// The resolve I/O network address
  pub id: usize,
  #[cfg_attr(feature = "ts", ts(type = "Array<string>"))]
  pub tags: Vec<Box<dyn Tag>>,
  #[cfg_attr(feature = "ts", ts(type = "[number, number, number] | null"))]
  pub location: Option<Vec3>,
}

impl Switch {
  /// Returns true if the Switch contains tag `T`
  pub fn has_tag<T: Tag + 'static>(&self) -> bool {
    self
      .tags
      .iter()
      .any(|tag| <dyn Tag>::as_any(tag.as_ref()).is::<T>())
  }

  pub(crate) fn has_typed_tag(&self, type_id: TypeId) -> bool {
    self
      .tags
      .iter()
      .any(|tag| <dyn Tag>::as_any(tag.as_ref()).type_id() == type_id)
  }
}

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;

  #[derive(frontbox_derive::Tag)]
  struct Playfield;
  #[derive(frontbox_derive::Tag)]
  struct Target;

  use super::*;

  #[test]
  fn tag_lookup() {
    static DEF: LazyLock<SwitchDefinition> = LazyLock::new(|| SwitchDefinition {
      name: "switch1",
      tags: vec![Box::new(Playfield)],
      location: None,
      config: None,
      initial_state: None,
      infrequently_hit: false,
    });

    let lookup = SwitchLookup::new(
      vec![IoAddressed {
        definition: &DEF,
        assignment: IoAddress::new(0, 1),
        id: 1,
      }],
      vec![SwitchState::Open],
    );

    let switches = lookup.by_tag::<Playfield>();
    assert_eq!(switches.len(), 1);
    assert_eq!(switches[0].name, "switch1");
  }

  #[test]
  fn wired_switches_have_hit_counters() {
    static DEF: LazyLock<SwitchDefinition> =
      LazyLock::new(|| SwitchDefinition::new("left_sling").build());

    let lookup = SwitchLookup::new(
      vec![IoAddressed {
        definition: &DEF,
        assignment: IoAddress::new(0, 1),
        id: 1,
      }],
      vec![],
    );

    let hits = lookup.hits_counter(1).unwrap().definition();
    assert_eq!(hits.key, "switch_hits.left_sling");
    assert_eq!(hits.label, "left_sling");
    assert!(lookup.hits_counter(2).is_none());
  }

  #[test]
  fn infrequently_hit_switches_arent_regularly_hit() {
    static SLING: LazyLock<SwitchDefinition> =
      LazyLock::new(|| SwitchDefinition::new("sling").build());
    static TILT: LazyLock<SwitchDefinition> =
      LazyLock::new(|| SwitchDefinition::new("tilt").infrequently_hit().build());

    let lookup = SwitchLookup::new(
      vec![
        IoAddressed {
          definition: &SLING,
          assignment: IoAddress::new(0, 1),
          id: 1,
        },
        IoAddressed {
          definition: &TILT,
          assignment: IoAddress::new(0, 2),
          id: 2,
        },
      ],
      vec![],
    );

    let regular: Vec<_> = lookup
      .regularly_hit()
      .into_iter()
      .map(|(switch, hits)| (switch.name, hits))
      .collect();
    assert_eq!(regular, [("sling", "switch_hits.sling")]);
  }

  #[test]
  fn switch_has_tag() {
    let switch = Switch {
      id: 1,
      name: "switch1",
      assignment: IoAddress::new(0, 1),
      tags: vec![Box::new(Playfield)],
      location: None,
    };

    assert!(switch.has_tag::<Playfield>());
    assert!(!switch.has_tag::<Target>());
  }

  #[test]
  fn switch_has_tag_type_id() {
    let switch = Switch {
      id: 1,
      name: "switch1",
      assignment: IoAddress::new(0, 1),
      tags: vec![Box::new(Playfield)],
      location: None,
    };

    let type_id = TypeId::of::<Playfield>();
    assert!(switch.has_typed_tag(type_id));
  }
}
