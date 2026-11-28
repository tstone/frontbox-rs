# Report 4: frontbox-pinball

| # | Finding | Effect | Size of fix |
|---|---|---|---|
| B1 | The game manager does four jobs behind one trait | Teams, split flipper, or any other game type means rewriting all of it | Large |
| B2 | Nothing sits above the game manager | No jukebox or LED test, and no tournament, team, or split flipper choice from a menu | Medium, started |
| C | Missing pinball behavior | Credits, bonus, match, multiball, and more | Varies |

## B. Architecture and types

### B1. The game manager does four jobs

`CompetitiveGame` is about 600 lines of logic doing four things:

| Part | Lines | Differs between game types? |
|---|---|---|
| Turn: serve, going active, the drain queue and `BallDraining`, `TurnEnding`, waiting for balls, the in-play check, lost balls, coin door drains, tilt | ~300 | No |
| Game: `GameStarting` and `GameEnding`, player entry, the ball return timer, quit | ~120 | Rarely |
| Scores and extra balls: points, multipliers, ignoring points after a tilt | ~80 | Only in who owns them |
| Rotation: who is up next, which group to activate, when the game is over | ~60 | Yes |

`GameManager` exposes all four. `GameSession` keeps players as five parallel `Vec`s, with a `Cooperative` variant
nothing constructs, and every accessor written out twice. Beside the phases, `CompetitiveGame` keeps flags that each
mean something in one phase only (`ball_served`, `draining`, `tilted`, `waiting_for_balls`,
`found_no_ball_in_play`), and `start_turn`, `tilt`, and `start_game_ending` each reset a different subset.

The game types this has to support:

- **Teams (co-op).** Each player still has their own turns, extra balls, and score. Players on a team share one system
  group (modes, progress) and their points: a point scored by any teammate is added to every teammate's score.
  Competitive play is the case where every team has one player.
- **Split flipper.** Two players compete at the same time, one flipper each, on the whole playfield. Each owns the
  shots made from their flipper. There's one ball, so a drain ends the turn for both.
- **Tournament.** Standard rules with different config.
- Others later, such as timed play, where a turn ends for other reasons.

**Suggestion.** Split along what a turn is, who it belongs to, and who is up next. The game stays at the root, where
the coordinator (B2) starts a game by adding its first player.

| Piece | What it is | Job | Knows about players? |
|---|---|---|---|
| `GameSession` | data | Players and teams | yes |
| Game | root system | Game lifecycle, rotation, which groups are active | yes |
| `ScoreSystem` | child of the game | Scores and multipliers per team | teams only |
| `TurnSystem` | child of the game | Runs one turn, owns `TurnPhase` | no |

- **`GameSession` as a struct.** `players: Vec<Player>` (turn, extra balls, extra balls granted, team index) and
  `teams: Vec<Team>` (group). Competitive play makes one team per player. This replaces both variants.
- **`ScoreSystem`.** Scores are kept per team, and a player's score is their team's. Each player's share of it is kept
  beside it, for end-of-game displays and initials.
  - `add_points(caller, points)` scores for the caller's team, found from the team group the caller is in. Rules
    code keeps calling `ctx.add_points`, and it's right in every game type. This needs a way to ask which group a
    system is under.
  - A caller outside every team group (a root scoop) scores for the team that's up. In split flipper two are up, so
    such a caller names the team: `add_points_for(team, points)`.
  - The game tells it which team is up when a turn starts, and when a turn is tilted. Points are ignored for the rest
    of a tilted turn. It doesn't watch turn events itself.
  - `add_points` and the multiplier methods leave the `GameManager` trait.
- **`TurnSystem`.** `start(turn)` runs one turn: the serve, going active, drains, `TurnEnding`, and waiting for balls.
  It emits `TurnCompleted { reason }` once no ball is left in play.
  - `turn` says who is up (players, team, turn number, start reason). `TurnSystem` copies it into the routines it
    starts and doesn't read it.
  - It takes no groups. The game activates the groups that are up before calling `start`, and a routine's
    participants are whichever instances are active. A group stays active across an extra ball, as it does today.
  - `end(reason)` ends the turn from outside, through `TurnEnding`: a tilt now, a timer later. `abort()` ends it
    without `TurnEnding`, for a quit or a slam tilt.
  - Inside, a private enum replaces the flags: `Starting { served }`, `Active { deciding_drain }`,
    `Ending { routine_completed }`, so the match in `on_event` says what each phase does with each event.
  - Most of today's `CompetitiveGame` tests are turn tests, and move with it.
