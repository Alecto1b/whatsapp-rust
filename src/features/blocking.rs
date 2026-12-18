//! Blocking feature for managing blocked contacts.
//!
//! This module provides high-level APIs for blocking and unblocking contacts.
//! Protocol-level types are defined in `wacore::iq::blocklist`.

use crate::client::Client;
use crate::request::IqError;
use log::debug;
use std::sync::{Arc, Weak, atomic::Ordering};
use thiserror::Error;
pub use wacore::iq::blocklist::BlocklistEntry;
use wacore::iq::blocklist::{GetBlocklistSpec, UpdateBlocklistSpec};
use wacore::iq::spec::IqSpec;
use wacore::socket::noise_socket::NoiseSocket;
use wacore_binary::Jid;

/// Opaque owner/connection receipt for delayed blocklist work. Keeping a receipt
/// does not keep a retired transport alive. Debug deliberately omits the owner.
#[derive(Clone)]
pub struct BlocklistSession {
    owner: Arc<str>,
    generation: u64,
    socket: Weak<NoiseSocket>,
}
impl std::fmt::Debug for BlocklistSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlocklistSession").finish_non_exhaustive()
    }
}
impl PartialEq for BlocklistSession {
    fn eq(&self, rhs: &Self) -> bool {
        self.generation == rhs.generation
            && self.owner == rhs.owner
            && self.socket.ptr_eq(&rhs.socket)
    }
}
impl Eq for BlocklistSession {}
impl BlocklistSession {
    /// Compare this receipt with the account shown in the UI.
    pub fn belongs_to(&self, owner: &str) -> bool {
        self.owner.as_ref() == owner
    }
}

