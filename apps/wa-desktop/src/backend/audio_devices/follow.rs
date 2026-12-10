//! Keeps a running call on the chosen device while the choice and the plugged in
//! devices change under it.

use super::{AudioRouter, DeviceId, DeviceKind, SwitchOutcome};
use std::fmt::Display;
use std::ops::ControlFlow;
use std::time::Duration;
use wacore::time::Instant;

/// Streams `kind` until `pump` breaks. `ready` hears whether the first open worked.
/// A later switch opens the new stream before closing the old one, so a device that
/// fails to open leaves the call as it was.
pub fn follow<S, E: Display>(
    router: &AudioRouter,
    kind: DeviceKind,
    recheck: Duration,
    open: impl Fn(Option<&DeviceId>) -> Result<S, E>,
    ready: impl FnOnce(Result<(), E>),
    mut pump: impl FnMut(&mut S) -> ControlFlow<()>,
) {
    let mut wanted = router.target(kind);
    let first = open(wanted.as_ref()).or_else(|error| match wanted {
        Some(_) => open(None),
        None => Err(error),
    });
    let mut stream = match first {
        Ok(stream) => stream,
        Err(error) => return ready(Err(error)),
    };
    ready(Ok(()));

    let mut checked_at = Instant::now();
    while pump(&mut stream).is_continue() {
        if checked_at.elapsed() < recheck {
            continue;
        }
        checked_at = Instant::now();
        let target = router.target(kind);
        if target == wanted {
            continue;
        }
        wanted = target;
        match open(wanted.as_ref()) {
            Ok(next) => {
                stream = next;
                router.report(SwitchOutcome::Switched(kind));
            }
            Err(error) => {
                log::warn!("could not switch the {kind:?}: {error}");
                router.report(SwitchOutcome::Failed(kind));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::audio_devices::fake::FakeCatalog;
    use std::sync::Arc;

    /// Runs `follow` on fakes, applying one step per pump, and returns the device
    /// each pump streamed.
    fn streamed(
        router: &AudioRouter,
        broken: Option<&str>,
        steps: &[&dyn Fn()],
    ) -> Result<Vec<String>, String> {
        let mut seen = Vec::new();
        let mut started = Ok(());
        let mut steps = steps.iter();
        follow(
            router,
            DeviceKind::Microphone,
            Duration::ZERO,
            |target| {
                let name = target.map_or("default", DeviceId::as_str).to_string();
                if broken == Some(name.as_str()) {
                    Err(format!("{name} is broken"))
                } else {
                    Ok(name)
                }
            },
            |result| started = result,
            |name| {
                seen.push(name.clone());
                match steps.next() {
                    Some(step) => {
                        step();
                        ControlFlow::Continue(())
                    }
                    None => ControlFlow::Break(()),
                }
            },
        );
        started.map(|()| seen)
    }

    fn choose(router: &AudioRouter, name: &str) {
        router
            .choose(DeviceKind::Microphone, Some(DeviceId::new(name)))
            .expect("choose");
    }

    #[test]
    fn a_live_call_moves_with_the_choice_and_with_unplugged_devices() {
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &[]));
        let router = AudioRouter::new(catalog.clone());

        let seen = streamed(
            &router,
            None,
            &[
                &|| choose(&router, "usb"),
                &|| catalog.set(&[], &[]),
                &|| catalog.set(&["usb"], &[]),
            ],
        );

        assert_eq!(seen.expect("started"), ["default", "usb", "default", "usb"]);
        let outcomes: Vec<_> = std::iter::from_fn(|| router.outcomes().try_recv().ok()).collect();
        assert_eq!(
            outcomes,
            [SwitchOutcome::Switched(DeviceKind::Microphone); 3]
        );
    }

    #[test]
    fn a_device_that_does_not_open_keeps_the_current_one() {
        let router = AudioRouter::new(Arc::new(FakeCatalog::new(&["usb"], &[])));

        let seen = streamed(&router, Some("usb"), &[&|| choose(&router, "usb")]);

        assert_eq!(seen.expect("started"), ["default", "default"]);
        assert_eq!(
            router.outcomes().try_recv(),
            Ok(SwitchOutcome::Failed(DeviceKind::Microphone))
        );
    }

    #[test]
    fn a_chosen_device_that_does_not_open_at_the_start_uses_the_default() {
        let router = AudioRouter::new(Arc::new(FakeCatalog::new(&["usb"], &[])));
        choose(&router, "usb");

        assert_eq!(
            streamed(&router, Some("usb"), &[]).expect("started"),
            ["default"]
        );
        assert_eq!(
            streamed(&router, Some("default"), &[]).expect("started"),
            ["usb"]
        );
        router.choose(DeviceKind::Microphone, None).expect("choose");
        assert_eq!(
            streamed(&router, Some("default"), &[]),
            Err("default is broken".to_string())
        );
    }
}