- **The game** keeps the game lifecycle, rotation, and which groups are active. On `TurnCompleted` it picks who is up
  next or ends the game. Extra balls stay here, since "the same player again" means something different in each game
  type. It says whether a player can join, and the coordinator publishes `PlayerEntry` from that. The wait for balls
  to come home after a game is the coordinator's too (both built). Rename `CompetitiveGame` to `Game`,
  since it handles teams as well.
- **Two templates.** `team_systems` (modes, progress) is spawned once per team, and `player_systems` (`TiltSystem`)
  once per player, so teammates don't share tilt warnings that last the game. In competitive play they come to the
  same thing. `player_group` gets a `team_group` beside it.
- **Teams in `Game`.** A team count in config, with players assigned in turn (`player % teams`: with 4 players and 2
  teams, players 1 and 3 play against 2 and 4). A team's group is spawned with its first player, and a player who
  joins later joins that group and its score.
- **`dyn GameManager` stays the only interface** the start button, credits, and displays use: `add_player`,
  `quit_game`, `tilt`, `session`. `add_player` goes through the coordinator. A game type with very different rules
  (split flipper) is its own game manager that reuses `TurnSystem` and `ScoreSystem`. Some duplication of the game
  lifecycle there is fine. Two game managers at the root need a change to core first (B2).
- **One game at a time.** `TurnPhase` has one owner, one routine of a type runs at a time, and there's one ball
  manager. `TurnSystem` and `ScoreSystem` can assume they're the only instance.

Open:

- **Who owns a shot in split flipper.** With both players' groups active, both copies of every mode hear every
  switch, so both progress and both score. "Each owns the shots made from their flipper" needs something that says
  whose shot it is (the last flipper used) and a way for a player's systems to hear only their own shots. Nothing here
  provides it. Decide before building split flipper; it doesn't change the split above.
- **Tilt in split flipper.** Two players' `TiltSystem`s read one bob, so each swing warns both.
- **Initials for a team score.** Decided: each teammate enters initials, and the team gets one entry, on a board
  kept apart from the one for players on their own (step 8).

### B2. The machine coordinator

A game manager used to be the top of the machine: `GamePhase::None` meant "nothing is going on". That leaves no room
for anything that isn't a game (a jukebox, an LED test), and no place to choose a game type.

**Built.** A `MachineCoordinator` at the root keeps track of what the machine is doing and publishes it as a state. It
runs nothing itself. Every other system reads the state and decides for itself when to be active, as systems
already do with `GamePhase` and `TurnPhase`.

```rust
pub struct MachineActivity {
  pub selected: &'static str,       // the game type the next game is, or the one being played
  pub running: Option<Activity>,    // None is attract mode
}
pub enum Activity { Game(&'static str), Entertainment(&'static str), Utility(&'static str) }
```

- **Systems register what they run** (`ctx.register_activity`), as they'd request a ball save, and the coordinator
  collects the names. They register as they spawn, so the coordinator is added to the app before them. An activity
  is forgotten when its system is despawned.
  `CompetitiveGame` registers its game types ("Standard" unless `game_types` names others), and anything else
  registers itself.
- **Three sorts of activity.** A game type takes players. Entertainment (a jukebox) is for players but isn't a game.
  A utility (an LED test) is for the operator. The player's menu lists game types and entertainment, and leaves
  utilities out.
- **One game type is selected**: the default at boot and after each activity, or another chosen with `select`.
  Selecting a game type starts nothing.
- **The start button.** `CreditsSystem` still takes the press and the credit, then calls `add_player`. With nothing
  running, the coordinator marks the selected game type as running, takes the ball count, and hands the player to
  the game manager. It knows nothing about credits.
- **Entertainment or a utility runs as soon as it's selected.** Its system is active while `MachineActivity` names
  it, and ends it with `ctx.end_activity()`. Only the system that registered it can end it.
