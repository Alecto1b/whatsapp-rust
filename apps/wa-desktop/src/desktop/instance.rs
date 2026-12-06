use super::link::LaunchRequest;
use sha2::{Digest, Sha256};
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_REQUEST_BYTES: u64 = 64;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a launch waits for an owner that holds the lock but is still binding.
const FORWARD_ATTEMPTS: u32 = 100;
const FORWARD_RETRY: Duration = Duration::from_millis(20);

#[derive(Debug, thiserror::Error)]
#[error("single-instance socket {path}: {source}")]
pub struct InstanceError {
    path: PathBuf,
    source: std::io::Error,
}

pub enum Claim {
    Primary(Owner),
    /// Another process owns this data directory and received the request.
    Forwarded,
}

/// The lock is held for as long as the listener lives.
pub struct Owner {
    listener: UnixListener,
    lock: File,
}

/// One socket per data directory, so separate `--data-dir` runs stay independent.
pub fn socket_path(runtime_dir: &Path, data_dir: &Path) -> PathBuf {
    let absolute = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let digest = Sha256::digest(absolute.as_os_str().as_encoded_bytes());
    let tag: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    runtime_dir.join(format!("wa-desktop-{tag}.sock"))
}

/// The lock decides the owner, so two launches at once cannot both bind; a
/// socket left by a crashed owner is replaced.
pub fn claim(socket: &Path, request: &LaunchRequest) -> Result<Claim, InstanceError> {
    let fail = |source| InstanceError {
        path: socket.to_path_buf(),
        source,
    };
    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(socket.with_extension("lock"))
        .map_err(fail)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return forward(socket, request).map_err(fail),
        Err(TryLockError::Error(e)) => return Err(fail(e)),
    }
    match std::fs::remove_file(socket) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(fail(e)),
        _ => {}
    }
    let listener = UnixListener::bind(socket).map_err(fail)?;
    Ok(Claim::Primary(Owner { listener, lock }))
}

fn forward(socket: &Path, request: &LaunchRequest) -> std::io::Result<Claim> {
    let mut running = (0..FORWARD_ATTEMPTS)
        .find_map(|_| {
            UnixStream::connect(socket).ok().or_else(|| {
                std::thread::sleep(FORWARD_RETRY);
                None
            })
        })
        .ok_or_else(|| std::io::Error::other("the running instance does not answer"))?;
    writeln!(running, "{}", request.to_line())?;
    Ok(Claim::Forwarded)
}

/// Accepts on a dedicated thread; each later launch yields its request.
pub fn requests(owner: Owner) -> async_channel::Receiver<LaunchRequest> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let Owner { listener, lock } = owner;
        for connection in listener.incoming().flatten() {
            if connection
                .set_read_timeout(Some(REQUEST_READ_TIMEOUT))
                .is_err()
            {
                continue;
            }
            let mut line = String::new();
            let read = BufReader::new(connection.take(MAX_REQUEST_BYTES)).read_line(&mut line);
            if read.is_ok()
                && let Some(request) = LaunchRequest::from_line(&line)
                && tx.send_blocking(request).is_err()
            {
                break;
            }
        }
        drop(lock);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;
    use crate::desktop::link::parse_link;
    use std::time::Duration;

    fn next(rx: &async_channel::Receiver<LaunchRequest>) -> Option<LaunchRequest> {
        (0..500).find_map(|_| {
            std::thread::sleep(Duration::from_millis(10));
            rx.try_recv().ok()
        })
    }

    #[test]
    fn a_second_launch_hands_its_request_to_the_first_and_steps_aside() {
        let dir = temp_dir("instance");
        let socket = socket_path(&dir, &dir.join("data"));
        let Ok(Claim::Primary(listener)) = claim(&socket, &LaunchRequest::Show) else {
            panic!("first launch owns the socket");
        };
        let requests = requests(listener);
        assert!(matches!(
            claim(&socket, &LaunchRequest::Show),
            Ok(Claim::Forwarded)
        ));
        assert_eq!(next(&requests), Some(LaunchRequest::Show));
        let open = parse_link("whatsapp://send?phone=15550101234").map(LaunchRequest::OpenChat);
        let open = open.expect("link parses");
        assert!(matches!(claim(&socket, &open), Ok(Claim::Forwarded)));
        assert_eq!(next(&requests), Some(open));
        let other = socket_path(&dir, &dir.join("other-data"));
        assert!(matches!(
            claim(&other, &LaunchRequest::Show),
            Ok(Claim::Primary(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_socket_left_by_a_dead_instance_is_reclaimed() {
        let dir = temp_dir("instance_stale");
        let socket = socket_path(&dir, &dir.join("data"));
        drop(UnixListener::bind(&socket).expect("bind"));
        assert!(socket.exists());
        let Ok(Claim::Primary(listener)) = claim(&socket, &LaunchRequest::Show) else {
            panic!("stale socket is reclaimed");
        };
        let requests = requests(listener);
        assert!(matches!(
            claim(&socket, &LaunchRequest::Show),
            Ok(Claim::Forwarded)
        ));
        assert_eq!(next(&requests), Some(LaunchRequest::Show));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_launch_while_the_owner_is_still_starting_waits_for_it_instead_of_starting_twice() {
        let dir = temp_dir("instance_race");
        let socket = socket_path(&dir, &dir.join("data"));
        let lock = File::create(socket.with_extension("lock")).expect("lock file");
        lock.try_lock().expect("owner takes the lock first");
        let late = {
            let socket = socket.clone();
            std::thread::spawn(move || {
                matches!(claim(&socket, &LaunchRequest::Show), Ok(Claim::Forwarded))
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        let requests = requests(Owner {
            listener: UnixListener::bind(&socket).expect("bind"),
            lock,
        });

        assert!(late.join().expect("late launch"));
        assert_eq!(next(&requests), Some(LaunchRequest::Show));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_connection_that_sends_nothing_does_not_hold_up_later_launches() {
        let dir = temp_dir("instance_silent");
        let socket = socket_path(&dir, &dir.join("data"));
        let Ok(Claim::Primary(owner)) = claim(&socket, &LaunchRequest::Show) else {
            panic!("first launch owns the socket");
        };
        let requests = requests(owner);
        let _silent = UnixStream::connect(&socket).expect("connect");

        assert!(matches!(
            claim(&socket, &LaunchRequest::Show),
            Ok(Claim::Forwarded)
        ));
        assert_eq!(next(&requests), Some(LaunchRequest::Show));
        let _ = std::fs::remove_dir_all(dir);
    }
}
