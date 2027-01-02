use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use zeroize::{Zeroize, Zeroizing};

const MAX_UNDO_STEPS: usize = 100;

struct Snapshot {
    text: Zeroizing<String>,
    caret: usize,
}

/// Positions are UTF-8 byte offsets, as used by GPUI's text layout.
#[derive(Default)]
pub(super) struct Buffer {
    text: Zeroizing<String>,
    anchor: usize,
    caret: usize,
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    last_coalesced_insert_caret: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Left,
    Right,
}

impl Buffer {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
    }

    pub fn grapheme_count(&self) -> usize {
        self.text.graphemes(true).count()
    }

    pub fn byte_to_grapheme_index(&self, byte_idx: usize) -> usize {
        let clamped = self.text.floor_char_boundary(byte_idx.min(self.text.len()));
        self.text[..clamped].graphemes(true).count()
    }

    pub fn grapheme_index_to_byte(&self, grapheme_idx: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .nth(grapheme_idx)
            .map_or(self.text.len(), |(byte_idx, _)| byte_idx)
    }

    pub fn set_caret(&mut self, index: usize, extend: bool) {
        self.caret = self.text.floor_char_boundary(index);
        if !extend {
            self.anchor = self.caret;
        }
        self.last_coalesced_insert_caret = None;
    }

    pub fn move_by(&mut self, direction: Direction, extend: bool, by_word: bool) {
        let range = self.selection();
        let previous = &self.text[..self.caret];
        let following = &self.text[self.caret..];
        let target = match direction {
            Direction::Left if !extend && !range.is_empty() => range.start,
            Direction::Right if !extend && !range.is_empty() => range.end,
            Direction::Left if by_word => previous
                .unicode_word_indices()
                .next_back()
                .map_or(0, |(i, _)| i),
            Direction::Right if by_word => following
                .unicode_word_indices()
                .find(|(i, _)| *i > 0)
                .map_or(self.text.len(), |(i, _)| self.caret + i),
            Direction::Left => previous
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i),
            Direction::Right => self.caret + following.graphemes(true).next().map_or(0, str::len),
        };
        self.set_caret(target, extend);
    }

    pub fn clear(&mut self) {
        self.text.zeroize();
        self.reset_history();
        self.set_caret(0, false);
    }

    pub fn reset_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.last_coalesced_insert_caret = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot_with_caret(self.caret);
        self.redo_stack.push(current);
        self.restore(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot_with_caret(self.caret);
        self.undo_stack.push(current);
        self.restore(next);
        true
    }

    fn snapshot_with_caret(&self, caret: usize) -> Snapshot {
        Snapshot {
            text: Zeroizing::new((*self.text).clone()),
            caret: self.text.floor_char_boundary(caret.min(self.text.len())),
        }
    }

    fn restore(&mut self, snap: Snapshot) {
        self.text = snap.text;
        self.caret = self
            .text
            .floor_char_boundary(snap.caret.min(self.text.len()));
        self.anchor = self.caret;
        self.last_coalesced_insert_caret = None;
    }

    fn push_undo_snapshot(&mut self, caret: usize) {
        if self.undo_stack.len() >= MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(self.snapshot_with_caret(caret));
        self.redo_stack.clear();
    }

    pub fn delete(&mut self, direction: Direction, by_word: bool) -> bool {
        let pre_caret = self.caret;
        if self.selection().is_empty() {
            self.move_by(direction, true, by_word);
        }
        self.replace_selection_with_undo_caret("", pre_caret)
    }

    pub fn insert(&mut self, text: &str, multiline: bool) -> bool {
        if !text.contains(['\r', '\n']) {
            return !text.is_empty() && self.replace_selection(text);
        }
        let filtered = Zeroizing::new(if multiline {
            text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            text.replace(['\r', '\n'], "")
        });
        !filtered.is_empty() && self.replace_selection(&filtered)
    }

    fn replace_selection(&mut self, text: &str) -> bool {
        let pre_caret = self.caret.max(self.anchor);
        self.replace_selection_with_undo_caret(text, pre_caret)
    }

    fn replace_selection_with_undo_caret(&mut self, text: &str, undo_caret: usize) -> bool {
        let range = self.selection();
        let end = range.start + text.len();
        let changed = self.text[range.clone()] != *text;
        if changed {
            // Coalesce consecutive non-whitespace single-grapheme typing into one undo step,
            // while keeping pastes, deletions, spaces, and selection replacements atomic.
            let single_typing_char = range.is_empty()
                && text.graphemes(true).count() == 1
                && !text.chars().any(char::is_whitespace);
            let can_coalesce =
                single_typing_char && self.last_coalesced_insert_caret == Some(range.start);
            if !can_coalesce {
                self.push_undo_snapshot(undo_caret);
            }

            if range.len() == self.text.len() {
                self.text.zeroize();
                self.text.push_str(text);
            } else {
                self.text.replace_range(range, text);
            }
            self.caret = self.text.floor_char_boundary(end);
            self.anchor = self.caret;
            self.last_coalesced_insert_caret = single_typing_char.then_some(self.caret);
            return true;
        }
        self.set_caret(end, false);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{Buffer, Direction::*};

    #[test]
    fn select_all_then_replace_or_delete() {
        let mut b = Buffer::default();
        b.insert("example", false);
        b.select_all();
        assert_eq!(b.selected_text(), "example");
        assert!(b.insert("new", false));
        assert_eq!(b.text(), "new");
        assert!(b.selection().is_empty());
        b.select_all();
        assert!(b.delete(Left, false));
        assert_eq!(b.text(), "");
        assert!(!b.delete(Right, false));
    }

    #[test]
    fn selection_preserves_graphemes_in_both_directions() {
        let mut b = Buffer::default();
        b.insert("e\u{301}👋🏽a", false);
        b.move_by(Left, false, false);
        b.move_by(Left, true, false);
        assert_eq!(b.selected_text(), "👋🏽");
        b.move_by(Left, false, false);
        b.move_by(Right, true, false);
        assert_eq!(b.selected_text(), "👋🏽");
        b.delete(Right, false);
        b.delete(Left, false);
        assert_eq!(b.text(), "a");
        assert_eq!(b.caret(), 0);
    }

    #[test]
    fn word_delete_does_not_clear_the_other_words() {
        let mut b = Buffer::default();
        b.insert("one two three", false);
        b.delete(Left, true);
        assert_eq!(b.text(), "one two ");
        b.set_caret(0, false);
        b.delete(Right, true);
        assert_eq!(b.text(), "two ");
    }

    #[test]
    fn paste_respects_line_mode_and_clear_resets_selection() {
        let mut b = Buffer::default();
        b.insert("a\r\nb\rc\n", false);
        assert_eq!(b.text(), "abc");
        b.select_all();
        assert!(!b.insert("\r\n", false));
        assert_eq!(b.selected_text(), "abc");
        b.insert("a\r\nb\rc\n", true);
        assert_eq!(b.text(), "a\nb\nc\n");
        b.select_all();
        b.clear();
        assert_eq!(b.text(), "");
        assert_eq!(b.selection(), 0..0);
    }

    #[test]
    fn grapheme_index_mapping_handles_multibyte_chars() {
        let mut b = Buffer::default();
        b.insert("a👋🏽b", false);
        assert_eq!(b.grapheme_count(), 3);
        assert_eq!(b.byte_to_grapheme_index(0), 0);
        assert_eq!(b.byte_to_grapheme_index(1), 1);
        assert_eq!(b.byte_to_grapheme_index(b.text().len() - 1), 2);
        assert_eq!(b.byte_to_grapheme_index(b.text().len()), 3);
        assert_eq!(b.grapheme_index_to_byte(0), 0);
        assert_eq!(b.grapheme_index_to_byte(1), 1);
        assert_eq!(b.grapheme_index_to_byte(2), b.text().len() - 1);
        assert_eq!(b.grapheme_index_to_byte(3), b.text().len());
    }

    #[test]
    fn undo_and_redo_restore_edits_and_delete_all() {
        let mut b = Buffer::default();
        for ch in ["P", "l", "a", "y", "e", "r"] {
            assert!(b.insert(ch, false));
        }
        assert_eq!(b.text(), "Player");
        // Single-char Backspace + Ctrl+Z must restore the character with no selection highlight.
        assert!(b.delete(Left, false));
        assert_eq!(b.text(), "Playe");
        assert!(b.undo());
        assert_eq!(b.text(), "Player");
        assert!(b.selection().is_empty());
        assert_eq!(b.caret(), 6);

        b.select_all();
        assert!(b.delete(Left, false));
        assert_eq!(b.text(), "");

        // Ctrl+Z restores the deleted selection cleanly without leaving text highlighted.
        assert!(b.undo());
        assert_eq!(b.text(), "Player");
        assert!(b.selection().is_empty());
        assert_eq!(b.caret(), 6);

        // Ctrl+Z again undoes the coalesced word typing.
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(b.selection().is_empty());
        assert!(!b.undo());

        // Ctrl+Y / Ctrl+Shift+Z redoes step by step without highlighting.
        assert!(b.redo());
        assert_eq!(b.text(), "Player");
        assert!(b.selection().is_empty());
        assert!(b.redo());
        assert_eq!(b.text(), "");
        assert!(b.selection().is_empty());
        assert!(!b.redo());

        // clear() wipes undo/redo stacks (e.g. when clearing passphrases).
        assert!(b.undo());
        b.clear();
        assert!(!b.undo());
        assert!(!b.redo());
    }
}