- **A game is over** when `GamePhase` goes back to `None`.
- **`PlayerEntry`** belongs to the coordinator. With nothing running it's open once the balls are home. While a
  entertainment or a utility runs it's closed. While a game runs, the coordinator asks the game (`can_add_player`), each time
  `GamePhase` or `TurnPhase` changes or a player is added.
- **Waiting for balls.** After an activity ends, no player can be added until the balls are home or 30 seconds
  pass. This is the game manager's ball return timer, moved.
- **Attract mode** and the DMD attract screens stay off while anything runs.

`tests/coordinator.rs` covers these.

**Why the game manager isn't spawned for each game.** The first version had the coordinator spawn the game as its
child and despawn it afterwards. A spawned system is a child, and lookups only go up, so the start button, the quit
combo, and the DMD couldn't reach the game. Taken to its end, every system a game needs would be spawned with it, and
one that spans game types (`LeaderboardsSystem`, which owns a file) would need a copy per type. Systems that turn
themselves on and off from a state don't have that problem.

Core has since gained public children (`ctx.systems.spawn_public`), which are found wherever their parent is, so a
game spawned by the coordinator could now be reached. The second point still stands, so this isn't revisited.

- **The menu**, where a player selects an activity. The coordinator runs it (`open_menu`, `highlight_next`,
  `highlight_previous`, `choose`, `close_menu`) and publishes the registered activities and the highlighted one as
  the `ActivityMenu` state. It draws nothing: `DmdActivityMenuSystem` reads the state and shows it.
  - It opens only with nothing running, with the selected game type highlighted. The buttons are the coordinator's:
    `menu_opens_when_held` names what opens it (more than one way, if called again), and `menu_switches` what works
    it while it's open. A system that does the work takes its own input; the display system only draws.
  - Held buttons and combos are a part any system can own (`SwitchCombo` in core). `SwitchComboSystem` is now a thin
    system around one.
  - No player can be added while it's open. A start press that chooses from it emits `StartRefused` with the reason
    `MenuOpen`, and the next press starts the game.
  - It closes itself after 30 seconds with no button pressed.
  - `menu_opened_scene` and `activity_chosen_scene` on the coordinator, and `start_refused_scene` on
    `CreditsSystem`, each take a scene to play at that moment. None comes with frontbox yet.

Still to do:

- **Utilities in the operator's menu.** A utility can only be run with `select` now. `DmdMenuSystem` (the coin door
  menu, in frontbox-display) knows nothing of activities, so it needs a way to list them. An LED test is the likely
  first utility, and a jukebox the first entertainment.
- **What a game type changes.** `CompetitiveGame` registers names but does the same thing for each. Team count,
  config, and the player template per game type come with teams (B1).
- **Config overrides for one game.** "No extra balls" in a tournament must not overwrite the operator's saved
  setting. The overrides are applied when a game of that type starts and reverted when it ends.
- **Paused.** A game that's still running but held up, by the coin door say. It's a `paused` field on
  `MachineActivity`, not another activity: a paused game is still a game, and systems that went inactive would lose
  what they hold (ball save clears its requests when it deactivates). Systems ask the coordinator to pause and
  release it, keyed by their id, so more than one cause can hold it. The operator menu then opens while paused or
  with nothing running. Build it with its first user, the timers that pause (section C).
- **A second game manager.** A group keeps one system per trait, the latest added, so two managers at the root both
  providing `dyn GameManager` hide one of them, and a state has one owner, so both can't set `GamePhase`. Core would
  keep every provider and hand back the active one. Only split flipper needs this.

This is the pattern for anything with something to show: the system does the work and publishes state, and display
systems read it. `LeaderboardsSystem` and `DmdInitialsEntrySystem` already work this way.

### B5. Requests keyed by owner

`BallSaveSystem.requests`, lotko's scoop `holds`, LED declarations, and score multipliers are the same thing: a value
per requesting system, removed when that system releases it or despawns, sometimes with a time limit. `TODO.md` asks
whether a "hold" should be a framework feature. Yes: a small collection type in core (`Requests<T>`: insert by owner
id, release, expire on tick, drop on `SystemDespawned`) would replace the hand-written copies, and each one today
handles despawn and deactivation slightly differently. `ScoreSystem`'s multipliers would be its first new user.

