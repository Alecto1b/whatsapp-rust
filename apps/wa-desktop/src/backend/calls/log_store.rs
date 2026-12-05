use crate::backend::calls::types::{CallFailure, CallLogEntry};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct LogStore {
    path: PathBuf,
}

fn log_failure(error: impl std::fmt::Display) -> CallFailure {
    CallFailure::Log(error.to_string())
}

impl LogStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("call_log.json"),
        }
    }

    pub fn load(&self) -> Result<Vec<CallLogEntry>, CallFailure> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(log_failure),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(log_failure(error)),
        }
    }

    pub fn save(&self, entries: &[CallLogEntry]) -> Result<(), CallFailure> {
        let bytes = serde_json::to_vec(entries).map_err(log_failure)?;
        let staging = self.path.with_extension("json.tmp");
        std::fs::write(&staging, bytes).map_err(log_failure)?;
        std::fs::rename(&staging, &self.path).map_err(log_failure)
    }

    pub fn clear(&self) -> Result<(), CallFailure> {
        match std::fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(log_failure(error)),
            _ => Ok(()),
        }
    }
}
