//! A catalog whose devices tests can plug in and pull out.

use super::{AudioDevice, DeviceCatalog, DeviceId, DeviceList};
use std::sync::Mutex;

#[derive(Debug)]
pub struct FakeCatalog(Mutex<DeviceList>);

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
        Self(Mutex::new(listed(microphones, speakers)))
    }

    pub fn set(&self, microphones: &[&str], speakers: &[&str]) {
        *self.0.lock().expect("devices") = listed(microphones, speakers);
    }
}

impl DeviceCatalog for FakeCatalog {
    fn list(&self) -> DeviceList {
        self.0.lock().expect("devices").clone()
    }
}
