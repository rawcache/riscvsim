//! Snapshot files for render tests: `cli/tests/snapshots/<name>.snap`.
//!
//! A test renders a screen to text and calls [`check`]. A missing file is
//! written; an existing one must match exactly. After an intended change,
//! rerun with `UPDATE_SNAPSHOTS=1` and review the diff. With
//! `RISCVSIM_CAPTURE_DIR` set, every screen is also copied there.
//!
//! When a snapshot does not match, the frame the test got and the one it
//! expected are written side by side to `target/snapshot-failures/`
//! (`<name>.actual.snap`, `<name>.expected.snap`), which CI uploads, so a
//! failure on a machine you cannot log in to can still be read and diffed.

use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("snapshots")
}

/// `target/snapshot-failures/` for this crate (honoring `CARGO_TARGET_DIR`).
pub fn failures_dir() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| manifest.join("target"), |t| manifest.join(t));
    target.join("snapshot-failures")
}

/// Write `actual` next to `expected` under [`failures_dir`]; a matching
/// snapshot clears any files a previous failing run left for `name`.
fn record(name: &str, expected: &str, actual: &str) {
    let dir = failures_dir();
    let actual_path = dir.join(format!("{name}.actual.snap"));
    let expected_path = dir.join(format!("{name}.expected.snap"));
    if expected == actual {
        let _ = std::fs::remove_file(actual_path);
        let _ = std::fs::remove_file(expected_path);
        return;
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&actual_path, actual);
    let _ = std::fs::write(&expected_path, expected);
}

/// Compare `text` with the stored snapshot `name`.
pub fn check(name: &str, text: &str) {
    if let Some(capture) = std::env::var_os("RISCVSIM_CAPTURE_DIR") {
        let capture = PathBuf::from(capture);
        let _ = std::fs::create_dir_all(&capture);
        let _ = std::fs::write(capture.join(format!("{name}.txt")), text);
    }
    let path = dir().join(format!("{name}.snap"));
    let update = std::env::var_os("UPDATE_SNAPSHOTS").is_some();
    match std::fs::read_to_string(&path) {
        Ok(expected) if !update => {
            record(name, &expected, text);
            assert!(
                expected == text,
                "snapshot {name} changed; rerun with UPDATE_SNAPSHOTS=1 if intended \
                 (actual and expected frames are in {})\n--- expected\n{expected}\n--- got\n{text}",
                failures_dir().display()
            );
        }
        _ => {
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::write(&path, text).unwrap();
        }
    }
}

/// A styled line as plain text plus a `[style]` marker per colored run, so
/// a snapshot also records where color goes. ANSI SGR codes become names.
pub fn mark_ansi(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            let mut code = String::new();
            for d in chars.by_ref() {
                if d == 'm' {
                    break;
                }
                code.push(d);
            }
            out.push_str(&format!("<{code}>"));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mismatch_leaves_both_frames_and_a_match_clears_them() {
        let name = "selftest.snapshot-failure";
        let dir = failures_dir();
        record(name, "expected frame\n", "actual frame\n");
        assert_eq!(std::fs::read_to_string(dir.join(format!("{name}.actual.snap"))).unwrap(), "actual frame\n");
        assert_eq!(std::fs::read_to_string(dir.join(format!("{name}.expected.snap"))).unwrap(), "expected frame\n");
        record(name, "same\n", "same\n");
        assert!(!dir.join(format!("{name}.actual.snap")).exists());
        assert!(!dir.join(format!("{name}.expected.snap")).exists());
    }
}
