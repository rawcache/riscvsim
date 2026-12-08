//! The release workflow must never overwrite a release, must keep write
//! access to the jobs that need it, and must say what the CHANGELOG says.
//! Every workflow builds with one exact, pinned Rust version.
//! Skips cleanly when the files are not in this checkout.

use std::path::PathBuf;

fn repo_file(rel: &str) -> Option<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    let text = std::fs::read_to_string(&path).ok();
    if text.is_none() {
        eprintln!("note: {rel} not found; skipping");
    }
    text
}

#[test]
fn release_never_overwrites_and_starts_read_only() {
    let Some(wf) = repo_file(".github/workflows/release.yml") else { return };
    let code: Vec<&str> = wf.lines().filter(|l| !l.trim_start().starts_with('#')).collect();
    assert!(!code.iter().any(|l| l.contains("--clobber")), "assets must never be replaced");
    assert!(wf.contains("\npermissions:\n  contents: read\n"), "read-only by default");
    assert!(wf.contains("gh release view \"$TAG\""), "preflight looks for an existing release");
    assert!(wf.contains("gh release create \"$TAG\""), "create fails if the release exists");
    assert!(wf.contains("tags: [\"v[0-9]*\"]"), "version tags only");
    for target in ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        assert!(wf.contains(target), "{target}");
    }
    // Every archive install.sh and the Homebrew formula download, and the
    // runners that build them (macos-14 is retired).
    for asset in ["riscvsim-macos-arm64", "riscvsim-macos-x86_64", "riscvsim-linux-x86_64", "riscvsim-linux-arm64"] {
        assert!(wf.contains(&format!("asset: {asset}\n")), "{asset}");
    }
    assert!(!wf.contains("macos-14"), "macos-14 runners are retired");
    assert!(wf.contains("runner: macos-15") && wf.contains("runner: ubuntu-24.04-arm"));
    for line in code.iter().filter(|l| l.contains("uses:")) {
        assert!(
            line.contains("actions/checkout@v5") || line.contains("dtolnay/rust-toolchain@master"),
            "only actions/checkout@v5 and dtolnay/rust-toolchain@master: {line}"
        );
    }
    assert!(wf.contains("${{ github.repository }}"), "the owner comes from the run, not the file");
    // write access appears only in jobs that write to the release
    let writes = wf.matches("contents: write").count();
    assert_eq!(writes, 3, "create, build and publish");
}

#[test]
fn changelog_describes_the_workflow_that_exists() {
    let (Some(wf), Some(log)) = (repo_file(".github/workflows/release.yml"), repo_file("CHANGELOG.md")) else { return };
    let flat = log.split_whitespace().collect::<Vec<_>>().join(" ");
    for phrase in [
        "checks that no release exists for the tag",
        "the tag matches the CLI version",
        "macOS (arm64, x86_64) and Linux (x86_64, arm64)",
        "a checksum-verifying `install.sh`",
        "fails instead of replacing an existing release or asset",
    ] {
        assert!(flat.contains(phrase), "CHANGELOG should say: {phrase}");
    }
    assert!(wf.contains("SHA256SUMS") && wf.contains("install.sh") && wf.contains("--draft=false"));
    assert!(wf.contains("cli/Cargo.toml"), "the version check reads the CLI version");
    for gone in ["Session 1", "Session 2", "Session 3", "Session 4"] {
        assert!(!log.contains(gone), "no internal headings: {gone}");
    }
    assert!(log.contains("## [0.3.0]") && log.contains("## [0.2.0]") && log.contains("## [0.1.0]"));
    // The newest entry is the version a tag of this commit releases.
    let version = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let version = version.lines().find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"')).unwrap();
    let newest = log.lines().find(|l| l.starts_with("## [")).unwrap();
    assert!(newest.starts_with(&format!("## [{version}]")), "newest CHANGELOG entry {newest} is not {version}");
}

