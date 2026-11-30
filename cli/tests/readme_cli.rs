//! The README is the first thing a stranger reads, so it must match the
//! tool exactly: the demo block is the real piped output, and every hard
//! number it states is the constant the engine uses. Skips cleanly in a
//! checkout without README.md.

use std::path::PathBuf;
use std::process::{Command, Stdio};

fn readme() -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join("README.md");
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(_) => {
            eprintln!("note: README.md not found; skipping the README checks");
            None
        }
    }
}

/// The fenced ```text block that follows `heading`.
fn block_after(text: &str, heading: &str) -> String {
    let at = text.find(heading).unwrap_or_else(|| panic!("README has no '{heading}'"));
    let open = "```text\n";
    let start = text[at..].find(open).expect("a text block") + at + open.len();
    let end = text[start..].find("```").expect("the block ends") + start;
    text[start..end].to_string()
}

fn demo_piped() -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
        .arg("demo")
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("LANG", "en_US.UTF-8")
        .env("COLUMNS", "80")
        .env_remove("LC_ALL")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("NO_COLOR")
        .stdin(Stdio::null())
        .output()
        .expect("run riscvsim demo");
    assert!(out.status.success());
    String::from_utf8(out.stdout).expect("utf-8")
}

#[test]
fn first_ten_seconds_block_is_the_real_demo_output() {
    let Some(text) = readme() else { return };
    let shown = block_after(&text, "## The first ten seconds");
    let real = demo_piped();
    let real = format!("{}\n", real.trim_matches('\n'));
    assert!(
        shown == real,
        "README 'The first ten seconds' differs from `riscvsim demo | cat`.\n\
         Paste this output into the README block:\n{real}"
    );
}

#[test]
fn title_names_the_tool_and_its_home() {
    let Some(text) = readme() else { return };
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    assert_eq!(lines.next(), Some("<h1 align=\"center\">riscvsim</h1>"));
    let second = lines.next().unwrap_or_default();
    assert!(second.contains("StudyRISC-V") && second.contains("studyriscv.com"), "{second}");
}

#[test]
fn install_line_is_the_one_doctor_prints() {
    let Some(text) = readme() else { return };
    let doctor = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/doctor.rs")).unwrap();
    let line = doctor
        .lines()
        .find(|l| l.contains("QUICK_INSTALL_COMMAND: &str"))
        .and_then(|l| l.split('"').nth(1))
        .expect("doctor's install command");
    assert!(text.contains(&format!("```sh\n{line}\n```")), "README must show: {line}");
    assert!(text.contains("](../../releases)"), "releases page as a relative link");
    assert!(text.contains("cargo install --path cli"));
    for absent in ["Homebrew", "brew install", "Windows", "install.ps1"] {
        assert!(!text.contains(absent), "the release workflow does not ship {absent}");
    }
}

fn mentions(text: &str, phrase: &str) {
    assert!(text.contains(phrase), "README should say: {phrase}");
}

