use unicode_width::UnicodeWidthChar;

const MAX_UNDO_HISTORY: usize = 100;

/// UTF-8 safe text buffer with byte-offset cursor, undo/redo, word motions, paste, and viewport slicing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    cursor: usize,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
}

impl TextBuffer {
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Replaces text while keeping an undo entry so formatting or paste can be undone.
    pub fn replace_all_undoable(&mut self, text: impl Into<String>) {
        let next = text.into();
        if next == self.text {
            return;
        }
        self.push_undo();
        self.text = next;
        self.cursor = self.cursor.min(self.text.len());
        while !self.text.is_char_boundary(self.cursor) {
            self.cursor = self.cursor.saturating_sub(1);
        }
    }

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.push_undo();
        }
        self.text.clear();
        self.cursor = 0;
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push((self.text.clone(), self.cursor));
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_text, prev_cursor)) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push((self.text.clone(), self.cursor));
        self.text = prev_text;
        self.cursor = prev_cursor.min(self.text.len());
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next_text, next_cursor)) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push((self.text.clone(), self.cursor));
        self.text = next_text;
        self.cursor = next_cursor.min(self.text.len());
        true
    }

    pub fn insert_char(&mut self, c: char) {
        self.push_undo();
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    /// Inserts a pasted string safely (normalizing CRLF, and stripping newlines for single-line inputs).
    pub fn insert_str(&mut self, raw: &str, multiline: bool) {
        let normalized = if multiline {
            raw.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            raw.replace(['\r', '\n'], " ")
        };
        if normalized.is_empty() {
            return;
        }
        self.push_undo();
        self.text.insert_str(self.cursor, &normalized);
        self.cursor += normalized.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        self.push_undo();
        let prev = self.prev_char_boundary(self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        self.push_undo();
        let next = self.next_char_boundary(self.cursor);
        self.text.replace_range(self.cursor..next, "");
    }

    pub fn delete_word_back(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let target = self.word_left_pos();
        if target < self.cursor {
            self.push_undo();
            self.text.replace_range(target..self.cursor, "");
            self.cursor = target;
        }
    }

    pub fn kill_to_line_start(&mut self) {
        let line_start = self.text[..self.cursor]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        if line_start < self.cursor {
            self.push_undo();
            self.text.replace_range(line_start..self.cursor, "");
            self.cursor = line_start;
        }
    }

    pub fn kill_to_line_end(&mut self) {
        let line_end = self.text[self.cursor..]
            .find('\n')
            .map(|i| self.cursor + i)
            .unwrap_or(self.text.len());
        if self.cursor < line_end {
            self.push_undo();
            self.text.replace_range(self.cursor..line_end, "");
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor > 0 {
            self.cursor = self.prev_char_boundary(self.cursor);
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor < self.text.len() {
            self.cursor = self.next_char_boundary(self.cursor);
        }
    }

    pub fn move_word_left(&mut self) {
        self.cursor = self.word_left_pos();
    }

    pub fn move_word_right(&mut self) {
        self.cursor = self.word_right_pos();
    }

    fn word_left_pos(&self) -> usize {
        if self.cursor == 0 {
            return 0;
        }
        let before = &self.text[..self.cursor];
        let mut iter = before.char_indices().rev().peekable();
        // Skip trailing whitespace
        while let Some(&(_, c)) = iter.peek() {
            if c.is_whitespace() {
                iter.next();
            } else {
                break;
            }
        }
        // Skip word or punctuation run
        if let Some(&(_, first)) = iter.peek() {
            let is_word = is_word_char(first);
            let mut pos = self.cursor;
            for (idx, c) in iter {
                if is_word_char(c) == is_word && !c.is_whitespace() {
                    pos = idx;
                } else {
                    break;
                }
            }
            pos
        } else {
            0
        }
    }

    fn word_right_pos(&self) -> usize {
        if self.cursor >= self.text.len() {
            return self.text.len();
        }
        let after = &self.text[self.cursor..];
        let mut iter = after.char_indices().peekable();
        if let Some(&(_, first)) = iter.peek() {
            let is_word = is_word_char(first);
            if !first.is_whitespace() {
                while let Some(&(_, c)) = iter.peek() {
                    if !c.is_whitespace() && is_word_char(c) == is_word {
                        iter.next();
                    } else {
                        break;
                    }
                }
            }
        }
        while let Some(&(_, c)) = iter.peek() {
            if c.is_whitespace() {
                iter.next();
            } else {
                break;
            }
        }
        iter.peek()
            .map(|(idx, _)| self.cursor + *idx)
            .unwrap_or(self.text.len())
    }

    pub fn move_home(&mut self) {
        let line_start = self.text[..self.cursor]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        self.cursor = line_start;
    }

    pub fn move_end(&mut self) {
        let line_end = self.text[self.cursor..]
            .find('\n')
            .map(|i| self.cursor + i)
            .unwrap_or(self.text.len());
        self.cursor = line_end;
    }

    pub fn move_up(&mut self) {
        let (line, col) = self.line_col();
        if line == 0 {
            return;
        }
        self.move_to_line_col(line - 1, col);
    }

    pub fn move_down(&mut self) {
        let (line, col) = self.line_col();
        let line_count = self.text.split('\n').count();
        if line + 1 >= line_count {
            return;
        }
        self.move_to_line_col(line + 1, col);
    }

    /// Returns `(0-based line, 0-based char column)`.
    pub fn line_col(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let line = before.bytes().filter(|&b| b == b'\n').count();
        let col = before
            .rsplit('\n')
            .next()
            .map(|s| s.chars().count())
            .unwrap_or(0);
        (line, col)
    }

    /// Computes a horizontally scrolled single-line viewport `(before, cursor_ch, after)`
    /// that fits inside `max_cells` display columns and always keeps the cursor visible.
    pub fn visible_single_line(
        &self,
        max_cells: usize,
        masked: bool,
    ) -> (String, String, String) {
        let max_cells = max_cells.max(4);
        let chars: Vec<char> = if masked {
            vec!['•'; self.text.chars().count()]
        } else {
            self.text.chars().collect()
        };
        let cursor_char_idx = self.text[..self.cursor.min(self.text.len())].chars().count();

        // Compute cell widths per char
        let widths: Vec<usize> = chars
            .iter()
            .map(|c| UnicodeWidthChar::width(*c).unwrap_or(1).max(1))
            .collect();

        // Determine start index so cursor is within [start, end] fitting max_cells - 1 (leave 1 cell for cursor at end)
        let budget = max_cells.saturating_sub(1).max(1);
        let mut start = 0usize;
        let mut width_before_cursor: usize = widths[..cursor_char_idx.min(widths.len())].iter().sum();
        while width_before_cursor > budget && start < cursor_char_idx {
            width_before_cursor = width_before_cursor.saturating_sub(widths[start]);
            start += 1;
        }

        let mut used = 0usize;
        let mut before = String::new();
        for i in start..cursor_char_idx.min(chars.len()) {
            let w = widths[i];
            if used + w > max_cells {
                break;
            }
            before.push(chars[i]);
            used += w;
        }

        let cursor_ch = if cursor_char_idx < chars.len() {
            let w = widths[cursor_char_idx];
            used += w;
            chars[cursor_char_idx].to_string()
        } else {
            used += 1;
            " ".to_string()
        };

        let mut after = String::new();
        for i in (cursor_char_idx + 1)..chars.len() {
            let w = widths[i];
            if used + w > max_cells {
                break;
            }
            after.push(chars[i]);
            used += w;
        }

        (before, cursor_ch, after)
    }

    fn move_to_line_col(&mut self, target_line: usize, target_col: usize) {
        let mut offset = 0usize;
        for (idx, line_str) in self.text.split('\n').enumerate() {
            if idx == target_line {
                let col_bytes = line_str
                    .char_indices()
                    .nth(target_col)
                    .map(|(i, _)| i)
                    .unwrap_or(line_str.len());
                self.cursor = offset + col_bytes;
                return;
            }
            offset += line_str.len() + 1;
        }
    }

    fn prev_char_boundary(&self, mut idx: usize) -> usize {
        idx = idx.saturating_sub(1);
        while idx > 0 && !self.text.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    fn next_char_boundary(&self, mut idx: usize) -> usize {
        idx += 1;
        while idx < self.text.len() && !self.text.is_char_boundary(idx) {
            idx += 1;
        }
        idx
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_navigates_and_supports_undo_redo_and_words() {
        let mut buf = TextBuffer::from_text("hello\nworld");
        assert_eq!(buf.line_col(), (1, 5));

        buf.move_up();
        assert_eq!(buf.line_col(), (0, 5));
        buf.move_home();
        assert_eq!(buf.line_col(), (0, 0));

        buf.move_right();
        buf.insert_char('X');
        assert_eq!(buf.as_str(), "hXello\nworld");

        assert!(buf.undo());
        assert_eq!(buf.as_str(), "hello\nworld");
        assert!(buf.redo());
        assert_eq!(buf.as_str(), "hXello\nworld");

        buf.backspace();
        assert_eq!(buf.as_str(), "hello\nworld");

        buf.delete();
        assert_eq!(buf.as_str(), "hllo\nworld");
    }

    #[test]
    fn supports_word_deletion_paste_and_horizontal_scroll() {
        let mut buf = TextBuffer::from_text("https://api.example.com/v1/users");
        buf.delete_word_back();
        assert_eq!(buf.as_str(), "https://api.example.com/v1/");

        buf.insert_str("posts\nignored", false);
        assert_eq!(buf.as_str(), "https://api.example.com/v1/posts ignored");

        let (before, cursor, after) = buf.visible_single_line(12, false);
        assert!(before.len() + cursor.len() + after.len() <= 13);
        assert_eq!(cursor, " ");
    }

    #[test]
    fn masked_viewport_tracks_real_cursor_position() {
        let mut buf = TextBuffer::from_text("secret123");
        buf.move_home();
        buf.move_right();
        buf.move_right();
        let (before, cur, after) = buf.visible_single_line(20, true);
        assert_eq!(before, "••");
        assert_eq!(cur, "•");
        assert_eq!(after, "••••••");
    }
}
