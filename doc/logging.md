# Log Targets

Every log call in frontbox names a target, so you can choose which parts of the framework to hear from. A target
names a subject you'd want to watch (the trough, the serial link), not the file the log comes from.

```rust
log::info!(target: "frontbox::scoop", "Ejecting {}", self.name);
```

## Filtering

Frontbox uses the [`log`](https://docs.rs/log) crate, so any logger works. With
[`env_logger`](https://docs.rs/env_logger), set `RUST_LOG`:

```sh
# Everything at info, plus ball handling at debug
RUST_LOG=info,frontbox::ball_management=debug

# Systems at trace, without the per-event skip messages
RUST_LOG=info,frontbox::systems=trace,frontbox::systems::delivery=off
```

A filter matches every target that starts with it, so `frontbox::ball_management` also covers
`frontbox::ball_management::trough`. When two filters match, the longer one wins.

## Targets

### App and run loop

| Target | Covers |
|---|---|
| `frontbox::app` | Startup, opening the metrics store |
| `frontbox::run_loop` | Message handling and timing, slow messages, shutdown |
| `frontbox::resources` | A resource's item added twice by the same name |
| `frontbox::config` | Reading and saving TOML files and operator config |
| `frontbox::metrics` | Writing metrics, the metrics report, and counters reset from it |

### Systems

| Target | Covers |
|---|---|
| `frontbox::systems` | Spawning, despawning, activating and deactivating systems and their children; panics; lookups of systems that aren't running or are in use; systems missing one they need; state |
| `frontbox::systems::delivery` | Each time an inactive system is skipped for an event (trace, noisy) |
| `frontbox::events` | Each event emitted |
| `frontbox::timers` | Creating, firing and completing timers |
| `frontbox::routines` | Routines starting, handing between participants, halting, pausing, cancelling and completing |
| `frontbox::slots` | Slots claimed, taken over and released |

### Hardware

| Target | Covers |
|---|---|
| `frontbox::hardware` | Hardware definitions, LED and reference plane setup, hardware queries |
| `frontbox::switches` | Switch opens and closes, unknown switches, switch combos, switches not in their initial state at boot, the switch test |
| `frontbox::machine` | Losing and reconnecting to the machine, hardware that doesn't match the configuration, malformed data |
| `frontbox::machine::boot` | Opening ports, resetting boards, configuring drivers |
| `frontbox::machine::serial` | Every frame sent and received, lost ports, unclaimed responses |
| `frontbox::machine::vm` | Commands sent to the virtual machine |
| `frontbox::watchdog` | Enabling, disabling and pinging the watchdog |
| `frontbox::power_filter` | Reading the power filter board: outputs losing and getting back their voltage, the board not answering, each reading (trace) |

### Pinball

| Target | Covers |
|---|---|
| `frontbox::ball_management` | Ball counts, ejects into play, drains |
| `frontbox::ball_management::trough` | Trough occupancy and ejects |
| `frontbox::ball_management::plunge_lane` | Balls arriving in and leaving the plunge lane |
| `frontbox::ball_management::autoplunger` | Autoplunger launches |
| `frontbox::ball_management::ball_search` | Ball search |
| `frontbox::ball_save` | Ball save starting, ending, and saving drains |
| `frontbox::tilt` | Tilt warnings, tilts and slam tilts |
| `frontbox::scoop` | Scoop captures and ejects |
| `frontbox::drop_bank` | Drop targets going down, banks cleared and swept, and raising them |
| `frontbox::shot` | Shot hits, and switch closures not counted as one (outside a turn, a repeat, a ball from behind) |
| `frontbox::coin_door` | Coin door open and close |
| `frontbox::cradle` | The player starting and ending a cradle |
| `frontbox::game_select` | Game types selected, games started, the menu opened and closed and what was chosen from it, and waiting for balls to come home after a program |
| `frontbox::game_manager` | Games, players, who is up next, tilts, the quit combo |
| `frontbox::turn` | A turn's serve, going active, drains, and ending |
| `frontbox::score` | Points ignored after a tilt, and scoring with no score system running |
| `frontbox::playfield_drivers` | Playfield drivers going live for a turn, and off after it |
| `frontbox::credits` | Coins, credits, and start presses that add a player or are refused |
| `frontbox::leaderboards` | Leaderboard submissions, placements, initials entry, and saving them |
| `frontbox::jukebox` | The jukebox starting and ending, and the tracks played on it |

### Output

| Target | Covers |
|---|---|
| `frontbox::scene` | Scene playbacks starting and ending, scenes that don't fit what the system playing them sends, variables pointed at values the scene doesn't have |
| `frontbox::lighting` | Light declarations and rendering |
| `frontbox::sound` | Audio output, sound effects, callouts, music |
| `frontbox::display` | Opening and losing displays, scenes drawn on displays that weren't added, menus, the attract and points screens' scenes, warnings raised and cleared |
| `frontbox::palette` | The game's palette, or one the console is trying, not reading while it's forced on the machine |
| `frontbox::widgets` | Widgets drawn from scenes, such as `Carousel`: their frames and pages failing to open |
| `frontbox::console` | The web console server, its clients, and commands sent from it |
| `frontbox::macros` | Console macros: playing, queueing, and stopping them, steps that can't run, and waits that run out |

## Adding a target

Use an existing target when the subject fits. Add a child target (`frontbox::machine::boot`) when a part of a subject
is noisy or worth watching on its own; a new subject gets a new top-level target. Add it to the tables above.
