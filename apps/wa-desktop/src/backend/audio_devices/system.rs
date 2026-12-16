//! The real devices. A chosen one is opened through the sound server (PulseAudio or
//! `pipewire-pulse`), the default one through ALSA, which follows the desktop's default.

use super::deadline::within;
use super::{AudioDevice, DeviceCatalog, DeviceId, DeviceKind, DeviceList};
use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{BufferSize, StreamConfig, SupportedStreamConfig};
use std::fmt::Display;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::DeviceDirection;

    const LONG: Duration = Duration::from_secs(30);

    #[test]
    fn a_connection_that_died_with_the_server_is_replaced_and_asked_again() {
        let mut server = Some(1);

        let answer = ask(
            &mut server,
            || Some(2),
            LONG,
            |host| match host {
                1 => Err("the server went away"),
                host => Ok(*host),
            },
        );

        assert_eq!((answer, server), (Some(2), Some(2)));
    }

    #[test]
    fn a_server_that_does_not_answer_is_given_up_on() {
        let mut server = Some(1);

        let answer = ask(
            &mut server,
            || Some(2),
            Duration::from_millis(20),
            |host| {
                std::thread::sleep(Duration::from_secs(2));
                Ok::<_, &str>(*host)
            },
        );

        assert_eq!(answer, None);
    }

    #[test]
    fn a_sink_that_shares_its_name_with_a_microphone_is_not_recorded_from() {
        let devices = [
            ("jack", DeviceDirection::Output),
            ("jack", DeviceDirection::Input),
        ];
        let found = |kind| {
            find_named(
                devices,
                kind,
                &DeviceId::new("jack"),
                |(name, direction)| Some((name.to_string(), *direction)),
            )
            .map(|(_, direction)| direction)
        };

        assert_eq!(found(DeviceKind::Microphone), Some(DeviceDirection::Input));
        assert_eq!(found(DeviceKind::Speaker), Some(DeviceDirection::Output));
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemCatalog;

const QUERY_TIMEOUT: Duration = Duration::from_secs(3);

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

fn on_sound_server<T: Send + 'static>(
    query: impl Fn(&cpal::Host) -> Result<T, cpal::Error> + Clone + Send + 'static,
) -> Option<T> {
    let mut server = SOUND_SERVER.lock().unwrap_or_else(PoisonError::into_inner);
    ask(&mut server, connect, QUERY_TIMEOUT, query)
}

#[cfg(target_os = "linux")]
fn default_host() -> cpal::Host {
    cpal::host_from_id(cpal::HostId::Alsa).unwrap_or_else(|_| cpal::default_host())
}

#[cfg(not(target_os = "linux"))]
fn default_host() -> cpal::Host {
    cpal::default_host()
}

/// Runs `query` on the cached connection, giving up after `timeout`. The connection
/// dies with the server, so a failed query is asked once more on a new one.
fn ask<H: Send + 'static, T: Send + 'static, E: Display + Send + 'static>(
    server: &mut Option<H>,
    connect: impl Fn() -> Option<H>,
    timeout: Duration,
    query: impl Fn(&H) -> Result<T, E> + Clone + Send + 'static,
) -> Option<T> {
    for _attempt in 0..2 {
        let host = server.take().or_else(&connect)?;
        let query = query.clone();
        let (host, answer) = within(
            timeout,
            || false,
            move || {
                let answer = query(&host);
                (host, answer)
            },
        )?;
        match answer {
            Ok(answer) => {
                *server = Some(host);
                return Some(answer);
            }
            Err(error) => log::warn!("the sound server did not answer: {error}"),
        }
    }
    None
}

/// A sink and a source may share a name, so the direction has to match too.
fn find_named<D>(
    devices: impl IntoIterator<Item = D>,
    kind: DeviceKind,
    id: &DeviceId,
    describe: impl Fn(&D) -> Option<(String, cpal::DeviceDirection)>,
) -> Option<D> {
    let wanted = match kind {
        DeviceKind::Microphone => cpal::DeviceDirection::Input,
        DeviceKind::Speaker => cpal::DeviceDirection::Output,
    };
    devices.into_iter().find(|device| {
        describe(device).is_some_and(|(name, direction)| name == id.as_str() && direction == wanted)
    })
}

fn named_device(kind: DeviceKind, id: &DeviceId) -> Option<cpal::Device> {
    let id = id.clone();
    on_sound_server(move |host| {
        Ok(find_named(host.devices()?, kind, &id, |device| {
            let name = device.id().ok()?.id().to_string();
            Some((name, device.description().ok()?.direction()))
        }))
    })
    .flatten()
}

/// `None` opens the default device.
pub fn open_device(kind: DeviceKind, target: Option<&DeviceId>) -> Option<cpal::Device> {
    match (target, kind) {
        (Some(id), _) => named_device(kind, id),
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
