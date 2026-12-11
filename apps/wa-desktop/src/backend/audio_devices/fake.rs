//! A catalog whose devices tests can plug in and pull out.

use super::{AudioDevice, DeviceCatalog, DeviceId, DeviceList};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug)]
pub struct FakeCatalog {
    devices: Mutex<DeviceList>,
    queries: AtomicUsize,
}

fn listed(microphones: &[&str], speakers: &[&str]) -> DeviceList {
    let devices = |names: &[&str]| {
        names
            .iter()
            .map(|name| AudioDevice {
                id: DeviceId::new(*name),
                label: format!("{name} device"),
            })
            .collect()
    };
    DeviceList {
        microphones: devices(microphones),
        speakers: devices(speakers),
    }
}

impl FakeCatalog {
    /// Each device is labelled `"<name> device"`.
    pub fn new(microphones: &[&str], speakers: &[&str]) -> Self {
        Self {
            devices: Mutex::new(listed(microphones, speakers)),
            queries: AtomicUsize::new(0),
        }
    }

    pub fn set(&self, microphones: &[&str], speakers: &[&str]) {
        *self.devices.lock().expect("devices") = listed(microphones, speakers);
    }

    /// How often the devices were asked for.
    pub fn queries(&self) -> usize {
        self.queries.load(Ordering::Relaxed)
    }
}

impl DeviceCatalog for FakeCatalog {
    fn list(&self) -> DeviceList {
        self.queries.fetch_add(1, Ordering::Relaxed);
        self.devices.lock().expect("devices").clone()
    }
}