### B6. Events and names

- Turn events and routines name one `current_player`. They should carry the team and the players who are up, since
  two are up at once in split flipper. Do this before teams, as every listener changes.
- `PointsAdded` names one player. It should carry the team, since every teammate's display changes.
- `PlayerAdded` has no fields. Listeners need the player's index, their team, and the new count.
- `GameEnding.scores` is one score per player. With teams it should say which team each belongs to, and each player's
  share.
- The same value is `current_player` in the routines and `player_index` in the events.
- `TurnActive::new` and `PointsAdded::new` add nothing over the public fields.
- `AGENTS.md` puts a module's public events in `mod.rs`. Game management keeps them in `game_events.rs`.

### B7. Redundancy

- **Fire, verify, retry is written three times**, or will be: trough ejects, the lane arrival kick, and the autoplunger
  (A5). Lotko's scoop has a fourth. One helper (coil, verifying switch, timeout, retry limit, optional stronger
  kick) belongs in a shared helper, and gives the failed eject item in `TODO.md` one place to add
  backoff.
- **Unused**: `TroughEjectStarted` is emitted and nothing listens; `TroughSystem::eject_many` has no caller;
  `HighScoresSystem.custom_scores` goes with the leaderboards item.
- **`GameStartable`** flashes a lamp through a cycling timer and plays an LED effect, each with its own rule for when it
  runs. The lamp half is done: `CreditsSystem` declares its start lamp, a driver light, flashing through light
  management.

### B8. What lotko wrote that belongs here

Lotko is the evidence for what the crate is missing, since it had to write these itself:

| In lotko | What it would be here |
|---|---|
| `EffectsSystem` | The one-shot LED effect item in `TODO.md` (Report 1, 5.3) |
| Multiball start and end, written twice (`heartwood_multiball`, `mini_wizards/run.rs`) | A multiball helper (section C) |
| `LowerScoopSystem`, `RearScoopSystem` | A generic scoop that ejects a ball found at boot, reports `set_balls_held`, and takes part in ball search (B3) |
| `ComboSystem`'s "time in the scoop doesn't count" | A timer that pauses while a ball is held (section C) |
| `cabinet::double_flip_combo` to skip bonus screens | A standard "skip" for routine participants |
| `AttractModeDmdSystem` beside `AttractSystem` | One attract rotation (below) |

**Attract mode as a routine.** `AttractSystem` plays LED scenes only. A real attract mode rotates pages that each
involve the display, lights, and sometimes sound: logo, high scores, last scores, credits. That is what a routine
already does: `app.routine::<Attracting>(routine![LogoPage, HighScoresPage, LastScoresPage])`, started again each
time it completes while `GamePhase` is `None`. A flipper press is then "complete the current step".

## C. Missing pinball behavior

Not in `TODO.md`, in rough order of how soon a machine needs them.

**To run unattended**

| Missing | Notes |
|---|---|
| Credits and coins | `lib.rs` names `CreditsPlay`; it doesn't exist. Coin switches, pricing, saved credits, service credits. The toggle group item in `TODO.md` is how free play and credit play would switch |
| Faulty switch tolerance | A trough or lane switch stuck closed changes every count. Report switches not seen in N games, and let the operator mark one as ignored |
| Tilt bob settling between players | The bob is ignored until the serve plus a grace period. A bob still swinging from the last player's tilt can warn the next one. Hold the serve until it has been quiet |
| Coin door and tests | Door-open handling for coil power (`CoinDoorSystem` knows the door), and switch, coil, lamp, and trough tests. These probably live with the DMD menu, but need hooks here (trough test, scoop test) |
| Lane ball left waiting | Operator option to launch after N seconds, and a reminder effect |

**Rules building blocks**

