use std::sync::Arc;

/// Where the messages that were unread when the chat opened begin. It stays
/// for as long as the chat stays open, like WhatsApp Web's unread marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadDivider {
    pub first_unread: Arc<str>,
    pub count: u32,
}

impl UnreadDivider {
    /// `newest_first` are the loaded unread ids; `count` can exceed them when
    /// the chat has more unread messages than the first page holds.
    pub(crate) fn above(newest_first: &[Arc<str>], count: u32) -> Option<Self> {
        newest_first.last().map(|oldest| Self {
            first_unread: Arc::clone(oldest),
            count,
        })
    }

    pub fn label(&self) -> String {
        match self.count {
            1 => "1 unread message".to_owned(),
            n => format!("{n} unread messages"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_names_the_count_in_whatsapps_words() {
        let one = UnreadDivider::above(&[Arc::from("a")], 1);
        let many = UnreadDivider::above(&[Arc::from("b"), Arc::from("a")], 14);
        assert_eq!(one.map(|d| d.label()).as_deref(), Some("1 unread message"));
        assert_eq!(
            many.map(|d| d.label()).as_deref(),
            Some("14 unread messages")
        );
    }
}
