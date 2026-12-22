# Changelog

All notable changes to riscvsim and the StudyRISC-V simulator. The format
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

On a tag `vX.Y.Z`, `.github/workflows/release.yml` checks that no release
exists for the tag and that the tag matches the CLI version, creates a
draft release, builds `riscvsim` for macOS (arm64, x86_64) and Linux
(x86_64, arm64), uploads the archives, a `SHA256SUMS` file and a
checksum-verifying `install.sh`, then publishes the release. It fails
instead of replacing an existing release or asset.

## [0.3.1] - 2026-12-21

### Fixed
- RV32 and RV64 now retire older instructions before reporting a misaligned
  jump. An older memory fault takes priority over a younger jump.
- Stepping back restores the execution log even after a cycle limit or
  when the log has evicted a line.
- RV64 jumps to high addresses in WebAssembly no longer wrap into the program.
- The local browser simulator loads its controls and styles offline, shows
  the opened filename and restores the selected register width on reload.
  Reset is available on narrow screens.

### Tests
- Added regression tests for both pipelines and smoke tests for the compiled
  WebAssembly module and the CLI's embedded browser simulator.

## [0.3.0] - 2026-12-07

### Added
- Added `riscvsim mcp`, an MCP server so AI agents can assemble, run and
  check programs.
- Added the logo banner to the `riscvsim` start screen.
- Pipeline snapshots now include per-stage latch contents
- `riscvsim demo`: a six-lesson course on the pipeline (first instructions,
  waiting for memory, forwarding, wrong branch guesses, loops, 64-bit
  values). Interactive on a terminal, plain text when piped; `--list` shows
  the lessons.
- `riscvsim translate --from LANG --to LANG`, with `--annotate` (each C or
  C++ line above the instructions it became) and `--subset c|cpp|rust`
  (exactly what each translator accepts).
- `tui --xlen=64` and `run -i --xlen=64` step through RV64 programs; RV64
  samples in the sample menu.
- `riscvsim serve` works without a file or an account, binds to 127.0.0.1
  only and picks a free port when the default is busy; `--port 0` asks the
  system for any free port and the panel shows which.
- `riscvsim completions bash|zsh|fish`; `run --watch REG`; `run --json`;
  `run --limit N`.
- The browser simulator runs RV64IM programs (an RV32 / RV64 switch; a
  saved program whose first line is `# xlen=64` opens in RV64 mode).
- C and C++ translation: pointers, globals, strings, block scopes, `switch`,
  `void` functions, pointer casts, enums, structs and unions; C and
  assembly can call each other. The supported subset is listed by
  `riscvsim translate --subset c` and in the docs.
- `riscvsim run FILE --expect REG=VALUE` (repeatable; decimal, negative or
  hex; `x3` or `a0`): checks the final registers, prints one line per check
  and exits 0 when all match, 1 when any does not. With `--json` the result
  gains an `expect` array.
- `riscvsim serve --xlen=64`, and the `tui` `/serve` command for RV64
  programs: the page receives the program with a `# xlen=64` first line (the
  file itself is not changed). A file that starts with that line is RV64 too.
- In `riscvsim demo`, Enter at the end of a lesson starts the next one on a
  terminal.
- `.github/workflows/ci.yml` runs the engine, CLI and WebAssembly crate
  tests on Ubuntu and macOS for every push and pull request.
- Documentation in `cli/docs/` (architecture, testing, limits, lessons),
  contributing, security and conduct guides, and issue and pull request
  templates in `.github/`. Tests check that every relative link in the
  README and these docs resolves, that the Commands table matches
  `riscvsim --help`, and that `cli/docs/limits.md` matches the engine's
  limits and translation subsets.

### Changed
- `riscvsim translate --from rv32 --to c` now lifts assembly to C that
  compiles back to the same program, instead of pseudocode. The C goes to
  stdout and warnings to stderr; a function that cannot be expressed in C is
  kept as commented assembly and the exit code is 3 (0 when the whole
  program was lifted). A program with no `main` that returns keeps every
  register it writes as a local of the same name and ends with a comment
  listing the registers it leaves set. RV64 to C is unchanged.
