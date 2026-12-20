//! Local capability for blocklist operations: UI and bridge must observe the
//! same authenticated identity and connection. No token or account data is persisted.
use std::sync::{Arc, Mutex, Weak};
use whatsapp_rust::{Client, features::BlocklistSession};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountSession {
    Live(BlocklistSession),
    #[cfg(test)]
    Fixture {
        owner: Arc<str>,
        generation: u64,
    },
}
impl AccountSession {
    pub(super) fn live(&self) -> Option<&BlocklistSession> {
        match self {
            Self::Live(s) => Some(s),
            #[cfg(test)]
            Self::Fixture { .. } => None,
        }
    }
    fn belongs_to(&self, owner: &str) -> bool {
        match self {
            Self::Live(s) => s.belongs_to(owner),
            #[cfg(test)]
            Self::Fixture { owner: who, .. } => who.as_ref() == owner,
        }
    }
}
#[derive(Clone, Default)]
pub(crate) struct LiveAccount(Arc<Mutex<Source>>);
#[derive(Default)]
struct Source {
    client: Weak<Client>,
    pin_owner: Option<Arc<str>>,
    pin_scope: Arc<()>,
    pin_revision: u64,
    #[cfg(test)]
    fixture: Option<AccountSession>,
}
impl LiveAccount {
    pub(super) fn replace(&self, client: Option<&Arc<Client>>) {
        if let Ok(mut source) = self.0.lock() {
            source.client = client.map_or_else(Weak::new, Arc::downgrade);
            source.pin_owner = None;
            source.pin_scope = Arc::new(());
            source.pin_revision = 0;
            #[cfg(test)]
            {
                source.fixture = None;
            }
        }
    }
    pub(crate) fn observe_pin_owner(&self, owner: Option<&str>) {
        if let Ok(mut source) = self.0.lock()
            && source.pin_owner.as_deref() != owner
        {
            source.pin_owner = owner.map(Arc::from);
            source.pin_scope = Arc::new(());
            source.pin_revision = 0;
        }
    }

    pub(crate) fn pin_scope(&self) -> Option<Arc<()>> {
        Some(Arc::clone(&self.0.lock().ok()?.pin_scope))
    }

    pub(crate) fn next_pin_stamp(&self) -> Option<crate::model::ChatPinStamp> {
        let mut source = self.0.lock().ok()?;
        source.pin_revision = source.pin_revision.checked_add(1)?;
        Some(crate::model::ChatPinStamp {
            scope: Arc::clone(&source.pin_scope),
            revision: source.pin_revision,
        })
    }

    pub(crate) fn matches_pin_scope(&self, scope: &Arc<()>, owner: Option<&str>) -> bool {
        self.0.lock().is_ok_and(|source| {
            Arc::ptr_eq(scope, &source.pin_scope) && source.pin_owner.as_deref() == owner
        })
    }

    pub(crate) fn accepts_chat_pin_ticket(&self, ticket: &crate::model::ChatPinTicket) -> bool {
        self.pin_scope()
            .is_some_and(|scope| ticket.in_account(&scope))
    }

    pub fn snapshot(&self, owner: &str) -> Option<AccountSession> {
        let source = self.0.lock().ok()?;
        #[cfg(test)]
        if let Some(s) = &source.fixture {
            return s.belongs_to(owner).then(|| s.clone());
        }
        let s = AccountSession::Live(source.client.upgrade()?.blocking().session()?);
        s.belongs_to(owner).then_some(s)
    }
    #[cfg(test)]
    pub(crate) fn fixture(&self, owner: Arc<str>, generation: u64) {
        self.0.lock().expect("fixture source").fixture =
            Some(AccountSession::Fixture { owner, generation });
    }
}
