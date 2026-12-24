//! What `/theme`, `/motion` and `/mouse` were set to, and whether the
//! first-time pages were shown, remembered between sessions in
//! one small text file under the config directory, and the copy of unsaved
//! work next to it.

use super::code::Lang;
use super::theme::Theme;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prefs {
    pub theme: Theme,
    pub motion: bool,
    /// Clicks go to riscvsim, not to the terminal.
    pub mouse: bool,
    /// The first-time pages were shown.
    pub welcome: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { theme: Theme::Auto, motion: true, mouse: false, welcome: false }
    }
}

/// `riscvsim/tui-settings` in the config directory.
pub fn path() -> Option<PathBuf> {
    let set = |key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let config = set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))?;
    Some(config.join("riscvsim").join("tui-settings"))
}

/// Where the copy of unsaved work is, beside the settings.
pub fn copy_path() -> Option<PathBuf> {
    path().map(|path| path.with_file_name("unsaved-work"))
}

/// A program that has not been saved.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Unsaved {
    pub name: String,
    pub lang: Lang,
    pub xlen: u32,
    /// The file it was opened from.
    pub file: Option<PathBuf>,
    pub source: String,
}

/// Write the copy beside the old one first, so that a crash halfway leaves
/// one of them whole.
pub fn keep_copy(path: &Path, work: &Unsaved) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let file = work.file.as_ref().map(|file| format!("file={}\n", file.display())).unwrap_or_default();
    let text = format!("name={}\nlanguage={}\nxlen={}\n{file}\n{}", work.name, work.lang.word(), work.xlen, work.source);
    let half = path.with_extension("new");
    std::fs::write(&half, text)?;
    std::fs::rename(&half, path)
}

pub fn read_copy(path: &Path) -> Option<Unsaved> {
    let text = std::fs::read_to_string(path).ok()?;
    let (head, source) = text.split_once("\n\n")?;
    let value = |key: &str| head.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).map(String::from);
    Some(Unsaved {
        name: value("name")?,
        lang: Lang::parse(&value("language")?)?,
        xlen: value("xlen").filter(|x| x == "64").map_or(32, |_| 64),
        file: value("file").map(PathBuf::from),
        source: source.to_string(),
    })
}

/// Anything missing or unreadable keeps its default.
pub fn load(path: &Path) -> Prefs {
    let mut prefs = Prefs::default();
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        match line.split_once('=').map(|(key, value)| (key.trim(), value.trim())) {
            Some(("theme", value)) => prefs.theme = Theme::parse(value).unwrap_or(prefs.theme),
            Some(("motion", value)) => prefs.motion = value != "off",
            Some(("mouse", value)) => prefs.mouse = value == "on",
            Some(("welcome", value)) => prefs.welcome = value == "seen",
            _ => {}
        }
    }
    prefs
}

pub fn save(path: &Path, prefs: Prefs) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let word = |on| if on { "on" } else { "off" };
    let welcome = if prefs.welcome { "welcome=seen\n" } else { "" };
    std::fs::write(path, format!("theme={}\nmotion={}\nmouse={}\n{welcome}", prefs.theme.label(), word(prefs.motion), word(prefs.mouse)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_restart_and_a_damaged_file() {
        let folder = std::env::temp_dir().join(format!("riscvsim-prefs-{}", std::process::id()));
        let file = folder.join("riscvsim").join("tui-settings");
        assert_eq!(load(&file), Prefs::default());
        let set = Prefs { theme: Theme::Light, motion: false, mouse: true, welcome: true };
        save(&file, set).unwrap();
        assert_eq!(load(&file), set);
        // A file from before there was /mouse.
        std::fs::write(&file, "theme=light\nmotion=off\n").unwrap();
        assert_eq!(load(&file), Prefs { mouse: false, welcome: false, ..set });
        // From before the first-time pages, with clicks on.
        std::fs::write(&file, "theme=light\nmotion=off\nmouse=on\n").unwrap();
        assert_eq!(load(&file), Prefs { welcome: false, ..set });
        std::fs::write(&file, "theme=purple\nmotion\n???").unwrap();
        assert_eq!(load(&file), Prefs::default());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
