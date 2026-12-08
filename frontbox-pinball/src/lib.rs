//! A turn-based game system for Frontbox. This provides systems, events, and commands for managing either player or team turns,
//! points, and similar mechanics.
//!
//! ### On Naming
//! Whereas many machines display the language "3 balls", this implementation refers to these as "turns". During a single turn, multiple
//! balls may be launched into play, or recovered (ball save, etc.). The word "turn" here is clearer.
//!
//! An extra ball is another turn for the same player, played right after the one that earned it ("shoot again"). The
//! turn ends as usual (bonus, mode cleanup), and the next `TurnStarting` is the same player's, with
//! `TurnStartReason::ExtraBall` and the same turn number.
//!
//! # Overview: What the Machine is Doing
//! What the machine is doing is core's `MachineProgram` slot, which one system holds at a time: the game manager during a
//! game, or a jukebox, a coil test, the editor preview. With nothing holding it, the machine is in attract mode. Each
//! of those systems is active only while it holds the slot (`ctx.slots.holds::<MachineProgram>()`), and lets go of it when
//! it's done.
//!
//! `GameSelectSystem` (at the root) does what's around that for a pinball machine:
//! - One game type is selected (`SelectedGameType`): the default at boot and after each program, or another chosen
//!   from the menu or with `select_game_type`. The game types are the game manager's (`GameManager::game_types`).
//! - When the first player is added, a game of the selected type starts, and the game manager holds the slot until
//!   it's over.
//! - Anything else is started by asking its system to (a public `start` method that claims the slot), and ends when
//!   its system releases the slot.
//! - A player picks a game type, or something the app lists with `GameSelectSystem::menu_program` (a jukebox),
//!   from the menu. It opens with nothing holding the slot (e.g. from a held button, with
//!   `GameSelectSystem::menu_opens_when_held`). It runs the menu and publishes it as the `ProgramMenu`
//!   state, and a system for the machine's display shows it (`ProgramMenuScreenSystem`).
//!
//! # Overview: Game Start
//! When the first player is added (e.g. by `CreditsSystem`, on a start press), `GameSelectSystem` passes them to the game manager, which starts the game and starts the `GameStarting` routine at the root.
//! 1. `RoutineStarted<GameStarting>` is broadcast first. The game is started, but no turn has begun and the playfield drivers are still off.
//! 2. Each participant (game-start sound, start-of-game display, etc.) takes its turn. More players can still be added meanwhile.
//! 3. Once the last participant completes its step, the first turn begins with `TurnStarting`.
//!
//! # Overview: Turn Flow
//! Regardless of competitive or cooperative play, every turn has the same lifecycle:
//! - Routine: `TurnStarting` -- before the ball is served
//! - Event: `TurnActive` -- the served ball is in play
//! - Routine: `BallDraining` -- for each drain, to decide whether it stands
//! - Routine: `TurnEnding` -- after the last ball has left play
//!
//! The game manager decides who is up, and its `TurnSystem` (a child it spawns) runs the turn, so a game manager for
//! another sort of game reuses it. In the steps below, "the game manager" serving the ball, deciding drains, and
//! ending the turn is its `TurnSystem`. The turn is over with `TurnCompleted`, which the game manager hears to pick
//! who is up next.
//!
//! In detail:
//! 1. A player's turn begins with the game manager activating the player's group and starting the `TurnStarting` routine. `RoutineStarted<TurnStarting>` is broadcast first: this is the time for "start of turn" mechanics, like music, and the playfield drivers are turned on.
//! 2. Each participant of the routine (player-up or shoot-again display, skill shot selection, etc.) takes its turn before the ball comes out.
//! 3. Once the last participant completes its step, `RoutineCompleted<TurnStarting>` is broadcast, and the game manager asks ball management for a ball.
//! 4. When the ball enters play (`BallEnteredPlay`), or a `ball_in_play_switches` switch is hit, whichever comes first, `TurnActive` is emitted. This happens once per turn, unlike `BallEnteredPlay`, which ball management emits for every ball that goes into play.
//! 5. Each time balls leave play (`BallsExitedPlay`), the game manager starts the `BallDraining` routine. Its participants (ball save, an outlane save, etc.) each get the chance to save the drain, and one that does halts the routine. A drain that comes in while another is being decided waits its turn. See "Overview: A Drain" below.
//! 6. When a drain that left no ball in play completes without being halted, or at once when the player tilts, the game manager starts the `TurnEnding` routine, with a `TurnEndReason`. `RoutineStarted<TurnEnding>` is broadcast first, signaling that play is over: this is the time for modes to clean up, and the playfield drivers are turned off.
//! 7. Each participant of the routine (bonus, etc.) takes its turn at the end-of-ball display, animations, etc. On `TurnEndReason::Tilted`, participants such as bonus skip.
//! 8. Once the last participant completes its step, `RoutineCompleted<TurnEnding>` is broadcast. Once no ball is left in play (balls still rolling down after a tilt, or released during the routine, are waited for, and can't be saved), the game manager advances to the next turn, or ends the game after the last one. If the player has an extra ball, they use it, and the next turn is theirs again.
//!
//! # Overview: A Drain
//! Ball management reports a drain, and the game manager decides what it means.
//! 1. A ball comes home to the trough. Once the trough settles, ball management emits `BallsExitedPlay` with how many balls drained and how many are still in play, worked out from the trough's switches and what holders report (`set_balls_held`), not from a running count. Every drain is reported and counted in the `BALLS_DRAINED` audit, including ones that are then saved or ignored.
//! 2. What the game manager does with it depends on the `TurnPhase`:
//!    - `None`: nothing. No game is being played.
//!    - `Starting`: the served ball came back before the turn went active (e.g. a weak plunge), so it's served again.
//!    - `Active`: steps 3 to 5.
//!    - `Ending`: it's waited for, and can't be saved. Once no ball is left in play and `TurnEnding` has completed, the turn advances.
//! 3. If the coin door is open (`CoinDoor::Open`) and `configs::IGNORE_DRAINS_WITH_COIN_DOOR_OPEN` is on, the drain doesn't count: no `BallDraining` is started, so no ball save is used and the turn doesn't end, and the balls are put back into play (`Launch::Auto`). An operator is most likely taking out a stuck ball.
//! 4. Otherwise the game manager starts the `BallDraining` routine. Only the groups of the player who is up and of their team are active, so the participants from the game's templates are theirs. In the order the app lists them, each gets the chance to save the drain (ball save puts a ball back into play), and one that does halts the routine. Only one drain is decided at a time; the next waits its turn.
//! 5. The game manager hears `RoutineCompleted<BallDraining>` first. `RoutineCompletion::Halted` means the drain was saved. `RoutineCompletion::AllSteps` means it stands, and if no ball is in play then and none is on its way in, `TurnEnding` starts with `TurnEndReason::Drained`. Everyone else hears it next: a multiball ends on a drain that stands with one ball left (`in_play`).
//!
//! Systems that should only react to drains that stand watch `RoutineCompleted<BallDraining>`, not `BallsExitedPlay`.
//!
//! Two cases have no drain reported, and are handled during an active turn:
//! - **A drain that's never reported** (e.g. a ball save's replacement that never left the trough): with nothing in play (held balls count as in play) and nothing on its way on two checks in a row, the game manager treats it as a drain, from step 3.
//! - **A ball nobody can find**: with no switch hit for `configs::BALL_SEARCH_DELAY`, `BallSearchSystem` runs the `BallSearching` routine, up to 3 rounds. If that finds nothing, one ball is taken out of the count as lost, and `BallSearchFailed` is emitted. If no ball is left in play, the game manager puts another into play without ending the turn. There's no search while the coin door is open, while a flipper button is held (`hold_switches`), or for a ball resting in a holder (`set_balls_held`).
//!
//! # Overview: Game End
//! After the last turn, or when the game is quit (`quit_game`, e.g. from `quit_game_combo` or a slam tilt), the game manager starts the `GameEnding` routine at the root. It carries the final scores and why the game ended (`GameEndReason`).
//! 1. `RoutineStarted<GameEnding>` is broadcast first, and the playfield drivers are turned off.
//! 2. Each participant (match, high-score entry, game-over display, etc.) takes its turn. The game is still started meanwhile, so the start button can't begin a new one.
//! 3. Once the last participant completes its step, `RoutineCompleted<GameEnding>` goes to the game manager first: the player groups are despawned, and `GamePhase` goes back to `None`. Only then does everyone else hear it, so systems that only run outside a game (attract mode, the start button) are active again by then, and can take the final scores from it.
//!
//! The routines are defined in the app:
//!
//! ```rust,ignore
//! app.routine::<GameStarting>(routine![GameStartPresenter]);
//! app.routine::<TurnStarting>(routine![PlayerUpPresenter]);
//! app.routine::<BallDraining>(routine![BallSaveSystem]);
//! app.routine::<TurnEnding>(routine![BonusPresenter]);
//! app.routine::<GameEnding>(routine![MatchPresenter, LeaderboardsSystem]);
//! ```
//!
//! With no `GameStarting` routine defined, the first turn begins right away; with no `TurnStarting` routine, the ball
//! is served right away; with no `BallDraining` routine, no drain is
//! saved; with no `TurnEnding` routine, the turn advances right away; with no `GameEnding` routine, the game ends right
//! away.
//!
//! ## Required Systems
//!
//! To receive the benefits of this crate, these systems must be added to the root of the app:
//! - `GameSelectSystem` - keeps the selected game type and what's running, and starts a game for the first player
//! - A `GameManager` - e.g. `CompetitiveGame`
//! - `PlayfieldDrivers` - makes the playfield's switch-fired drivers live during each turn
//! - `BallManager` - e.g. `StandardBallManager::builder`
//! - `CreditsSystem` - adds players on a start press, on free play or for a credit
//!
//! ## Scoring
//! Any system scores with `ctx.add_points(points)` (`ScoreExt`), wherever it is in the app. The points go to the
//! team that's up, multiplied by its multiplier (`ctx.set_multiplier`, `ctx.clear_multiplier`), and are ignored for
//! the rest of a tilted turn. `ScoreSystem`, a public child of the game manager, keeps the scores, one per team: a player's
//! score is their team's, and `GameSession` says which team a player is on. Read them with `ctx.score_system()`.
//! `PointsAdded` is emitted for each award.
//!
//! ## Ball Save, Multiball, Extra Balls, and Similar Mechanics
//! `BallSaveSystem` (in the game's team systems) saves drained balls while any system has requested a ball save. It takes
//! part in `BallDraining`, so the app lists it there. Other mechanics that save a drain (outlane saves) are
//! `BallDraining` participants too, and the app picks their order.
//!
//! Extra balls are kept by the game manager, per player. Any system grants one with `ctx.grant_extra_ball()`
//! (`GameManagerExt`), up to the `MAX_EXTRA_BALLS` operator config's limit per game. Past the limit, the game manager
//! gives points in its place if the game named a config for them (`CompetitiveGame::extra_ball_points`), so a limit
//! of 0 gives points instead of extra balls. It returns an `ExtraBallAward` saying which the player got, for the
//! caller to show.
//!
//! A multiball is a mode asking ball management for more balls, usually with a ball save request alongside. It knows
//! it's over from `RoutineCompleted<BallDraining>`: a drain completing with `RoutineCompletion::AllSteps` wasn't saved,
//! and its `in_play` is how many balls are left.
//!
//! ## Tilt and Slam Tilt
//! Given the tilt bob (`CompetitiveGame::tilt_bob`), the game manager spawns a `TiltSystem` for each player. It reads
//! the bob, warning the player (`TiltWarned`) up to the `TILT_WARNINGS` operator config, and tilting them on the next
//! swing. A tilt (`GameManager::tilt`) emits `PlayerTilted` and starts `TurnEnding` at once with `TurnEndReason::Tilted`: modes clean up and the drivers go off
//! while the balls roll down, points are ignored, and drains can't be saved. Warnings can be earned with
//! `ctx.grant_tilt_warning()` (`TiltExt`).
//!
//! `SlamTiltSystem` (at the root) ends the game at once on the slam tilt switch, with `GameEndReason::SlamTilted`.
//!
//! ## Scoops
//! `ScoopSystem<S>` (at the root) runs one scoop: it ejects a ball that lands in it, unless another system is holding
//! the ball there (`hold`, `release`). `S` is a marker type naming the scoop, so a machine has one system per scoop,
//! each with its own `ScoopBallEntered<S>` and `ScoopEjected<S>`.
//!
//! ## Drop Banks
//! `DropBankSystem<B>` (at the root) runs one bank of drop targets: it emits `DropTargetHit<B>` as each goes down,
//! `DropBankCleared<B>` once they all are, and `DropBankSwept<B>` when they all went down within its sweep window. It
//! raises a cleared bank after a short delay, or when another system calls `reset`. `B` is a marker type naming the
//! bank, as with scoops.
//!
//! ## Shots
//! `ShotSystem<S>` (at the root) emits `ShotHit<S>` each time the ball makes one shot during a turn. `S` is a marker type
//! naming the shot, as with scoops. It can ignore a ball crossing the switch twice for one shot (`dedupe_time`), and a
//! ball coming through the shot from behind (`back_entrance_switch`).
//!
//! ## Attract Mode
//! `AttractSystem` (at the root) plays a list of screens while nothing is running, one after another, each until its
//! scene completes. A screen is one scene, so it can draw on the displays and play on the lights together. Besides the
//! app's own scenes, there are screens for the last game's scores, press start, and the leaderboards. The flipper
//! buttons, if it's given them, step back and forward through the screens.
//!
//! A scene that should play alongside the others while no game is running (e.g. an animation on the start button's
//! lights) is a second `AttractSystem` with just that screen.
//!
//! ## Credits and the Start Button
//! `CreditsSystem` (at the root) counts coins into credits, and adds a player on a start press, spending a credit, or
//! none with the `FREE_PLAY` operator config on (the default). It flashes the start lamp while a press would add a
//! player. `CreditsChanged` is emitted whenever the credits change, for a display to show them. A press that adds no
//! player emits `StartRefused`, with the reason (no credit, a game in progress or ending, balls still coming home, the program menu open, something that isn't a game running).

mod attract_system;
pub mod ball_management;
mod ball_save;
mod coin_door;
pub mod configs;
mod cradle;
mod credits;
mod drop_bank;
mod game_management;
mod game_select;
#[cfg(feature = "sound")]
mod jukebox;
mod leaderboards;
pub mod metrics;
mod moment_scene;
mod operator_menu;
mod points_screen_system;
mod scenes;
mod scoop;
mod shot;
pub mod tags;
mod tilt;

pub use attract_system::*;
pub use ball_management::*;
pub use ball_save::*;
pub use coin_door::*;
pub use cradle::*;
pub use credits::*;
pub use drop_bank::*;
pub use game_management::*;
pub use game_select::*;
#[cfg(feature = "sound")]
pub use jukebox::*;
pub use leaderboards::*;
pub use operator_menu::*;
pub use points_screen_system::*;
pub use scoop::*;
pub use shot::*;
pub use tilt::*;
