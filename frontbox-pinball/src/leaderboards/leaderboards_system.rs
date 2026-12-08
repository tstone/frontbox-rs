use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, SubsecRound, Utc};
use frontbox_core::prelude::*;
use frontbox_core::toml;
use frontbox_display::bundled_sounds;
#[cfg(feature = "sound")]
use frontbox_sound::SoundSystemExt;

use crate::{
  BACK, GameEndReason, GameEnding, GameStarting, InitialsEntered, InitialsEntry, InitialsInput,
  Leaderboard, LeaderboardDefinition, LeaderboardValue, configs,
};

/// Played when the letter changes to the one after it
const NEXT_SND: &str = bundled_sounds::MENU_UP;
/// Played when the letter changes to the one before it
const PREVIOUS_SND: &str = bundled_sounds::MENU_DOWN;
/// Played when a letter is accepted
const ACCEPT_SND: &str = bundled_sounds::MENU_SELECT;
/// Played when the last letter is accepted, completing the initials
const COMPLETE_SND: &str = bundled_sounds::MENU_END;
/// Played when [`BACK`] is accepted, going back to the letter before
const BACK_SND: &str = bundled_sounds::MENU_BACK;

/// How long a button is held before the letter starts changing by itself
const REPEAT_DELAY: Duration = Duration::from_millis(400);
/// How often the letter changes while a button stays held
const REPEAT_INTERVAL: Duration = Duration::from_millis(120);

/// Keeps the machine's leaderboards, saved to a file, and takes the initials of the players who make them. See
/// [leaderboards](crate::leaderboards).
pub struct LeaderboardsSystem {
  path: PathBuf,
  /// In the order the app listed them, which is the order they're shown in
  boards: Vec<LeaderboardDefinition>,
  /// The key of the board that takes each player's score when a game ends
  final_scores: Option<&'static str>,
  saved: SavedLeaderboards,
  /// What players have earned in the game in progress, not yet saved
  submissions: Vec<Submission>,
  /// The buttons initials are entered with. Without them, none are.
  entry_switches: Option<EntrySwitches>,
  /// The initials being entered now, published as [`InitialsEntry`]
  entry: Option<InitialsInput>,
  /// The players (0 for player 1) who enter theirs after that, in order
  entry_queue: Vec<u8>,
  /// The team each player was on in the game that just ended, by player. Empty until a game ends, and each player
  /// counts as a team of their own.
  teams: Vec<u8>,
  /// Initials entered by players whose teammates haven't all entered theirs yet, by player
  entered: BTreeMap<u8, String>,
  timeout_timer: Option<u64>,
  repeat_timer: Option<u64>,
}

impl LeaderboardsSystem {
  pub fn new(path: impl AsRef<Path>) -> Self {
    let path = path.as_ref().to_path_buf();
    Self {
      saved: toml::load(&path).unwrap_or_default(),
      path,
      boards: Vec::new(),
      final_scores: None,
      submissions: Vec::new(),
      entry_switches: None,
      entry: None,
      entry_queue: Vec::new(),
      teams: Vec::new(),
      entered: BTreeMap::new(),
      timeout_timer: None,
      repeat_timer: None,
    }
  }

  /// Take initials at the end of a game from each player who made a board, with these buttons: `previous` and `next`
  /// change the letter (the flipper buttons, say), and `accept` takes it (the start button, an action button, or
  /// both). The system also has to be listed in the `GameEnding` routine, which waits at its step until the initials
  /// are in.
  pub fn initials_entry(mut self, previous: SwitchQ, next: SwitchQ, accept: SwitchQ) -> Self {
    self.entry_switches = Some(EntrySwitches {
      previous,
      next,
      accept,
    });
    self
  }

  /// Add a board. Boards are shown in the order they're added.
  pub fn board<T: LeaderboardValue>(mut self, board: &Leaderboard<T>) -> Self {
    let definition = board.definition();
    assert!(
      self.boards.iter().all(|b| b.key != definition.key),
      "leaderboard key `{}` is used by more than one board",
      definition.key
    );
    self.boards.push(definition.clone());
    self
  }

  /// Add the board that takes each player's score when a game ends (`GameEnding`), without anything submitting it
  pub fn final_scores(mut self, board: &Leaderboard<u64>) -> Self {
    self.final_scores = Some(board.definition().key);
    self.board(board)
  }

  /// Every board, in the order they're shown
  pub fn boards(&self) -> &[LeaderboardDefinition] {
    &self.boards
  }

  /// A board as it stands for players on their own, best first: what they've earned ranked with the board's
  /// defaults. Submissions from the game in progress aren't on it until their initials are entered.
  pub fn standings(&self, board: &LeaderboardDefinition) -> Vec<Standing> {
    self.standings_among(board, false)
  }

  /// A board as it stands for teams of more than one player, best first. It's kept apart from
  /// [`standings`](Self::standings), has none of the board's defaults, and is empty until a team earns a place.
  pub fn team_standings(&self, board: &LeaderboardDefinition) -> Vec<Standing> {
    self.standings_among(board, true)
  }

  fn standings_among(&self, board: &LeaderboardDefinition, teams: bool) -> Vec<Standing> {
    self
      .ranked(board, teams, &[])
      .into_iter()
      .enumerate()
      .map(|(rank, ranked)| Standing {
        rank,
        names: ranked.names,
        value: ranked.value,
        at: ranked.at,
      })
      .collect()
  }

