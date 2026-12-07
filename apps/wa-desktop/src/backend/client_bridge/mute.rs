use super::BridgeContext;
use crate::model::{AppError, ChatId, ChatMute};
use wacore_binary::Jid;

impl BridgeContext {
    pub(super) async fn set_mute(&self, chat_id: ChatId, mute: ChatMute) {
        if let Some(client) = &self.client
            && let Ok(jid) = chat_id.as_str().parse::<Jid>()
        {
            let actions = client.chat_actions();
            let res = match mute {
                ChatMute::Off => actions.unmute_chat(&jid).await,
                ChatMute::Always => actions.mute_chat(&jid).await,
                ChatMute::Until { epoch_ms } => actions.mute_chat_until(&jid, epoch_ms).await,
            };
            if let Err(err) = res {
                self.emit_error(AppError::Protocol(format!("mute chat: {err}")));
                return;
            }
        }
        let (muted, until) = match mute {
            ChatMute::Off => (false, None),
            ChatMute::Always => (true, None),
            ChatMute::Until { epoch_ms } => (true, Some(epoch_ms)),
        };
        let store = self.store.clone();
        let cid = chat_id.clone();
        let _ =
            tokio::task::spawn_blocking(move || store.update_chat_mute(&cid, muted, until)).await;
        self.emit_chat_upserted(&chat_id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::super::session_end::tests::{linked_account, run};
    use crate::model::{BackendCommand, BackendEvent, ChatId, ChatMute};

    const MAYA: &str = "15550100001@s.whatsapp.net";
    const EIGHT_HOURS_LATER_MS: i64 = 1_800_028_800_000;

    fn muted_summary(events: &[BackendEvent]) -> Option<(bool, Option<i64>)> {
        events.iter().rev().find_map(|event| match event {
            BackendEvent::ChatUpserted(chat) if chat.id.as_str() == MAYA => {
                Some((chat.is_muted, chat.mute_until_ts))
            }
            _ => None,
        })
    }

    #[test]
    fn a_timed_mute_keeps_its_end_time_and_unmuting_clears_it() {
        let mut account = linked_account("timed_mute");
        let mute = |mute| BackendCommand::SetMute {
            chat_id: ChatId::from(MAYA),
            mute,
        };

        run(account.ctx.handle_command(mute(ChatMute::Until {
            epoch_ms: EIGHT_HOURS_LATER_MS,
        })));
        assert_eq!(
            muted_summary(&account.drain()),
            Some((true, Some(EIGHT_HOURS_LATER_MS)))
        );

        run(account.ctx.handle_command(mute(ChatMute::Off)));
        assert_eq!(muted_summary(&account.drain()), Some((false, None)));
    }
}