/// Error returned by blocklist operations.
#[derive(Error)]
#[non_exhaustive]
pub enum BlockingError {
    /// The IQ to the server failed (transport, timeout, server rejection).
    #[error("{0}")]
    Iq(#[from] IqError),
    /// The target JID is not a user JID, or has no resolvable LID↔PN mapping
    /// (modern WA requires both sides for a block).
    #[error("invalid blocklist target: {0}")]
    InvalidJid(String),
    /// The LID/PN store lookup failed.
    #[error("{0}")]
    Store(#[from] wacore::store::error::StoreError),
}

impl std::fmt::Debug for BlockingError {
    #[inline(never)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

/// Feature handle for blocklist operations.
pub struct Blocking<'a> {
    client: &'a Client,
}

impl<'a> Blocking<'a> {
    pub(crate) fn new(client: &'a Client) -> Self {
        Self { client }
    }

    /// Resolve `bare` (LID or PN) into the `(lid, pn)` pair the server expects
    /// on blocklist stanzas.
    async fn resolve_lid_pn(&self, bare: Jid) -> Result<(Jid, Jid), BlockingError> {
        if bare.user.is_empty() || !(bare.is_lid() || bare.is_pn()) {
            return Err(BlockingError::InvalidJid(
                "jid is neither PN nor LID".into(),
            ));
        }
        let entry = self.client.get_lid_pn_entry(&bare).await?.ok_or_else(|| {
            BlockingError::InvalidJid("no LID↔PN mapping for provided jid".into())
        })?;
        Ok(if bare.is_lid() {
            (bare, Jid::pn(&*entry.phone_number))
        } else {
            (Jid::lid(&*entry.lid), bare)
        })
    }

    /// Capture an authenticated, reachable session. Anonymous or changing
    /// connections cannot authorize a subsequent mutation.
    pub fn session(&self) -> Option<BlocklistSession> {
        let g = self.client.connection_generation.load(Ordering::SeqCst);
        let socket = self.client.get_noise_socket().ok()?;
        let owner = self
            .client
            .pn()
            .or_else(|| self.client.lid())?
            .to_non_ad_string();
        (!self.client.is_terminal()
            && self.client.can_reach_server()
            && self.client.connection_generation.load(Ordering::SeqCst) == g)
            .then(|| BlocklistSession {
                owner: owner.into(),
                generation: g,
                socket: Arc::downgrade(&socket),
            })
    }

    /// Read the list only on the captured connection.
    pub async fn get_blocklist_in_session(
        &self,
        scope: &BlocklistSession,
    ) -> Result<Vec<BlocklistEntry>, BlockingError> {
        self.execute_in_session(scope, GetBlocklistSpec).await
    }

    /// Change a block on the captured connection only; resolving a PN/LID
    /// mapping may await disk, so the socket is revalidated after resolution.
    pub async fn set_in_session(
        &self,
        scope: &BlocklistSession,
        jid: &Jid,
        blocked: bool,
    ) -> Result<(), BlockingError> {
        if self.session().as_ref() != Some(scope) {
            return Err(IqError::NotConnected.into());
        }
        let bare = jid.to_non_ad();
        if !(bare.is_lid() || bare.is_pn()) {
            return Err(BlockingError::InvalidJid("not a user JID".into()));
        }
        let spec = if blocked {
            let (lid, pn) = self.resolve_lid_pn(bare).await?;
            UpdateBlocklistSpec::block_with_pn(&lid, &pn)
        } else {
            let lid = if bare.is_lid() {
                bare
            } else {
                self.resolve_lid_pn(bare).await?.0
            };
            UpdateBlocklistSpec::unblock(&lid)
        };
        self.execute_in_session(scope, spec).await
    }

    async fn execute_in_session<S: IqSpec>(
        &self,
        scope: &BlocklistSession,
        spec: S,
    ) -> Result<S::Response, BlockingError> {
        if self.session().as_ref() != Some(scope) {
            return Err(IqError::NotConnected.into());
        }
        let socket = scope.socket.upgrade().ok_or(IqError::NotConnected)?;
        let response = self
            .client
            .send_blocklist_iq_in_scope(spec.build_iq(), scope.generation, socket)
            .await?;
        if self.session().as_ref() != Some(scope) {
            return Err(IqError::NotConnected.into());
        }
        spec.parse_response(response.get())
            .map_err(|e| IqError::ParseError(Box::new(e)).into())
    }

    /// Block a contact. Accepts either LID or PN; the wire stanza always
    /// carries both (`jid=LID, pn_jid=PN`) — modern WA rejects PN-only blocks.
    pub async fn block(&self, jid: &Jid) -> Result<(), BlockingError> {
        debug!(target: "Blocking", "Blocking contact");
        let (lid_jid, pn_jid) = self.resolve_lid_pn(jid.to_non_ad()).await?;
        self.client
            .execute(UpdateBlocklistSpec::block_with_pn(&lid_jid, &pn_jid))
            .await?;
        debug!(target: "Blocking", "Successfully blocked contact");
        Ok(())
    }

    /// Unblock a contact. Stanza only needs the LID, but PN input is accepted
    /// and resolved through the mapping.
    pub async fn unblock(&self, jid: &Jid) -> Result<(), BlockingError> {
        debug!(target: "Blocking", "Unblocking contact");
        // The unblock stanza only needs the LID, so a LID input must not require a
        // PN↔LID mapping (resolve_lid_pn hard-fails when none exists).
        let bare = jid.to_non_ad();
        let lid_jid = if bare.is_lid() {
            bare
        } else {
            self.resolve_lid_pn(bare).await?.0
        };
        self.client
            .execute(UpdateBlocklistSpec::unblock(&lid_jid))
            .await?;
        debug!(target: "Blocking", "Successfully unblocked contact");
        Ok(())
    }

    /// Get the full blocklist.
    pub async fn get_blocklist(&self) -> Result<Vec<BlocklistEntry>, BlockingError> {
        debug!(target: "Blocking", "Fetching blocklist...");
        let entries = self.client.execute(GetBlocklistSpec).await?;
        debug!(target: "Blocking", "Fetched {} blocked contacts", entries.len());
        Ok(entries)
    }

    /// Check if a contact is blocked.
    ///
    /// Ignores device IDs while preserving the PN/LID namespace. The other
    /// namespace is checked only when an explicit LID↔PN mapping is available.
    /// Non-PN/LID targets are rejected before sending an IQ; mapping lookup
    /// failures are returned rather than treated as an absent mapping.
    pub async fn is_blocked(&self, jid: &Jid) -> Result<bool, BlockingError> {
        self.is_blocked_with(jid, None).await
    }

    /// Authorize at most two received voice-note senders (and the direct chat
    /// peer). One current blocklist read for the pair, not one per sender.
    pub async fn voice_sources_unblocked_in_session(
        &self,
        scope: &BlocklistSession,
        targets: &[Jid],
    ) -> Result<bool, BlockingError> {
        if self.session().as_ref() != Some(scope) {
            return Err(IqError::NotConnected.into());
        }
        if targets.is_empty() || targets.len() > 3 {
            return Ok(false);
        }
        let mut candidates: Vec<(Jid, Option<Jid>)> = vec![];
        for target in targets {
            let jid = target.to_non_ad();
            if jid.user.is_empty() || !(jid.is_pn() || jid.is_lid()) {
                return Ok(false);
            }
            if candidates
                .iter()
                .any(|(a, b)| a == &jid || b.as_ref() == Some(&jid))
            {
                continue;
            }
            let mapped = self.client.get_lid_pn_entry(&jid).await?.map(|e| {
                if jid.is_lid() {
                    Jid::pn(&*e.phone_number)
                } else {
                    Jid::lid(&*e.lid)
                }
            });
            candidates.push((jid, mapped));
        }
        let list = self.get_blocklist_in_session(scope).await?;
        Ok(voice_sources_clear(&candidates, &list))
    }

    /// Read the authoritative membership of one contact without leaving the
    /// captured socket, preserving PN/LID alias handling of the ordinary read.
    pub async fn is_blocked_in_session(
        &self,
        scope: &BlocklistSession,
        jid: &Jid,
    ) -> Result<bool, BlockingError> {
        if self.session().as_ref() != Some(scope) {
            return Err(IqError::NotConnected.into());
        }
        self.is_blocked_with(jid, Some(scope)).await
    }

    async fn is_blocked_with(
        &self,
        jid: &Jid,
        scope: Option<&BlocklistSession>,
    ) -> Result<bool, BlockingError> {
        let bare = jid.to_non_ad();
        if (scope.is_some() && bare.user.is_empty()) || !(bare.is_lid() || bare.is_pn()) {
            return Err(BlockingError::InvalidJid(
                "jid is neither PN nor LID".into(),
            ));
        }
        let mapping = self.client.get_lid_pn_entry(&bare).await?;
        let alternative = mapping.map(|entry| {
            if bare.is_lid() {
                Jid::pn(&*entry.phone_number)
            } else {
                Jid::lid(&*entry.lid)
            }
        });
        let blocklist = match scope {
            Some(scope) => self.get_blocklist_in_session(scope).await?,
            None => self.get_blocklist().await?,
        };
        if scope.is_some() {
            return scoped_membership(&bare, alternative.as_ref(), &blocklist).ok_or_else(|| {
                BlockingError::InvalidJid("cannot establish blocked-contact identity".into())
            });
        }
        Ok(blocklist.into_iter().any(|entry| {
            let entry = entry.jid.into_non_ad();
            entry == bare || alternative.as_ref() == Some(&entry)
        }))
    }
}

/// None if an opposite-namespace entry has no verified mapping. A confirmed
/// exact match remains positive even if other entries have unknown identities.
fn scoped_membership(who: &Jid, alias: Option<&Jid>, entries: &[BlocklistEntry]) -> Option<bool> {
    let mut ambiguous = false;
    for entry in entries {
        let other = entry.jid.to_non_ad();
        if &other == who || alias == Some(&other) {
            return Some(true);
        }
        ambiguous |= !(other.is_pn() || other.is_lid())
            || other.user.is_empty()
            || (alias.is_none() && other.is_lid() != who.is_lid());
    }
    (!ambiguous).then_some(false)
}

fn voice_sources_clear(candidates: &[(Jid, Option<Jid>)], entries: &[BlocklistEntry]) -> bool {
    !candidates.is_empty()
        && candidates
            .iter()
            .all(|(who, alias)| scoped_membership(who, alias.as_ref(), entries) == Some(false))
}

impl Client {
    /// Access blocking operations.
    pub fn blocking(&self) -> Blocking<'_> {
        Blocking::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lid_pn_cache::{LearningSource, LidPnEntry};
    use crate::test_utils::{answer_iq, create_iq_test_client, decode_sent_iq};
    use wacore_binary::builder::NodeBuilder;

    #[test]
    fn group_authorization_needs_every_sender_and_unambiguous_aliases() {
        let pn = Jid::pn("15550100001");
        let lid = Jid::lid("10001");
        let other = Jid::pn("15550100002");
        let other_lid = Jid::lid("10002");
        let sources = [
            (pn.clone(), Some(lid.clone())),
            (other_lid.clone(), Some(other.clone())),
        ];
        let entry = |jid| BlocklistEntry {
            jid,
            timestamp: None,
        };
        assert!(voice_sources_clear(&sources, &[]));
        assert!(voice_sources_clear(&sources, &[entry(Jid::lid("10003"))]));
        for blocked in [pn, lid, other.clone(), other_lid] {
            assert!(!voice_sources_clear(&sources, &[entry(blocked)]));
        }
        assert!(!voice_sources_clear(
            &[(other, None)],
            &[entry(Jid::lid("10004"))]
        ));
        assert!(!voice_sources_clear(&[], &[]));
    }

    async fn identify_mock(client: &Arc<Client>) {
        client
            .persistence_manager
            .process_command(crate::store::commands::DeviceCommand::SetId(Some(
                "15550100001:2@s.whatsapp.net".parse().expect("fixture jid"),
            )))
            .await;
        crate::test_utils::authenticate_iq_test_client(client);
    }

    #[tokio::test]
    async fn confirmed_receipt_cannot_send_on_replaced_socket_or_new_generation() {
        let (a, first) = create_iq_test_client().await;
        let (b, replacement) = create_iq_test_client().await;
        identify_mock(&a).await;
        identify_mock(&b).await;
        let scope = a.blocking().session().expect("authenticated mock");
        assert!(scope.belongs_to("15550100001@s.whatsapp.net"));
        let row = Jid::lid("15550100003");
        assert!(
            b.blocking()
                .set_in_session(&scope, &row, false)
                .await
                .is_err()
        );
        assert!(b.blocking().get_blocklist_in_session(&scope).await.is_err());
        a.advance_generation_for_test(1, Ordering::SeqCst);
        crate::test_utils::authenticate_iq_test_client(&a);
        assert!(
            a.blocking()
                .set_in_session(&scope, &row, false)
                .await
                .is_err()
        );
        assert!(first.sent().is_empty());
        assert!(replacement.sent().is_empty());
    }

    #[tokio::test]
    async fn result_received_after_retirement_does_not_confirm_blocklist_write() {
        let (client, transport) = create_iq_test_client().await;
        identify_mock(&client).await;
        let receipt = client.blocking().session().expect("authenticated mock");
        let pending = {
            let client = client.clone();
            tokio::spawn(async move {
                client
                    .blocking()
                    .set_in_session(&receipt, &Jid::lid("15550100003"), false)
                    .await
            })
        };
        let request = decode_sent_iq(&transport, 0).await;
        let id = request
            .get()
            .get_attr("id")
            .expect("request ID")
            .as_str()
            .into_owned();
        client.advance_generation_for_test(1, Ordering::SeqCst);
        crate::test_utils::authenticate_iq_test_client(&client);
        let reply = NodeBuilder::new("iq")
            .attr("id", id.as_str())
            .attr("type", "result")
            .build();
        answer_iq(&client, &id, &reply).await;
        assert!(pending.await.expect("join").is_err());
        assert_eq!(transport.sent().len(), 1);
    }

    #[tokio::test]
    async fn invalid_query_rejected_before_iq() {
        let (client, transport) = create_iq_test_client().await;
        for target in ["15555550100@g.us", "status@broadcast", "123@newsletter"] {
            let jid = target.parse().unwrap();
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                client.blocking().is_blocked(&jid),
            )
            .await
            .expect("invalid targets must fail without waiting for an IQ response");
            assert!(matches!(result, Err(BlockingError::InvalidJid(_))));
        }
        assert!(transport.sent().is_empty());
    }

    #[tokio::test]
    async fn mapping_backend_failure_is_returned_before_iq() {
        let uri = format!(
            "file:blocking_mapping_failure_{}?mode=memory&cache=shared",
            uuid::Uuid::new_v4()
        );
        let backend = std::sync::Arc::new(crate::store::SqliteStore::open(&uri).await.unwrap());
        let (client, transport) =
            crate::test_utils::create_iq_test_client_with_backend(backend).await;
        tokio::task::spawn_blocking(move || {
            use diesel::{Connection, connection::SimpleConnection};
            let mut conn = diesel::SqliteConnection::establish(&uri).unwrap();
            conn.batch_execute("DROP TABLE lid_pn_mapping").unwrap();
        })
        .await
        .unwrap();

        for jid in [Jid::pn("15555550100"), Jid::lid("100000000000001")] {
            let error = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                client.blocking().is_blocked(&jid),
            )
            .await
            .expect("lookup failure must return without waiting for an IQ")
            .unwrap_err();
            let BlockingError::Store(_cause) = error else {
                panic!("expected the mapping backend error, got {error:?}");
            };
        }
        assert!(transport.sent().is_empty());
    }