/// The installer attached to each release and the Homebrew formula download
/// exactly the four archives the build job makes.
#[test]
fn installer_and_formula_name_the_four_archives() {
    if let Some(sh) = repo_file(".github/release/install.sh") {
        assert!(sh.contains("asset=\"riscvsim-$os-$cpu.tar.gz\""), "archive name pattern");
        for case in ["Darwin) os=macos", "Linux) os=linux", "aarch64) cpu=arm64", "amd64) cpu=x86_64"] {
            assert!(sh.contains(case), "{case}");
        }
        assert!(!sh.contains("Linux on ARM"), "Linux arm64 has a prebuilt archive again");
    }
    if let Some(rb) = repo_file("Formula/riscvsim.rb") {
        let mut named: Vec<&str> = rb
            .lines()
            .filter_map(|l| l.trim().strip_prefix("url \"")?.rsplit('/').next()?.strip_suffix(".tar.gz\""))
            .collect();
        named.sort();
        assert_eq!(
            named,
            ["riscvsim-linux-arm64", "riscvsim-linux-x86_64", "riscvsim-macos-arm64", "riscvsim-macos-x86_64"]
        );
    }
}

/// Every workflow that uses Rust pins one exact version, written once in that
/// file (`RUST_TOOLCHAIN`), and all workflows pin the same one, so a new
/// stable release cannot change what CI or a release builds with.
#[test]
fn workflows_pin_one_exact_rust_toolchain() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.github/workflows");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        eprintln!("note: .github/workflows not found; skipping");
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("yml" | "yaml")))
        .collect();
    files.sort();
    let mut pins: Vec<(String, String)> = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(path).unwrap();
        match rust_pin(&text) {
            Ok(Some(version)) => pins.push((name, version)),
            Ok(None) => {}
            Err(problems) => panic!("{name}:\n  {}", problems.join("\n  ")),
        }
    }
    for needed in ["ci.yml", "release.yml"] {
        assert!(pins.iter().any(|(n, _)| n == needed), "{needed} must pin Rust; pins: {pins:?}");
    }
    let first = &pins[0].1;
    assert!(pins.iter().all(|(_, v)| v == first), "workflows pin different Rust versions: {pins:?}");
}

/// The checker rejects every way a workflow can end up on a floating or
/// different toolchain, and accepts a correctly pinned one.
#[test]
fn rust_pin_checker_catches_floating_toolchains() {
    const GOOD: &str = r#"env:
  RUST_TOOLCHAIN: "1.100.0"
jobs:
  build:
    steps:
      - uses: actions/checkout@v5
      - name: rustup
        run: |
          if ! command -v cargo >/dev/null 2>&1; then
            curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain "$RUST_TOOLCHAIN"
          fi
      - uses: dtolnay/rust-toolchain@master
        with:
          toolchain: ${{ env.RUST_TOOLCHAIN }}
          components: clippy
      - run: cargo test --locked
"#;
    assert_eq!(rust_pin(GOOD), Ok(Some("1.100.0".to_string())));
    assert_eq!(rust_pin("jobs:\n  lint:\n    steps:\n      - run: npm ci\n"), Ok(None), "no Rust, no pin needed");

    let bad = |from: &str, to: &str, why: &str| {
        assert!(GOOD.contains(from), "{why}: fixture lacks {from:?}");
        let text = GOOD.replacen(from, to, 1);
        assert!(rust_pin(&text).is_err(), "{why} must be rejected:\n{text}");
    };
    bad("@master", "@stable", "action ref @stable");
    bad("@master", "@nightly", "action ref @nightly");
    bad("@master", "@1.100.0", "a version in the action ref");
    bad("${{ env.RUST_TOOLCHAIN }}", "stable", "toolchain: stable");
    bad("${{ env.RUST_TOOLCHAIN }}", "beta", "toolchain: beta");
    bad("${{ env.RUST_TOOLCHAIN }}", "1.99.0", "toolchain: another version");
    bad("${{ env.RUST_TOOLCHAIN }}", "1.100.0", "the version written twice instead of referenced");
    bad("          toolchain: ${{ env.RUST_TOOLCHAIN }}\n", "", "the action without a toolchain");
    bad(" --default-toolchain \"$RUST_TOOLCHAIN\"", "", "rustup installer defaulting to stable");
    bad("\"$RUST_TOOLCHAIN\"", "nightly", "rustup installer on nightly");
    bad("cargo test --locked", "cargo +nightly test --locked", "a +toolchain override");
    bad("cargo test --locked", "rustup update && cargo test", "rustup update");
    bad("\"1.100.0\"", "stable", "RUST_TOOLCHAIN: stable");
    bad("\"1.100.0\"", "\"1.100\"", "a version that is not exact");
    bad("  RUST_TOOLCHAIN: \"1.100.0\"\n", "", "no RUST_TOOLCHAIN");
    bad("env:\n  RUST_TOOLCHAIN: \"1.100.0\"\n", "", "no RUST_TOOLCHAIN or env block");
    bad("jobs:\n", "  OTHER: x\njobs:\n  setup:\n    env:\n      RUST_TOOLCHAIN: \"1.100.0\"\n", "RUST_TOOLCHAIN defined twice");
    bad("      - run: cargo test --locked\n", "      - run: cargo test --locked\n  late:\n    steps:\n      - run: cargo clippy\n", "a job that never installs the pinned toolchain");
    bad("      - uses: dtolnay", "      - run: cargo fetch\n      - uses: dtolnay", "cargo before the pinned toolchain is installed");
}