  /// [`standings`](Self::standings), with each value as the board's type
  pub fn entries<T: LeaderboardValue>(&self, board: &Leaderboard<T>) -> Vec<LeaderboardEntry<T>> {
    Self::typed(self.standings(board.definition()))
  }

  /// [`team_standings`](Self::team_standings), with each value as the board's type
  pub fn team_entries<T: LeaderboardValue>(
    &self,
    board: &Leaderboard<T>,
  ) -> Vec<LeaderboardEntry<T>> {
    Self::typed(self.team_standings(board.definition()))
  }

  fn typed<T: LeaderboardValue>(standings: Vec<Standing>) -> Vec<LeaderboardEntry<T>> {
    standings
      .into_iter()
      .map(|standing| LeaderboardEntry {
        rank: standing.rank,
        names: standing.names,
        value: T::from_raw(standing.value),
        at: standing.at,
      })
      .collect()
  }

  /// The team a player is on. Their own, until a game has ended and said otherwise.
  fn team_of(&self, player: u8) -> u8 {
    self.teams.get(player as usize).copied().unwrap_or(player)
  }

  /// The players on a team, in player order
  fn players_on(&self, team: u8) -> Vec<u8> {
    let players: Vec<u8> = (0..self.teams.len() as u8)
      .filter(|player| self.teams[*player as usize] == team)
      .collect();
    if players.is_empty() {
      // a player no game has placed on a team is one of their own
      vec![team]
    } else {
      players
    }
  }

  /// Offer a value a player (0 for player 1) earned for a board. Only the player's best for the board is kept, so a
  /// running count can be submitted each time it goes up. On a team, it counts for the team: the best of what its
  /// players submitted. It's held until the game ends: see [`placements`](Self::placements).
  pub fn submit<T: LeaderboardValue>(&mut self, board: &Leaderboard<T>, player: u8, value: T) {
    let definition = board.definition();
    let Some(registered) = self.boards.iter().find(|b| b.key == definition.key) else {
      log::error!(
        target: "frontbox::leaderboards",
        "Ignoring a submission to `{}`, which wasn't added to the leaderboards",
        definition.key
      );
      return;
    };
    if registered.type_name != definition.type_name {
      log::error!(
        target: "frontbox::leaderboards",
        "Ignoring a {} submitted to `{}`, which holds {}",
        definition.type_name,
        definition.key,
        registered.type_name
      );
      return;
    }

    let value = value.to_raw();
    let held = self
      .submissions
      .iter_mut()
      .find(|s| s.key == definition.key && s.player == player);
    match held {
      Some(held) => {
        if registered.order(value, held.value).is_lt() {
          held.value = value;
        }
      }
      None => self.submissions.push(Submission {
        key: definition.key,
        player,
        value,
      }),
    }
  }

  /// The boards made in the game in progress: every team's best submissions ranked together against each board as it
  /// stands, in board order. A value has to beat an entry to rank above it. Each player in the result enters their
  /// initials once, with [`enter_initials`](Self::enter_initials).
  ///
  /// A player on their own is ranked against [`standings`](Self::standings), and a team of more than one against
  /// [`team_standings`](Self::team_standings), so the two never share a board. Who is on which team is known once the
  /// game ends (`GameEnding`); before that, each player is ranked on their own.
  ///
  /// Teams that tie on a board in the same game are ranked in team order here, but end up in the order their initials
  /// are entered.
  pub fn placements(&self) -> Vec<Placement> {
    let mut placements = Vec::new();
    for board in &self.boards {
      // each team's best
      let mut best: Vec<(u8, u64)> = Vec::new();
      for submission in self.submissions.iter().filter(|s| s.key == board.key) {
        let team = self.team_of(submission.player);
        match best.iter_mut().find(|(held, _)| *held == team) {
          Some((_, held)) => {
            if board.order(submission.value, *held).is_lt() {
              *held = submission.value;
            }
          }
          None => best.push((team, submission.value)),
        }
      }
      best.sort_by_key(|(team, _)| *team);

      for teams in [false, true] {
        let candidates: Vec<(u8, u64)> = best
          .iter()
          .copied()
          .filter(|(team, _)| (self.players_on(*team).len() > 1) == teams)
          .collect();
        for (rank, ranked) in self
          .ranked(board, teams, &candidates)
          .into_iter()
          .enumerate()
        {
          if let Some(team) = ranked.candidate {
            placements.push(Placement {
              board: board.clone(),
              team,
              players: self.players_on(team),
              rank,
              value: ranked.value,
            });
          }
        }
      }
    }
    placements
  }