    #[tokio::test]
    async fn blocklist_query_preserves_namespace_and_resolves_explicit_mapping() {
        let (client, transport) = create_iq_test_client().await;
        let pn = Jid::pn("15555550100");
        let lid = Jid::lid("100000000000001");
        let cases = [
            (pn.clone(), Jid::lid(&*pn.user), false),
            (lid.clone(), Jid::pn(&*lid.user), false),
            (
                pn.clone(),
                format!("{}@g.us", pn.user).parse().unwrap(),
                false,
            ),
            (pn.with_device(7), pn.with_device(2), true),
            (lid.with_device(3), lid.with_device(8), true),
            (pn.clone(), lid.clone(), false),
            (pn.with_device(4), lid.with_device(2), true),
            (lid.with_device(5), pn.with_device(3), true),
        ];
        for (index, (query, blocked, expected)) in cases.into_iter().enumerate() {
            if index == 6 {
                client
                    .lid_pn_cache
                    .add(&LidPnEntry::new(
                        lid.user.to_string(),
                        pn.user.to_string(),
                        LearningSource::Usync,
                    ))
                    .await;
            }
            let task = {
                let client = client.clone();
                tokio::spawn(async move { client.blocking().is_blocked(&query).await })
            };
            let request = decode_sent_iq(&transport, index).await;
            let id = request
                .get()
                .attrs()
                .optional_string("id")
                .unwrap()
                .into_owned();
            let response = NodeBuilder::new("iq")
                .attr("id", id.as_str())
                .attr("type", "result")
                .children([NodeBuilder::new("list")
                    .children([NodeBuilder::new("item").attr("jid", blocked).build()])
                    .build()])
                .build();
            answer_iq(&client, &id, &response).await;
            assert_eq!(task.await.unwrap().unwrap(), expected, "case {index}");
        }
        assert_eq!(transport.sent().len(), 8);
    }
}
