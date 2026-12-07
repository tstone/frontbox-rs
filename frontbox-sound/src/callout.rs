use std::collections::VecDeque;
use std::time::Instant;

use frontbox_core::prelude::*;
use frontbox_scene::{Completes, PlayableScene};

/// A line to say. A plain key is a request with no priority, lead-in or limit on its wait.
///
/// ```rust
/// # use frontbox_core::prelude::*;
/// # use frontbox_sound::*;
/// # fn example(ctx: &SystemContext) {
/// ctx.play_callout("nice_shot");
/// ctx.play_callout(CalloutRequest::new("multiball").priority(1).lead_in("chime"));
/// ctx.play_callout(CalloutRequest::new("nice_shot").max_wait(Duration::from_secs(2)));
/// ctx.play_callout(CalloutRequest::new("four").then("of").then("six"));
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct CalloutRequest {
  key: &'static str,
  /// Which request it is, given by [`SoundSystem`](crate::SoundSystem) as it's asked for
  pub(crate) line: u64,
  /// Played to say the line, in place of `key`'s sound
  pub(crate) scene: Option<PlayableScene<Completes>>,
  /// Said straight after `key`, in order, as part of the same line
  then: Vec<&'static str>,
  priority: u8,
  lead_in: Option<&'static str>,
  max_wait: Option<Duration>,
}

impl CalloutRequest {
  pub fn new(key: &'static str) -> Self {
    Self {
      key,
      line: 0,
      scene: None,
      then: Vec::new(),
      priority: 0,
      lead_in: None,
      max_wait: None,
    }
  }

  /// Say another sound straight after, as part of the line, to build one from words such as "four", "of", "six". The
  /// line is still known by its first key.
  pub fn then(mut self, key: &'static str) -> Self {
    self.then.push(key);
    self
  }

  /// Queuing this replaces any waiting lines of a lower priority. The line already playing always plays out.
  pub fn priority(mut self, priority: u8) -> Self {
    self.priority = priority;
    self
  }

  /// A sound played right before the line, as part of it. It's skipped when the line follows straight on from one with
  /// the same lead-in, so a run of lines is introduced once.
  pub fn lead_in(mut self, key: &'static str) -> Self {
    self.lead_in = Some(key);
    self
  }

  /// Say the line by playing `scene` rather than `key`'s sound, for a line that's seen as well as heard. Its sound
  /// layers marked `callout` are the voice, so the scene can follow it, such as with an envelope on its sound layer.
  /// It starts once the lead-in has played, and the line is over when it completes, or is stopped. The line is still
  /// known by `key`.
  pub fn scene(mut self, scene: PlayableScene<Completes>) -> Self {
    self.scene = Some(scene);
    self
  }

  /// Give up on the line if it's waited this long, for one that's only worth saying around the time it happened
  pub fn max_wait(mut self, max_wait: Duration) -> Self {
    self.max_wait = Some(max_wait);
    self
  }

  pub(crate) fn key(&self) -> &'static str {
    self.key
  }

  pub(crate) fn then_keys(&self) -> &[&'static str] {
    &self.then
  }

  pub(crate) fn lead_in_key(&self) -> Option<&'static str> {
    self.lead_in
  }
}

impl From<&'static str> for CalloutRequest {
  fn from(key: &'static str) -> Self {
    Self::new(key)
  }
}

/// The lines waiting for the one playing to end, in the order they'll be said. Higher priorities go first, and priorities
/// tie by who asked first.
#[derive(Default)]
pub(crate) struct CalloutQueue {
  waiting: VecDeque<Waiting>,
}

impl CalloutQueue {
  /// Add a line, replacing any of a lower priority. Returns the lines replaced.
  pub fn push(&mut self, request: CalloutRequest, now: Instant) -> Vec<CalloutRequest> {
    let replaced = self.remove(|line| line.request.priority < request.priority);
    // what's left is at least this priority, so the back is this line's place
    self.waiting.push_back(Waiting {
      request,
      queued_at: now,
    });
    replaced
  }

  pub fn pop(&mut self) -> Option<CalloutRequest> {
    self.waiting.pop_front().map(|line| line.request)
  }

  /// Remove the lines that have waited too long. Returns them.
  pub fn take_stale(&mut self, now: Instant) -> Vec<CalloutRequest> {
    self.remove(|line| {
      line
        .request
        .max_wait
        .is_some_and(|max_wait| now.duration_since(line.queued_at) >= max_wait)
    })
  }

  fn remove(&mut self, matches: impl Fn(&Waiting) -> bool) -> Vec<CalloutRequest> {
    let (removed, kept): (VecDeque<_>, VecDeque<_>) =
      self.waiting.drain(..).partition(|line| matches(line));
    self.waiting = kept;
    removed.into_iter().map(|line| line.request).collect()
  }
}

struct Waiting {
  request: CalloutRequest,
  queued_at: Instant,
}

#[cfg(test)]
mod tests {
  use super::*;

  fn order(queue: &mut CalloutQueue) -> Vec<&'static str> {
    keys(std::iter::from_fn(|| queue.pop()).collect())
  }

  fn keys(requests: Vec<CalloutRequest>) -> Vec<&'static str> {
    requests.iter().map(|request| request.key()).collect()
  }

  #[test]
  fn lines_are_said_in_the_order_they_were_asked_for() {
    let mut queue = CalloutQueue::default();
    let now = Instant::now();
    queue.push("first".into(), now);
    queue.push("second".into(), now);
    queue.push("third".into(), now);

    assert_eq!(order(&mut queue), vec!["first", "second", "third"]);
  }

  #[test]
  fn a_higher_priority_replaces_lower_ones_waiting() {
    let mut queue = CalloutQueue::default();
    let now = Instant::now();
    queue.push("hit".into(), now);
    queue.push("hit again".into(), now);

    let replaced = queue.push(CalloutRequest::new("mode start").priority(1), now);

    assert_eq!(keys(replaced), vec!["hit", "hit again"]);
    assert_eq!(order(&mut queue), vec!["mode start"]);
  }

  #[test]
  fn a_lower_priority_waits_behind_a_higher_one_and_replaces_nothing() {
    let mut queue = CalloutQueue::default();
    let now = Instant::now();
    queue.push(CalloutRequest::new("mode start").priority(1), now);

    let replaced = queue.push("hit".into(), now);

    assert!(replaced.is_empty());
    assert_eq!(order(&mut queue), vec!["mode start", "hit"]);
  }

  #[test]
  fn the_same_priority_replaces_nothing() {
    let mut queue = CalloutQueue::default();
    let now = Instant::now();
    queue.push(CalloutRequest::new("one").priority(1), now);
    queue.push(CalloutRequest::new("two").priority(1), now);

    assert_eq!(order(&mut queue), vec!["one", "two"]);
  }

  #[test]
  fn only_lines_past_their_wait_go_stale() {
    let mut queue = CalloutQueue::default();
    let now = Instant::now();
    let limit = Duration::from_secs(2);
    queue.push(CalloutRequest::new("hit").max_wait(limit), now);
    queue.push("patient".into(), now);

    assert!(queue.take_stale(now + Duration::from_secs(1)).is_empty());
    assert_eq!(keys(queue.take_stale(now + limit)), vec!["hit"]);
    assert_eq!(order(&mut queue), vec!["patient"]);
  }
}
