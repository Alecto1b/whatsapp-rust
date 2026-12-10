//! The real devices. A chosen one is opened through the sound server (PulseAudio or
//! `pipewire-pulse`), the default one through ALSA, which follows the desktop's default.

use super::{AudioDevice, DeviceCatalog, DeviceId, DeviceKind, DeviceList};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{BufferSize, StreamConfig, SupportedStreamConfig};
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemCatalog;

/// One connection per process: the client's worker thread outlives its last handle,
/// so a connection per query would pile threads up.
static SOUND_SERVER: Mutex<Option<cpal::Host>> = Mutex::new(None);

#[cfg(target_os = "linux")]
fn connect() -> Option<cpal::Host> {
    cpal::host_from_id(cpal::HostId::PulseAudio)
        .inspect_err(|error| log::debug!("no sound server to list devices from: {error}"))
        .ok()
}

#[cfg(not(target_os = "linux"))]
fn connect() -> Option<cpal::Host> {
    None
}

/// A failed query drops the connection, so the next one reconnects.
fn on_sound_server<T>(query: impl FnOnce(&cpal::Host) -> Result<T, cpal::Error>) -> Option<T> {
    let mut server = SOUND_SERVER.lock().unwrap_or_else(PoisonError::into_inner);
    let host = server.take().or_else(connect)?;
    match query(&host) {
        Ok(answer) => {
            *server = Some(host);
            Some(answer)
        }
        Err(error) => {
            log::warn!("the sound server did not answer: {error}");
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn default_host() -> cpal::Host {
    cpal::host_from_id(cpal::HostId::Alsa).unwrap_or_else(|_| cpal::default_host())
}

#[cfg(not(target_os = "linux"))]
fn default_host() -> cpal::Host {
    cpal::default_host()
}

fn named_device(id: &DeviceId) -> Option<cpal::Device> {
    on_sound_server(|host| {
        Ok(host
            .devices()?
            .find(|device| device.id().is_ok_and(|found| found.id() == id.as_str())))
    })
    .flatten()
}

/// `None` opens the default device.
pub fn open_device(kind: DeviceKind, target: Option<&DeviceId>) -> Option<cpal::Device> {
    match (target, kind) {
        (Some(id), _) => named_device(id),
        (None, DeviceKind::Microphone) => default_host().default_input_device(),
        (None, DeviceKind::Speaker) => default_host().default_output_device(),
    }
}

/// The sound server buffers two seconds unless a period is asked for.
pub fn stream_config(
    supported: SupportedStreamConfig,
    target: Option<&DeviceId>,
    periods_per_second: u32,
) -> StreamConfig {
    let config: StreamConfig = supported.into();
    match target {
        Some(_) => StreamConfig {
            buffer_size: BufferSize::Fixed(config.sample_rate / periods_per_second.max(1)),
            ..config
        },
        None => config,
    }
}

impl DeviceCatalog for SystemCatalog {
    fn list(&self) -> DeviceList {
        let Some(devices) = on_sound_server(|host| host.devices()) else {
            return DeviceList::default();
        };
        let (microphones, speakers): (Vec<_>, Vec<_>) = devices
            .filter_map(|device| {
                let name = device.id().ok()?.id().to_string();
                // A sink's monitor records what is playing and is no microphone.
                if name.ends_with(".monitor") {
                    return None;
                }
                let description = device.description().ok()?;
                let listed = AudioDevice {
                    id: DeviceId::new(name),
                    label: description.name().to_string(),
                };
                Some((description.direction(), listed))
            })
            .partition(|(direction, _)| *direction == cpal::DeviceDirection::Input);
        let strip = |found: Vec<(cpal::DeviceDirection, AudioDevice)>| {
            found.into_iter().map(|(_, device)| device).collect()
        };
        DeviceList {
            microphones: strip(microphones),
            speakers: strip(speakers),
        }
    }
}
