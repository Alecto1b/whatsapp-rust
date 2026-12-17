use crate::backend::audio_devices::AudioRouter;
use crate::backend::playback;
use crate::model::ChatId;
use crate::state::notifications::NotificationRequest;
use futures::StreamExt;
use futures::future::{FutureExt, LocalBoxFuture};
use futures::stream::FuturesUnordered;
use notify_rust::{Hint, Notification, NotificationHandle, NotificationResponse};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const APP_NAME: &str = "WhatsApp";
const DEFAULT_ACTION: &str = "default";
const MESSAGE_CATEGORY: &str = "im.received";
const MESSAGE_SOUND: &str = "message-new-instant";

pub trait Notifier: Send + Sync {
    fn show(&self, request: NotificationRequest);
    fn play_send_tone(&self) {}
    fn invalidate_send_tones(&self) {}
    fn close_chat(&self, chat_id: &ChatId);
    fn clicks(&self) -> async_channel::Receiver<ChatId>;
}

pub struct NoopNotifier;

impl Notifier for NoopNotifier {
    fn show(&self, _request: NotificationRequest) {}

    fn close_chat(&self, _chat_id: &ChatId) {}

    fn clicks(&self) -> async_channel::Receiver<ChatId> {
        async_channel::bounded(1).1
    }
}

enum Command {
    Show(NotificationRequest),
    CloseChat(ChatId),
}

pub struct SystemNotifier {
    commands: async_channel::Sender<Command>,
    send_tones: playback::SendToneQueue,
    clicks: async_channel::Receiver<ChatId>,
}

impl SystemNotifier {
    pub fn spawn(router: AudioRouter) -> Self {
        let (commands, command_rx) = async_channel::unbounded();
        let (click_tx, clicks) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("wa-notifier".to_string())
            .spawn(move || run_thread(&command_rx, &click_tx));
        if let Err(err) = spawned {
            log::error!("could not start the notification thread: {err}");
        }
        Self {
            commands,
            clicks,
            send_tones: playback::send_tone_worker(router),
        }
    }
}

impl Notifier for SystemNotifier {
    fn show(&self, request: NotificationRequest) {
        let _ = self.commands.try_send(Command::Show(request));
    }

    fn play_send_tone(&self) {
        self.send_tones.enqueue();
    }

    fn invalidate_send_tones(&self) {
        self.send_tones.invalidate();
    }

    fn close_chat(&self, chat_id: &ChatId) {
        let _ = self.commands.try_send(Command::CloseChat(chat_id.clone()));
    }

    fn clicks(&self) -> async_channel::Receiver<ChatId> {
        self.clicks.clone()
    }
}

fn run_thread(commands: &async_channel::Receiver<Command>, clicks: &async_channel::Sender<ChatId>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    match runtime {
        Ok(runtime) => runtime.block_on(serve(commands, clicks)),
        Err(err) => log::error!("could not start the notification runtime: {err}"),
    }
}

struct Outcome {
    chat_id: ChatId,
    id: u32,
    clicked: bool,
}

type OpenNotifications = HashMap<ChatId, Vec<Rc<NotificationHandle>>>;

async fn serve(
    commands: &async_channel::Receiver<Command>,
    clicks: &async_channel::Sender<ChatId>,
) {
    let mut open = OpenNotifications::new();
    let mut waiting: FuturesUnordered<LocalBoxFuture<'static, Outcome>> = FuturesUnordered::new();
    let mut failure_reported = false;
    loop {
        tokio::select! {
            command = commands.recv() => {
                let Ok(command) = command else { return };
                match command {
                    Command::Show(request) => match send(&request).await {
                        Ok(handle) => {
                            let handle = Rc::new(handle);
                            open.entry(request.chat_id.clone())
                                .or_default()
                                .push(Rc::clone(&handle));
                            waiting.push(await_response(request.chat_id, handle).boxed_local());
                        }
                        Err(err) if failure_reported => log::debug!("desktop notification failed: {err}"),
                        Err(err) => {
                            failure_reported = true;
                            log::warn!("desktop notifications are unavailable: {err}");
                        }
                    },
                    Command::CloseChat(chat_id) => {
                        for handle in open.remove(&chat_id).unwrap_or_default() {
                            handle.close_async().await;
                        }
                    }
                }
            }
            Some(outcome) = waiting.next(), if !waiting.is_empty() => {
                forget(&mut open, &outcome);
                if outcome.clicked {
                    let _ = clicks.try_send(outcome.chat_id);
                }
            }
        }
    }
}

fn forget(open: &mut OpenNotifications, outcome: &Outcome) {
    let Some(handles) = open.get_mut(&outcome.chat_id) else {
        return;
    };
    handles.retain(|handle| handle.id() != outcome.id);
    if handles.is_empty() {
        open.remove(&outcome.chat_id);
    }
}

async fn await_response(chat_id: ChatId, handle: Rc<NotificationHandle>) -> Outcome {
    let clicked = Cell::new(false);
    handle
        .wait_for_action_async(|response| {
            clicked.set(matches!(
                response,
                NotificationResponse::Default | NotificationResponse::Action(_)
            ));
        })
        .await;
    Outcome {
        chat_id,
        id: handle.id(),
        clicked: clicked.get(),
    }
}

async fn send(request: &NotificationRequest) -> notify_rust::error::Result<NotificationHandle> {
    let sound = if request.play_sound {
        Hint::SoundName(MESSAGE_SOUND.to_string())
    } else {
        Hint::SuppressSound(true)
    };
    Notification::new()
        .appname(APP_NAME)
        .summary(&request.title)
        .body(&escape_markup(&request.body))
        .action(DEFAULT_ACTION, "Open")
        .hint(Hint::Category(MESSAGE_CATEGORY.to_string()))
        .hint(sound)
        .show_async()
        .await
}

fn escape_markup(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(chat: &str) -> NotificationRequest {
        NotificationRequest {
            chat_id: ChatId::from(chat),
            title: "Maya Chen".to_string(),
            body: "wa-desktop notifier check <b>&</b>".to_string(),
            play_sound: false,
        }
    }

    #[test]
    fn message_text_cannot_inject_markup() {
        assert_eq!(
            escape_markup("<a href=\"x\">AT&T</a>"),
            "&lt;a href=\"x\"&gt;AT&amp;T&lt;/a&gt;"
        );
    }

    #[test]
    fn closing_a_chat_with_nothing_open_is_harmless_and_dropping_the_notifier_ends_the_thread() {
        let (commands, command_rx) = async_channel::unbounded();
        let (click_tx, clicks) = async_channel::unbounded();
        let worker = std::thread::spawn(move || run_thread(&command_rx, &click_tx));

        commands
            .send_blocking(Command::CloseChat(ChatId::from(
                "15550100001@s.whatsapp.net",
            )))
            .expect("send");
        drop(commands);

        worker.join().expect("the notifier thread ends cleanly");
        assert!(clicks.try_recv().is_err());
    }

    #[test]
    #[ignore = "needs a session D-Bus with a notification daemon and shows a real notification"]
    fn a_notification_reaches_the_session_daemon() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let handle = runtime
            .block_on(send(&request("15550100001@s.whatsapp.net")))
            .expect("the daemon accepted the notification");

        assert!(handle.id() > 0);
        runtime.block_on(handle.close_async());
    }
}
