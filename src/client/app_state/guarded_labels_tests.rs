use super::send_patch_response_tests::{
    collection_error_result, empty_sync_result, iq_error_result, seed_collection,
};
use super::*;

async fn seeded_client() -> (
    Arc<Client>,
    Arc<crate::transport::mock::CapturingMockTransport>,
) {
    let (client, transport) = crate::test_utils::create_iq_test_client().await;
    crate::test_utils::authenticate_iq_test_client(&client);
    seed_collection(&client, "regular").await;
    (client, transport)
}

fn spawn_guarded_add(
    client: &Arc<Client>,
) -> tokio::task::JoinHandle<Result<crate::LabelWriteOutcome, AppStateError>> {
    let client = Arc::clone(client);
    tokio::spawn(async move {
        let labels = client.labels();
        let guard = labels.guard().unwrap();
        guard
            .add_chat_label("label", &"1234567@s.whatsapp.net".parse().unwrap())
            .await
    })
}

fn advance_generation(client: &Client) {
    let next = client.connection_generation.fetch_add(1, Ordering::SeqCst) + 1;
    client
        .authenticated_generation
        .store(next, Ordering::SeqCst);
}

fn replace_socket(client: &Client) -> Arc<crate::transport::mock::CapturingMockTransport> {
    let transport = Arc::new(crate::transport::mock::CapturingMockTransport::new());
    let socket = NoiseSocket::new(
        Arc::clone(&client.runtime),
        Arc::clone(&transport) as Arc<dyn crate::transport::Transport>,
        wacore::handshake::NoiseCipher::new(&[0; 32]).unwrap(),
        wacore::handshake::NoiseCipher::new(&[0; 32]).unwrap(),
    );
    *client.noise_socket.lock().unwrap() = Some(Arc::new(socket));
    transport
}

#[tokio::test]
async fn retired_guard_rejects_all_label_operations() {
    let (client, transport) = crate::test_utils::create_iq_test_client().await;
    crate::test_utils::authenticate_iq_test_client(&client);
    let labels = client.labels();
    let guard = labels.guard().unwrap();
    let chat: Jid = "1234567@s.whatsapp.net".parse().unwrap();
    advance_generation(&client);
    assert!(matches!(
        guard.view().await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard.create_label("a", "Example", 1).await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard
            .write_label(&crate::ChatLabel::new("a", "Example"))
            .await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard.delete_label("a").await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard.add_chat_label("a", &chat).await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard.remove_chat_label("a", &chat).await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(matches!(
        guard
            .apply_chat_labels(&[crate::ChatLabelChange::Add {
                label_id: "a",
                chat_jid: &chat
            }])
            .await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(transport.sent().is_empty());
}

#[tokio::test]
async fn guarded_definition_write_preserves_metadata_and_field_presence() {
    for list_type in [Some(5), Some(0), None] {
        let (client, transport) = crate::test_utils::create_iq_test_client().await;
        crate::test_utils::authenticate_iq_test_client(&client);
        let key_id = seed_collection(&client, "regular").await;
        let mut label = crate::ChatLabel::new("42", "Renamed list");
        if list_type.is_some() {
            label.color = Some(0);
            label.predefined_id = Some(0);
            label.order_index = Some(17);
            label.is_active = Some(false);
            label.list_type = list_type;
            label.is_immutable = Some(false);
            label.mute_end_time_ms = Some(0);
        }
        label.action_timestamp_ms = Some(1);
        let expected = label.clone();
        let earliest = client.runtime.wall_time_millis();
        let task = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.labels().guard().unwrap().write_label(&label).await })
        };
        let iq = crate::test_utils::decode_sent_iq(&transport, 0).await;
        let node = iq.get().to_owned();
        let id = node.attrs().optional_string("id").unwrap().into_owned();
        let patch = node
            .get_optional_child_by_tag(&["sync", "collection", "patch"])
            .unwrap();
        let wacore_binary::NodeContent::Bytes(bytes) = patch.content.as_ref().unwrap() else {
            panic!("patch bytes")
        };
        let patch = waproto::codec::syncd_patch_decode(bytes).unwrap();
        assert_eq!(patch.mutations.len(), 1);
        let mutation = &patch.mutations[0];
        let keys = wacore::appstate::expand_app_state_keys(&[5u8; 32]);
        let (decoded, _) = wacore::appstate::decode_record(
            mutation.operation.unwrap().as_known().unwrap(),
            mutation.record.as_option().unwrap(),
            &keys,
            &key_id,
            true,
        )
        .unwrap();
        assert_eq!(decoded.index, ["label_edit", "42"]);
        let value = decoded.action_value.as_ref().unwrap();
        assert_eq!(value.label_edit_action.deleted, Some(false));
        let latest = client.runtime.wall_time_millis();
        assert!(
            value
                .timestamp
                .is_some_and(|timestamp| (earliest..=latest).contains(&timestamp))
        );
        let ops = wacore::appstate_sync::extract_label_ops(&[decoded]);
        let [wacore::types::labels::LabelMutationOp::UpsertLabel(actual)] = ops.as_slice() else {
            panic!("one label definition")
        };
        let mut expected = expected;
        expected.action_timestamp_ms = actual.action_timestamp_ms;
        assert_eq!(actual, &expected);
        crate::test_utils::answer_iq(&client, &id, &empty_sync_result(&id, "regular")).await;
        let resync = crate::test_utils::decode_sent_iq(&transport, 1).await;
        let id = resync
            .get()
            .attrs()
            .optional_string("id")
            .unwrap()
            .into_owned();
        crate::test_utils::answer_iq(&client, &id, &iq_error_result(&id)).await;
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .unwrap()
                .unwrap(),
            Ok(crate::LabelWriteOutcome::SyncPending)
        ));
    }
}

