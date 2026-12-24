# Testing

Each of the three projects has its own suite. None needs the network.

See also: [architecture](architecture.md), [limits](limits.md),
[lessons](lessons.md), [contributing](../../.github/CONTRIBUTING.md)

```sh
(cd sim-engine && cargo test --locked --offline)
(cd cli        && cargo test --locked --offline)
(cd rust-core  && cargo test --locked --offline)
```

CI runs the same three commands (without `--offline`) on Linux and macOS
([`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)), plus
`cargo clippy`, which fails the build only for `rust-core`.

## Layers

| Layer | Where | What it guards |
| --- | --- | --- |
| Pipeline unit tests | `sim-engine/src/pipeline.rs` | Forwarding removes ALU-to-ALU stalls; a load-use hazard stalls exactly once; a load two instructions ahead does not stall; misprediction flushes |
| Execution semantics | `sim-engine/tests/execution_semantics.rs`, `rv64_execution.rs` | The result of each instruction, including edge cases such as division by zero and overflow |
| Execution differential | `sim-engine/tests/execution_differential.rs` | Randomly generated programs end with the same registers, memory and outcome on the pipeline as on a separate reference interpreter (`tests/support/reference.rs`) |
| Encoding cross-check | `rust-core/src/encoding_crosscheck.rs`, `sim-engine/tests/assembler_encoding.rs` | Assembled programs, encoded to machine code and run by an independent decoder in `rust-core`, end with the same registers |
| Translator tests | `sim-engine/tests/c_*.rs`, `cpp_structs.rs` | Each C and C++ construct compiles and the program returns the expected value on RV32 and RV64 |
| Host-cc differential | the same `c_*.rs` files | The same C programs, compiled by the host `cc` and run natively, return the same value (see below) |
| Robustness | `sim-engine/tests/robustness.rs`, `stack_budget.rs`, `limits.rs` | No entry point panics, hangs or overflows a 1 MiB stack on arbitrary input; each limit gives a named error |
| CLI behavior | `cli/tests/*_cli.rs` | Commands, flags, exit codes, `--expect`, RV64, the loopback-only server, completions |
| Snapshots | `cli/tests/snapshots/`, `cli/tests/annotate/` | The exact text of demo frames, tui layouts at several sizes, help, errors and `translate --annotate` output |
| Docs truth | `cli/tests/readme_cli.rs` | The README demo block is the real output; numbers match engine constants; links resolve; `limits.md` matches the subset constants |
| Privacy | `cli/tests/no_personal_strings.rs` | No personal names, addresses or home paths in the CLI sources and tests |

## Snapshot tests

A test renders a screen to text and compares it with a stored `.snap`
file; a missing file is written, an existing one must match exactly.
Colored screens are stored with a `[style]` marker per colored run, so a
color change shows up as a diff too. After an intended change:

```sh
cd cli && UPDATE_SNAPSHOTS=1 cargo test --locked --offline
git diff --stat tests/snapshots tests/annotate
```

Review every changed file before committing. Setting
`RISCVSIM_CAPTURE_DIR=some/dir` also copies each rendered screen there as
plain text.

## Differential tests

- **Reference interpreter.** `execution_differential.rs` generates programs
  from a seeded generator and runs each on the pipeline and on a simple
  one-instruction-at-a-time interpreter written separately. Any difference
  in registers, the data buffer, the top of the stack or the outcome fails.
- **Host C compiler.** Each `c_*.rs` file ends with a test that wraps every
  program in a `main` and compiles it with `cc` (LP64, compared with the
  RV64 result). If `cc --version` fails, the test prints
  `SKIP ... no host cc` and passes, so it gives no coverage on machines
  without a C compiler.
- **Heavier runs.** `RISCVSIM_STRESS=1` raises the iteration counts of the
  randomized tests.

## Check the compiled applications

Run these optional checks from the repository root. The first one uses
the release profile and a larger set of generated programs.

```sh
RISCVSIM_STRESS=1 cargo test --locked --release --manifest-path sim-engine/Cargo.toml
```

With Node.js, Playwright and its Chromium browser installed, exercise
the embedded page at desktop and phone widths. The test launches a
temporary local server for each case and checks Step, Back, Run and Reset.

```sh
cargo build --locked --release --manifest-path cli/Cargo.toml
node cli/tests/browser_smoke.cjs
```

With Node.js and wasm-pack installed, check the compiled wasm32 module.
This catches address truncation that a native 64-bit build can miss.

```sh
wasm-pack build rust-core --target nodejs --out-dir target/node
node rust-core/tests/wasm_smoke.cjs rust-core/target/node/riscvsim_core.js
```

## Known gaps

- The tui is tested through rendered snapshots and its state machine, not
  through a real terminal.
- Prebuilt archives are exercised only by the release workflow. The
  installers run against a folder of fake release files in the website's
  tests, not in `cargo test`, and `install.ps1` is not run by any test.
- `sim-engine/tests/docs_sync.rs` checks the website's docs page, which is
  not in this repository; it skips with a note.
- Clippy warnings in `sim-engine` and `cli` are reported, not enforced.
