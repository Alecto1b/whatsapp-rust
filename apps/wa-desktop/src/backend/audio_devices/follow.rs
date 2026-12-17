//! Keeps a running call on the chosen device while the choice and the plugged in
//! devices change under it.

use super::{AudioRouter, DeviceId, DeviceKind, SwitchOutcome, SwitchResult};
use std::fmt::Display;
use std::time::Duration;

/// What a turn of the pump found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pumped {
    Streaming,
    /// The stream died and has to be opened again.
    Lost,
    Done,
}

/// The longest wait between attempts at a device that does not open, in rechecks.
const LONGEST_BACKOFF: u32 = 16;

/// A device that did not open, and when to try it again.
struct Failing {
    target: Option<DeviceId>,
    delay: Duration,
    due: Duration,
}

/// Streams `kind` until `pump` is done. `ready` hears whether the first open worked.
/// A later switch opens the new stream before closing the old one, so a device that
/// fails to open leaves the call as it was, and is tried again less and less often.
/// Every choice gets an outcome, also one that leaves the stream where it is.
pub fn follow<S, E: Display>(
    router: &AudioRouter,
    kind: DeviceKind,
    recheck: Duration,
    now: impl Fn() -> Duration,
    open: impl Fn(Option<&DeviceId>) -> Result<S, E>,
    ready: impl FnOnce(Result<(), E>),
    mut pump: impl FnMut(&mut S) -> Pumped,
) {
    let outcome = |revision, result| SwitchOutcome {
        kind,
        revision,
        result,
    };
    // The revision is read before opening, since an open can outlast the next pick.
    let (mut revision, chosen) = router.selection(kind);
    let wanted = router.resolve(kind, chosen.as_ref());
    // `working` is the choice the stream last did serve, which a failure goes back to.
    let (mut stream, mut current, mut working, mut failing) = match open(wanted.as_ref()) {
        Ok(stream) => {
            router.report(outcome(revision, SwitchResult::Switched));
            (stream, wanted, chosen, None)
        }
        Err(error) => {
            let fallback = match wanted {
                Some(_) => open(None),
                None => Err(error),
            };
            match fallback {
                Ok(stream) => {
                    let failed = SwitchResult::Failed { working: None };
                    router.report(outcome(revision, failed));
                    let failing = Failing {
                        target: wanted,
                        delay: recheck,
                        due: now() + recheck,
                    };
                    (stream, None, None, Some(failing))
                }
                Err(error) => return ready(Err(error)),
            }
        }
    };
    ready(Ok(()));

    let mut lost = false;
    let mut checked_at = now();
    loop {
        match pump(&mut stream) {
            Pumped::Streaming => {}
            Pumped::Lost => lost = true,
            Pumped::Done => return,
        }
        if now().saturating_sub(checked_at) < recheck {
            continue;
        }
        checked_at = now();
        let (latest, chosen) = router.selection(kind);
        let chose = std::mem::replace(&mut revision, latest) != latest;
        let target = router.resolve(kind, chosen.as_ref());
        if chose || failing.as_ref().is_some_and(|f| f.target != target) {
            failing = None;
        }
        if target == current && !lost {
            failing = None;
            working = chosen;
            if chose {
                router.report(outcome(revision, SwitchResult::Switched));
            }
            continue;
        }
        if failing.as_ref().is_some_and(|f| checked_at < f.due) {
            continue;
        }
        match open(target.as_ref()) {
            Ok(next) => {
                stream = next;
                current = target;
                working = chosen;
                lost = false;
                failing = None;
                router.report(outcome(revision, SwitchResult::Switched));
            }
            Err(error) => {
                // A dead stream is silence, which the default device beats.
                if lost
                    && target.is_some()
                    && let Ok(fallback) = open(None)
                {
                    stream = fallback;
                    current = None;
                    working = None;
                    lost = false;
                }
                // An open that the hang-up cut short says nothing about the device.
                if pump(&mut stream) == Pumped::Done {
                    return;
                }
                if failing.is_none() {
                    log::warn!("could not switch the {kind:?}: {error}");
                    let working = working.clone();
                    router.report(outcome(revision, SwitchResult::Failed { working }));
                }
                let delay = failing
                    .as_ref()
                    .map_or(recheck, |f| (f.delay * 2).min(recheck * LONGEST_BACKOFF));
                failing = Some(Failing {
                    target,
                    delay,
                    due: checked_at + delay,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::audio_devices::fake::FakeCatalog;
    use std::cell::{Cell, RefCell};
    use std::sync::Arc;

    const RECHECK: Duration = Duration::from_secs(1);
    const SWITCHED: SwitchResult = SwitchResult::Switched;
    const FAILED: SwitchResult = SwitchResult::Failed { working: None };

    /// What happens during one pump, and what that pump finds.
    type Step<'a> = &'a dyn Fn() -> Pumped;

    struct Ran {
        started: Result<(), String>,
        /// The device under each pump.
        streamed: Vec<String>,
        opened: Vec<String>,
    }

    /// Runs `follow` on fakes. A recheck's worth of time passes during every pump.
    fn run(router: &AudioRouter, broken: impl Fn(&str) -> bool, steps: &[Step<'_>]) -> Ran {
        let clock = Cell::new(Duration::ZERO);
        let opened = RefCell::new(Vec::new());
        let mut streamed = Vec::new();
        let mut started = Ok(());
        let mut steps = steps.iter();
        follow(
            router,
            DeviceKind::Microphone,
            RECHECK,
            || clock.get(),
            |target| {
                let name = target.map_or("default", DeviceId::as_str).to_string();
                opened.borrow_mut().push(name.clone());
                if broken(&name) {
                    Err(format!("{name} is broken"))
                } else {
                    Ok(name)
                }
            },
            |result| started = result,
            |name| {
                streamed.push(name.clone());
                clock.set(clock.get() + RECHECK);
                steps.next().map_or(Pumped::Done, |step| step())
            },
        );
        Ran {
            started,
            streamed,
            opened: opened.into_inner(),
        }
    }

    fn router() -> (Arc<FakeCatalog>, AudioRouter) {
        let catalog = Arc::new(FakeCatalog::new(&["usb"], &[]));
        (catalog.clone(), AudioRouter::new(catalog))
    }

    fn choose(router: &AudioRouter, name: Option<&str>) -> Pumped {
        router
            .choose(DeviceKind::Microphone, name.map(DeviceId::new))
            .expect("choose");
        Pumped::Streaming
    }

    fn outcomes(router: &AudioRouter) -> Vec<SwitchResult> {
        std::iter::from_fn(|| router.outcomes().try_recv().ok())
            .map(|outcome| outcome.result)
            .collect()
    }

    fn idle() -> Pumped {
        Pumped::Streaming
    }

    #[test]
    fn a_live_call_moves_with_the_choice_and_with_unplugged_devices() {
        let (catalog, router) = router();

        let ran = run(
            &router,
            |_| false,
            &[
                &|| choose(&router, Some("usb")),
                &|| {
                    catalog.set(&[], &[]);
                    Pumped::Streaming
                },
                &|| {
                    catalog.set(&["usb"], &[]);
                    Pumped::Streaming
                },
            ],
        );

        assert_eq!(ran.streamed, ["default", "usb", "default", "usb"]);
        assert_eq!(outcomes(&router), vec![SWITCHED; 4]);
    }

    #[test]
    fn a_failed_switch_keeps_the_current_device_and_is_tried_again() {
        let (_, router) = router();
        let refusals = Cell::new(2u32);
        let pick = || choose(&router, Some("usb"));
        let steps: Vec<Step<'_>> = std::iter::once::<Step<'_>>(&pick)
            .chain(std::iter::repeat_n::<Step<'_>>(&idle, 10))
            .collect();

        let ran = run(
            &router,
            |name| name == "usb" && refusals.replace(refusals.get().saturating_sub(1)) > 0,
            &steps,
        );

        assert_eq!(ran.streamed[1], "default");
        assert_eq!(ran.streamed.last().map(String::as_str), Some("usb"));
        assert_eq!(outcomes(&router), [SWITCHED, FAILED, SWITCHED]);
    }

    #[test]
    fn a_device_that_never_opens_is_retried_ever_less_often_and_reported_once() {
        let (_, router) = router();
        let pick = || choose(&router, Some("usb"));
        let steps: Vec<Step<'_>> = std::iter::once::<Step<'_>>(&pick)
            .chain(std::iter::repeat_n::<Step<'_>>(&idle, 99))
            .collect();

        let ran = run(&router, |name| name == "usb", &steps);

        let attempts = ran.opened.iter().filter(|name| *name == "usb").count();
        assert!((4..=20).contains(&attempts), "{attempts} attempts");
        assert_eq!(outcomes(&router), [SWITCHED, FAILED]);
    }

    #[test]
    fn a_chosen_device_that_does_not_open_at_the_start_uses_the_default() {
        let (_, router) = router();
        choose(&router, Some("usb"));

        let ran = run(&router, |name| name == "usb", &[]);
        assert_eq!(ran.streamed, ["default"]);
        assert_eq!(outcomes(&router), [FAILED]);

        assert_eq!(
            run(&router, |name| name == "default", &[]).streamed,
            ["usb"]
        );
        choose(&router, None);
        assert_eq!(
            run(&router, |name| name == "default", &[]).started,
            Err("default is broken".to_string())
        );
    }

    #[test]
    fn a_stream_that_dies_is_opened_again() {
        let (_, router) = router();

        let ran = run(&router, |_| false, &[&|| Pumped::Lost, &idle]);

        assert_eq!(ran.opened, ["default", "default"]);
    }

    #[test]
    fn a_dead_stream_whose_device_will_not_reopen_moves_to_the_default() {
        let (_, router) = router();
        choose(&router, Some("usb"));
        let opens = Cell::new(0);

        let ran = run(
            &router,
            |name| name == "usb" && opens.replace(opens.get() + 1) > 0,
            &[&|| Pumped::Lost, &idle],
        );

        assert_eq!(ran.streamed, ["usb", "default", "default"]);
    }

    #[test]
    fn an_open_cut_short_by_the_hang_up_is_not_reported_as_a_failure() {
        let (_, router) = router();

        run(
            &router,
            |name| name == "usb",
            &[&|| choose(&router, Some("usb")), &|| Pumped::Done],
        );

        assert_eq!(outcomes(&router), [SWITCHED]);
    }

    #[test]
    fn a_choice_that_changes_nothing_is_still_confirmed() {
        let (_, router) = router();

        run(&router, |_| false, &[&|| choose(&router, None)]);

        assert_eq!(outcomes(&router), [SWITCHED, SWITCHED]);
    }
}