  /// Take a player's initials for every board their team made this game. They go on the boards, and are saved, once
  /// each of the team's players has entered theirs: right away for a player on their own. An entry for a team has
  /// every teammate's initials, in player order. Returns what was put on the boards by this call, as in
  /// [`placements`](Self::placements). The rest of what the team submitted is dropped.
  pub fn enter_initials(&mut self, player: u8, initials: &str) -> Vec<Placement> {
    let team = self.team_of(player);
    let players = self.players_on(team);
    self.entered.insert(player, initials.to_string());
    if !players.iter().all(|p| self.entered.contains_key(p)) {
      return Vec::new();
    }
    let names: Vec<String> = players
      .iter()
      .filter_map(|p| self.entered.remove(p))
      .collect();

    let made: Vec<Placement> = self
      .placements()
      .into_iter()
      .filter(|p| p.team == team)
      .collect();
    let teams = self.teams.clone();
    self
      .submissions
      .retain(|s| teams.get(s.player as usize).copied().unwrap_or(s.player) != team);

    let at = Utc::now().trunc_subsecs(0);
    for placement in &made {
      let board = &placement.board;
      let boards = if placement.is_team() {
        &mut self.saved.team_boards
      } else {
        &mut self.saved.boards
      };
      let earned = boards.entry(board.key.to_string()).or_default();
      earned.entries.push(SavedEntry {
        name: SavedNames::of(&names),
        value: placement.value,
        at: Some(at),
      });
      // stable, so on a tie the older entry stays ahead
      earned.entries.sort_by(|a, b| board.order(a.value, b.value));
      earned.entries.truncate(board.capacity);
      log::info!(
        target: "frontbox::leaderboards",
        "{} is {} on {} with {}",
        join_names(&names),
        board.rank_title(placement.rank),
        board.label,
        board.format(placement.value)
      );
    }

    if !made.is_empty() {
      self.write();
    }
    made
  }

  /// The best `capacity` of a board's earned entries, its defaults, and `candidates` (team and value), among teams of
  /// more than one player (`teams`) or players on their own. Where values tie, earned entries stay ahead of defaults,
  /// and both ahead of candidates. The defaults are for players on their own only.
  fn ranked(
    &self,
    board: &LeaderboardDefinition,
    teams: bool,
    candidates: &[(u8, u64)],
  ) -> Vec<Ranked> {
    let boards = if teams {
      &self.saved.team_boards
    } else {
      &self.saved.boards
    };
    let earned = boards.get(board.key);
    let earned = earned
      .iter()
      .flat_map(|saved| &saved.entries)
      .map(|e| Ranked {
        names: e.name.to_vec(),
        value: e.value,
        at: e.at,
        candidate: None,
      });
    let defaults = board
      .defaults
      .iter()
      .filter(|_| !teams)
      .map(|(name, value)| Ranked {
        names: vec![name.to_string()],
        value: *value,
        at: None,
        candidate: None,
      });
    let candidates = candidates.iter().map(|(team, value)| Ranked {
      names: Vec::new(),
      value: *value,
      at: None,
      candidate: Some(*team),
    });

    let mut ranked: Vec<Ranked> = earned.chain(defaults).chain(candidates).collect();
    ranked.sort_by(|a, b| board.order(a.value, b.value));
    ranked.truncate(board.capacity);
    ranked
  }

  fn on_game_ending(&mut self, game: &GameEnding) {
    self.teams = game.scores.iter().map(|score| score.team).collect();
    if game.reason == GameEndReason::SlamTilted {
      log::info!(target: "frontbox::leaderboards", "Dropping this game's submissions after a slam tilt");
      self.submissions.clear();
      return;
    }

    let Some(board) = self.final_scores else {
      return;
    };
    for (player, score) in game.scores.iter().enumerate() {
      match self
        .submissions
        .iter_mut()
        .find(|s| s.key == board && s.player == player as u8)
      {
        Some(held) => held.value = held.value.max(score.score),
        None => self.submissions.push(Submission {
          key: board,
          player: player as u8,
          value: score.score,
        }),
      }
    }
  }

  /// This system's step of `GameEnding`: each player whose team made a board enters their initials, in player order
  fn on_entry_step(&mut self, game: &GameEnding, ctx: &SystemContext) {
    // in case the step comes before `RoutineStarted` is heard
    self.on_game_ending(game);

    let placements = self.placements();
    let mut players: Vec<u8> = placements
      .iter()
      .flat_map(|p| p.players.iter().copied())
      .collect();
    players.sort();
    players.dedup();
    if self.entry_switches.is_none() && !players.is_empty() {
      log::warn!(
        target: "frontbox::leaderboards",
        "Players made the leaderboards, but no buttons were given to enter initials with (`initials_entry`)"
      );
      players.clear();
    }
    self.entry_queue = players;
    self.start_next_entry(ctx);
  }

  /// Starts the next player's entry, or completes the `GameEnding` step when no one is left
  fn start_next_entry(&mut self, ctx: &SystemContext) {
    while !self.entry_queue.is_empty() {
      let player = self.entry_queue.remove(0);
      // ranked again, as the initials entered before this may have moved them
      let made: Vec<Placement> = self
        .placements()
        .into_iter()
        .filter(|p| p.players.contains(&player))
        .collect();
      if made.is_empty() {
        continue;
      }
      log::info!(
        target: "frontbox::leaderboards",
        "Player {} is entering initials for {} leaderboard(s)",
        player + 1,
        made.len()
      );
      self.entry = Some(InitialsInput::new(player, made));
      self.restart_timeout(ctx);
      self.publish_entry(ctx);
      return;
    }
    self.publish_entry(ctx);
    ctx.routines.complete_step::<GameEnding>();
  }

