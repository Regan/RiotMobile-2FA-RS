use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;
use zeroize::{Zeroize, Zeroizing};

/// Positions are UTF-8 byte offsets, as used by GPUI's text layout.
#[derive(Default)]
pub(super) struct Buffer {
    text: Zeroizing<String>,
    anchor: usize,
    caret: usize,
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

    pub fn set_caret(&mut self, index: usize, extend: bool) {
        self.caret = self.text.floor_char_boundary(index);
        if !extend {
            self.anchor = self.caret;
        }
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
        self.set_caret(0, false);
    }

    pub fn delete(&mut self, direction: Direction, by_word: bool) -> bool {
        if self.selection().is_empty() {
            self.move_by(direction, true, by_word);
        }
        self.replace_selection("")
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
        let range = self.selection();
        let end = range.start + text.len();
        let changed = self.text[range.clone()] != *text;
        if changed {
            if range.len() == self.text.len() {
                self.text.zeroize();
                self.text.push_str(text);
            } else {
                self.text.replace_range(range, text);
            }
        }
        self.set_caret(end, false);
        changed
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
}