- `--version` and `--help` say the translators handle a documented subset
  of C, C++ and Rust.
- Exit codes: 0 ok, 1 a problem with the program or input (assembly and
  translation errors included; they used to exit 3), 2 usage error, 130
  Ctrl-C.
- Errors show `file:line:col`, the source line, a caret and a did-you-mean;
  unknown flags are errors instead of being ignored.
- Colors and symbols follow one rule everywhere: `--no-color`, a non-empty
  `NO_COLOR` or `TERM=dumb` turn color off; ASCII symbols when the locale is
  not UTF-8.
- The update check no longer delays startup; its notice comes from a cache.
- Lessons use only `x` register names and plain scratch registers (x5 to
  x7, x10, x11); lesson 1 mentions ABI names, lesson 2 explains `lui`. The
  `tui` register pane is labelled `x0` to `x31` to match.
- Explanations name two in-flight instructions with the same mnemonic by
  their first operand ("addi x6 needs x5 from addi x5"), say "pipeline
  register" instead of "latch", and define forwarding, pipeline registers,
  stalls and flushes the first time a lesson uses them.
- An RV64-only instruction in an RV32 run says to add `--xlen=64`.
- The release workflow checks that no release exists for the tag before it
  builds, never replaces a release or an asset, and grants write access only
  to the jobs that write to the release. It builds four archives: macOS
  arm64 and x86_64 on `macos-15` (x86_64 cross-compiled there), Linux
  x86_64, and Linux arm64 (`riscvsim-linux-arm64.tar.gz`, built natively on
  `ubuntu-24.04-arm`), which the release `install.sh` installs.

### Removed
- The "do you trust this folder" prompt before `tui` opened a file, and the
  `trusted` file it wrote to the config folder. It protected nothing: a
  program only ever runs inside the simulator, and the file was already
  read before the prompt appeared.

### Fixed
- `riscvsim serve --xlen=64` sends every pipeline latch value, address,
  immediate and branch target as a 16-digit hex string, like the browser
  engine, so values above 2^53 reach the page exactly.
- `tui` follows `--no-color`, `TERM=dumb` and an empty `NO_COLOR` like
  every other command (it used to read `NO_COLOR` on its own).
- The unknown-command error lists every command, `completions` included.
- RV64 `%lo(symbol)` now sign-extends, so `lui` + `addi` build the right
  address when the low 12 bits are 0x800 or more.
- No input makes the assemblers, pipelines or translators panic or hang;
  each documented limit (source size, nesting, labels, instructions, data,
  cycles) ends with an error that names it.
- The terminal UI's snapshot tests render the same frames on every OS:
  animations are drawn from a clock the tests freeze, the tests no longer
  read the terminal's environment or the working directory, and every
  width calculation uses the same Unicode width function ratatui draws
  with. A failing snapshot writes the actual and expected frames to
  `target/snapshot-failures/`, which CI uploads.
- "Did you mean" file suggestions no longer depend on the order the file
  system lists a directory in.
- `riscvsim serve` no longer answers or logs a connection that closes
  without sending a request (a readiness probe or a browser preconnect).
  The serve tests start servers on `--port 0` instead of probing for a free
  port, which on macOS could leak the probe socket into another test's
  server and fail intermittently.

## [0.2.0] - 2026-11-14

### Added
- The `riscvsim` command: `run` (RV32, or RV64 with `--xlen=64`), `tui`
  (RV32), `serve` (the browser simulator on localhost) and `doctor`.
- Translators in the engine and the browser: a subset of C, C++ and Rust to
  RV32 or RV64 assembly and between the three, assembly to C pseudocode,
  and RV32 to RV64 conversion.

## [0.1.0]

### Added
- The browser simulator: an RV32IM assembler (labels, pseudo-instructions,
  data directives) and a 5-stage pipeline with forwarding, load-use stalls
  and branch prediction, compiled to WebAssembly.
- Register, memory, call-stack and effect views; saved programs; shareable
  links.