  /// Sets [`InitialsEntry`] to the initials being entered now. Called after anything that changes them.
  fn publish_entry(&self, ctx: &SystemContext) {
    ctx
      .states
      .set(InitialsEntry(self.entry.as_ref().map(InitialsInput::view)));
  }

  /// Puts the initials on the boards, and moves on to the next player
  fn complete_entry(&mut self, initials: String, ctx: &SystemContext) {
    let Some(entry) = self.entry.take() else {
      return;
    };
    ctx.timers.cancel(self.timeout_timer.take());
    ctx.timers.cancel(self.repeat_timer.take());
    self.enter_initials(entry.player(), &initials);
    ctx.emit(InitialsEntered {
      player: entry.player(),
      initials,
    });
    self.start_next_entry(ctx);
  }

  /// A press of one of the entry buttons
  fn on_entry_input(&mut self, input: EntryInput, ctx: &SystemContext) {
    let Some(entry) = &mut self.entry else {
      return;
    };
    ctx.timers.cancel(self.repeat_timer.take());
    let initials = match input {
      EntryInput::Previous => {
        entry.previous();
        play_sound(PREVIOUS_SND, ctx);
        None
      }
      EntryInput::Next => {
        entry.next();
        play_sound(NEXT_SND, ctx);
        None
      }
      EntryInput::Accept => {
        let going_back = entry.letters()[entry.cursor()] == Some(BACK);
        let initials = entry.accept();
        let sound = match (&initials, going_back) {
          (Some(_), _) => COMPLETE_SND,
          (None, true) => BACK_SND,
          (None, false) => ACCEPT_SND,
        };
        play_sound(sound, ctx);
        initials
      }
    };
    match initials {
      Some(initials) => self.complete_entry(initials, ctx),
      None => {
        if input != EntryInput::Accept {
          let repeat = Timer::Once(REPEAT_DELAY);
          self.repeat_timer = Some(ctx.timers.start(EntryRepeated { input }, repeat));
        }
        self.restart_timeout(ctx);
        self.publish_entry(ctx);
      }
    }
  }

  /// A button is still held: the letter changes again
  fn on_entry_repeated(&mut self, input: EntryInput, ctx: &SystemContext) {
    let Some(entry) = &mut self.entry else {
      return;
    };
    match input {
      EntryInput::Previous => {
        entry.previous();
        play_sound(PREVIOUS_SND, ctx);
      }
      EntryInput::Next => {
        entry.next();
        play_sound(NEXT_SND, ctx);
      }
      EntryInput::Accept => return,
    }
    let repeat = Timer::Once(REPEAT_INTERVAL);
    self.repeat_timer = Some(ctx.timers.start(EntryRepeated { input }, repeat));
    self.restart_timeout(ctx);
    self.publish_entry(ctx);
  }

  /// Counts the `INITIALS_ENTRY_TIMEOUT` operator config from now
  fn restart_timeout(&mut self, ctx: &SystemContext) {
    ctx.timers.cancel(self.timeout_timer.take());
    let timeout = ctx.config.get(&configs::INITIALS_ENTRY_TIMEOUT);
    if !timeout.is_zero() {
      self.timeout_timer = Some(ctx.timers.start(EntryTimedOut, Timer::Once(timeout)));
    }
  }

  fn on_switch(&mut self, switch: &Switch, closed: bool, ctx: &SystemContext) {
    if self.entry.is_none() {
      return;
    }
    let Some(switches) = &self.entry_switches else {
      return;
    };
    let input = if switches.previous.matches(switch) {
      EntryInput::Previous
    } else if switches.next.matches(switch) {
      EntryInput::Next
    } else if switches.accept.matches(switch) {
      EntryInput::Accept
    } else {
      return;
    };
    if closed {
      self.on_entry_input(input, ctx);
    } else {
      // let go: the letter stops changing by itself
      ctx.timers.cancel(self.repeat_timer.take());
    }
  }

  fn write(&self) {
    if let Err(e) = toml::save(&self.path, &self.saved) {
      log::error!(
        target: "frontbox::leaderboards",
        "Failed to save leaderboards to {}: {e}",
        self.path.display()
      );
    }
  }
}

impl System for LeaderboardsSystem {
  fn on_event(&mut self, event: &dyn Event, ctx: &SystemContext) {
    if event.is::<RoutineStarted<GameStarting>>() {
      // left over when the last game's initials were never entered
      self.submissions.clear();
      self.entered.clear();
      self.teams.clear();
    } else if let Some(started) = event.downcast_ref::<RoutineStarted<GameEnding>>() {
      self.on_game_ending(&started.routine);
    } else if let Some(SwitchClosed { switch }) = event.downcast_ref::<SwitchClosed>() {
      self.on_switch(switch, true, ctx);
    } else if let Some(SwitchOpened { switch }) = event.downcast_ref::<SwitchOpened>() {
      self.on_switch(switch, false, ctx);
    } else if let Some(repeated) = event.downcast_ref::<EntryRepeated>() {
      self.on_entry_repeated(repeated.input, ctx);
    } else if event.is::<EntryTimedOut>()
      && let Some(entry) = &self.entry
    {
      log::info!(
        target: "frontbox::leaderboards",
        "Player {} ran out of time entering initials",
        entry.player() + 1
      );
      self.complete_entry(entry.initials(), ctx);
    }
  }

