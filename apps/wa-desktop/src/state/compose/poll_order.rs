use super::PollDraft;
use iced::widget::Id;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollMove {
    Up,
    Down,
}

impl PollMove {
    pub(crate) fn destination(self, index: usize, len: usize) -> Option<usize> {
        if index >= len {
            return None;
        }
        match self {
            Self::Up => index.checked_sub(1),
            Self::Down => index.checked_add(1).filter(|next| *next < len),
        }
    }
}

impl PollDraft {
    pub(super) fn move_option(&mut self, index: usize, direction: PollMove) -> Option<usize> {
        let dest = direction.destination(index, self.options.len())?;
        self.options.swap(index, dest);
        Some(dest)
    }
}

pub(crate) fn poll_option_id(index: usize) -> Id {
    Id::from(format!("poll-draft-option-{index}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_and_invalid_indices_never_move_a_row() {
        for (direction, index, len) in [
            (PollMove::Up, 0, 3),
            (PollMove::Down, 2, 3),
            (PollMove::Up, 3, 3),
            (PollMove::Down, usize::MAX, 3),
            (PollMove::Up, 0, 0),
        ] {
            assert_eq!(direction.destination(index, len), None);
        }
    }
}
