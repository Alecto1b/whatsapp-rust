//! Sound server calls have no timeout of their own and may never return.

use std::sync::mpsc;
use std::time::Duration;
use wacore::time::Instant;

const ABANDON_POLL: Duration = Duration::from_millis(5);

/// Runs `work` on its own thread, giving up after `timeout` or once `abandoned`.
/// An answer that arrives later is dropped there.
pub fn within<T: Send + 'static>(
    timeout: Duration,
    abandoned: impl Fn() -> bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, answer) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("wa-audio-call-out".to_string())
        .spawn(move || {
            let _ = sender.send(work());
        })
        .inspect_err(|error| log::warn!("could not start an audio thread: {error}"))
        .ok()?;
    let started = Instant::now();
    loop {
        match answer.recv_timeout(ABANDON_POLL) {
            Ok(answer) => return Some(answer),
            Err(mpsc::RecvTimeoutError::Timeout) if started.elapsed() < timeout && !abandoned() => {
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Late(mpsc::Sender<&'static str>);

    impl Drop for Late {
        fn drop(&mut self) {
            let _ = self.0.send("closed");
        }
    }

    const SHORT: Duration = Duration::from_millis(20);
    const LONG: Duration = Duration::from_secs(30);

    #[test]
    fn a_call_that_hangs_is_given_up_on_and_what_it_opens_later_is_closed() {
        for (timeout, abandoned) in [(SHORT, false), (LONG, true)] {
            let (release, blocked) = mpsc::channel::<()>();
            let (closed, closes) = mpsc::channel();
            let watchdog = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                drop(release);
            });

            let answer = within(
                timeout,
                move || abandoned,
                move || {
                    let _ = blocked.recv();
                    Late(closed)
                },
            );

            assert!(answer.is_none(), "timeout {timeout:?}");
            assert_eq!(closes.recv_timeout(LONG), Ok("closed"));
            watchdog.join().expect("watchdog");
        }
    }

    #[test]
    fn an_answer_in_time_is_returned() {
        assert_eq!(within(LONG, || false, || 7), Some(7));
    }
}