#[tokio::test]
async fn guarded_label_detects_socket_replacement_with_same_generation() {
    let (client, transport) = crate::test_utils::create_iq_test_client().await;
    crate::test_utils::authenticate_iq_test_client(&client);
    let labels = client.labels();
    let guard = labels.guard().unwrap();
    let old_socket = client.get_noise_socket().unwrap();
    let replacement = replace_socket(&client);
    assert!(matches!(
        guard
            .add_chat_label("label", &"1234567@s.whatsapp.net".parse().unwrap())
            .await,
        Err(AppStateError::StaleConnection)
    ));
    assert!(transport.sent().is_empty());
    assert!(replacement.sent().is_empty());
    drop(old_socket);
}

#[tokio::test]
async fn guarded_label_conflict_cannot_retry_on_new_connection() {
    let (client, transport) = seeded_client().await;
    let task = spawn_guarded_add(&client);
    let request = crate::test_utils::decode_sent_iq(&transport, 0).await;
    let id = request
        .get()
        .attrs()
        .optional_string("id")
        .unwrap()
        .into_owned();
    advance_generation(&client);
    crate::test_utils::answer_iq(
        &client,
        &id,
        &collection_error_result(&id, "regular", "409"),
    )
    .await;
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(result, Err(AppStateError::StaleConnection)));
    assert_eq!(transport.sent().len(), 1);
}

#[tokio::test]
async fn guarded_label_batch_sends_one_patch_with_distinct_mutations() {
    let (client, transport) = crate::test_utils::create_iq_test_client().await;
    crate::test_utils::authenticate_iq_test_client(&client);
    let key_id = seed_collection(&client, "regular").await;
    let task = {
        let client = Arc::clone(&client);
        tokio::spawn(async move {
            let labels = client.labels();
            let guard = labels.guard().unwrap();
            let chat_a = "1234567@s.whatsapp.net".parse().unwrap();
            let chat_b = "2345678@s.whatsapp.net".parse().unwrap();
            guard
                .apply_chat_labels(&[
                    crate::ChatLabelChange::Add {
                        label_id: "a",
                        chat_jid: &chat_a,
                    },
                    crate::ChatLabelChange::Remove {
                        label_id: "b",
                        chat_jid: &chat_b,
                    },
                ])
                .await
        })
    };
    let iq = crate::test_utils::decode_sent_iq(&transport, 0).await;
    let node = iq.get().to_owned();
    let id = node.attrs().optional_string("id").unwrap().into_owned();
    let patch = node
        .get_optional_child_by_tag(&["sync", "collection", "patch"])
        .unwrap();
    let wacore_binary::NodeContent::Bytes(bytes) = patch.content.as_ref().unwrap() else {
        panic!("patch bytes")
    };
    let patch = waproto::codec::syncd_patch_decode(bytes).unwrap();
    assert_eq!(patch.mutations.len(), 2);
    let keys = wacore::appstate::expand_app_state_keys(&[5u8; 32]);
    for (mutation, expected_index, expected_labeled) in patch
        .mutations
        .iter()
        .zip([
            (vec!["label_jid", "a", "1234567@s.whatsapp.net"], true),
            (vec!["label_jid", "b", "2345678@s.whatsapp.net"], false),
        ])
        .map(|(mutation, (index, labeled))| (mutation, index, labeled))
    {
        let op = mutation.operation.unwrap().as_known().unwrap();
        let (decoded, _) = wacore::appstate::decode_record(
            op,
            mutation.record.as_option().unwrap(),
            &keys,
            &key_id,
            true,
        )
        .unwrap();
        assert_eq!(decoded.index, expected_index);
        assert_eq!(
            decoded
                .action_value
                .unwrap()
                .label_association_action
                .labeled,
            Some(expected_labeled)
        );
    }
    crate::test_utils::answer_iq(&client, &id, &empty_sync_result(&id, "regular")).await;
    let resync = crate::test_utils::decode_sent_iq(&transport, 1).await;
    let id = resync
        .get()
        .attrs()
        .optional_string("id")
        .unwrap()
        .into_owned();
    crate::test_utils::answer_iq(&client, &id, &iq_error_result(&id)).await;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap(),
        Ok(crate::LabelWriteOutcome::SyncPending)
    ));
    assert_eq!(transport.sent().len(), 2);
}

