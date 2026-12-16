//! Clipboard history: the last few things copied, in memory only.
//!
//! Nothing is written to disk, so passwords and tokens that pass through
//! the clipboard are gone when Atoll quits. Password managers mark their
//! copies (KeePassXC, Bitwarden, 1Password use the KDE hint), and those
//! are never kept at all.

use std::collections::VecDeque;

/// Enough to find "the thing I copied a minute ago", small enough to scan.
pub const CAPACITY: usize = 12;
/// Huge copies (a log file) aren't what history is for; skip them.
const MAX_CHARS: usize = 20_000;

/// The MIME type password managers add to say "don't remember this".
pub const SECRET_HINT: &str = "x-kde-passwordManagerHint";

#[derive(Default)]
pub struct History {
    /// Newest first.
    items: VecDeque<String>,
}

impl History {
    /// Records a copy. Copying an older entry again moves it to the top
    /// instead of adding a duplicate. Returns whether anything changed.
    pub fn push(&mut self, text: &str) -> bool {
        if text.trim().is_empty() || text.chars().count() > MAX_CHARS {
            return false;
        }
        if self.items.front().is_some_and(|t| t == text) {
            return false;
        }
        self.items.retain(|t| t != text);
        self.items.push_front(text.to_owned());
        self.items.truncate(CAPACITY);
        true
    }

    pub fn remove(&mut self, text: &str) {
        self.items.retain(|t| t != text);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn items(&self) -> impl Iterator<Item = &String> {
        self.items.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One line for the list: whitespace runs (newlines, indentation) folded
/// into single spaces, so a copied code block still reads as a preview.
pub fn preview(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recopy_moves_to_top_without_duplicates() {
        let mut h = History::default();
        h.push("a");
        h.push("b");
        h.push("a");
        let items: Vec<&String> = h.items().collect();
        assert_eq!(items, ["a", "b"]);
    }

    #[test]
    fn blank_and_repeated_copies_are_ignored() {
        let mut h = History::default();
        assert!(!h.push("   "));
        assert!(h.push("x"));
        assert!(!h.push("x"));
    }

    #[test]
    fn keeps_only_the_newest() {
        let mut h = History::default();
        for i in 0..CAPACITY + 3 {
            h.push(&i.to_string());
        }
        assert_eq!(h.items().count(), CAPACITY);
        assert_eq!(h.items().next().map(String::as_str), Some("14"));
    }

    #[test]
    fn preview_folds_whitespace() {
        assert_eq!(
            preview("fn main() {\n    run();\n}"),
            "fn main() { run(); }"
        );
    }
}
