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
    #[cfg(test)]
    fixture: Option<AccountSession>,
}
impl LiveAccount {
    pub(super) fn replace(&self, client: Option<&Arc<Client>>) {
        if let Ok(mut source) = self.0.lock() {
            source.client = client.map_or_else(Weak::new, Arc::downgrade);
            #[cfg(test)]
            {
                source.fixture = None;
            }
        }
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
