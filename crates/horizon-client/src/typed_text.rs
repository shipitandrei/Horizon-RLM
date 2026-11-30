//! Horizon PE: what takes a typed character before the open screen's own text boxes.
//!
//! A server's dialog, a book and a sign editor are drawn over the screen that is open, and take
//! the keyboard from it. An iPhone's on-screen keyboard sends each character as a key event
//! with no key code, which no screen's key handler reads: it goes where this says, and only
//! then to the open screen's focused box (`type_chars_into_screen`, game/runtime/control.rs).
//! The dialog was not among them, so nothing could be typed in the forms a server shows (a
//! login, a search) on a phone, while a keyboard with key codes typed there as ever.

/// Something drawn over the open screen that takes the typed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// A server's dialog: its focused text input, or its first.
    Dialog,
    /// The book being written.
    Book,
    /// The sign being edited.
    Sign,
}

/// What takes a typed character before the open screen does: the topmost of what is open.
/// A dialog is over everything (`text_field_focused` asks it first too), then a book, then a
/// sign.
pub fn over(dialog: bool, book: bool, sign: bool) -> Option<Over> {
    if dialog {
        Some(Over::Dialog)
    } else if book {
        Some(Over::Book)
    } else if sign {
        Some(Over::Sign)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_dialog_takes_the_typed_text_before_anything_under_it() {
        assert_eq!(over(true, false, false), Some(Over::Dialog));
        // Whatever else is open under it.
        assert_eq!(over(true, true, true), Some(Over::Dialog));
        assert_eq!(over(false, true, true), Some(Over::Book));
        assert_eq!(over(false, false, true), Some(Over::Sign));
        // Nothing over the screen: its own boxes take the text.
        assert_eq!(over(false, false, false), None);
    }
}
