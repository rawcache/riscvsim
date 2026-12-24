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

/// The README's sum.s (run D2, Quick start).
const SUM_S: &str = "addi t0, zero, 10\naddi t1, zero, 20\nadd t2, t0, t1\n";

/// The README's sum.c, the same sum in C.
const SUM_C: &str = "int main() {\n    int a = 10;\n    int b = 20;\n    return a + b;\n}\n";

/// Runs riscvsim with `args` in a fresh folder holding sum.s and sum.c; stdout and exit code.
fn run_sum(args: &[&str]) -> (String, i32) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("riscvsim-readme-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("sum.s"), SUM_S).unwrap();
    std::fs::write(dir.join("sum.c"), SUM_C).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
        .args(args)
        .current_dir(&dir)
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1")
        .env("COLUMNS", "80")
        .env("LANG", "en_US.UTF-8")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::null())
        .output()
        .expect("run riscvsim");
    let _ = std::fs::remove_dir_all(&dir);
    (String::from_utf8(out.stdout).expect("utf-8"), out.status.code().unwrap_or(-1))
}

// Replaces "first_ten_seconds_block_is_the_real_demo_output" (run D2): the
// README now shows `riscvsim run sum.s` and `--expect` in Quick start, and
// the demo as assets/demo.svg (demo_image_is_the_real_cli_output).
#[test]
fn quick_start_blocks_are_the_real_output() {
    let Some(text) = readme() else { return };
    assert!(text.contains(&format!("```asm\n{SUM_S}```")), "README Quick start must show sum.s as:\n{SUM_S}");
    let (out, code) = run_sum(&["run", "sum.s"]);
    assert_eq!(code, 0, "riscvsim run sum.s should pass");
    let shown = format!("```sh\nriscvsim run sum.s\n```\n\n```text\n{}\n```", out.trim_end());
    assert!(text.contains(&shown), "README block for `riscvsim run sum.s` differs from the real output:\n{out}");
    // Run 16: the same program in C, down to what main returned.
    assert!(text.contains(&format!("```c\n{SUM_C}```")), "README must show sum.c as:\n{SUM_C}");
    let (out, code) = run_sum(&["run", "sum.c"]);
    assert_eq!(code, 0, "riscvsim run sum.c should pass");
    let top = out.lines().take(3).collect::<Vec<_>>().join("\n");
    assert!(top.ends_with("main returned 30"), "{out}");
    let shown = format!("```sh\nriscvsim run sum.c\n```\n\nThe output starts with the answer, and the registers follow:\n\n```text\n{top}\n```");
    assert!(text.contains(&shown), "README block for `riscvsim run sum.c` differs from the real output:\n{out}");
    assert!(text.contains("`.cpp` and `.rs` files work the same way."));
    // Run 13: the README shows what --expect adds, which is the last line.
    let (out, code) = run_sum(&["run", "sum.s", "--expect", "t2=30"]);
    assert_eq!(code, 0, "riscvsim run sum.s --expect t2=30 should pass");
    let last = out.trim_end().lines().last().expect("output");
    let shown = format!("```sh\nriscvsim run sum.s --expect t2=30\n```\n\nThe last line is then:\n\n```text\n{last}\n```");
    assert!(text.contains(&shown), "README block for --expect differs from the real last line: {last}");
    let (out, code) = run_sum(&["run", "sum.s", "--expect", "t2=31"]);
    assert_eq!(code, 1, "a failing check exits 1, as the README says");
    assert!(out.contains("t2 expected 31, got 30"), "{out}");
    assert!(text.contains("the exit code is 0 only if every check matches (1 if any does not)"));
}

// Replaces "title_names_the_tool_and_its_home" (run D2, T4): the centered
// header is now the logo picture, the title and the tagline.
#[test]
fn header_names_the_tool_and_its_home() {
    let Some(text) = readme() else { return };
    let header = &text[..text.find("## Install").expect("an Install section")];
    assert!(header.lines().any(|l| l == "<h1 align=\"center\">riscvsim</h1>"));
    assert!(header.contains("A RISC-V simulator with a real five-stage pipeline. The engine behind <a href=\"https://studyriscv.com\">studyriscv.com</a>."));
    assert!(header.contains("<source media=\"(prefers-color-scheme: dark)\" srcset=\"assets/logo-dark.svg\">"));
    assert!(header.contains("<img src=\"assets/logo-light.svg\" width=\"72\" alt=\"riscvsim logo\">"));
    // Run 13: the header shows the terminal app, and lesson 1 has the demo.
    assert!(header.contains("<img src=\"assets/terminal.svg\" width=\"760\""));
    assert_eq!(text.matches("assets/demo.svg").count(), 1, "the demo picture is shown once");
    assert!(!text.contains("OWNER_TOKEN"), "the owner placeholder was not filled in");
}