#[test]
fn implementation_numbers_match_the_engine() {
    let Some(text) = readme() else { return };
    let section = {
        let at = text.find("## What it implements").expect("a 'What it implements' section");
        let end = text[at + 3..].find("\n## ").map(|e| e + at + 3).unwrap_or(text.len());
        text[at..end].to_string()
    };
    mentions(&section, &format!("Code starts at `0x{:08x}`", sim_engine::TEXT_BASE));
    mentions(&section, &format!("data (`.data`) at `0x{:08x}`", sim_engine::DATA_BASE));
    mentions(&section, &format!("`0x{:08x}` on RV32", sim_engine::STACK_TOP));
    mentions(&section, &format!("`0x{:08x}` on RV64", sim_engine::pipeline64::STACK_TOP64));
    mentions(&section, &format!("{}-entry direct-mapped", sim_engine::BTB_ENTRIES));
    let limit = sim_engine::DEFAULT_MAX_CYCLES.to_string();
    let grouped: String = limit
        .chars()
        .rev()
        .collect::<Vec<_>>()
        .chunks(3)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(",")
        .chars()
        .rev()
        .collect();
    mentions(&section, &format!("stops after {grouped} cycles"));

    // The penalties have no constant; measure them on the real pipeline.
    let cycles = |src: &str| {
        let mut p = sim_engine::Pipeline::new(sim_engine::assemble(src).expect("assembles"));
        assert!(p.run(1000));
        p.snapshot().stats
    };
    let data = ".data\nv: .word 7\n.text\nlui x8, 0x10000\n";
    let independent = cycles(&format!("{data}lw x5, 0(x8)\naddi x6, x0, 1\naddi x7, x0, 2\n"));
    let dependent = cycles(&format!("{data}lw x5, 0(x8)\naddi x6, x5, 1\naddi x7, x0, 2\n"));
    let stall = dependent.cycles - independent.cycles;
    assert_eq!(dependent.stalls, 1);
    mentions(&section, &format!("waits {stall} cycle (a load-use stall)"));

    // A taken branch the cold predictor guesses wrong, against one it never sees.
    let straight = cycles("addi x5, x0, 1\naddi x6, x0, 2\naddi x7, x0, 3\naddi x10, x0, 4\n");
    let taken = cycles("addi x5, x0, 1\nbeq x0, x0, skip\naddi x6, x0, 2\nskip:\naddi x7, x0, 3\naddi x10, x0, 4\n");
    assert_eq!(taken.mispredictions, 1);
    // Same instructions retired minus the skipped one, plus the branch itself.
    let penalty = taken.cycles - straight.cycles;
    mentions(&section, &format!("throws away the {penalty} instructions fetched behind"));
    mentions(&section, &format!("a {penalty}-cycle penalty"));
    mentions(&section, "Five stages: IF, ID, EX, MEM, WB");
}

/// The repository root, when this checkout has the published layout
/// (sim-engine/, cli/ and rust-core/ side by side).
fn repo_root() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let full = ["sim-engine", "cli", "rust-core"].iter().all(|d| root.join(d).is_dir());
    if full {
        Some(root)
    } else {
        eprintln!("note: not the full repository layout; skipping the link checks");
        None
    }
}

/// Link targets in markdown `](target)` and HTML `href="target"` / `src="target"`.
fn link_targets(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let after = &rest[at + 2..];
        if let Some(end) = after.find(')') {
            out.push(after[..end].to_string());
        }
        rest = &rest[at + 2..];
    }
    for attr in ["href=\"", "src=\""] {
        let mut rest = text;
        while let Some(at) = rest.find(attr) {
            let after = &rest[at + attr.len()..];
            if let Some(end) = after.find('"') {
                out.push(after[..end].to_string());
            }
            rest = &rest[at + attr.len()..];
        }
    }
    out
}

/// Pages GitHub serves for every repository; they are not files in it.
const GITHUB_ROUTES: &[&str] = &["../../releases", "../../actions/workflows/ci.yml", "../../actions/workflows/ci.yml/badge.svg"];

/// Every relative link in `file` (relative to the repo root) must exist.
fn check_links(root: &std::path::Path, file: &str) -> Vec<String> {
    let text = std::fs::read_to_string(root.join(file)).unwrap_or_else(|_| panic!("read {file}"));
    let base = root.join(file).parent().unwrap().to_path_buf();
    let mut broken = Vec::new();
    for target in link_targets(&text) {
        if target.starts_with("http://") || target.starts_with("https://") || target.starts_with('#') || target.is_empty() {
            continue;
        }
        assert!(!target.starts_with('/'), "{file}: links must be relative: {target}");
        if target.starts_with("../../") && base == root {
            assert!(GITHUB_ROUTES.contains(&target.as_str()), "{file}: unknown GitHub route {target}");
            continue;
        }
        let path = target.split('#').next().unwrap();
        if !base.join(path).exists() {
            broken.push(format!("{file}: {target}"));
        }
    }
    broken
}

#[test]
fn every_relative_link_in_the_readme_and_docs_resolves() {
    let Some(root) = repo_root() else { return };
    if !root.join("README.md").is_file() {
        return;
    }
    let mut files = vec!["README.md".to_string()];
    for dir in ["cli/docs", ".github"] {
        if let Ok(entries) = std::fs::read_dir(root.join(dir)) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.ends_with(".md") {
                    files.push(format!("{dir}/{name}"));
                }
            }
        }
    }
    let broken: Vec<String> = files.iter().flat_map(|f| check_links(&root, f)).collect();
    assert!(broken.is_empty(), "broken relative links:\n{}", broken.join("\n"));
    assert!(link_targets(&std::fs::read_to_string(root.join("README.md")).unwrap()).len() > 10);
}

