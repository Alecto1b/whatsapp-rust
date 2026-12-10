use std::sync::Arc;
use wacore::client::context::GroupRoutingInfo;
use wacore_binary::Jid;

use super::same_group_user;

/// The members a group message was sent to, read from the very group snapshot
/// the send used. A later roster change leaves it as it was.
pub struct GroupAudience {
    group: Arc<GroupRoutingInfo>,
    own_pn: Jid,
    own_lid: Jid,
}

/// One member of a [`GroupAudience`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GroupAudienceMember {
    /// The member in the group's addressing mode, which is how their receipts
    /// name them.
    pub jid: Jid,
    /// Their other identity (phone number in a LID group, LID in a phone number
    /// group), when the group metadata knows it.
    pub alternate: Option<Jid>,
}

impl GroupAudience {
    pub(super) fn new(group: Arc<GroupRoutingInfo>, own_pn: Jid, own_lid: Jid) -> Self {
        Self {
            group,
            own_pn,
            own_lid,
        }
    }

    /// Everyone in the group at send time except ourselves.
    pub fn members(&self) -> impl Iterator<Item = GroupAudienceMember> + '_ {
        let group = &*self.group;
        group
            .participants
            .iter()
            .filter(move |member| {
                !same_group_user(member, &self.own_pn, group)
                    && !same_group_user(member, &self.own_lid, group)
            })
            .map(move |member| GroupAudienceMember {
                jid: member.to_non_ad(),
                alternate: alternate_identity(member, group),
            })
    }
}

fn alternate_identity(member: &Jid, group: &GroupRoutingInfo) -> Option<Jid> {
    if member.is_lid() {
        group
            .phone_jid_for_lid_user(&member.user)
            .map(Jid::to_non_ad)
    } else if member.is_pn() {
        group
            .lid_user_for_phone_user(&member.user)
            .map(|lid| Jid::lid(lid.clone()))
    } else {
        None
    }
}

impl PartialEq for GroupAudience {
    fn eq(&self, other: &Self) -> bool {
        self.members().eq(other.members())
    }
}

impl std::fmt::Debug for GroupAudience {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GroupAudience({} members)", self.members().count())
    }
}
