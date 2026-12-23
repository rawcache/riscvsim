//! The text of the program while it is being written: a cursor, and undo.

/// How many changes can be undone.
const MOST_STEPS: usize = 200;
/// What Tab would be in other editors, and what a pasted tab becomes.
pub const INDENT: &str = "    ";

#[derive(Clone, Debug, PartialEq, Eq)]
struct State {
    lines: Vec<String>,
    row: usize,
    col: usize,
}

#[derive(Clone, Debug)]
pub struct Editor {
    now: State,
    undo: Vec<State>,
    redo: Vec<State>,
    /// The column Up and Down try to stay in.
    goal: usize,
    /// The last change typed a letter, so the next one belongs to it.
    in_word: bool,
    /// How the file ends its lines, and whether the last one has an end.
    ending: &'static str,
    ended: bool,
}

fn byte(line: &str, col: usize) -> usize {
    line.char_indices().nth(col).map_or(line.len(), |(i, _)| i)
}

fn length(line: &str) -> usize {
    line.chars().count()
}

/// Pasted text as the program keeps it: plain line ends, no tabs and no
/// control characters.
pub fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', INDENT);
    text.chars().filter(|c| *c == '\n' || !c.is_control()).collect()
}

impl Editor {
    pub fn new(source: &str) -> Self {
        let mut lines: Vec<String> = source.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_string()).collect();
        let ended = source.is_empty() || source.ends_with('\n');
        if source.ends_with('\n') {
            lines.pop();
        }
        Self {
            now: State { lines, row: 0, col: 0 },
            undo: Vec::new(),
            redo: Vec::new(),
            goal: 0,
            in_word: false,
            ending: if source.contains("\r\n") { "\r\n" } else { "\n" },
            ended,
        }
    }

    pub fn text(&self) -> String {
        let mut text = self.now.lines.join(self.ending);
        if self.ended && !text.is_empty() {
            text.push_str(self.ending);
        }
        text
    }

    pub fn lines(&self) -> &[String] {
        &self.now.lines
    }

    /// The cursor: its line, counted from 1, and the characters before it.
    pub fn cursor(&self) -> (usize, usize) {
        (self.now.row + 1, self.now.col)
    }

    /// Put the cursor on line `line` (from 1), as near `col` as it goes.
    pub fn go_to(&mut self, line: usize, col: usize) {
        self.in_word = false;
        self.now.row = line.saturating_sub(1).min(self.now.lines.len() - 1);
        self.now.col = col.min(length(self.line()));
        self.goal = self.now.col;
    }

    fn line(&self) -> &str {
        &self.now.lines[self.now.row]
    }

    pub fn left(&mut self) {
        let (line, col) = self.cursor();
        if col > 0 {
            self.go_to(line, col - 1);
        } else if line > 1 {
            self.go_to(line - 1, usize::MAX);
        }
    }

    pub fn right(&mut self) {
        let (line, col) = self.cursor();
        if col < length(self.line()) {
            self.go_to(line, col + 1);
        } else if line < self.now.lines.len() {
            self.go_to(line + 1, 0);
        }
    }

    /// Move `rows` lines down, or up when negative.
    pub fn down(&mut self, rows: isize) {
        let goal = self.goal;
        self.go_to((self.now.row + 1).saturating_add_signed(rows).max(1), goal);
        self.goal = goal;
    }

    pub fn home(&mut self) {
        self.go_to(self.now.row + 1, 0);
    }

    pub fn end(&mut self) {
        self.go_to(self.now.row + 1, usize::MAX);
    }

    /// Remember how things are before a change.
    fn keep(&mut self) {
        self.redo.clear();
        self.undo.push(self.now.clone());
        if self.undo.len() > MOST_STEPS {
            self.undo.remove(0);
        }
        self.in_word = false;
    }

    pub fn type_char(&mut self, c: char) {
        // Undo takes back a word at a time.
        let word = c.is_alphanumeric() || c == '_';
        if !(word && self.in_word) {
            self.keep();
        }
        let at = byte(self.line(), self.now.col);
        self.now.lines[self.now.row].insert(at, c);
        self.now.col += 1;
        self.goal = self.now.col;
        self.in_word = word;
    }

    /// Put in text of any length, already [`clean`].
    pub fn paste(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.keep();
        self.insert(text);
    }

    fn insert(&mut self, text: &str) {
        let at = byte(self.line(), self.now.col);
        let rest = self.now.lines[self.now.row].split_off(at);
        let mut parts = text.split('\n');
        self.now.lines[self.now.row].push_str(parts.next().unwrap_or(""));
        let more: Vec<String> = parts.map(String::from).collect();
        let next = self.now.row + 1;
        self.now.row += more.len();
        self.now.lines.splice(next..next, more);
        self.now.col = length(self.line());
        self.goal = self.now.col;
        self.now.lines[self.now.row].push_str(&rest);
    }

    /// A new line, as far in as this one, and further after `{`.
    pub fn enter(&mut self) {
        self.keep();
        let before = &self.line()[..byte(self.line(), self.now.col)];
        let mut start: String = before.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        if before.trim_end().ends_with('{') {
            start.push_str(INDENT);
        }
        self.insert(&format!("\n{start}"));
    }

    pub fn backspace(&mut self) {
        if (self.now.row, self.now.col) == (0, 0) {
            return;
        }
        self.keep();
        self.left();
        self.remove();
    }

    pub fn delete(&mut self) {
        if self.now.row + 1 == self.now.lines.len() && self.now.col == length(self.line()) {
            return;
        }
        self.keep();
        self.remove();
    }

    /// Take out the character after the cursor, or the end of the line.
    fn remove(&mut self) {
        let (row, col) = (self.now.row, self.now.col);
        if col < length(self.line()) {
            let at = byte(self.line(), col);
            self.now.lines[row].remove(at);
        } else {
            let next = self.now.lines.remove(row + 1);
            self.now.lines[row].push_str(&next);
        }
    }

    /// Replace everything, as one change.
    pub fn replace(&mut self, text: &str) {
        self.keep();
        self.now = Editor::new(text).now;
        self.goal = 0;
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.now, before));
        self.settle();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.now, after));
        self.settle();
        true
    }

    fn settle(&mut self) {
        self.goal = self.now.col;
        self.in_word = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(editor: &mut Editor, text: &str) {
        for c in text.chars() {
            if c == '\n' { editor.enter() } else { editor.type_char(c) }
        }
    }

    #[test]
    fn enter_keeps_the_indent_and_adds_to_it_after_a_brace() {
        let mut e = Editor::new("");
        typed(&mut e, "int main() {\nint a = 1;\nreturn a;");
        assert_eq!(e.text(), "int main() {\n    int a = 1;\n    return a;\n");
        assert_eq!(e.cursor(), (3, 13));
    }

    #[test]
    fn undo_returns_to_the_start_and_redo_to_the_end() {
        let start = "li a0, 1\n";
        let mut e = Editor::new(start);
        e.end();
        typed(&mut e, "0\nli a1, 2");
        e.backspace();
        e.paste("7\nadd a0, a0, a1");
        e.home();
        e.delete();
        let end = e.text();
        assert_eq!(end, "li a0, 10\nli a1, 7\ndd a0, a0, a1\n");
        while e.undo() {}
        assert_eq!(e.text(), start);
        while e.redo() {}
        assert_eq!(e.text(), end);
        // 200 changes back, and no further.
        let mut e = Editor::new("");
        for _ in 0..300 {
            e.type_char(' ');
        }
        assert_eq!((0..).take_while(|_| e.undo()).count(), 200);
    }

    #[test]
    fn moving_stays_inside_the_text() {
        let mut e = Editor::new("añb\n\nlonger line\n");
        e.left();
        e.backspace();
        assert_eq!(e.cursor(), (1, 0));
        e.end();
        assert_eq!(e.cursor(), (1, 3));
        e.down(1);
        assert_eq!(e.cursor(), (2, 0));
        e.down(1);
        assert_eq!(e.cursor(), (3, 3), "back to the column it came from");
        e.down(50);
        e.end();
        e.right();
        e.delete();
        assert_eq!(e.cursor(), (3, 11));
        e.down(-50);
        assert_eq!(e.cursor(), (1, 3));
        e.left();
        e.backspace();
        assert_eq!(e.text(), "ab\n\nlonger line\n");
    }

    #[test]
    fn a_file_keeps_its_line_ends() {
        for source in ["a\r\nb\r\n", "a\nb", "", "\n", "a\n\n"] {
            let e = Editor::new(source);
            assert_eq!(e.text(), if source == "\n" { "" } else { source });
        }
        assert_eq!(clean("a\tb\r\nc\x1b[0m"), "a    b\nc[0m");
    }
}
