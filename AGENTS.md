# Agent Guidelines

## Code Layout

A file leads with its main type: the struct, then its `impl` blocks. Private helper types (internal structs, enums)
go below the main type's `impl`, never between the struct and its `impl`.

## Logging

Every log call names a target from `doc/logging.md` (`log::info!(target: "frontbox::scoop", ...)`). A new subject
gets a new target, added to that doc.

## Systems

### Public system methods take `ServiceContext`

A public method on a system is called by other systems, so it must take `&ServiceContext`, never `&SystemContext`.
A `SystemContext` is a `ServiceContext` plus the handle of the current system, so passing one to another system
hands it the caller's identity: events it emits, timers it schedules, and lookups it does would all act as the caller.

The system builds its own `SystemContext` from its handle:

```rust
pub fn eject(&mut self, ctx: &ServiceContext) {
  let ctx = &ctx.for_system(self.handle);
  // ...
}
```

Private methods may take `&SystemContext`. When calling a public method from inside the system, convert with
`ctx.into()`. See the docs on `ServiceContext` in `frontbox-core/src/systems/service_context.rs`.

A public method that needs to know who is calling it (e.g. to key a request or declaration by its owner) takes the
caller's id as a parameter, passed as `ctx.id()`. Never take the caller's `SystemContext` or `SystemHandle` for this:
both let the callee act as the caller, where an id only says who it is.

```rust
pub fn request(&mut self, requester: u64, duration: Duration, ctx: &ServiceContext) { /* ... */ }

// caller
ctx.systems.with::<BallSaveSystem, _>(|ball_save| ball_save.request(ctx.id(), duration, ctx.into()));
```

### A system lists the systems it needs

A system that can't work without another lists it in `System::requires` (`requires.system::<CoinDoorSystem>()`, or
`requires.provider::<dyn BallManager>()`). Once systems have spawned, a missing one is logged, shown as a warning, and
marked on the system's page in the console. One it only uses when it's there (the ball manager's
`AutoPlungerSystem`) isn't listed.

### A child other systems call is spawned public

A child is private: only its parent and its siblings find it by a lookup. Spawn a child that other systems call
directly with `ctx.systems.spawn_public` (`ScoreSystem`, under the game manager), and it's found wherever its parent
is. Don't work around a private child with a method on the parent that passes the call on, or by handing out the
parent's id for `get_in`. Keep a child private when only its parent should use it (`TroughSystem`, `TurnSystem`).

### A system with something to show draws nothing itself

A system that has something to show a player (a menu, initials being entered) does the work and takes the buttons,
and publishes what's going on. A second system reads that and draws it. A machine with a different display swaps the
second system's scenes, or the second system, and keeps everything else.

Pair | Working system | State | Drawing system
--- | --- | --- | ---
Program menu | `GameSelectSystem` | `ProgramMenu` | `ProgramMenuScreenSystem`
Operator menu | `OperatorMenuSystem` | `OperatorMenu` | `DmdOperatorMenuScreenSystem`
Switch test | `SwitchTestSystem` | `SwitchTest` | `SwitchTestScreenSystem`
Metrics report | `MetricsReportSystem` | `MetricsReport` | `DmdMetricsReportScreenSystem`
Initials entry | `LeaderboardsSystem` | `InitialsEntry` | `InitialsEntryScreenSystem`
Points | `ScoreSystem`, the game manager | `Scores`, `GameSession` | `PointsScreenSystem`
Jukebox | `JukeboxSystem` | `Jukebox` | `JukeboxScreenSystem`

- The working system is named for what it does (`GameSelectSystem`, `LeaderboardsSystem`, `OperatorMenuSystem`),
  and never mentions a display.
- It publishes what's shown as a state, named for what it is (`ProgramMenu`, `OperatorMenu`), and sets it after
  anything that changes it. The state's default is what's shown while nothing is: `OperatorMenu(None)` while the door
  is closed. When the state only exists while something is shown, it's `Option` of a plain-data view
  (`OperatorMenu(Option<OperatorMenuView>)`). It has no public method for what to show.
- It takes its own input, with the switches named by a builder (`menu_switches`, `initials_entry`). A held button or
  a combo is a `SwitchCombo` it owns (`menu_opens_when_held`), not a second system the app has to add.
- The operator menu and the tools it starts are the exception: `CoinDoorSystem` names the door's switches once, and
  they listen for its events (`MenuButtonPressed`).
- The drawing system reads no switches and changes nothing. It reads the state, never the working system, and draws
  when `StateChanged` says it changed (and on spawn and reactivate, from `ctx.states.get`), not by checking each tick.
  A tick is only for what moves with time while the state stays the same (titles taking turns).
- It's named `{State}ScreenSystem` for the state it shows (`SwitchTestScreenSystem`). One that shows more than one
  state is named for what's on the display (`PointsScreenSystem`).
- It draws by playing scenes, which name the display they draw on, so it isn't tied to one. It comes with bundled
  scenes, and has a builder for each scene's name so a game can name its own: `scene` when there's one,
  `{part}_scene` when there are more (`page_scene`, `transition_scene`), and `scene_folder` for a set read from a
  folder by name.
- Only a drawing system that lays things out for one display in code (a row height in pixels, how many rows fit) has
  that display before its name (`DmdOperatorMenuScreenSystem`).
- A scene for a moment (the menu opening) is an optional builder on the working system, taking a scene that
  completes (`menu_opened_scene`). So is a single scene shown while the working system's own state holds
  (the plunge lane's `ball_present_scene`): a second system for one scene isn't worth it.

### Events and timers

- Name events in the past tense (`BallSaved`), and routine payloads in the present progressive for what's going on
  while they run (`TurnEnding`).
- Say "complete" rather than "finish" for something that runs to an end, such as a routine or one of its steps
  (`RoutineCompleted`, `ctx.routines.complete_step`).
- Events a system sends itself with a timer are private and live in the same file as the system.
- Public events for a module are centralized in that module's `mod.rs`, not spread across system files.
- An event always reaches every active system; nothing can stop it. When systems need the chance to change what
  happens next (saving a drain, extending a turn), make that a routine they take part in, and have them halt it.

## Ball Management (`frontbox-pinball/src/ball_management`)

- `TroughSystem` is the only system that reads trough switches. Other systems ask it (`occupancy()`,
  `read_switch_occupancy()`) and never read those switches themselves.
- Ball counts are derived from the trough's reported occupancy, not kept as running counters that drift when an event
  is halted, an eject fails, or a drain is missed. Consumers read `BallsExitedPlay.in_play` rather than keeping their
  own counts.
- A ball a mechanism keeps is either held (`set_balls_held`: a scoop or VUK that will kick it back out, still in play)
  or locked (`set_balls_locked`: a ball lock keeping it for later, out of play until released). Don't use one for the
  other: a held ball keeps the turn going, and a locked one doesn't.
- Ball management reports drains but doesn't decide what they mean. During a turn, the game manager runs the
  `BallDraining` routine for each drain. Systems that can save a drain (ball save, outlane saves) are its
  participants, and halt it when they save one; the app lists them in the order they get the chance.
- `BallsExitedPlay` includes drains that are then saved. Anything that should only react to drains that stand (a
  multiball ending) watches `RoutineCompleted<BallDraining>` for `RoutineCompletion::AllSteps` instead.
