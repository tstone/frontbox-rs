/// Who is playing the game in progress: its players, the teams they're on, and who is up. Kept by the game manager,
/// and read with `GameManager::session`.
///
/// Every player is on a team, and a score belongs to a team: a player's score is their team's, which `ScoreSystem`
/// keeps. In a game where everyone plays for themselves, each player is the only one on their team. Players and teams
/// are numbered from 0, in the order they were added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameSession {
  max_players: u8,
  current_player: u8,
  players: Vec<Player>,
  team_count: u8,
  /// How many teams the players are dealt into. `None` puts each on a team of their own.
  teams: Option<u8>,
}

impl GameSession {
  /// A game nobody has joined yet, which takes up to `max_players`. With `teams`, the players are dealt into that
  /// many teams in the order they join: with 2, players 1 and 3 play against 2 and 4. With `None`, everyone plays for
  /// themselves.
  pub fn new(max_players: u8, teams: Option<u8>) -> Self {
    Self {
      max_players,
      current_player: 0,
      players: Vec::new(),
      team_count: 0,
      teams: teams.map(|teams| teams.max(1)),
    }
  }

  /// The players, in the order they joined
  pub fn players(&self) -> &[Player] {
    &self.players
  }

  pub fn player(&self, player_index: u8) -> Option<&Player> {
    self.players.get(player_index as usize)
  }

  pub fn player_count(&self) -> u8 {
    self.players.len() as u8
  }

  pub fn team_count(&self) -> u8 {
    self.team_count
  }

  pub fn max_players(&self) -> u8 {
    self.max_players
  }

  /// The player who is up. 0 before anyone has joined.
  pub fn current_player(&self) -> u8 {
    self.current_player
  }

  /// The team of the player who is up. `None` before anyone has joined.
  pub fn current_team(&self) -> Option<u8> {
    Some(self.player(self.current_player)?.team)
  }

  /// How many turns the player who is up has completed, so 0 during their first
  pub fn current_player_turn(&self) -> u8 {
    self
      .player(self.current_player)
      .map_or(0, |player| player.turn)
  }

  /// The players on a team, in player order
  pub fn players_on_team(&self, team_index: u8) -> Vec<u8> {
    (0..self.player_count())
      .filter(|player| self.players[*player as usize].team == team_index)
      .collect()
  }

  /// Extra balls the player has and hasn't used
  pub fn extra_balls(&self, player_index: u8) -> u8 {
    self
      .player(player_index)
      .map_or(0, |player| player.extra_balls)
  }

  /// Extra balls the player has been granted this game, used or not
  pub fn extra_balls_granted(&self, player_index: u8) -> u8 {
    self
      .player(player_index)
      .map_or(0, |player| player.extra_balls_granted)
  }

  /// Adds a player, on the next team in turn. Returns the player's index.
  pub(crate) fn add_player(&mut self) -> u8 {
    let player = self.player_count();
    let team = match self.teams {
      Some(teams) => player % teams,
      None => player,
    };
    self.team_count = self.team_count.max(team + 1);
    self.players.push(Player {
      team,
      turn: 0,
      extra_balls: 0,
      extra_balls_granted: 0,
    });
    self.player_count() - 1
  }

  /// The next player is up, or the first after the last
  pub(crate) fn advance_turn(&mut self) {
    let next_player = self.current_player + 1;
    self.current_player = if next_player >= self.player_count() {
      0
    } else {
      next_player
    };
  }

  pub(crate) fn increment_current_player_turn(&mut self) {
    if let Some(player) = self.players.get_mut(self.current_player as usize) {
      player.turn += 1;
    }
  }

  pub(crate) fn grant_extra_ball(&mut self, player_index: u8) {
    if let Some(player) = self.players.get_mut(player_index as usize) {
      player.extra_balls = player.extra_balls.saturating_add(1);
      player.extra_balls_granted = player.extra_balls_granted.saturating_add(1);
    }
  }

  /// Uses one of the player's extra balls. False if they have none.
  pub(crate) fn use_extra_ball(&mut self, player_index: u8) -> bool {
    match self.players.get_mut(player_index as usize) {
      Some(player) if player.extra_balls > 0 => {
        player.extra_balls -= 1;
        true
      }
      _ => false,
    }
  }
}

/// One player in a [`GameSession`]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
  /// The index of the team they're on
  pub team: u8,
  /// How many turns they've completed, so 0 during their first. An extra ball isn't another turn.
  pub turn: u8,
  /// Extra balls they have and haven't used
  pub extra_balls: u8,
  /// Extra balls they've been granted this game, used or not
  pub extra_balls_granted: u8,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn session(players: u8) -> GameSession {
    let mut session = GameSession::new(4, None);
    (0..players).for_each(|_| {
      session.add_player();
    });
    session
  }

  #[test]
  fn each_player_added_is_on_a_team_of_their_own() {
    let session = session(3);
    assert_eq!(session.player_count(), 3);
    assert_eq!(session.team_count(), 3);
    assert_eq!(session.player(2).unwrap().team, 2);
    assert_eq!(session.players_on_team(1), vec![1]);
  }

  #[test]
  fn players_are_dealt_into_teams_in_the_order_they_join() {
    let mut session = GameSession::new(4, Some(2));
    (0..4).for_each(|_| {
      session.add_player();
    });
    assert_eq!(session.team_count(), 2);
    assert_eq!(session.players_on_team(0), vec![0, 2]);
    assert_eq!(session.players_on_team(1), vec![1, 3]);
  }

  #[test]
  fn a_team_exists_once_it_has_a_player() {
    let mut session = GameSession::new(4, Some(2));
    session.add_player();
    assert_eq!(session.team_count(), 1);
  }

  #[test]
  fn the_turn_goes_around_the_players_and_back_to_the_first() {
    let mut session = session(2);
    session.increment_current_player_turn();
    session.advance_turn();
    assert_eq!(
      (session.current_player(), session.current_player_turn()),
      (1, 0)
    );
    session.increment_current_player_turn();
    session.advance_turn();
    assert_eq!(
      (session.current_player(), session.current_player_turn()),
      (0, 1)
    );
  }

  #[test]
  fn an_extra_ball_is_used_once_and_still_counts_as_granted() {
    let mut session = session(1);
    session.grant_extra_ball(0);
    assert!(session.use_extra_ball(0));
    assert!(!session.use_extra_ball(0));
    assert_eq!(session.extra_balls(0), 0);
    assert_eq!(session.extra_balls_granted(0), 1);
  }

  #[test]
  fn a_session_nobody_has_joined_reads_as_empty() {
    let session = session(0);
    assert_eq!(session.current_player(), 0);
    assert_eq!(session.current_player_turn(), 0);
    assert_eq!(session.current_team(), None);
  }
}
