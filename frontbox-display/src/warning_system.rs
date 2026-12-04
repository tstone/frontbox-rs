use frontbox_core::prelude::*;
use frontbox_core::provided::{FuseBlown, FusesRestored, MissingDependencies};
use frontbox_scene::prelude::*;

const WARNING_SCENE: &str = "frontbox/128x32/warning.scene";

/// The z warnings are drawn at unless [`WarningSystem::z`] says otherwise: over a game's screens, and under the
/// operator menu
pub const DEFAULT_WARNING_Z: i8 = 100;

/// Shows a warning over whatever else is shown while something is wrong: `frontbox/128x32/warning.scene` unless
/// [`scene`](Self::scene) names another, with the warning's message. A warning is raised by one event and cleared by
/// another. It comes with one for the machine's hardware being disconnected ([`MachineDisconnected`] until
/// [`MachineReconnected`]), and one for a blown fuse on the power filter board ([`FuseBlown`] until [`FusesRestored`],
/// with a `PowerFilterSystem` reading it), and one for a system that needs another that isn't running (while
/// [`MissingDependencies`] lists one). A game adds its own with [`warning`](Self::warning). With more than one raised,
/// the last raised is shown.
///
/// The scene names the display it's drawn on. A game changes how warnings look by putting its own file under the
/// scene's name in its content folder, or by naming another scene.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_display::WarningSystem;
/// # #[derive(Event, serde::Serialize, Debug, Clone)] struct DoorJammed;
/// # #[derive(Event, serde::Serialize, Debug, Clone)] struct DoorFreed;
/// # let mut app = App::new(BootConfig { config_path: None, ..Default::default() });
/// app.system(WarningSystem::new().warning::<DoorJammed, DoorFreed>("Door jammed"));
/// ```
pub struct WarningSystem {
  scene: &'static str,
  z: i8,
  warnings: Vec<Warning>,
  /// The first system missing from [`MissingDependencies`], and when it was raised among the others
  missing_dependency: Option<(u64, String)>,
  player: Option<ScenePlayer>,
  /// The `raised` the next warning raised gets
  next_raised: u64,
}

impl WarningSystem {
  pub fn new() -> Self {
    Self {
      scene: WARNING_SCENE,
      z: DEFAULT_WARNING_Z,
      warnings: Vec::new(),
      missing_dependency: None,
      player: None,
      next_raised: 0,
    }
    .warning::<MachineDisconnected, MachineReconnected>("Hardware disconnected")
    .warning::<FuseBlown, FusesRestored>("Fuse blown")
  }

  /// Shows `message` from when a `Raised` is emitted until a `Cleared` is
  pub fn warning<Raised: Event, Cleared: Event>(mut self, message: &'static str) -> Self {
    self.warnings.push(Warning {
      message,
      raised_by: is::<Raised>,
      cleared_by: is::<Cleared>,
      raised: None,
    });
    self
  }

  /// The scene warnings are shown with, by name, in place of the bundled one. It's sent the same variables.
  pub fn scene(mut self, name: &'static str) -> Self {
    self.scene = name;
    self
  }

  /// Draws warnings at `z` among everything on the display. [`DEFAULT_WARNING_Z`] unless this says otherwise.
  pub fn z(mut self, z: i8) -> Self {
    self.z = z;
    self
  }

  /// The message to show: that of the warning raised last
  fn message(&self) -> Option<&str> {
    self
      .warnings
      .iter()
      .filter_map(|warning| Some((warning.raised?, warning.message)))
      .chain(
        self
          .missing_dependency
          .as_ref()
          .map(|(raised, message)| (*raised, message.as_str())),
      )
      .max()
      .map(|(_, message)| message)
  }

  /// Raises and clears the warnings `event` is for. Returns whether any changed.
  fn update(&mut self, event: &dyn Event) -> bool {
    if let Some(changed) = event.downcast_ref::<StateChanged<MissingDependencies>>() {
      return self.update_missing_dependency(&changed.to);
    }
    let mut changed = false;
    for warning in &mut self.warnings {
      if warning.raised.is_none() && (warning.raised_by)(event) {
        log::warn!(target: "frontbox::display", "⚠️ Warning raised: {}", warning.message);
        self.next_raised += 1;
        warning.raised = Some(self.next_raised);
        changed = true;
      } else if warning.raised.is_some() && (warning.cleared_by)(event) {
        log::info!(target: "frontbox::display", "Warning cleared: {}", warning.message);
        warning.raised = None;
        changed = true;
      }
    }
    changed
  }

  /// Shows the first system missing from `missing`, or clears it. Returns whether it changed.
  fn update_missing_dependency(&mut self, missing: &MissingDependencies) -> bool {
    let message = missing
      .0
      .first()
      .map(|missing| format!("Missing {}", short_type_name(missing.dependency)));
    if message.as_ref() == self.missing_dependency.as_ref().map(|(_, shown)| shown) {
      return false;
    }
    self.missing_dependency = match message {
      Some(message) => {
        log::warn!(target: "frontbox::display", "⚠️ Warning raised: {message}");
        // another system missing is the same warning, so it keeps its place among the others
        let raised = match &self.missing_dependency {
          Some((raised, _)) => *raised,
          None => {
            self.next_raised += 1;
            self.next_raised
          }
        };
        Some((raised, message))
      }
      None => {
        log::info!(target: "frontbox::display", "Warning cleared: no system is missing");
        None
      }
    };
    true
  }
}

impl Default for WarningSystem {
  fn default() -> Self {
    Self::new()
  }
}

