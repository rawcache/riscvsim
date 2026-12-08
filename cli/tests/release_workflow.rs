//! The release workflow must never overwrite a release, must keep write
//! access to the jobs that need it, and must say what the CHANGELOG says.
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
        assert!(line.contains("actions/checkout@v5"), "only actions/checkout@v5: {line}");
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
