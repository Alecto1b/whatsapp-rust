//! The screen lock's password rules and its record on disk. The password itself is never
//! stored, only a salted PBKDF2-HMAC-SHA256 verifier.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use subtle::ConstantTimeEq;
use wacore::crypto::pbkdf2_hmac_sha256;
use zeroize::Zeroize;

/// WA Web's `web_screen_lock_max_retries`; reaching it logs out.
pub const MAX_ATTEMPTS: u32 = 10;
/// WA Web's PBKDF2 base count, also OWASP's figure for HMAC-SHA256.
pub const ITERATIONS: u32 = 600_000;
const MIN_PASSWORD: usize = 6;
const MAX_PASSWORD: usize = 128;
const FILE: &str = "app_lock.json";

/// A typed password. It never reaches logs and is wiped when dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: String) -> Self {
        Self(text)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordRule {
    Length,
    Characters,
    Mismatch,
}

impl PasswordRule {
    pub fn message(self) -> &'static str {
        match self {
            Self::Length => "Password must be 6-128 characters.",
            Self::Characters => {
                "Password can only contain letters, numbers and common punctuation."
            }
            Self::Mismatch => "Passwords must match.",
        }
    }
}

/// WA Web's `^[ -~]{6,128}$`, reporting the length first as it does.
pub fn check_password(password: &str) -> Result<(), PasswordRule> {
    if !(MIN_PASSWORD..=MAX_PASSWORD).contains(&password.encode_utf16().count()) {
        return Err(PasswordRule::Length);
    }
    if !password.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return Err(PasswordRule::Characters);
    }
    Ok(())
}

/// How long the user has to be away before the app locks itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "u32", into = "u32")]
pub enum AutoLock {
    OneMinute,
    #[default]
    FifteenMinutes,
    OneHour,
    EightHours,
}

impl AutoLock {
    pub const ALL: [Self; 4] = [
        Self::OneMinute,
        Self::FifteenMinutes,
        Self::OneHour,
        Self::EightHours,
    ];

    const fn secs(self) -> u32 {
        match self {
            Self::OneMinute => 60,
            Self::FifteenMinutes => 15 * 60,
            Self::OneHour => 60 * 60,
            Self::EightHours => 8 * 60 * 60,
        }
    }

    pub fn duration(self) -> Duration {
        Duration::from_secs(self.secs().into())
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::OneMinute => "After 1 minute",
            Self::FifteenMinutes => "After 15 minutes",
            Self::OneHour => "After 1 hour",
            Self::EightHours => "After 8 hours",
        }
    }
}

/// An unknown stored value falls back to the default, like WA Web.
impl From<u32> for AutoLock {
    fn from(secs: u32) -> Self {
        Self::ALL
            .into_iter()
            .find(|choice| choice.secs() == secs)
            .unwrap_or_default()
    }
}

impl From<AutoLock> for u32 {
    fn from(choice: AutoLock) -> Self {
        choice.secs()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verifier {
    iterations: u32,
    salt: [u8; 16],
    hash: [u8; 32],
}

impl std::fmt::Debug for Verifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Verifier(..)")
    }
}

impl Verifier {
    /// Blocking.
    pub fn derive(password: &Secret, iterations: u32) -> Self {
        let salt: [u8; 16] = rand::random();
        Self {
            iterations,
            salt,
            hash: stretch(password, &salt, iterations),
        }
    }

    /// Blocking.
    pub fn matches(&self, password: &Secret) -> bool {
        stretch(password, &self.salt, self.iterations)
            .ct_eq(&self.hash)
            .into()
    }
}

fn stretch(password: &Secret, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut hash = [0; 32];
    pbkdf2_hmac_sha256(password.as_str().as_bytes(), salt, iterations, &mut hash);
    hash
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockRecord {
    pub verifier: Verifier,
    pub auto_lock: AutoLock,
    pub failed_attempts: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum LockStoreError {
    #[error("app lock file: {0}")]
    Io(#[from] std::io::Error),
    #[error("app lock file is damaged: {0}")]
    Format(#[from] serde_json::Error),
}

fn file(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

/// `Ok(None)` only when no lock was ever set, so a damaged file cannot open the app.
pub fn load(data_dir: &Path) -> Result<Option<LockRecord>, LockStoreError> {
    match std::fs::read(file(data_dir)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub fn save(data_dir: &Path, record: &LockRecord) -> Result<(), LockStoreError> {
    const OWNER_ONLY: u32 = 0o600;
    let path = file(data_dir);
    let partial = path.with_extension("json.part");
    let json = serde_json::to_vec(record)?;
    std::fs::create_dir_all(data_dir)?;
    let mut out = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(OWNER_ONLY)
        .open(&partial)?;
    out.set_permissions(std::fs::Permissions::from_mode(OWNER_ONLY))?;
    out.write_all(&json)?;
    out.sync_all()?;
    std::fs::rename(&partial, &path)?;
    Ok(())
}

pub fn delete(data_dir: &Path) -> Result<(), LockStoreError> {
    match std::fs::remove_file(file(data_dir)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::test_support::temp_dir;

    const FAST: u32 = 2;

    fn secret(text: &str) -> Secret {
        Secret::new(text.to_string())
    }

    fn record(password: &str) -> LockRecord {
        LockRecord {
            verifier: Verifier::derive(&secret(password), FAST),
            auto_lock: AutoLock::OneHour,
            failed_attempts: 3,
        }
    }

    #[test]
    fn passwords_are_6_to_128_printable_ascii_characters() {
        assert_eq!(check_password("12345"), Err(PasswordRule::Length));
        assert_eq!(check_password("123456"), Ok(()));
        assert_eq!(check_password(&"a".repeat(128)), Ok(()));
        assert_eq!(check_password(&"a".repeat(129)), Err(PasswordRule::Length));
        assert_eq!(check_password("a b~! "), Ok(()));
        assert_eq!(
            check_password("secre\u{e9}t"),
            Err(PasswordRule::Characters)
        );
        assert_eq!(check_password("secret\n"), Err(PasswordRule::Characters));
    }

    #[test]
    fn only_the_same_password_matches_and_each_lock_gets_its_own_salt() {
        let first = record("open sesame").verifier;
        let second = record("open sesame").verifier;

        assert!(first.matches(&secret("open sesame")));
        assert!(!first.matches(&secret("open sesamE")));
        assert!(!first.matches(&secret("")));
        assert_ne!(first.salt, second.salt);
        assert_ne!(first.hash, second.hash);
    }

    #[test]
    fn the_saved_record_comes_back_owner_only_and_without_the_password() {
        let dir = temp_dir("app_lock_store");
        assert_eq!(load(&dir).expect("load"), None);
        let saved = record("open sesame");

        save(&dir, &saved).expect("save");

        assert_eq!(load(&dir).expect("load"), Some(saved));
        let bytes = std::fs::read(file(&dir)).expect("file");
        assert!(!String::from_utf8_lossy(&bytes).contains("open sesame"));
        let mode = std::fs::metadata(file(&dir)).expect("meta").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        delete(&dir).expect("delete");
        assert_eq!(load(&dir).expect("load"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_record_is_an_error_instead_of_no_lock() {
        let dir = temp_dir("app_lock_damaged");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(file(&dir), b"{\"auto_lock\":").expect("write");

        assert!(load(&dir).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn typed_passwords_stay_out_of_debug_output() {
        let shown = format!("{:?} {:?}", secret("hunter22"), record("hunter22"));
        assert!(!shown.contains("hunter22"), "{shown}");
    }
}
