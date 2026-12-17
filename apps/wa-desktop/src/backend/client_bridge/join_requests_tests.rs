use super::super::session_end::tests::{Account, linked_account, run};
use super::JoinRequest;
use crate::backend::api::{FeatureEvent, GroupEvent};
use crate::model::{AppError, BackendEvent, ChatId};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use whatsapp_rust::{GroupMetadata, GroupParticipant, ParticipantType};

const GROUP: &str = "120363000000000001@g.us";
const OTHER_GROUP: &str = "120363000000000002@g.us";
const ME: &str = "15550100099@s.whatsapp.net";
const MEMBER: &str = "15550100002@s.whatsapp.net";

type Listed = Vec<JoinRequest>;

fn asking() -> Listed {
    vec![JoinRequest {
        member: ChatId::new(MEMBER),
        name: Arc::from("Owen Park"),
        push_name: None,
        requested_at: None,
    }]
}

/// A lookup the test answers when it chooses to.
fn held() -> (
    oneshot::Sender<Listed>,
    impl Future<Output = Result<Listed, AppError>> + Send + 'static,
) {
    let (answer, answered) = oneshot::channel();
    let lookup = async move {
        answered
            .await
            .map_err(|err| AppError::Backend(err.to_string()))
    };
    (answer, lookup)
}

/// Lets the lookups running beside the test publish whatever they have.
async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

fn published(account: &Account) -> Vec<(ChatId, Result<Listed, String>)> {
    account
        .drain()
        .into_iter()
        .filter_map(|event| match event {
            BackendEvent::Feature(feature) => match *feature {
                FeatureEvent::Group(GroupEvent::JoinRequestsLoaded { chat_id, requests }) => {
                    Some((chat_id, requests))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn reviewed_group() -> GroupMetadata {
    let mut me = GroupParticipant::new(ME.parse().expect("jid"));
    me.participant_type = ParticipantType::Admin;
    let mut meta = GroupMetadata::new(GROUP.parse().expect("group"));
    meta.subject = Some("Weekend hikers".to_string());
    meta.description = Some("Trails and maps".to_string());
    meta.membership_approval = true;
    meta.participants = vec![me, GroupParticipant::new(MEMBER.parse().expect("jid"))];
    meta
}

#[test]
fn group_info_is_saved_while_the_request_list_is_still_loading() {
    let account = linked_account("slow_request_list");
    let chat_id = ChatId::new(GROUP);
    let own = [Some(ME.parse().expect("jid"))];

    run(async {
        let unanswered = std::future::pending::<Result<Vec<JoinRequest>, AppError>>();
        tokio::time::timeout(
            Duration::from_secs(5),
            account
                .ctx
                .keep_group_metadata(&chat_id, reviewed_group(), &own, unanswered),
        )
        .await
        .expect("saving the group waited for the request list");
    });

    let details = account
        .ctx
        .store
        .load_chat_details(&chat_id)
        .expect("load")
        .expect("saved group");
    assert_eq!(details.title.as_ref(), "Weekend hikers");
    assert_eq!(
        details.about_or_description.as_deref(),
        Some("Trails and maps")
    );
    assert_eq!(details.participants.len(), 2);
}

#[test]
fn an_older_request_list_never_follows_a_newer_one() {
    let account = linked_account("request_list_order");
    let (group, other) = (ChatId::new(GROUP), ChatId::new(OTHER_GROUP));

    run(async {
        let (first_other, lookup) = held();
        account.ctx.publish_join_requests(&other, lookup).await;
        let (older, lookup) = held();
        account.ctx.publish_join_requests(&group, lookup).await;
        let (newer, lookup) = held();
        account.ctx.publish_join_requests(&group, lookup).await;

        newer.send(Vec::new()).expect("newer lookup still wanted");
        settle().await;
        let _ = older.send(asking());
        first_other.send(asking()).expect("other group unaffected");
        settle().await;
    });

    assert_eq!(
        published(&account),
        [(group, Ok(Vec::new())), (other, Ok(asking()))]
    );
}

#[test]
fn a_list_read_before_an_answer_is_dropped() {
    let account = linked_account("request_list_answered");
    let group = ChatId::new(GROUP);

    run(async {
        let (stale, lookup) = held();
        account.ctx.publish_join_requests(&group, lookup).await;

        account
            .ctx
            .answer_join_request(group.clone(), ChatId::new(MEMBER), true)
            .await;
        let _ = stale.send(asking());
        settle().await;
    });

    assert_eq!(published(&account), []);
}

#[test]
fn losing_admin_rights_drops_the_list_being_loaded() {
    let account = linked_account("request_list_demoted");
    let group = ChatId::new(GROUP);
    let own = [Some(ME.parse().expect("jid"))];
    let mut demoted = reviewed_group();
    demoted.participants = vec![GroupParticipant::new(ME.parse().expect("jid"))];

    run(async {
        let (stale, lookup) = held();
        account.ctx.publish_join_requests(&group, lookup).await;

        account
            .ctx
            .keep_group_metadata(&group, demoted, &own, std::future::pending())
            .await;
        let _ = stale.send(asking());
        settle().await;
    });

    assert_eq!(published(&account), []);
}

#[test]
fn ending_the_connection_drops_the_lists_being_loaded() {
    let mut account = linked_account("request_list_disconnected");
    let group = ChatId::new(GROUP);

    run(async {
        let (stale, lookup) = held();
        account.ctx.publish_join_requests(&group, lookup).await;

        account.ctx.shutdown_bot().await;
        let _ = stale.send(asking());
        settle().await;
    });

    assert_eq!(published(&account), []);
}