  /// The system's step in `GameEnding`, which is held until every player who made a board has entered initials
  fn on_routine(&mut self, routine: &dyn Event, ctx: &SystemContext) {
    if let Some(game) = routine.downcast_ref::<GameEnding>() {
      self.on_entry_step(game, ctx);
    }
  }

  fn description() -> Option<&'static str> {
    Some("Keeps the high scores and other leaderboards, saved to a file")
  }
}

/// One rank of a board as it stands, from [`LeaderboardsSystem::standings`]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
  /// Counting from 0 for the best. See [`LeaderboardDefinition::rank_title`].
  pub rank: usize,
  /// The initials of who holds it: one player's, or each teammate's on a team board, in player order
  pub names: Vec<String>,
  /// The raw value. Show it with [`LeaderboardDefinition::format`].
  pub value: u64,
  /// When the initials were entered. `None` for one of the board's defaults.
  pub at: Option<DateTime<Utc>>,
}

impl Standing {
  /// The initials as they're shown: "TMS", or "TMS & JKL" for a team
  pub fn name(&self) -> String {
    join_names(&self.names)
  }
}

/// One rank of a board as it stands, with its value as the board's type. From [`LeaderboardsSystem::entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaderboardEntry<T> {
  /// Counting from 0 for the best
  pub rank: usize,
  /// The initials of who holds it: one player's, or each teammate's on a team board, in player order
  pub names: Vec<String>,
  pub value: T,
  /// When the initials were entered. `None` for one of the board's defaults.
  pub at: Option<DateTime<Utc>>,
}

impl<T> LeaderboardEntry<T> {
  /// The initials as they're shown: "TMS", or "TMS & JKL" for a team
  pub fn name(&self) -> String {
    join_names(&self.names)
  }
}

/// A rank a team earned in the game in progress, waiting for its players' initials. A player on their own is a team
/// of one.
#[derive(Debug, Clone)]
pub struct Placement {
  pub board: LeaderboardDefinition,
  /// The team that earned it
  pub team: u8,
  /// The players on the team (0 for player 1), who each enter their initials
  pub players: Vec<u8>,
  /// Counting from 0 for the best. See [`LeaderboardDefinition::rank_title`].
  pub rank: usize,
  /// The raw value. Show it with [`LeaderboardDefinition::format`].
  pub value: u64,
}

impl Placement {
  /// Whether more than one player earned it together, so it goes on the board kept for teams
  /// ([`LeaderboardsSystem::team_standings`])
  pub fn is_team(&self) -> bool {
    self.players.len() > 1
  }

  /// What the place is called: "Grand Champion", or "Team Grand Champion" on the board kept for teams
  pub fn title(&self) -> String {
    let title = self.board.place_title(self.rank);
    if self.is_team() {
      format!("{TEAM_TITLE_PREFIX}{title}")
    } else {
      title
    }
  }
}

/// What a place on a board kept for teams is called, ahead of what it's called for a player on their own
pub const TEAM_TITLE_PREFIX: &str = "Team ";

/// How the initials of an entry are shown
fn join_names(names: &[String]) -> String {
  names.join(" & ")
}

/// Plays `name` from the app's resources. A game's file at the same path replaces the one frontbox comes with.
fn play_sound(name: &str, ctx: &SystemContext) {
  #[cfg(feature = "sound")]
  ctx.play_sound(name);
  #[cfg(not(feature = "sound"))]
  let _ = (name, ctx);
}

/// The buttons initials are entered with
struct EntrySwitches {
  previous: SwitchQ,
  next: SwitchQ,
  accept: SwitchQ,
}

/// What a press of an entry button does
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
enum EntryInput {
  Previous,
  Next,
  Accept,
}

/// A button that changes the letter has been held long enough to change it again
#[derive(serde::Serialize, Event)]
struct EntryRepeated {
  input: EntryInput,
}

/// The player hasn't pressed a button for the `INITIALS_ENTRY_TIMEOUT` operator config
#[derive(serde::Serialize, Event)]
struct EntryTimedOut;

/// A player's best value for a board in the game in progress
struct Submission {
  key: &'static str,
  player: u8,
  value: u64,
}

/// An entry while a board is being ranked
struct Ranked {
  names: Vec<String>,
  value: u64,
  at: Option<DateTime<Utc>>,
  /// The team whose submission this is, when it isn't on the board yet
  candidate: Option<u8>,
}

