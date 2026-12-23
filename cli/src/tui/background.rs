//! Asking the terminal for its background color (OSC 11).
//!
//! The answer comes back through the same stream as key presses, so it
//! arrives looking like typing: `]11;rgb:1e1e/1e1e/1e1e` and an end mark.
//! [`Reply`] picks it out before it can reach the input line, however late
//! it comes and however it is split up.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub const QUESTION: &str = "\x1b]11;?\x1b\\";

const START: &str = "]11;";
/// No answer is longer than this.
const LONGEST: usize = 64;

/// Watches the key presses for the answer to [`QUESTION`].
#[derive(Default)]
pub struct Reply {
    waiting: bool,
    held: Vec<KeyEvent>,
    /// Set once the answer is in: true for a light background.
    pub light: Option<bool>,
}

impl Reply {
    pub fn expect(&mut self) {
        self.waiting = true;
        self.light = None;
    }

    /// Only an Escape is held: it is the start of an answer, or a key press.
    pub fn unsure(&self) -> bool {
        matches!(self.held.as_slice(), [one] if one.code == KeyCode::Esc)
    }

    /// Let go of what is held when nothing followed it.
    pub fn release(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.held)
    }

    /// Take one key press and return the ones that are really typing.
    pub fn feed(&mut self, key: KeyEvent) -> Vec<KeyEvent> {
        if !self.waiting {
            return vec![key];
        }
        self.held.push(key);
        // An Escape and the character after it can arrive as one key press
        // with Alt, or as two.
        let mut text = String::new();
        for (i, key) in self.held.iter().enumerate() {
            match key.code {
                KeyCode::Esc => text.push('\x1b'),
                KeyCode::Char(c) if key.modifiers.contains(KeyModifiers::ALT) => text.extend(['\x1b', c]),
                KeyCode::Char('g') if i > 0 && key.modifiers.contains(KeyModifiers::CONTROL) => text.push('\x07'),
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => text.push(c),
                _ => return self.release(),
            }
        }
        let begun = text.strip_prefix('\x1b').unwrap_or("?");
        let answer = begun.strip_prefix(START);
        if !START.starts_with(begun) && answer.is_none() || text.len() > LONGEST {
            return self.release();
        }
        if let Some(answer) = answer.and_then(|a| a.strip_suffix("\x1b\\").or(a.strip_suffix('\x07'))) {
            self.light = light(answer);
            self.waiting = false;
            self.held.clear();
        }
        Vec::new()
    }
}

/// Is `rgb:RRRR/GGGG/BBBB` closer to white than to black?
fn light(answer: &str) -> Option<bool> {
    let (_, parts) = answer.split_once(':')?;
    let parts: Vec<f64> = parts
        .split('/')
        .take(3)
        .map(|hex| {
            let most = 16f64.powi(hex.len() as i32) - 1.0;
            u32::from_str_radix(hex, 16).ok().map(|v| f64::from(v) / most)
        })
        .collect::<Option<_>>()?;
    let [r, g, b] = parts[..] else { return None };
    Some(0.299 * r + 0.587 * g + 0.114 * b > 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn typed(text: &str) -> Vec<KeyEvent> {
        text.chars().map(|c| key(KeyCode::Char(c), KeyModifiers::NONE)).collect()
    }

    #[test]
    fn the_answer_never_reaches_the_input_line() {
        let alt = |c| vec![key(KeyCode::Char(c), KeyModifiers::ALT)];
        let split = |c: char| vec![key(KeyCode::Esc, KeyModifiers::NONE), key(KeyCode::Char(c), KeyModifiers::NONE)];
        let bell = vec![key(KeyCode::Char('g'), KeyModifiers::CONTROL)];
        for (color, want) in [("1e1e/1e1e/1e1e", false), ("ffff/ffff/ffff", true), ("fa/f0/e6", true)] {
            for start in [alt(']'), split(']')] {
                for end in [alt('\\'), split('\\'), bell.clone()] {
                    let mut reply = Reply::default();
                    reply.expect();
                    let all = [start.clone(), typed(&format!("11;rgb:{color}")), end].concat();
                    let passed: Vec<KeyEvent> = all.into_iter().flat_map(|k| reply.feed(k)).collect();
                    assert!(passed.is_empty(), "{passed:?}");
                    assert_eq!(reply.light, Some(want));
                    assert_eq!(reply.feed(typed("a")[0]), typed("a"), "typing works again");
                }
            }
        }
    }

    #[test]
    fn typing_while_waiting_is_kept_in_order() {
        let mut reply = Reply::default();
        reply.expect();
        let keys = [typed("/a]1"), vec![key(KeyCode::Enter, KeyModifiers::NONE)]].concat();
        assert_eq!(keys.iter().flat_map(|k| reply.feed(*k)).collect::<Vec<_>>(), keys);
        let escape = key(KeyCode::Esc, KeyModifiers::NONE);
        assert!(reply.feed(escape).is_empty() && reply.unsure());
        assert_eq!(reply.feed(typed("x")[0]), [vec![escape], typed("x")].concat());
        assert!(reply.feed(escape).is_empty());
        assert_eq!(reply.release(), [escape]);
    }
}
