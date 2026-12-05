use iced::widget::text_editor::{Action, Content, Edit, Motion};
use std::sync::Arc;

/// The content of a multiline input together with its current text.
#[derive(Default)]
pub struct TextBuffer {
    content: Content,
    text: String,
}

impl TextBuffer {
    pub fn new(text: &str) -> Self {
        let mut content = Content::with_text(text);
        content.perform(Action::Move(Motion::DocumentEnd));
        Self {
            content,
            text: text.to_string(),
        }
    }

    pub const fn content(&self) -> &Content {
        &self.content
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Applies an editor action and reports whether it could have changed the text.
    pub fn perform(&mut self, action: Action) -> bool {
        let edits = action.is_edit();
        self.content.perform(action);
        if edits {
            self.text = self.content.text();
        }
        edits
    }

    /// Replaces the selection, or inserts at the cursor.
    pub fn insert(&mut self, snippet: &str) {
        self.perform(Action::Edit(Edit::Paste(Arc::new(snippet.to_string()))));
    }

    /// The actions an editor emits when everything in it is replaced by `text`.
    #[cfg(test)]
    pub fn replacement(text: &str) -> [Action; 2] {
        [
            Action::SelectAll,
            Action::Edit(Edit::Paste(Arc::new(text.to_string()))),
        ]
    }
}

#[cfg(test)]
impl super::AppState {
    pub fn type_draft(&mut self, text: &str) {
        for action in TextBuffer::replacement(text) {
            let _ = self.update(super::Message::ComposerAction(action));
        }
    }

    pub fn type_edit(&mut self, text: &str) {
        for action in TextBuffer::replacement(text) {
            let _ = self.update(super::Message::Edit(super::EditAction::Input(action)));
        }
    }
}
