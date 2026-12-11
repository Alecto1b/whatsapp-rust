//! Reading a collection again without touching what the client has stored for it.

use super::*;
use wacore::appstate_sync::Mutation;
use wacore::store::InMemoryBackend;
use wacore::store::traits::AppSyncStore;

impl Client {
    /// Dispatches again what `collection` currently holds for the named `actions` (an action
    /// is the first element of a mutation index, such as `"lock"`), for a consumer that
    /// missed them. The events carry `from_full_sync`.
    ///
    /// The collection is read into a throwaway store. Unlike
    /// [`resync_app_state`](Self::resync_app_state), the client's sync position stays where
    /// it was and no other action is dispatched again, so the replay cannot undo later local
    /// state such as a chat's unread count.
    pub fn replay_app_state<'a>(
        &'a self,
        collection: WAPatchName,
        actions: &'a [&'a str],
    ) -> wacore::runtime::BoxFuture<'a, Result<(), AppStateError>> {
        Box::pin(async move {
            if collection == WAPatchName::Unknown {
                return Err(AppStateError::InvalidRequest(
                    "WAPatchName::Unknown is not a collection that can be read".to_owned(),
                ));
            }
            if !self.await_connection().await {
                return Err(AppStateError::NotConnected);
            }
            let scope = self.sync_scope(None);
            // Held as a patch send holds it, so a sync waits for this to end instead of
            // standing down, and whatever it then reports is dispatched after these records.
            let _held = rt_timeout(
                &*self.runtime,
                APP_STATE_RESERVATION_WAIT,
                self.app_state_syncing
                    .begin(collection, SyncHolder::PatchSend),
            )
            .await
            .map_err(|_| AppStateError::Internal("another writer held the collection".into()))?;
            let (records, version) = self.read_records(collection, actions, scope).await?;
            self.dispatch_collection_mutations(records, collection, version, true, true)
                .await;
            Ok(())
        })
    }

    /// The wanted records of the server's snapshot and the patches after it, oldest first,
    /// with the version they reach.
    async fn read_records(
        &self,
        collection: WAPatchName,
        actions: &[&str],
        scope: SyncScope,
    ) -> Result<(Vec<Mutation>, u64), AppStateSyncFailure> {
        if self.authoritative_app_state()? {
            return Err(AppStateSyncFailureKind::AuthoritativeCannotRestoreSnapshot.into());
        }
        let backend = self.persistence_manager.backend();
        let scratch = Arc::new(InMemoryBackend::new());
        let processor = AppStateProcessor::new(scratch.clone(), self.runtime.clone());
        let mut records = Vec::new();
        let mut version = 0;
        let mut first = true;
        let mut pages = Pagination::default();
        loop {
            self.admits(scope).map_err(|_| ClientError::NotConnected)?;
            if pages.next_page().is_none() {
                return Err(AppStateSyncFailureKind::ReplayUnfinished(collection).into());
            }
            let node = NodeBuilder::new("collection")
                .attr("name", collection.as_str())
                .attr("return_snapshot", if first { "true" } else { "false" })
                .attr("version", version)
                .build();
            let response = self
                .send_iq(app_state_sync_query(vec![node], false, None))
                .await?;
            let (mut list, server_version) =
                wacore::appstate::patch_decode::parse_sync_patch_list_ref(response.get())?;
            let served =
                list.snapshot.is_some() || list.snapshot_ref.is_some() || !list.patches.is_empty();
            if first && !served && list.error.is_none() {
                mark_unserved_nonzero_snapshot(&mut list, server_version, &mut None);
            }
            if list.error.is_some() {
                return Err(AppStateSyncFailureKind::ReplayUnfinished(collection).into());
            }
            let (list, blobs) = self.pre_download_one_external_blobs(list).await;
            let download = external_blob_resolver(&blobs);
            let prepared =
                Box::pin(processor.prepare_metadata_validated_patch_list(list, &download)).await;
            if prepared.is_ready() {
                let missing = processor.get_missing_key_ids(prepared.list()).await?;
                if !self
                    .request_keys_and_wait(missing.clone(), APP_STATE_KEY_REQUEST_TIMEOUT)
                    .await
                {
                    return Err(AppStateSyncFailureKind::DecodeKeysMissing(collection).into());
                }
                for key_id in missing {
                    if let Some(key) = backend.get_sync_key(&key_id).await? {
                        scratch.set_sync_key(&key_id, key).await?;
                    }
                }
            }
            let (mutations, state, list) = processor
                .process_prepared_patch_list(prepared, true)
                .await
                .map_err(from_processing_error)?;
            records.extend(mutations.into_iter().filter(|mutation| {
                mutation
                    .index
                    .first()
                    .is_some_and(|action| actions.contains(&action.as_str()))
            }));
            version = state.version;
            first = false;
            if !list.has_more_patches {
                return Ok((records, version));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wacore::appstate::encode::encode_record;
    use wacore::appstate::hash::HashState;
    use wacore::appstate::keys::expand_app_state_keys;
    use wacore::appstate_sync::AppStateProcessor;
    use wacore::store::traits::AppStateSyncKey;
    use wacore::types::events::ChannelEventHandler;
    use waproto::protobuf::MessageField;

    const KEY_ID: &[u8] = b"replay-key";
    const CHAT: &str = "15550100001@s.whatsapp.net";

    /// One patch from version 0 holding a lock, a read mark and an archive.
    async fn served_patch() -> Vec<u8> {
        let scratch = Arc::new(InMemoryBackend::new());
        scratch.set_sync_key(KEY_ID, key()).await.unwrap();
        let processor =
            AppStateProcessor::new(scratch, Arc::new(crate::runtime_impl::TokioRuntime));
        let mut lock = wa::SyncActionValue::default();
        let mut action = wa::sync_action_value::LockChatAction::default();
        action.locked = Some(true);
        lock.lock_chat_action = MessageField::some(action);
        let mut read = wa::SyncActionValue::default();
        let mut action = wa::sync_action_value::MarkChatAsReadAction::default();
        action.read = Some(true);
        read.mark_chat_as_read_action = MessageField::some(action);
        let mut archive = wa::SyncActionValue::default();
        let mut action = wa::sync_action_value::ArchiveChatAction::default();
        action.archived = Some(true);
        archive.archive_chat_action = MessageField::some(action);

        let keys = expand_app_state_keys(&key().key_data);
        let records = [
            ("lock", lock),
            ("markChatAsRead", read),
            ("archive", archive),
        ]
        .into_iter()
        .map(|(name, mut value)| {
            value.timestamp = Some(1_700_000_000_000);
            let index = format!(r#"["{name}","{CHAT}"]"#);
            encode_record(
                wa::syncd_mutation::SyncdOperation::Set,
                index.as_bytes(),
                &value,
                &keys,
                KEY_ID,
                &[7; 16],
                3,
            )
            .0
        })
        .collect();
        let (patch, base) = processor
            .build_patch(WAPatchName::RegularLow.as_str(), records)
            .await
            .unwrap();
        assert_eq!(base, 0);
        let mut patch = waproto::codec::syncd_patch_decode(&patch).unwrap();
        patch.version.get_or_insert_default().version = Some(1);
        waproto::codec::syncd_patch_to_vec(&patch)
    }

    fn key() -> AppStateSyncKey {
        AppStateSyncKey {
            key_data: vec![5; 32],
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_replay_announces_only_what_was_asked_and_keeps_the_sync_position() {
        let (client, transport) = crate::test_utils::create_iq_test_client().await;
        client.set_logged_in_for_test(true, Ordering::Relaxed);
        client.authenticated_generation.store(
            client.connection_generation.load(Ordering::SeqCst),
            Ordering::SeqCst,
        );
        let backend = client.persistence_manager.backend();
        backend.set_sync_key(KEY_ID, key()).await.unwrap();
        let stored = HashState {
            version: 7,
            ..Default::default()
        };
        backend
            .set_version(WAPatchName::RegularLow.as_str(), stored)
            .await
            .unwrap();
        let (handler, events) = ChannelEventHandler::new();
        let _subscription = client.subscribe_handler(handler);
        let patch = served_patch().await;

        let server = async {
            let node = crate::test_utils::decode_sent_iq(&transport, 0).await;
            let node = node.get();
            let id = node.attrs().optional_string("id").unwrap();
            let collection = node
                .get_optional_child("sync")
                .and_then(|sync| sync.get_optional_child("collection"))
                .unwrap();
            for (attr, expected) in [("return_snapshot", "true"), ("version", "0")] {
                assert_eq!(
                    collection.attrs().optional_string(attr).as_deref(),
                    Some(expected)
                );
            }
            let patches = NodeBuilder::new("patches")
                .children([NodeBuilder::new("patch").bytes(patch).build()])
                .build();
            let answered = NodeBuilder::new("collection")
                .attr("name", WAPatchName::RegularLow.as_str())
                .children([patches])
                .build();
            crate::test_utils::answer_iq(
                &client,
                &id,
                &NodeBuilder::new("iq")
                    .attr("type", "result")
                    .attr("id", id.as_ref())
                    .attr("from", "s.whatsapp.net")
                    .children([NodeBuilder::new("sync").children([answered]).build()])
                    .build(),
            )
            .await;
        };
        let (replayed, ()) = futures::join!(
            client.replay_app_state(WAPatchName::RegularLow, &["lock"]),
            server
        );
        replayed.unwrap();

        let seen: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
        let [event] = seen.as_slice() else {
            panic!("expected only the lock, got {seen:?}");
        };
        let Event::LockChatUpdate(update) = &**event else {
            panic!("expected the lock, got {event:?}");
        };
        assert_eq!(update.jid.to_string(), CHAT);
        assert_eq!(update.action.locked, Some(true));
        assert!(update.from_full_sync);
        let kept = backend
            .get_version(WAPatchName::RegularLow.as_str())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.version, 7);
    }
}