/// The file: what players have earned, by board key. Boards the app no longer lists are kept.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SavedLeaderboards {
  /// What players on their own have earned
  boards: BTreeMap<String, SavedBoard>,
  /// What teams of more than one player have earned, kept apart
  #[serde(skip_serializing_if = "BTreeMap::is_empty")]
  team_boards: BTreeMap<String, SavedBoard>,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SavedBoard {
  /// Best first, and no more than the board keeps
  entries: Vec<SavedEntry>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct SavedEntry {
  name: SavedNames,
  value: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  at: Option<DateTime<Utc>>,
}

/// Whose entry it is: a player's initials (`name = "TMS"`), or each teammate's (`name = ["TMS", "JKL"]`)
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum SavedNames {
  Player(String),
  Team(Vec<String>),
}

impl SavedNames {
  fn of(names: &[String]) -> Self {
    match names {
      [name] => Self::Player(name.clone()),
      names => Self::Team(names.to_vec()),
    }
  }

  fn to_vec(&self) -> Vec<String> {
    match self {
      Self::Player(name) => vec![name.clone()],
      Self::Team(names) => names.clone(),
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::LazyLock;

  use super::*;
  use crate::INITIALS_LENGTH;

  static SCORES: LazyLock<Leaderboard<u64>> = LazyLock::new(|| {
    Leaderboard::highest("High Scores", 3)
      .key("scores")
      .rank_titles(["Grand Champion"])
      .defaults([("AAA", 300), ("BBB", 200), ("CCC", 100)])
  });

  static LOOPS: LazyLock<Leaderboard<u32>> =
    LazyLock::new(|| Leaderboard::highest("Loop Champion", 1).key("loops"));

  static FASTEST: LazyLock<Leaderboard<Duration>> = LazyLock::new(|| {
    Leaderboard::lowest("Fastest", 1)
      .key("fastest")
      .defaults([("AAA", Duration::from_secs(60))])
  });

  /// A path in a fresh, empty directory per test
  fn test_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
      "frontbox-leaderboards-{}-{name}",
      std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("leaderboards.toml")
  }

  fn system(path: &Path) -> LeaderboardsSystem {
    LeaderboardsSystem::new(path)
      .final_scores(&SCORES)
      .board(&LOOPS)
      .board(&FASTEST)
  }

  fn names(boards: &LeaderboardsSystem, board: &LeaderboardDefinition) -> Vec<String> {
    let standings = boards.standings(board);
    standings.into_iter().map(|s| s.name()).collect()
  }

  /// (board key, team, rank)
  fn placed(placements: &[Placement]) -> Vec<(&'static str, u8, usize)> {
    let placed = placements.iter().map(|p| (p.board.key, p.team, p.rank));
    placed.collect()
  }

  #[test]
  fn a_new_board_shows_its_defaults() {
    let boards = system(&test_path("defaults"));

    assert_eq!(names(&boards, SCORES.definition()), ["AAA", "BBB", "CCC"]);
    assert!(boards.standings(LOOPS.definition()).is_empty());
  }

  #[test]
  fn only_a_players_best_submission_is_kept() {
    let mut boards = system(&test_path("best"));
    boards.submit(&LOOPS, 0, 4);
    boards.submit(&LOOPS, 0, 9);
    boards.submit(&LOOPS, 0, 6);
    boards.submit(&FASTEST, 0, Duration::from_secs(50));
    boards.submit(&FASTEST, 0, Duration::from_secs(40));
    boards.submit(&FASTEST, 0, Duration::from_secs(45));

    let placements = boards.placements();
    assert_eq!(placed(&placements), [("loops", 0, 0), ("fastest", 0, 0)]);
    assert_eq!(placements[0].value, 9);
    assert_eq!(placements[1].value, 40_000);
  }

  #[test]
  fn players_are_ranked_together() {
    let mut boards = system(&test_path("together"));
    // both beat CCC, but the board only has room for one more below AAA and BBB
    boards.submit(&SCORES, 0, 150);
    boards.submit(&SCORES, 1, 180);
    boards.submit(&LOOPS, 0, 3);
    boards.submit(&LOOPS, 1, 5);

    assert_eq!(
      placed(&boards.placements()),
      [("scores", 1, 2), ("loops", 1, 0)]
    );
  }

  #[test]
  fn a_value_has_to_beat_an_entry_to_rank_above_it() {
    let mut boards = system(&test_path("ties"));
    boards.submit(&SCORES, 0, 100);
    boards.submit(&FASTEST, 0, Duration::from_secs(60));
    assert!(boards.placements().is_empty());

    boards.submit(&SCORES, 0, 300);
    assert_eq!(placed(&boards.placements()), [("scores", 0, 1)]);
  }

  #[test]
  fn initials_go_on_every_board_the_player_made_and_are_saved() {
    let path = test_path("initials");
    let mut boards = system(&path);
    boards.submit(&SCORES, 0, 500);
    boards.submit(&LOOPS, 0, 7);
    boards.submit(&LOOPS, 1, 2);

    let made = boards.enter_initials(0, "TMS");
    assert_eq!(placed(&made), [("scores", 0, 0), ("loops", 0, 0)]);
    assert!(boards.enter_initials(1, "XXX").is_empty());
    assert!(boards.placements().is_empty());

    let loaded = system(&path);
    assert_eq!(names(&loaded, SCORES.definition()), ["TMS", "AAA", "BBB"]);
    let loops = loaded.entries(&LOOPS);
    assert_eq!((loops[0].name().as_str(), loops[0].value), ("TMS", 7));
    assert!(loops[0].at.is_some());
    assert!(loaded.standings(SCORES.definition())[1].at.is_none());
  }

  #[test]
  fn an_older_entry_stays_ahead_on_a_tie() {
    let path = test_path("older");
    let mut boards = system(&path);
    boards.submit(&SCORES, 0, 250);
    assert_eq!(placed(&boards.enter_initials(0, "OLD")), [("scores", 0, 1)]);

    boards.submit(&SCORES, 0, 250);
    assert_eq!(placed(&boards.enter_initials(0, "NEW")), [("scores", 0, 2)]);
    assert_eq!(names(&boards, SCORES.definition()), ["AAA", "OLD", "NEW"]);
  }

  #[test]
  fn final_scores_are_submitted_when_the_game_ends() {
    let context = TestContext::default();
    let mut boards = system(&test_path("final"));
    let ending = |reason| RoutineStarted {
      routine: GameEnding {
        scores: vec![
          crate::PlayerScore { team: 0, score: 50 },
          crate::PlayerScore {
            team: 1,
            score: 400,
          },
        ],
        reason,
      },
    };

    boards.on_event(&ending(GameEndReason::Completed), &context.sys_ctx());
    assert_eq!(placed(&boards.placements()), [("scores", 1, 0)]);

    // never entered: gone by the next game
    let starting = RoutineStarted {
      routine: GameStarting,
    };
    boards.on_event(&starting, &context.sys_ctx());
    assert!(boards.placements().is_empty());

    boards.submit(&LOOPS, 0, 3);
    boards.on_event(&ending(GameEndReason::SlamTilted), &context.sys_ctx());
    assert!(boards.placements().is_empty());
  }

  #[test]
  fn a_submission_to_a_board_that_wasnt_added_is_ignored() {
    let mut boards = LeaderboardsSystem::new(test_path("unknown")).board(&SCORES);
    boards.submit(&LOOPS, 0, 3);
    assert!(boards.placements().is_empty());
  }

  fn with_entry(path: &Path) -> LeaderboardsSystem {
    system(path).initials_entry(
      SwitchQ::name("left"),
      SwitchQ::name("right"),
      SwitchQ::name("start"),
    )
  }

  fn ending(scores: Vec<u64>, reason: GameEndReason) -> GameEnding {
    GameEnding {
      scores: scores
        .into_iter()
        .enumerate()
        .map(|(player, score)| crate::PlayerScore {
          team: player as u8,
          score,
        })
        .collect(),
      reason,
    }
  }

  #[test]
  fn each_player_who_made_a_board_enters_initials_in_turn() {
    let mut context = TestContext::default();
    let mut boards = with_entry(&test_path("entry"));
    let game = ending(vec![50, 400, 250], GameEndReason::Completed);
    boards.on_routine(&game, &context.sys_ctx());

    // player 1 made nothing, so player 2 goes first
    let entry = boards.entry.as_ref().unwrap();
    assert_eq!(entry.player(), 1);
    assert_eq!(placed(entry.placements()), [("scores", 1, 0)]);

    boards.on_entry_input(EntryInput::Next, &context.sys_ctx());
    for _ in 0..INITIALS_LENGTH {
      boards.on_entry_input(EntryInput::Accept, &context.sys_ctx());
    }
    assert_eq!(boards.entry.as_ref().unwrap().player(), 2);
    assert!(!context.routine_step_completed::<GameEnding>());

    // player 3 walks away, and gets what was showing
    boards.on_event(&EntryTimedOut, &context.sys_ctx());
    assert!(boards.entry.as_ref().is_none());
    assert!(context.routine_step_completed::<GameEnding>());
    assert_eq!(names(&boards, SCORES.definition()), ["BBB", "AAA", "A"]);
  }

  #[test]
  fn the_initials_being_entered_are_published_until_the_last_are_in() {
    // a state is set by a system that's been spawned, which this stands in for
    struct Owner;
    impl System for Owner {}

    let mut context = TestContext::default();
    let owner = context.insert_system(Owner);
    let ctx = || context.svc_ctx().for_system(owner);
    let mut boards = with_entry(&test_path("entry_published"));
    let game = ending(vec![50, 400, 250], GameEndReason::Completed);
    boards.on_routine(&game, &ctx());
    boards.on_entry_input(EntryInput::Next, &ctx());
    context.apply_states();
    let shown = context.sys_ctx().states.get::<InitialsEntry>().0.unwrap();
    assert_eq!(shown.player, 1);
    assert_eq!(shown.letters, [Some('B'), None, None]);
    assert_eq!(shown.cursor, 0);

    // players 2 and 3 both walk away
    let ctx = context.svc_ctx().for_system(owner);
    boards.on_event(&EntryTimedOut, &ctx);
    boards.on_event(&EntryTimedOut, &ctx);
    drop(ctx);
    context.apply_states();
    assert_eq!(context.sys_ctx().states.get::<InitialsEntry>().0, None);
  }

  /// A game where the players were on these teams, by player, each with their team's score
  fn team_ending(teams: &[u8], team_scores: &[u64]) -> GameEnding {
    GameEnding {
      scores: teams
        .iter()
        .map(|team| crate::PlayerScore {
          team: *team,
          score: team_scores[*team as usize],
        })
        .collect(),
      reason: GameEndReason::Completed,
    }
  }

  #[test]
  fn a_team_goes_on_its_own_board_with_every_teammates_initials() {
    let context = TestContext::default();
    let path = test_path("team");
    let mut boards = system(&path);
    // players 1 and 3 against 2 and 4
    let game = RoutineStarted {
      routine: team_ending(&[0, 1, 0, 1], &[500, 50]),
    };
    boards.on_event(&game, &context.sys_ctx());

    // both teams place, as the board for teams starts empty
    let placements = boards.placements();
    assert_eq!(placed(&placements), [("scores", 0, 0), ("scores", 1, 1)]);
    assert_eq!(placements[0].players, [0, 2]);
    assert_eq!(placements[0].title(), "Team Grand Champion");

    // nothing is on the board until both have entered theirs
    assert!(boards.enter_initials(2, "JKL").is_empty());
    assert!(boards.team_standings(SCORES.definition()).is_empty());
    assert_eq!(placed(&boards.enter_initials(0, "TMS")), [("scores", 0, 0)]);

    let loaded = system(&path);
    let team = loaded.team_standings(SCORES.definition());
    assert_eq!(team.len(), 1);
    assert_eq!(team[0].names, ["TMS", "JKL"]);
    assert_eq!(team[0].name(), "TMS & JKL");
    // and never on the one for players on their own
    assert_eq!(names(&loaded, SCORES.definition()), ["AAA", "BBB", "CCC"]);
  }

  #[test]
  fn a_team_board_has_none_of_the_defaults_to_beat() {
    let context = TestContext::default();
    let mut boards = system(&test_path("team-defaults"));
    // 50 beats none of the defaults, which are for players on their own
    let game = RoutineStarted {
      routine: team_ending(&[0, 0], &[50]),
    };
    boards.on_event(&game, &context.sys_ctx());
    assert_eq!(placed(&boards.placements()), [("scores", 0, 0)]);
  }

  #[test]
  fn a_teams_value_is_the_best_any_of_its_players_submitted() {
    let context = TestContext::default();
    let mut boards = system(&test_path("team-best"));
    boards.submit(&LOOPS, 0, 3);
    boards.submit(&LOOPS, 1, 8);
    let game = RoutineStarted {
      routine: team_ending(&[0, 0], &[0]),
    };
    boards.on_event(&game, &context.sys_ctx());

    let loops: Vec<_> = boards
      .placements()
      .into_iter()
      .filter(|p| p.board.key == "loops")
      .collect();
    assert_eq!(loops.len(), 1);
    assert_eq!((loops[0].value, loops[0].is_team()), (8, true));
  }

  #[test]
  fn a_player_alone_on_a_team_goes_on_the_board_for_players() {
    let context = TestContext::default();
    let mut boards = system(&test_path("team-of-one"));
    // three players dealt into two teams: player 2 is alone on theirs
    let game = RoutineStarted {
      routine: team_ending(&[0, 1, 0], &[500, 400]),
    };
    boards.on_event(&game, &context.sys_ctx());

    let placements = boards.placements();
    assert_eq!(placed(&placements), [("scores", 1, 0), ("scores", 0, 0)]);
    assert!(!placements[0].is_team());
    assert!(placements[1].is_team());
  }

  #[test]
  fn every_teammate_enters_initials_before_the_step_completes() {
    let mut context = TestContext::default();
    let mut boards = with_entry(&test_path("team-entry"));
    let game = team_ending(&[0, 0], &[400]);
    boards.on_routine(&game, &context.sys_ctx());

    assert_eq!(boards.entry.as_ref().unwrap().player(), 0);
    boards.on_event(&EntryTimedOut, &context.sys_ctx());
    assert_eq!(boards.entry.as_ref().unwrap().player(), 1);
    assert!(!context.routine_step_completed::<GameEnding>());
    boards.on_entry_input(EntryInput::Next, &context.sys_ctx());
    boards.on_event(&EntryTimedOut, &context.sys_ctx());

    assert!(boards.entry.as_ref().is_none());
    assert!(context.routine_step_completed::<GameEnding>());
    let team = boards.team_standings(SCORES.definition());
    assert_eq!(team[0].name(), "A & B");
  }

  #[test]
  fn a_held_button_keeps_changing_the_letter() {
    let context = TestContext::default();
    let mut boards = with_entry(&test_path("held"));
    let game = ending(vec![400], GameEndReason::Completed);
    boards.on_routine(&game, &context.sys_ctx());

    boards.on_entry_input(EntryInput::Next, &context.sys_ctx());
    let repeated = EntryRepeated {
      input: EntryInput::Next,
    };
    boards.on_event(&repeated, &context.sys_ctx());
    boards.on_event(&repeated, &context.sys_ctx());
    assert_eq!(boards.entry.as_ref().unwrap().letters()[0], Some('D'));
  }

  #[test]
  fn the_step_completes_at_once_with_no_initials_to_enter() {
    let mut context = TestContext::default();

    // no one made a board
    let mut boards = with_entry(&test_path("none"));
    let game = ending(vec![50], GameEndReason::Completed);
    boards.on_routine(&game, &context.sys_ctx());
    assert!(boards.entry.as_ref().is_none());
    assert!(context.routine_step_completed::<GameEnding>());

    // a slam tilt drops what was made
    let game = ending(vec![400], GameEndReason::SlamTilted);
    boards.on_routine(&game, &context.sys_ctx());
    assert!(boards.entry.as_ref().is_none());
    assert!(context.routine_step_completed::<GameEnding>());

    // no buttons to enter them with
    let mut boards = system(&test_path("no-buttons"));
    let game = ending(vec![400], GameEndReason::Completed);
    boards.on_routine(&game, &context.sys_ctx());
    assert!(boards.entry.as_ref().is_none());
    assert!(context.routine_step_completed::<GameEnding>());
  }
}