impl System for WarningSystem {
  fn description() -> Option<&'static str> {
    Some("Shows a warning while something is wrong, such as the hardware being disconnected")
  }

  fn on_spawn(&mut self, ctx: &SystemContext) {
    match Scene::open(&ctx.resources, self.scene) {
      Ok(mut scene) => {
        WARNING_SENDS.log_mismatches(self.scene, &scene);
        scene
          .layers
          .iter_mut()
          .filter_map(SceneLayer::as_display_mut)
          .for_each(|layer| layer.z = self.z);
        self.player = Some(ScenePlayer::new(PlayableScene::new(scene)));
      }
      Err(error) => log::error!(
        target: "frontbox::display",
        "Warnings can't be drawn: {error}{}",
        crate::bundle_hint(self.scene)
      ),
    }
  }

  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if !self.update(event) {
      return;
    }
    let message = self.message().map(str::to_owned);
    let Some(player) = &mut self.player else {
      return;
    };
    match message {
      Some(message) => {
        player.set_variable("message", message, ctx);
        player.start(ctx);
      }
      None => player.stop(ctx),
    }
  }
}

/// Something wrong that's shown from one event until another
struct Warning {
  message: &'static str,
  raised_by: fn(&dyn Event) -> bool,
  cleared_by: fn(&dyn Event) -> bool,
  /// When it was raised, among the others. `None` while it isn't.
  raised: Option<u64>,
}

fn is<E: Event>(event: &dyn Event) -> bool {
  event.is::<E>()
}

/// A type's name without its modules: `ScoopSystem<Lower>` for `frontbox_pinball::scoop::ScoopSystem<lotko::Lower>`
fn short_type_name(name: &str) -> String {
  let mut short = String::new();
  let mut word = String::new();
  let mut chars = name.chars().peekable();
  while let Some(c) = chars.next() {
    if c == ':' && chars.peek() == Some(&':') {
      chars.next();
      word.clear();
    } else if c.is_alphanumeric() || c == '_' {
      word.push(c);
    } else {
      short.push_str(&word);
      word.clear();
      short.push(c);
    }
  }
  short + &word
}

const WARNING_SENDS: Sends = Sends {
  variables: &[SentVariable {
    name: "message",
    sent_as: VariableType::Text,
    values: &[],
    about: "What's wrong",
  }],
};

#[cfg(test)]
mod tests {
  use super::*;

  #[derive(Event, serde::Serialize, Debug, Clone)]
  struct Jammed;
  #[derive(Event, serde::Serialize, Debug, Clone)]
  struct Freed;

  fn system() -> WarningSystem {
    WarningSystem::new().warning::<Jammed, Freed>("Jammed")
  }

  #[test]
  fn a_warning_shows_from_its_first_event_until_its_second() {
    let mut system = system();
    assert_eq!(system.message(), None);
    assert!(system.update(&MachineDisconnected));
    assert_eq!(system.message(), Some("Hardware disconnected"));
    assert!(!system.update(&MachineDisconnected), "it's already raised");
    assert!(!system.update(&Freed), "that clears another warning");
    assert!(system.update(&MachineReconnected));
    assert_eq!(system.message(), None);
  }

  fn missing(dependencies: &[&'static str]) -> StateChanged<MissingDependencies> {
    use frontbox_core::provided::MissingDependency;
    StateChanged {
      from: MissingDependencies::default(),
      to: MissingDependencies(
        dependencies
          .iter()
          .map(|dependency| MissingDependency {
            system: "frontbox_pinball::OperatorMenuSystem",
            system_id: 1,
            dependency,
          })
          .collect(),
      ),
    }
  }

  #[test]
  fn a_missing_system_is_shown_by_its_short_name_until_none_is() {
    let mut system = system();
    assert!(system.update(&missing(&["frontbox_pinball::coin_door::CoinDoorSystem"])));
    assert_eq!(system.message(), Some("Missing CoinDoorSystem"));
    assert!(!system.update(&missing(&["frontbox_pinball::coin_door::CoinDoorSystem"])));
    assert!(system.update(&missing(&[])));
    assert_eq!(system.message(), None);
  }

  #[test]
  fn another_system_missing_keeps_the_warnings_place() {
    let mut system = system();
    system.update(&missing(&["a::Sound"]));
    system.update(&MachineDisconnected);
    system.update(&missing(&["a::Trough"]));
    assert_eq!(system.message(), Some("Hardware disconnected"));
  }

  #[test]
  fn a_short_type_name_drops_every_module() {
    assert_eq!(
      short_type_name("frontbox_pinball::scoop::ScoopSystem<lotko::Lower>"),
      "ScoopSystem<Lower>"
    );
    assert_eq!(
      short_type_name("dyn frontbox_pinball::BallManager"),
      "dyn BallManager"
    );
  }

  #[test]
  fn the_warning_raised_last_is_shown_until_its_cleared() {
    let mut system = system();
    system.update(&Jammed);
    system.update(&MachineDisconnected);
    assert_eq!(system.message(), Some("Hardware disconnected"));
    system.update(&MachineReconnected);
    assert_eq!(system.message(), Some("Jammed"));
  }

  #[test]
  fn a_raised_warning_plays_the_scene_and_a_cleared_one_stops_it() {
    let mut context = TestContext::default();
    context.set_resources(crate::bundle::bundle());
    context.insert_system(SceneSystem::new());
    let ctx = context.sys_ctx();
    let mut system = system();
    system.on_spawn(&ctx);
    let shown = || ctx.systems.get::<SceneSystem>().unwrap().shown().count();

    system.on_event(&MachineDisconnected, &ctx);
    assert_eq!(shown(), 1);
    system.on_event(&MachineReconnected, &ctx);
    assert_eq!(shown(), 0);
  }

  #[test]
  fn the_bundled_scene_fits_what_is_sent() {
    let scene = Scene::open(&crate::bundle::bundle(), WARNING_SCENE).unwrap();
    assert_eq!(WARNING_SENDS.check(&scene), []);
  }
}
