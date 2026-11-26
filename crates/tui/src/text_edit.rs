/// UTF-8 safe text buffer with byte-offset cursor and line/column navigation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    cursor: usize,
}

impl TextBuffer {
    pub fn from_text(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn insert_char(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let prev = self.prev_char_boundary(self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.cursor >= self.text.len() {
            return;
        }
        let next = self.next_char_boundary(self.cursor);
        self.text.replace_range(self.cursor..next, "");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_and_navigates_multiline_text() {
        let mut buf = TextBuffer::from_text("hello\nworld");
        assert_eq!(buf.line_col(), (1, 5));

        buf.move_up();
        assert_eq!(buf.line_col(), (0, 5));
        buf.move_home();
        assert_eq!(buf.line_col(), (0, 0));

        buf.move_right();
        buf.insert_char('X');
        assert_eq!(buf.as_str(), "hXello\nworld");

        buf.backspace();
        assert_eq!(buf.as_str(), "hello\nworld");

        buf.delete();
        assert_eq!(buf.as_str(), "hllo\nworld");
    }
}