/// The license the README names is the LICENSE file at the root, and both the
/// License section and the badge link to it.
#[test]
fn license_section_and_badge_link_the_license_file() {
    let Some(text) = readme() else { return };
    assert!(text.contains("<a href=\"LICENSE\"><img alt=\"License: MIT\""), "the license badge links LICENSE");
    let section = &text[text.find("\n## License\n").expect("a License section")..];
    assert!(section.contains("[MIT License](LICENSE)"), "the License section links LICENSE");
    let Some(root) = repo_root() else { return };
    let license = std::fs::read_to_string(root.join("LICENSE")).expect("LICENSE at the repository root");
    // Only the shape is checked; the holder name is whatever the file says.
    // The messages below never echo the file's contents.
    let first = license.lines().map(str::trim).find(|l| !l.is_empty());
    assert!(first == Some("MIT License"), "LICENSE's first non-empty line must be \"MIT License\"");
    let has_copyright = license.lines().any(|l| {
        l.strip_prefix("Copyright (c) ").is_some_and(|rest| {
            let year = rest.get(..4).unwrap_or("");
            year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()) && rest[4..].trim().len() > 0
        })
    });
    assert!(has_copyright, "LICENSE needs a line \"Copyright (c) <year> <holder>\"");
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
    // Run D2 (T4) adds Homebrew and Windows. This replaces the check that
    // they were absent: each line must point at something this repo ships,
    // and the Windows line must say it builds from source for as long as
    // the release workflow builds no Windows archive.
    let brew: Vec<&str> = text.lines().filter(|l| l.starts_with("brew install ")).collect();
    assert_eq!(brew.len(), 1, "one Homebrew line");
    let tap = brew[0].trim_start_matches("brew install ");
    assert!(tap.ends_with("/riscvsim/riscvsim") && tap.split('/').count() == 3, "the Homebrew line names <owner>/riscvsim/riscvsim");
    assert!(text.contains("```powershell\nirm https://studyriscv.com/install.ps1 | iex\n```"));
    if let Some(root) = repo_root() {
        // The public repository ships without Formula/ and frontend/; check
        // the files they must hold only when the directory is present.
        if root.join("Formula").is_dir() {
            assert!(root.join("Formula/riscvsim.rb").is_file(), "the Homebrew line needs the formula");
        } else {
            eprintln!("note: no Formula/ in this checkout; skipping the formula check");
        }
        if root.join("frontend").is_dir() {
            assert!(root.join("frontend/public/install.ps1").is_file(), "the site serves install.ps1");
        } else {
            eprintln!("note: no frontend/ in this checkout; skipping the install.ps1 check");
        }
        let wf = std::fs::read_to_string(root.join(".github/workflows/release.yml")).unwrap();
        if !wf.to_lowercase().contains("windows") {
            assert!(
                text.contains("**Windows PowerShell** (there is no prebuilt Windows binary yet, so this builds from source and needs Rust and Git)"),
                "the release builds no Windows archive; the README must say the Windows line builds from source"
            );
        }
    }
}

fn mentions(text: &str, phrase: &str) {
    assert!(text.contains(phrase), "README should say: {phrase}");
}

#[test]
fn implementation_numbers_match_the_engine() {
    let Some(text) = readme() else { return };
    let section = {
        let at = text.find("## What it simulates").expect("a 'What it simulates' section");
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
const GITHUB_ROUTES: &[&str] = &["../../releases", "../../issues", "../../actions/workflows/ci.yml", "../../actions/workflows/ci.yml/badge.svg"];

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
    // Run D2 (T5): and the other way round, every command in help has a row.
    let commands = help.split("\nCommands\n").nth(1).expect("a Commands list in help");
    for line in commands.lines().take_while(|l| l.starts_with("  ")) {
        let name = line.split_whitespace().next().unwrap();
        assert!(table.iter().any(|r| r.starts_with(&format!("| `{name}`"))), "README Commands has no row for {name}");
    }
}

fn start_screen() -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1")
        .env("COLUMNS", "80")
        .env("LANG", "en_US.UTF-8")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::null())
        .output()
        .expect("run riscvsim");
    String::from_utf8(out.stdout).expect("utf-8")
}

// Replaces "tui_screen_is_the_captured_asset" (run D2, T3): the README no
// longer shows the tui text capture; its picture is assets/demo.svg, drawn
// by frontend/scripts/build-readme-assets.mjs from the captured CLI output.
// Every line of text in it must be a line `riscvsim` or `riscvsim demo`
// prints today, so a version bump or a wording change shows up here.
#[test]
fn demo_image_is_the_real_cli_output() {
    let Some(root) = repo_root() else { return };
    let svg = std::fs::read_to_string(root.join("assets/demo.svg")).expect("assets/demo.svg");
    let real = format!("{}\n{}", start_screen(), demo_piped());
    let real: Vec<&str> = real.lines().collect();
    let open = "xml:space=\"preserve\">";
    let mut texts = Vec::new();
    let mut rest = svg.as_str();
    while let Some(at) = rest.find(open) {
        let after = &rest[at + open.len()..];
        let end = after.find("</text>").expect("text ends");
        texts.push(after[..end].replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"));
        rest = &after[end..];
    }
    assert!(texts.len() > 20, "demo.svg shows the start screen and the demo");
    for t in &texts {
        if let Some(cmd) = t.strip_prefix("$ ") {
            assert!(cmd == "riscvsim" || cmd == "riscvsim demo", "unexpected command in demo.svg: {cmd}");
        } else {
            assert!(real.contains(&t.as_str()), "demo.svg line is not real output; rerun node scripts/capture-terminal.mjs and node scripts/build-readme-assets.mjs in frontend/: {t}");
        }
    }
    let version = format!("riscvsim v{}", env!("CARGO_PKG_VERSION"));
    assert!(texts.iter().any(|t| t.starts_with(&version)), "demo.svg shows {version}");
    for logo in ["assets/logo-light.svg", "assets/logo-dark.svg"] {
        assert!(root.join(logo).is_file(), "{logo} is missing");
    }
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
