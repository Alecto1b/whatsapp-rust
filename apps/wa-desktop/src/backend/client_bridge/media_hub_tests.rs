use super::super::send::Outbound;
use super::super::session_end::tests::linked_account;
use crate::backend::api::{FeatureCommand, FeatureEvent};
use crate::model::{
    BackendEvent, ChatId, HubFilter, HubQuery, HubSection, HubSort, HubTab, HubTicket,
    MessageContent, SentBy,
};
use std::sync::Arc;
use std::time::Duration;
use waproto::whatsapp as wa;

const MAYA: &str = "15550100001@s.whatsapp.net";
const DAY: u32 = 86_400;

fn links() -> HubQuery {
    HubQuery {
        tab: HubTab::Links,
        sort: HubSort::Newest,
        sent_by: SentBy::All,
        filter: HubFilter::Everything,
        after: None,
        limit: 100,
    }
}

#[test]
fn a_hub_query_does_not_hold_up_the_command_loop() {
    let account = linked_account("hub_query");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .expect("runtime");

    runtime.block_on(async {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let busy = tokio::task::spawn_blocking(move || held.recv());
        let ticket = HubTicket {
            generation: 1,
            section: HubSection::Listing,
            append: false,
        };
        let command = FeatureCommand::LoadMediaHub {
            ticket,
            query: links(),
        };

        tokio::time::timeout(Duration::from_secs(5), account.ctx.handle_feature(command))
            .await
            .expect("the loop waited for the query");
        release.send(()).expect("release");
        busy.await.expect("join").expect("released");

        let answered = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let answered = account.drain().into_iter().any(|event| {
                    matches!(
                        event,
                        BackendEvent::Feature(feature) if matches!(
                            *feature,
                            FeatureEvent::MediaHubLoaded { ticket: answer, page: Ok(_) }
                                if answer == ticket
                        )
                    )
                });
                if answered {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(answered.is_ok(), "no page came back");
    });
}

#[tokio::test]
async fn what_is_sent_from_here_takes_the_chat_timer() {
    let account = linked_account("hub_sent_timer");
    let chat_id = ChatId::from(MAYA);
    account
        .ctx
        .store
        .set_chat_timer(&chat_id, DAY)
        .expect("timer");

    account
        .ctx
        .publish_outbound(
            Outbound {
                chat_id,
                message_id: Arc::from("sent"),
                content: MessageContent::Text("https://example.com".to_string()),
                is_forwarded: false,
                sender: None,
                audience: Vec::new(),
            },
            &wa::Message::default(),
        )
        .await
        .expect("publish");

    let listed = |now| {
        account
            .ctx
            .store
            .query_media_hub(&links(), now)
            .expect("query")
            .items
            .len()
    };
    let now = wacore::time::now_secs();
    assert_eq!(listed(now), 1);
    assert_eq!(listed(now + i64::from(DAY) + 1), 0);
}
