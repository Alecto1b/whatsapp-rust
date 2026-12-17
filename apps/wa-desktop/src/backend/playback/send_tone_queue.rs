//! A bounded wake-up is separate from the pending tone's account/setting epoch.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

#[derive(Default)]
struct PendingTone {
    epoch: AtomicUsize,
    ticket: Mutex<Option<usize>>,
}

pub(crate) struct SendToneQueue {
    wake: mpsc::SyncSender<()>,
    pending: Arc<PendingTone>,
}

pub(super) struct SendToneWorker {
    wake: mpsc::Receiver<()>,
    pending: Arc<PendingTone>,
}

impl SendToneQueue {
    pub(crate) fn enqueue(&self) {
        let mut ticket = self.pending.ticket.lock().unwrap();
        // Serialize the epoch snapshot and mailbox write with invalidation.
        *ticket = Some(self.pending.epoch.load(Ordering::Relaxed));
        // A previously queued wake is sufficient, even if it belonged to an
        // older epoch: the worker reads the latest ticket from the mailbox.
        let _ = self.wake.try_send(());
    }

    pub(crate) fn invalidate(&self) {
        let mut ticket = self.pending.ticket.lock().unwrap();
        self.pending.epoch.fetch_add(1, Ordering::AcqRel);
        *ticket = None;
    }
}

pub(super) fn channel() -> (SendToneQueue, SendToneWorker) {
    let (tx, rx) = mpsc::sync_channel(1);
    let pending = Arc::new(PendingTone::default());
    (
        SendToneQueue {
            wake: tx,
            pending: Arc::clone(&pending),
        },
        SendToneWorker { wake: rx, pending },
    )
}

impl SendToneWorker {
    pub(super) fn run_one(&self, play: impl FnOnce(&dyn Fn() -> bool)) -> bool {
        while self.wake.recv().is_ok() {
            let ticket = self.pending.ticket.lock().unwrap().take();
            let Some(ticket) = ticket else { continue };
            let is_current = || self.pending.epoch.load(Ordering::Acquire) == ticket;
            if is_current() {
                play(&is_current);
            }

            // Drop a burst queued while playing this epoch, but never clear a
            // newer epoch if the user has changed the account or setting.
            let mut pending = self.pending.ticket.lock().unwrap();
            if *pending == Some(ticket) {
                *pending = None;
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_tone_replaces_a_stale_pending_wake() {
        let (queue, worker) = channel();
        queue.enqueue();
        queue.invalidate();
        queue.enqueue();
        drop(queue);

        assert!(worker.run_one(|current| assert!(current())));
        assert!(!worker.run_one(|_| panic!("old epoch replayed")));
    }

    #[test]
    fn invalidation_without_a_fresh_tone_leaves_no_playback() {
        let (queue, worker) = channel();
        queue.enqueue();
        queue.invalidate();
        drop(queue);

        assert!(!worker.run_one(|_| panic!("cancelled epoch reached playback")));
    }

    #[test]
    fn a_fresh_tone_survives_an_old_playback_finishing() {
        let (queue, worker) = channel();
        queue.enqueue();
        assert!(worker.run_one(|current| {
            assert!(current());
            // Model a slow output open/drain: a burst is already pending
            // while the old call is in flight, then the setting changes.
            queue.enqueue();
            queue.invalidate();
            assert!(!current());
            queue.enqueue();
        }));
        drop(queue);

        assert!(worker.run_one(|current| assert!(current())));
        assert!(!worker.run_one(|_| panic!("replayed a burst")));
    }

    #[test]
    fn a_same_epoch_burst_does_not_replay() {
        let (queue, worker) = channel();
        queue.enqueue();
        queue.enqueue();
        assert!(worker.run_one(|current| {
            assert!(current());
            queue.enqueue();
            queue.enqueue();
        }));
        drop(queue);

        assert!(!worker.run_one(|_| panic!("same-epoch backlog not cleared")));
    }
}