/// The exact version a workflow pins (`None` if it never uses Rust), or every
/// problem found. A workflow passes when it defines `RUST_TOOLCHAIN: "X.Y.Z"`
/// exactly once in its top-level `env:`, every `dtolnay/rust-toolchain` step is
/// `@master` with `toolchain: ${{ env.RUST_TOOLCHAIN }}`, the rustup installer
/// passes `--default-toolchain "$RUST_TOOLCHAIN"`, no Rust-related line names
/// stable, beta, nightly or another version, and every job that runs cargo,
/// rustc or wasm-pack installs the pinned toolchain first.
fn rust_pin(text: &str) -> Result<Option<String>, Vec<String>> {
    const REF: &str = "${{ env.RUST_TOOLCHAIN }}";
    let lines: Vec<&str> = text.lines().collect();
    let is_code = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut problems = Vec::new();

    // The single definition, in the workflow-level env block.
    let defs: Vec<usize> = (0..lines.len())
        .filter(|&i| is_code(lines[i]) && lines[i].trim_start().starts_with("RUST_TOOLCHAIN:"))
        .collect();
    let version = match defs.as_slice() {
        [] => None,
        [i] => {
            let parent = lines[..*i].iter().rev().find(|l| is_code(l) && indent(l) < indent(lines[*i]));
            if indent(lines[*i]) != 2 || parent.map(|l| l.trim_end()) != Some("env:") {
                problems.push(format!("RUST_TOOLCHAIN must be in the top-level env: block: {}", lines[*i].trim()));
            }
            let value = lines[*i].trim_start()["RUST_TOOLCHAIN:".len()..].trim().trim_matches('"').trim_matches('\'');
            let parts: Vec<&str> = value.split('.').collect();
            if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
                problems.push(format!("RUST_TOOLCHAIN must be an exact X.Y.Z version, not {value:?}"));
            }
            Some(value.to_string())
        }
        _ => {
            problems.push(format!("RUST_TOOLCHAIN is defined {} times; define it once", defs.len()));
            None
        }
    };

    let runs_rust = |l: &str| {
        let t = l.trim_start().trim_start_matches("- ").trim_start_matches("run:").trim_start();
        ["cargo ", "rustc ", "wasm-pack ", "rustup "].iter().any(|c| t.starts_with(c))
    };
    let about_rust = |l: &str| {
        let l = l.to_ascii_lowercase();
        ["rust", "cargo ", "cargo +", "toolchain"].iter().any(|k| l.contains(k))
    };
    let mut uses_rust = false;
    for (i, &line) in lines.iter().enumerate() {
        if !is_code(line) {
            continue;
        }
        let trimmed = line.trim_start();
        if line.contains("dtolnay/rust-toolchain") {
            uses_rust = true;
            let reference = line.split("dtolnay/rust-toolchain").nth(1).unwrap_or("").trim();
            if reference != "@master" {
                problems.push(format!("use dtolnay/rust-toolchain@master with toolchain: {REF}, not {reference:?}"));
            }
            // The step's keys sit at this key's indent; its `with:` entries deeper.
            let key = indent(line) + if trimmed.starts_with("- ") { 2 } else { 0 };
            let step = lines[i + 1..].iter().take_while(|l| !is_code(l) || indent(l) >= key);
            if !step.filter(|l| is_code(l)).any(|l| l.trim() == format!("toolchain: {REF}")) {
                problems.push(format!("dtolnay/rust-toolchain at line {} needs toolchain: {REF}", i + 1));
            }
        }
        if let Some(value) = trimmed.strip_prefix("toolchain:") {
            if value.trim() != REF {
                problems.push(format!("toolchain: must be {REF}, not {:?}", value.trim()));
            }
        }
        if line.contains("sh.rustup.rs") {
            uses_rust = true;
            let pinned = line.split_once("--default-toolchain").is_some_and(|(_, rest)| {
                let rest = rest.trim_start().trim_start_matches(['"', '\'']);
                ["$RUST_TOOLCHAIN", "${RUST_TOOLCHAIN}", REF].iter().any(|r| rest.starts_with(r))
            });
            if !pinned {
                problems.push(format!("the rustup installer must pass --default-toolchain \"$RUST_TOOLCHAIN\": {}", trimmed));
            }
        }
        if runs_rust(line) {
            uses_rust = true;
        }
        for cmd in ["rustup update", "rustup default", "rustup override", "rustup install", "rustup toolchain install"] {
            if line.contains(cmd) && !line.contains("RUST_TOOLCHAIN") {
                problems.push(format!("{cmd} must name RUST_TOOLCHAIN: {}", trimmed));
            }
        }
        if about_rust(line) && !trimmed.starts_with("RUST_TOOLCHAIN:") {
            let lower = line.to_ascii_lowercase();
            for word in ["stable", "beta", "nightly"] {
                if words(&lower).any(|w| w == word) {
                    problems.push(format!("floating toolchain {word:?}: {}", trimmed));
                }
            }
            for v in versions(line) {
                if Some(v) != version.as_deref() {
                    problems.push(format!("version {v} is not RUST_TOOLCHAIN ({}): {}", version.as_deref().unwrap_or("undefined"), trimmed));
                } else {
                    problems.push(format!("write {REF} (or $RUST_TOOLCHAIN) instead of repeating {v}: {}", trimmed));
                }
            }
        }
    }

    // Every job that runs Rust installs the pinned toolchain before using it.
    if let Some(start) = lines.iter().position(|l| l.trim_end() == "jobs:") {
        let mut job: Option<(&str, bool)> = None;
        for &line in &lines[start + 1..] {
            if !is_code(line) {
                continue;
            }
            if indent(line) == 0 {
                break;
            }
            if indent(line) == 2 {
                job = Some((line.trim().trim_end_matches(':'), false));
            } else if let Some((name, pinned)) = job.as_mut() {
                if line.contains("dtolnay/rust-toolchain@") {
                    *pinned = true;
                } else if runs_rust(line) && !*pinned {
                    problems.push(format!("job {name} runs Rust before installing the pinned toolchain: {}", line.trim()));
                    *pinned = true; // one report per job
                }
            }
        }
    }

    if uses_rust && version.is_none() && defs.is_empty() {
        problems.push("uses Rust but defines no RUST_TOOLCHAIN in its top-level env:".to_string());
    }
    if problems.is_empty() {
        Ok(version)
    } else {
        Err(problems)
    }
}

/// Alphanumeric runs of `s` ("cargo +nightly-2026" gives cargo, nightly, 2026).
fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty())
}

/// Version-like tokens (1.89, 1.100.0) that do not continue a word, so the
/// `1.2` in `--tlsv1.2` is not one.
fn versions(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts = bytes[i].is_ascii_digit() && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'.'));
        if !starts {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
            j += 1;
        }
        let token = s[i..j].trim_end_matches('.');
        if token.contains('.') {
            found.push(token);
        }
        i = j;
    }
    found
}
