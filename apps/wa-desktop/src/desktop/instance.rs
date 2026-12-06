use super::link::LaunchRequest;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

const MAX_REQUEST_BYTES: u64 = 64;

#[derive(Debug, thiserror::Error)]
#[error("single-instance socket {path}: {source}")]
pub struct InstanceError {
    path: PathBuf,
    source: std::io::Error,
}

pub enum Claim {
    Primary(UnixListener),
    /// Another process owns this data directory and received the request.
    Forwarded,
}

/// One socket per data directory, so separate `--data-dir` runs stay independent.
pub fn socket_path(runtime_dir: &Path, data_dir: &Path) -> PathBuf {
    let absolute = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let digest = Sha256::digest(absolute.as_os_str().as_encoded_bytes());
    let tag: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    runtime_dir.join(format!("wa-desktop-{tag}.sock"))
}

/// A socket nobody accepts on was left by a crashed instance, so it is replaced.
pub fn claim(socket: &Path, request: &LaunchRequest) -> Result<Claim, InstanceError> {
    let fail = |source| InstanceError {
        path: socket.to_path_buf(),
        source,
    };
    if let Ok(mut running) = UnixStream::connect(socket) {
        writeln!(running, "{}", request.to_line()).map_err(fail)?;
        return Ok(Claim::Forwarded);
    }
    match std::fs::remove_file(socket) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(fail(e)),
        _ => {}
    }
    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent).map_err(fail)?;
    }
    UnixListener::bind(socket).map(Claim::Primary).map_err(fail)
}

/// Accepts on a dedicated thread; each later launch yields its request.
pub fn requests(listener: UnixListener) -> async_channel::Receiver<LaunchRequest> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        for connection in listener.incoming().flatten() {
            let mut line = String::new();
            let read = BufReader::new(connection.take(MAX_REQUEST_BYTES)).read_line(&mut line);
            if read.is_ok()
                && let Some(request) = LaunchRequest::from_line(&line)
                && tx.send_blocking(request).is_err()
            {
                return;
            }
        }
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
}