#[tokio::test]
async fn guarded_label_batch_rejects_duplicate_wire_indexes() {
    let (client, transport) = crate::test_utils::create_iq_test_client().await;
    crate::test_utils::authenticate_iq_test_client(&client);
    let labels = client.labels();
    let guard = labels.guard().unwrap();
    let first: Jid = "1234567@s.whatsapp.net".parse().unwrap();
    let mut second = first.clone();
    second.integrator = 1;
    assert_ne!(first, second);
    assert_eq!(first.to_string(), second.to_string());
    let result = guard
        .apply_chat_labels(&[
            crate::ChatLabelChange::Add {
                label_id: "a",
                chat_jid: &first,
            },
            crate::ChatLabelChange::Remove {
                label_id: "a",
                chat_jid: &second,
            },
        ])
        .await;
    assert!(matches!(result, Err(AppStateError::InvalidRequest(_))));
    assert!(matches!(
        guard.apply_chat_labels(&[]).await,
        Err(AppStateError::InvalidRequest(_))
    ));
    assert!(transport.sent().is_empty());
}

#[tokio::test]
async fn guarded_label_write_reports_synced_only_after_projection_advances() {
    let (client, transport) = seeded_client().await;
    client
        .persistence_manager
        .backend()
        .set_version_with_labels(
            "regular",
            wacore::appstate::hash::HashState {
                version: 7,
                bootstrapped: true,
                ..Default::default()
            },
            Some(wacore::types::labels::LabelCommit {
                replace: true,
                ops: &[wacore::types::labels::LabelMutationOp::UpsertLabel(
                    crate::ChatLabel::new("label", "Example"),
                )],
            }),
        )
        .await
        .unwrap();
    let task = spawn_guarded_add(&client);
    let request = crate::test_utils::decode_sent_iq(&transport, 0).await;
    let node = request.get().to_owned();
    let id = node.attrs().optional_string("id").unwrap().into_owned();
    let patch = node
        .get_optional_child_by_tag(&["sync", "collection", "patch"])
        .unwrap();
    let wacore_binary::NodeContent::Bytes(bytes) = patch.content.as_ref().unwrap() else {
        panic!("patch bytes")
    };
    let mut patch = waproto::codec::syncd_patch_decode(bytes).unwrap();
    patch.version.get_or_insert_default().version = Some(8);
    let patch = waproto::codec::syncd_patch_to_vec(&patch);
    crate::test_utils::answer_iq(&client, &id, &empty_sync_result(&id, "regular")).await;
    let resync = crate::test_utils::decode_sent_iq(&transport, 1).await;
    let id = resync
        .get()
        .attrs()
        .optional_string("id")
        .unwrap()
        .into_owned();
    let response = NodeBuilder::new("iq")
        .attr("type", "result")
        .attr("id", id.as_str())
        .attr("from", "s.whatsapp.net")
        .children([NodeBuilder::new("sync")
            .children([NodeBuilder::new("collection")
                .attr("name", "regular")
                .attr("version", "8")
                .children([NodeBuilder::new("patches")
                    .children([NodeBuilder::new("patch").bytes(patch).build()])
                    .build()])
                .build()])
            .build()])
        .build();
    crate::test_utils::answer_iq(&client, &id, &response).await;
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(result, Ok(crate::LabelWriteOutcome::Synced)));
    let view = client.labels().view().await.unwrap();
    assert_eq!(view.verified_version(), Some(8));
    assert_eq!(view.memberships.len(), 1);
    assert_eq!(view.memberships[0].label_id, "label");
}
