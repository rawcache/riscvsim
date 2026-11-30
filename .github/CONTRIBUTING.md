# Contributing to riscvsim

Thank you for taking the time. Bug reports, lesson corrections and small,
focused pull requests are all welcome. Please follow the
[code of conduct](CODE_OF_CONDUCT.md).

## Layout

There are three Rust projects. Each is its own Cargo project with its own
`Cargo.lock`, and there is deliberately no root workspace (the website's
WebAssembly build depends on this layout). Run commands inside the project
you are changing.

| Folder | What it is |
| --- | --- |
| `sim-engine/` | The engine: assemblers, pipelines, translators, limits |
| `cli/` | The `riscvsim` binary, which links `sim-engine` by path |
| `rust-core/` | WebAssembly bindings around `sim-engine` for the website |

How they fit together: [`cli/docs/architecture.md`](../cli/docs/architecture.md).

## Setup

You need a stable Rust toolchain (`rustup` is the easiest way to get one).
Nothing else is required. A C compiler (`cc`) is optional; see the host-cc
tests below.

```sh
(cd sim-engine && cargo build --locked)
(cd cli && cargo build --locked)
(cd rust-core && cargo build --locked)
```

`--locked` uses the versions in each `Cargo.lock`. Once the dependencies
are downloaded, every command on this page also works with `--offline`.

To try your build:

```sh
(cd cli && cargo run --locked -- demo)
```

## Running the tests

```sh
(cd sim-engine && cargo test --locked)
(cd cli && cargo test --locked)
(cd rust-core && cargo test --locked)
```

These are the same commands CI runs on Linux and macOS. What each layer
guards, and the known gaps, are in [`cli/docs/testing.md`](../cli/docs/testing.md).

Lint as CI does:

```sh
(cd rust-core && cargo clippy --locked --all-targets -- -D warnings)
(cd sim-engine && cargo clippy --locked --all-targets)
(cd cli && cargo clippy --locked --all-targets)
```

`rust-core` must stay warning-free. `sim-engine` and `cli` still have
warnings; please do not add new ones.

### Snapshot tests

Screens (demo frames, tui layouts at several sizes, help text, errors) are
compared with text files in `cli/tests/snapshots/`, and
`translate --annotate` output with `cli/tests/annotate/`. A changed screen
fails the test with the expected and actual text. If the change is
intended:

```sh
cd cli
UPDATE_SNAPSHOTS=1 cargo test --locked
git diff --stat tests/snapshots tests/annotate
```

Read every changed snapshot before you commit, and mention them in the
pull request. Do not update snapshots to make an unexplained failure go
away.

### Host-cc differential tests

Each `sim-engine/tests/c_*.rs` file also compiles its C programs with the
host `cc` and checks that the native result matches the RV64 result. When
`cc --version` fails, these tests print `SKIP ... no host cc` and pass. If
you change the C translator, run them on a machine with a C compiler.

`RISCVSIM_STRESS=1` raises the iteration counts of the randomized tests:

```sh
(cd sim-engine && RISCVSIM_STRESS=1 cargo test --locked --release)
```

## Terminal output style

All terminal output goes through two modules in `cli/src/`:

- **`term.rs`** decides color, symbols and width once per process. Color
  only when the stream is a TTY (or `CLICOLOR_FORCE` is set), `NO_COLOR` is
  unset or empty, `TERM` is not `dumb` and `--no-color` was not given.
  Unicode symbols only with a UTF-8 locale; otherwise use the ASCII
  stand-in through `Paint::sym`. Width comes from `COLUMNS`, then the
  terminal, then 80. Use the `Paint` helpers (`success`, `error`, `warn`,
  `gray`, `bold`, `ok_mark`, `err_mark`) instead of writing escape codes.
- **`diag.rs`** renders errors in compiler style: `error: message`, then
  `--> file:line:col`, the source line, and a caret under the token, with
  any "did you mean" suggestion under the caret.

Write messages in plain English that say what happened and what to do
next. Keep piped output free of color and cursor movement so it can be
diffed and grepped.

## The browser UI

`cli/web/index.html` is generated from the website's simulator page by
`cli/build-web.mjs`, and the website sources are not in this repository.
Please do not edit `cli/web/` by hand; report UI problems with the
"Lesson or website problem" issue form instead.

## Pull request checklist

- [ ] The change is focused, and the description says what and why.
- [ ] `cargo test --locked` passes in each project you touched (and in
      `cli` if you touched `sim-engine`).
- [ ] New behavior has a test; a bug fix has a test that failed before it.
- [ ] Changed snapshots were reviewed and are listed in the pull request.
- [ ] No new clippy warnings; `rust-core` is warning-free.
- [ ] User-facing changes are in `CHANGELOG.md` under `[Unreleased]`.
- [ ] README or `cli/docs/` updated if commands, flags or limits changed.
      `cli/tests/readme_cli.rs` checks the README against the real tool.

## Reporting security problems

Please do not open a public issue. See [`SECURITY.md`](SECURITY.md).
