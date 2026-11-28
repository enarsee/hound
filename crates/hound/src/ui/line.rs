//! One line of editable text: the popup's query. The cursor is kept as the
//! number of graphemes after it (0 is the end), so text replaced from outside
//! leaves the cursor at its end, and a cursor past the start is clamped.

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit<'a> {
    Insert(char),
    InsertStr(&'a str),
    Left,
    Right,
    Home,
    End,
    /// To the start of this word or the previous one.
    WordLeft,
    /// To the end of this word or the next one.
    WordRight,
    Backspace,
    Delete,
    /// The word before the cursor, and the separators after it.
    DeleteWordBack,
    DeleteToStart,
    DeleteToEnd,
}

/// Applies `op` to `text` with the cursor `back` graphemes from its end.
/// Whether `text` changed.
pub fn edit(text: &mut String, back: &mut usize, op: Edit) -> bool {
    let bounds = boundaries(text);
    let count = bounds.len() - 1;
    // Cursor as a grapheme index from the start.
    let at = count - (*back).min(count);
    let is_word = |i: usize| {
        text[bounds[i]..bounds[i + 1]]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric)
    };
    let word_left = || {
        let mut i = at;
        while i > 0 && !is_word(i - 1) {
            i -= 1;
        }
        while i > 0 && is_word(i - 1) {
            i -= 1;
        }
        i
    };
    let word_right = || {
        let mut i = at;
        while i < count && !is_word(i) {
            i += 1;
        }
        while i < count && is_word(i) {
            i += 1;
        }
        i
    };

    // (new cursor index, range of grapheme indexes removed, text inserted)
    let mut buf = [0u8; 4];
    let (to, remove, insert): (usize, (usize, usize), &str) = match op {
        Edit::Insert(c) => (at, (at, at), c.encode_utf8(&mut buf)),
        Edit::InsertStr(s) => (at, (at, at), s),
        Edit::Left => (at.saturating_sub(1), (at, at), ""),
        Edit::Right => ((at + 1).min(count), (at, at), ""),
        Edit::Home => (0, (at, at), ""),
        Edit::End => (count, (at, at), ""),
        Edit::WordLeft => (word_left(), (at, at), ""),
        Edit::WordRight => (word_right(), (at, at), ""),
        Edit::Backspace => {
            let from = at.saturating_sub(1);
            (from, (from, at), "")
        }
        Edit::Delete => (at, (at, (at + 1).min(count)), ""),
        Edit::DeleteWordBack => {
            let from = word_left();
            (from, (from, at), "")
        }
        Edit::DeleteToStart => (0, (0, at), ""),
        Edit::DeleteToEnd => (at, (at, count), ""),
    };

    let after = count - remove.1;
    let changed = remove.0 != remove.1 || !insert.is_empty();
    if changed {
        text.replace_range(bounds[remove.0]..bounds[remove.1], insert);
        // Graphemes after the cursor are those after the removed range; an
        // insert can merge with its neighbours, so count again.
        *back = after.min(text.graphemes(true).count());
    } else {
        *back = count - to;
    }
    changed
}

/// Byte offsets of every grapheme boundary in `s`, from 0 to `s.len()`.
fn boundaries(s: &str) -> Vec<usize> {
    s.grapheme_indices(true)
        .map(|(i, _)| i)
        .chain(std::iter::once(s.len()))
        .collect()
}