| Missing | Notes |
|---|---|
| Multiball helper | The recipe in the `BallSaveSystem` docs as a type: eject N, save until launched, then timed save, end on `RoutineCompleted<BallDraining>` with one left, add-a-ball. Lotko has it twice |
| Locks | Physical and virtual locks, counted per player, reporting `set_balls_held` |
| Bonus | Named counters, a multiplier, optional carry-over, and a `TurnEnding` participant that skips on tilt. The presentation stays with the game |
| Match, replay, special | `GameEnding` participants and score thresholds, with the award configurable. "Config: No extra balls/points instead" in `TODO.md` is one case |
| Timers that pause | Mode timers, hurry-ups, and ball save should stop while a ball is held or waiting in the lane. One clock that systems read, paused by `set_balls_held` and the lane |
| Shots and sequences | Ordered switch hits within a window (orbits, ramps, combos). Core has `SwitchComboSystem` for held buttons only; lotko has an orbit system per orbit |
| Playfield devices | Drop target bank, kickback, lane change, spinner, and standard driver definitions for flippers, slings, and pops. The crate defines coils only for the trough and autoplunger |
| Status report | Flipper held during play shows a status page; needs a way for systems to contribute lines |

**Game types**

| Missing | Notes |
|---|---|
| Team and cooperative play | B1 |
| Split flipper | B1 and B2, plus flippers enabled per player |
| Tournament settings | Fixed seed (the `RandSystem` item), no extra balls, no random awards |
| Last game's scores | Kept after `GameEnding` for attract mode |

## Suggested order

1. **Done: `MachineCoordinator`**, with `MachineActivity`, registered activities, `PlayerEntry`, and the wait for
   balls. `tests/game_flow.rs` passes unchanged.
2. **Done: the menu**: the coordinator's menu methods and state, the hold helper, and a DMD system that shows it.
   Still to do: utilities in the operator's menu, with an LED test as the first.
3. **Paused**, when the timers that pause are built.
4. **Done: `GameSession` as a struct** of players and a team count, with one team per player. No change in behavior.
   Groups are still kept by the game.
5. **Done: `ScoreSystem`**, as a child of the game, keeping a score and a multiplier per team. `ctx.add_points` and
   the multiplier calls moved to `ScoreExt`, and `PointsAdded` names the team.
   - It scores for the team that's up, not the caller's team. The two only differ in split flipper, where two teams
     are up at once, so finding the caller's team group waits until then.
   - It's a public child (`ctx.systems.spawn_public`, new in core), so systems at the root find it as well as the
     players' own. A public child is found wherever its parent is; everything else about it is a child's.
   - The multiplier is still one value per team. B5 when a second system wants its own.
   - Each player's share of a team score isn't kept yet. It comes with teams (step 8).
6. **Done: `TurnSystem`**, as a child of the game, with the private phase enum. It owns `TurnPhase` and emits
   `TurnCompleted`. The turn tests moved with it, and `tests/game_flow.rs` passes unchanged. `start` takes a `Turn`
   (player, team, turn number, start reason).
7. **Done: B6.** Every turn event and routine names `player` and `team`, as do `PlayerTilted` and the extra ball
   events. `PlayerAdded` says who joined, their team, and the new count. `GameEnding.scores` is a `PlayerScore` (team
   and score) per player. The `new` functions are gone, and the events live in `game_management/mod.rs`.
   - One player and one team are up, not a list: split flipper is two game managers (step 10), each with one up.
   - A player's share of a team score isn't on `PlayerScore` yet. It comes with teams (step 8).
8. **Done: teams.** A game type names how many teams its players are dealt into (`GameType::new("Teams").teams(2)`,
   or 1 for co-op), and the game reads the selected one as it starts. `tests/teams.rs` plays 4 players on 2 teams,
   where player 3 picks up a mode player 1 started.
   - The game's template is per team (`team_group`). `player_systems`, and `tilt_bob`, are per player
     (`player_group`). The two groups are side by side under the game, so their systems don't find each other by a
     lookup.
   - Leaderboards keep every board twice: for players on their own, and for teams of more than one. A team's entry
     has each teammate's initials ("TMS & JKL"), and each enters theirs. A player alone on a team is ranked with the
     players on their own. The boards for teams have none of the defaults.
   - Not built: a player's share of a team score, which nothing needs now that a team has one entry; boards split by
     team size; a board that credits one player in a team game.
   - `CompetitiveGame` isn't renamed to `Game` yet.
9. From section C: credits, the multiball helper, and attract as a routine, in whichever order the next game needs.
10. Later: config overrides for one game and a Tournament game type, then split flipper, once who owns a shot is
    decided and core can hold two game managers.
