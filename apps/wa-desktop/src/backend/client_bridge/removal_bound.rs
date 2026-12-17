//! Only accept coverage that the current scalar storage and view predicates
//! can represent. Keys carry author/chat identity; a timestamp cannot replace
//! them, nor can it replace a distinct bound for system messages.
use waproto::whatsapp::sync_action_value::SyncActionMessageRange;

pub(super) fn scalar_bound(range: &SyncActionMessageRange) -> Option<i64> {
    let through = range.last_message_timestamp?;
    if through <= 0
        || wacore::time::from_secs(through).is_none()
        || !range.messages.is_empty()
        || range
            .last_system_message_timestamp
            .is_some_and(|system| system != through)
    {
        return None;
    }
    Some(through)
}

#[cfg(test)]
mod tests {
    use super::*;
    use waproto::whatsapp::sync_action_value::SyncActionMessage;

    #[test]
    fn unrepresentable_coverage_is_never_promoted_to_a_scalar_cutoff() {
        let mut range = SyncActionMessageRange::default();
        assert_eq!(scalar_bound(&range), None);
        for ts in [0, -1, i64::MAX] {
            range.last_message_timestamp = Some(ts);
            assert_eq!(scalar_bound(&range), None);
        }
        range.last_message_timestamp = Some(42);
        assert_eq!(scalar_bound(&range), Some(42));
        for system in [1, 43] {
            range.last_system_message_timestamp = Some(system);
            assert_eq!(scalar_bound(&range), None);
        }
        range.last_system_message_timestamp = Some(42);
        assert_eq!(scalar_bound(&range), Some(42));
        range.messages.push(SyncActionMessage::default());
        assert_eq!(scalar_bound(&range), None);
    }
}
