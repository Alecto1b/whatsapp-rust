//! Which microphone and speaker calls and voice notes use. As on WhatsApp Web, a
//! chosen device that is gone falls back to the default and is used again when it
//! comes back.

pub mod deadline;
#[cfg(test)]
pub mod fake;
pub mod follow;
pub mod system;

use crate::model::AppError;
use portable_atomic::{AtomicU64, Ordering};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
}

/// The sound server's name for a device, which `pw-record` accepts too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceId(String);

impl DeviceId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: DeviceId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceList {
    pub microphones: Vec<AudioDevice>,
    pub speakers: Vec<AudioDevice>,
}

impl DeviceList {
    pub fn of(&self, kind: DeviceKind) -> &[AudioDevice] {
        match kind {
            DeviceKind::Microphone => &self.microphones,
            DeviceKind::Speaker => &self.speakers,
        }
    }

    pub fn has(&self, kind: DeviceKind, id: &DeviceId) -> bool {
        self.of(kind).iter().any(|device| &device.id == id)
    }
}

pub trait DeviceCatalog: fmt::Debug + Send + Sync {
    /// Blocks while the sound server answers.
    fn list(&self) -> DeviceList;
}

/// `None` is the default device.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceChoice {
    microphone: Option<DeviceId>,
    speaker: Option<DeviceId>,
}

impl DeviceChoice {
    pub fn get(&self, kind: DeviceKind) -> Option<&DeviceId> {
        match kind {
            DeviceKind::Microphone => self.microphone.as_ref(),
            DeviceKind::Speaker => self.speaker.as_ref(),
        }
    }

    fn with(&self, kind: DeviceKind, id: Option<DeviceId>) -> Self {
        match kind {
            DeviceKind::Microphone => Self {
                microphone: id,
                speaker: self.speaker.clone(),
            },
            DeviceKind::Speaker => Self {
                microphone: self.microphone.clone(),
                speaker: id,
            },
        }
    }

    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<(), AppError> {
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| AppError::Io(format!("encode audio devices: {e}")))?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, json))
            .map_err(|e| AppError::Io(format!("save audio devices: {e}")))
    }
}

/// How a call's audio took the choice that had this revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchOutcome {
    pub kind: DeviceKind,
    pub revision: u64,
    pub result: SwitchResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchResult {
    Switched,
    /// `working` is the last choice the call did switch to.
    Failed {
        working: Option<DeviceId>,
    },
}

#[derive(Debug)]
struct Shared {
    catalog: Arc<dyn DeviceCatalog>,
    /// Locked because the audio threads read it while the interface changes it.
    choice: RwLock<DeviceChoice>,
    microphone_choices: AtomicU64,
    speaker_choices: AtomicU64,
    store: Option<PathBuf>,
    report: async_channel::Sender<SwitchOutcome>,
    outcomes: async_channel::Receiver<SwitchOutcome>,
}

/// Shared by the interface, which picks devices, and the audio paths, which open them.
#[derive(Debug, Clone)]
pub struct AudioRouter(Arc<Shared>);

impl AudioRouter {
    /// Forgets the choice on exit.
    pub fn new(catalog: Arc<dyn DeviceCatalog>) -> Self {
        Self::build(catalog, DeviceChoice::default(), None)
    }

    pub fn persistent(catalog: Arc<dyn DeviceCatalog>, data_dir: &Path) -> Self {
        let store = data_dir.join("audio_devices.json");
        Self::build(catalog, DeviceChoice::load(&store), Some(store))
    }

    fn build(
        catalog: Arc<dyn DeviceCatalog>,
        choice: DeviceChoice,
        store: Option<PathBuf>,
    ) -> Self {
        // Unbounded so that a report nobody has read yet never crowds out a newer one.
        let (report, outcomes) = async_channel::unbounded();
        Self(Arc::new(Shared {
            catalog,
            choice: RwLock::new(choice),
            microphone_choices: AtomicU64::new(0),
            speaker_choices: AtomicU64::new(0),
            store,
            report,
            outcomes,
        }))
    }

    pub fn choice(&self) -> DeviceChoice {
        self.0
            .choice
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Takes effect even when it cannot be saved.
    pub fn choose(&self, kind: DeviceKind, id: Option<DeviceId>) -> Result<(), AppError> {
        let mut choice = self
            .0
            .choice
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *choice = choice.with(kind, id);
        self.choices(kind).fetch_add(1, Ordering::Release);
        self.0
            .store
            .as_deref()
            .map_or(Ok(()), |path| choice.save(path))
    }

    fn choices(&self, kind: DeviceKind) -> &AtomicU64 {
        match kind {
            DeviceKind::Microphone => &self.0.microphone_choices,
            DeviceKind::Speaker => &self.0.speaker_choices,
        }
    }

    /// Grows with every choice, including one that changes nothing.
    pub fn revision(&self, kind: DeviceKind) -> u64 {
        self.choices(kind).load(Ordering::Acquire)
    }

    /// Blocks like [`DeviceCatalog::list`].
    pub fn devices(&self) -> DeviceList {
        self.0.catalog.list()
    }

    /// The revision and the choice that has it, read together.
    pub fn selection(&self, kind: DeviceKind) -> (u64, Option<DeviceId>) {
        let choice = self.0.choice.read().unwrap_or_else(PoisonError::into_inner);
        (self.revision(kind), choice.get(kind).cloned())
    }

    /// The device to open for `chosen`, `None` meaning the default. Blocks when
    /// there is one.
    pub fn resolve(&self, kind: DeviceKind, chosen: Option<&DeviceId>) -> Option<DeviceId> {
        let chosen = chosen?;
        self.devices().has(kind, chosen).then(|| chosen.clone())
    }

    /// [`Self::resolve`] for the current choice.
    pub fn target(&self, kind: DeviceKind) -> Option<DeviceId> {
        self.resolve(kind, self.selection(kind).1.as_ref())
    }

    pub fn report(&self, outcome: SwitchOutcome) {
        let _ = self.0.report.try_send(outcome);
    }

    pub fn outcomes(&self) -> async_channel::Receiver<SwitchOutcome> {
        self.0.outcomes.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeCatalog;
    use super::*;
    use crate::backend::test_support::temp_dir;

    #[test]
    fn a_chosen_device_survives_a_restart_and_falls_back_while_it_is_gone() {
        let dir = temp_dir("audio_router");
        let catalog = Arc::new(FakeCatalog::new(&["built-in", "usb"], &["speakers"]));
        let usb = DeviceId::new("usb");
        let router = AudioRouter::persistent(catalog.clone(), &dir);
        assert_eq!(router.target(DeviceKind::Microphone), None);
        router
            .choose(DeviceKind::Microphone, Some(usb.clone()))
            .expect("save");

        let restarted = AudioRouter::persistent(catalog.clone(), &dir);
        assert_eq!(restarted.target(DeviceKind::Microphone), Some(usb.clone()));
        assert_eq!(restarted.target(DeviceKind::Speaker), None);

        catalog.set(&["built-in"], &["speakers"]);
        assert_eq!(restarted.target(DeviceKind::Microphone), None);
        catalog.set(&["built-in", "usb"], &["speakers"]);
        assert_eq!(restarted.target(DeviceKind::Microphone), Some(usb));

        restarted
            .choose(DeviceKind::Microphone, None)
            .expect("save");
        let defaulted = AudioRouter::persistent(catalog, &dir);
        assert_eq!(defaulted.choice(), DeviceChoice::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}
