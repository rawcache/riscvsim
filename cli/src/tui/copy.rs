//! `/copy`: put text on the clipboard with the system's own command, or ask
//! the terminal to do it when there is none.

use std::io::{self, Write};
use std::process::{Command, Stdio};

/// A command that reads the text to copy from its input.
type Tool = (&'static str, &'static [&'static str]);

/// The commands to try, best first.
fn tools() -> &'static [Tool] {
    if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else if cfg!(target_os = "linux") {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    } else {
        &[]
    }
}

/// Copy `text`. Without a command that works, `terminal` gets the sequence
/// that asks the terminal itself.
pub fn copy(text: &str, terminal: &mut dyn Write) -> io::Result<()> {
    copy_with(tools(), text, terminal)
}

fn copy_with(tools: &[Tool], text: &str, terminal: &mut dyn Write) -> io::Result<()> {
    if tools.iter().any(|tool| run(tool, text).is_ok_and(|done| done)) {
        return Ok(());
    }
    terminal.write_all(sequence(text).as_bytes())?;
    terminal.flush()
}

fn run((name, arguments): &Tool, text: &str) -> io::Result<bool> {
    let mut child = Command::new(name).args(*arguments).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let sent = child.stdin.take().map_or(Ok(()), |mut input| input.write_all(text.as_bytes()));
    // Always wait, so that no finished command is left behind.
    let ended = child.wait()?;
    sent?;
    Ok(ended.success())
}

/// OSC 52: "set the clipboard to this", in base64.
fn sequence(text: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut coded = String::new();
    for three in text.as_bytes().chunks(3) {
        let bits = (0..3).fold(0u32, |bits, i| bits << 8 | u32::from(three.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            let letter = LETTERS[(bits >> (18 - 6 * i) & 63) as usize];
            coded.push(if i <= three.len() { letter as char } else { '=' });
        }
    }
    format!("\x1b]52;c;{coded}\x07")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_is_asked_when_no_command_works() {
        for (text, coded) in [("", ""), ("a", "YQ=="), ("ab", "YWI="), ("abc", "YWJj"), ("int a;\n", "aW50IGE7Cg=="), ("é", "w6k=")] {
            let mut said = Vec::new();
            copy_with(&[("riscvsim-no-such-command", &[])], text, &mut said).unwrap();
            assert_eq!(String::from_utf8(said).unwrap(), format!("\x1b]52;c;{coded}\x07"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_works_is_enough() {
        let mut said = Vec::new();
        // The first one is missing, the second fails and the third works.
        copy_with(&[("riscvsim-no-such-command", &[]), ("false", &[]), ("cat", &[])], "text", &mut said).unwrap();
        assert!(said.is_empty());
    }
}
