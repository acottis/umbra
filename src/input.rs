#[derive(Default)]
pub struct InputEditor {
    text: String,
    cursor: usize,
    history: Vec<String>,
    history_index: Option<usize>,
    history_matches: Vec<usize>,
    draft: String,
}

impl InputEditor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
    }

    pub fn load(&mut self, text: String) {
        self.end_history_mode();
        self.text = text;
        self.cursor = self.text.len();
    }

    pub fn commit(&mut self, entry: &str) {
        if !entry.is_empty() && self.history.last().map(String::as_str) != Some(entry) {
            self.history.push(entry.to_string());
        }
        self.end_history_mode();
        self.draft.clear();
        self.clear();
    }

    pub fn insert_char(&mut self, c: char) {
        self.insert_str(c.encode_utf8(&mut [0; 4]));
    }

    pub fn insert_str(&mut self, text: &str) {
        self.end_history_mode();
        let text = text.replace('\r', "\n");
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.end_history_mode();
            self.move_left();
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.end_history_mode();
            self.text.remove(self.cursor);
        }
    }

    pub fn move_left(&mut self) {
        self.cursor = self.text.floor_char_boundary(self.cursor.saturating_sub(1));
    }

    pub fn move_right(&mut self) {
        let next = (self.cursor + 1).min(self.text.len());
        self.cursor = self.text.ceil_char_boundary(next);
    }

    pub fn head(&self) -> &str {
        &self.text[..self.cursor]
    }

    fn tail(&self) -> &str {
        &self.text[self.cursor..]
    }

    pub fn word_start(&self) -> usize {
        self.head().rfind(char::is_whitespace).map_or(0, |i| i + 1)
    }

    pub fn move_word_left(&mut self) {
        let head = self.head().trim_end();
        let cut = head.rfind(char::is_whitespace).unwrap_or(0);
        self.cursor = head[..cut].trim_end().len();
    }

    pub fn move_word_right(&mut self) {
        let tail = self.tail();
        let word = tail.trim_start();
        let word_len = word.find(char::is_whitespace).unwrap_or(word.len());
        self.cursor += tail.len() - word.len() + word_len;
    }

    pub fn delete_word_left(&mut self) {
        self.end_history_mode();
        let end = self.cursor;
        self.move_word_left();
        self.text.replace_range(self.cursor..end, "");
    }

    pub fn replace_word(&mut self, word_start: usize, replacement: &str) {
        self.text
            .replace_range(word_start..self.cursor, replacement);
        self.cursor = word_start + replacement.len();
    }

    fn line_start(&self) -> usize {
        self.head().rfind('\n').map_or(0, |i| i + 1)
    }

    fn column(&self) -> usize {
        self.text[self.line_start()..self.cursor].chars().count()
    }

    fn move_to_column(&mut self, line_start: usize, column: usize) {
        let line = self.text[line_start..].split('\n').next().unwrap_or("");
        let offset = line
            .char_indices()
            .nth(column)
            .map_or(line.len(), |(i, _)| i);
        self.cursor = line_start + offset;
    }

    pub fn line_home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn line_end(&mut self) {
        let tail = self.tail();
        self.cursor += tail.find('\n').unwrap_or(tail.len());
    }

    pub fn move_up(&mut self) -> bool {
        let line_start = self.line_start();
        if line_start == 0 {
            return false;
        }
        let prev_start = self.text[..line_start - 1].rfind('\n').map_or(0, |i| i + 1);
        self.move_to_column(prev_start, self.column());
        true
    }

    pub fn move_down(&mut self) -> bool {
        let Some(newline) = self.tail().find('\n') else {
            return false;
        };
        self.move_to_column(self.cursor + newline + 1, self.column());
        true
    }

    pub fn history_mode(&self) -> bool {
        self.history_index.is_some()
    }

    fn end_history_mode(&mut self) {
        self.history_index = None;
        self.history_matches.clear();
    }

    fn show_history(&mut self, index: usize) {
        self.history_index = Some(index);
        self.text = self.history[self.history_matches[index]].clone();
        self.cursor = self.text.len();
    }

    pub fn history_prev(&mut self) {
        if let Some(index) = self.history_index {
            return self.show_history(index.saturating_sub(1));
        }
        let needle = self.head().to_lowercase();
        self.history_matches = (0..self.history.len())
            .filter(|&i| self.history[i].to_lowercase().starts_with(&needle))
            .collect();
        if let Some(last) = self.history_matches.len().checked_sub(1) {
            self.draft = self.text.clone();
            self.show_history(last);
        }
    }

    pub fn history_next(&mut self) {
        match self.history_index {
            Some(index) if index + 1 < self.history_matches.len() => self.show_history(index + 1),
            Some(_) => self.cancel_history(),
            None => {}
        }
    }

    pub fn cancel_history(&mut self) {
        self.text = std::mem::take(&mut self.draft);
        self.end_history_mode();
        self.cursor = self.text.len();
    }
}
