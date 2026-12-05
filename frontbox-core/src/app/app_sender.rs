//! The run loop's queue, and what each message on it says about where it came from: the work being handled when it was
//! queued, and the system that queued it. Tracers follow these to show what caused what.

use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::mpsc;
use tokio::sync::mpsc::error::SendError;

use crate::app::app_message::AppMessage;

/// Queues messages for the run loop. A message sent straight through it has no cause, as from the machine or the
/// ctrl-c handler. Systems send through their context instead, which attributes what they send.
#[derive(Clone)]
pub struct AppSender(mpsc::UnboundedSender<QueuedMessage>);

impl AppSender {
  /// A new queue, and the receiver the run loop reads it from
  pub(crate) fn channel() -> (Self, mpsc::UnboundedReceiver<QueuedMessage>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (Self(tx), rx)
  }

  /// Queue a message with no cause
  pub(crate) fn send(&self, message: AppMessage) -> Result<(), SendError<AppMessage>> {
    self.send_attributed(message, Attribution::default())
  }

  pub(crate) fn send_attributed(
    &self,
    message: AppMessage,
    attribution: Attribution,
  ) -> Result<(), SendError<AppMessage>> {
    self
      .0
      .send(QueuedMessage {
        id: next_work_id(),
        cause: attribution.cause,
        by: attribution.by,
        message,
      })
      .map_err(|SendError(queued)| SendError(queued.message))
  }

  /// A sender attributing what it sends to `work`, with no system responsible: what the run loop sends itself while
  /// handling that work. `None` outside of any work, as at boot.
  pub(crate) fn during(&self, work: Option<u64>) -> AttributedSender<'_> {
    AttributedSender {
      sender: self,
      attribution: Attribution {
        cause: work,
        by: None,
      },
    }
  }
}

/// A message on the run loop's queue, with where it came from
pub(crate) struct QueuedMessage {
  /// Unique among all the work the run loop handles. See [`next_work_id`].
  pub id: u64,
  /// The work being handled when it was queued, or `None` for one from outside the run loop
  pub cause: Option<u64>,
  /// The system whose handler queued it, or `None` for one the run loop queued itself
  pub by: Option<u64>,
  pub message: AppMessage,
}

/// Where a message or a trace came from: the work being handled, and the system acting
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Attribution {
  /// The id of the work being handled, or `None` outside the run loop
  pub cause: Option<u64>,
  /// The id of the system acting, or `None` for the run loop itself
  pub by: Option<u64>,
}

/// An [`AppSender`] that attributes what it sends. Contexts hold one, so whatever a system queues names the system and
/// the work it was handling.
#[derive(Clone, Copy)]
pub(crate) struct AttributedSender<'a> {
  sender: &'a AppSender,
  attribution: Attribution,
}

impl<'a> AttributedSender<'a> {
  pub(crate) fn send(&self, message: AppMessage) -> Result<(), SendError<AppMessage>> {
    self.sender.send_attributed(message, self.attribution)
  }

  /// The same sender, with the system `by` responsible for what it sends
  pub(crate) fn by(self, by: u64) -> Self {
    Self {
      attribution: Attribution {
        by: Some(by),
        ..self.attribution
      },
      ..self
    }
  }

  /// The same sender, for what's sent while handling `work`
  pub(crate) fn during_work(self, work: u64) -> Self {
    Self {
      attribution: Attribution {
        cause: Some(work),
        ..self.attribution
      },
      ..self
    }
  }
}

/// From 1, so every id is set
static NEXT_WORK_ID: AtomicU64 = AtomicU64::new(1);

/// A new id for a unit of work: a queued message, a tick, a timer firing, or a tracer's command
pub(crate) fn next_work_id() -> u64 {
  NEXT_WORK_ID.fetch_add(1, Ordering::Relaxed)
}
