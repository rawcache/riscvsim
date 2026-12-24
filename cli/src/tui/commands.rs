//! The commands panel, the keys page and spelling suggestions share these
//! lists. The panel stays short; `/keys` shows the rest.
pub struct Command {
    pub name: &'static str,
    pub hint: &'static str,
    /// What to type after the name.
    pub needs: Option<&'static str>,
}

const fn command(name: &'static str, hint: &'static str) -> Command {
    Command { name, hint, needs: None }
}

const fn with(name: &'static str, hint: &'static str, needs: &'static str) -> Command {
    Command { name, hint, needs: Some(needs) }
}

/// What typing `/` lists.
pub const COMMANDS: &[Command] = &[
    with("examples", "pick a program to try", "a name, for example factorial"),
    with("new", "write your own", "c, cpp, rust or asm"),
    with("open", "open a file", "path to a file, for example sum.s"),
    with("to", "see it in another language", "c, cpp, rust or asm"),
    command("finish", "jump to the answer"),
    command("restart", "go back to the start"),
    with("speed", "slow, normal or fast", "slow, normal or fast"),
    command("home", "back to the start screen"),
    command("keys", "every key on one page"),
];

/// These work when typed. The keys page lists them.
pub const MORE: &[Command] = &[
    with("edit", "change the program", "a line number, for example 4"),
    command("use", "edit the translation"),
    command("undo", "take back a change"),
    command("unsaved", "open your unsaved work"),
    with("copy", "copy the program", "nothing, or right"),
    with("language", "what it is read as", "c, cpp, rust or asm"),
    with("break", "pause before a line", "a line number, for example 4"),
    command("registers", "show the registers"),
    with("memory", "show memory", "stack, or an address"),
    command("log", "what has finished so far"),
    command("hex", "numbers in hex and back"),
    with("theme", "dark or light colors", "dark, light or auto"),
    with("motion", "turn movement on or off", "on or off"),
    with("mouse", "click, or select text", "on or off"),
    command("serve", "open it in a browser"),
    command("welcome", "the first pages again"),
    command("version", "the installed version"),
    command("doctor", "check the installation"),
    command("quit", "leave riscvsim"),
];

/// The listed commands that `typed` finds: by name first, then by a word of
/// the description, so `/fast` finds speed. A full name of an unlisted
/// command finds nothing, because Enter should run that one.
pub fn matching(typed: &str) -> Vec<&'static Command> {
    if MORE.iter().map(|c| c.name).chain(OLD_NAMES.iter().copied()).any(|name| name == typed) {
        return Vec::new();
    }
    let named = |c: &&Command| c.name.starts_with(typed);
    let about = |c: &&Command| c.hint.split([' ', ',']).any(|word| word.starts_with(typed));
    COMMANDS.iter().filter(named).chain(COMMANDS.iter().filter(|c| !named(c) && about(c))).collect()
}

/// Earlier names. They work when typed, but nothing lists them.
pub const OLD_NAMES: &[&str] = &["help", "run", "reset", "regs", "step", "back", "demo", "exit", "tour", "save"];