#[test]
fn every_command_in_the_table_is_in_help() {
    let Some(text) = readme() else { return };
    let at = text.find("## Commands").expect("a Commands section");
    let table: Vec<&str> = text[at..].lines().skip_while(|l| !l.starts_with('|')).take_while(|l| l.starts_with('|')).collect();
    let help = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
        .arg("--help")
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1")
        .output()
        .expect("run riscvsim --help");
    let help = String::from_utf8(help.stdout).unwrap();
    let mut seen = 0;
    for row in table.iter().skip(2) {
        let cell = row.split('|').nth(1).unwrap().trim();
        if cell == "*(none)*" {
            continue;
        }
        let cmd = cell.trim_matches('`');
        let name = cmd.split_whitespace().next().unwrap();
        assert!(help.lines().any(|l| l.trim_start().starts_with(&format!("{name} "))), "`{name}` is not in riscvsim --help");
        if let Some(flag) = cmd.split_whitespace().nth(1) {
            let sub = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
                .args([name, "--help"])
                .env("RISCVSIM_NO_UPDATE_CHECK", "1")
                .env("NO_COLOR", "1")
                .output()
                .expect("command help");
            let sub = String::from_utf8_lossy(&sub.stdout).to_string() + &String::from_utf8_lossy(&sub.stderr);
            assert!(sub.contains(flag), "`{name} --help` does not mention {flag}");
        }
        seen += 1;
    }
    assert!(seen >= 7, "expected the Commands table, found {seen} rows");
}

#[test]
fn tui_screen_is_the_captured_asset() {
    let Some(root) = repo_root() else { return };
    let Some(text) = readme() else { return };
    let Ok(asset) = std::fs::read_to_string(root.join(".github/assets/tui-100x30.txt")) else {
        eprintln!("note: no tui capture; skipping");
        return;
    };
    let shown = block_after(&text, "### The interactive simulator");
    assert_eq!(shown.trim_end(), asset.trim_end(), "README tui block differs from .github/assets/tui-100x30.txt");
    assert!(asset.lines().all(|l| l.chars().count() <= 100), "the capture is 100 columns wide");
    assert!(asset.contains("riscvsim v") && asset.contains("EX/MEM"));
}

#[test]
fn limits_doc_lists_the_engine_constants_and_subsets() {
    let Some(root) = repo_root() else { return };
    let Ok(doc) = std::fs::read_to_string(root.join("cli/docs/limits.md")) else {
        eprintln!("note: no cli/docs/limits.md; skipping");
        return;
    };
    use sim_engine::limits::*;
    use sim_engine::{
        CPP_SUBSET_SUPPORTED, CPP_SUBSET_UNSUPPORTED, C_SUBSET_SUPPORTED, C_SUBSET_UNSUPPORTED, RUST_SUBSET_SUPPORTED,
        RUST_SUBSET_UNSUPPORTED,
    };
    for (name, value) in [
        ("MAX_SOURCE_BYTES", MAX_SOURCE_BYTES),
        ("MAX_LINE_LENGTH", MAX_LINE_LENGTH),
        ("MAX_NESTING_DEPTH", MAX_NESTING_DEPTH),
        ("MAX_STRUCT_BYTES", MAX_STRUCT_BYTES),
        ("MAX_LABELS", MAX_LABELS),
        ("MAX_STRING_LITERAL_BYTES", MAX_STRING_LITERAL_BYTES),
        ("MAX_INSTRUCTIONS", MAX_INSTRUCTIONS),
        ("MAX_DATA_BYTES", MAX_DATA_BYTES),
    ] {
        let row = format!("| `{name}` | {value} |");
        assert!(doc.contains(&row), "limits.md should have the row: {row}");
    }
    for list in [
        C_SUBSET_SUPPORTED,
        C_SUBSET_UNSUPPORTED,
        CPP_SUBSET_SUPPORTED,
        CPP_SUBSET_UNSUPPORTED,
        RUST_SUBSET_SUPPORTED,
        RUST_SUBSET_UNSUPPORTED,
    ] {
        for item in list.split(" · ") {
            let line = format!("- {}", item.trim());
            assert!(doc.lines().any(|l| l == line), "limits.md should list: {line}");
        }
    }
}
