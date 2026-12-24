# Changelog

All notable changes to riscvsim and the StudyRISC-V simulator. The format
follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

On a tag `vX.Y.Z`, `.github/workflows/release.yml` checks that no release
exists for the tag and that the tag matches the CLI version, creates a
draft release, builds `riscvsim` for macOS (arm64, x86_64) and Linux
(x86_64, arm64), uploads the archives, a `SHA256SUMS` file and a
checksum-verifying `install.sh`, then publishes the release. It fails
instead of replacing an existing release or asset.

## [0.4.2] - 2026-12-24

### Added
- The input line in the terminal app shows `/copy`, `/home` and `/keys` at its
  right end until you type. `/copy` is also in the list that `/` opens.

### Changed
- The keys page says that dragging selects both sides at once, and that
  `/copy` takes only your code.

## [0.4.1] - 2026-12-23

### Added
- `riscvsim run` takes C, C++ and Rust. `riscvsim run sum.c` translates the
  program, runs it and says what `main` returned. Errors name the line in
  your own file. A file with another ending is still read as RISC-V, with a
  hint when it looks like another language.
- Shift+Tab moves the keyboard between your code and the result, so you can
  write on the left and scroll on the right without the mouse.
- A short welcome the first time the terminal app opens, where you can pick
  its colors. `/welcome` shows it again, and `/home` goes back to the first
  screen.
- The start screen says when a newer riscvsim is installed but an older copy
  opens first. `riscvsim doctor` gives the command that removes the older one.

### Changed
- The installers are shorter to read and end in one clear next step. When
  your terminal cannot find riscvsim yet, they show one command to paste.
  When Homebrew already has riscvsim, they install nothing and show how to
  update it.
- The mouse is off in the terminal app until you turn it on with `/mouse`, so
  selecting and copying text works as usual.
- Ctrl+P and Ctrl+N bring back earlier commands. The up and down arrows
  scroll.

### Fixed
- `riscvsim run prog.s | head` stops quietly instead of crashing. So does
  every other command that prints and exits.
- A click outside a menu in the terminal app no longer chooses anything.
- A shared C, C++ or Rust program on the website no longer opens next to the
  C text of another program.

## [0.4.0] - 2026-12-22

### Added
- A new terminal screen. Run `riscvsim`, choose "Step through an example" and
  press Enter. The program is on the left, registers, memory or another
  language on the right, and the five pipeline stages below. One plain
  sentence says what happens in each cycle and why an instruction waits. The
  bottom line shows the keys that work right now.
- C, C++ and Rust in the terminal. `riscvsim tui sum.c` also opens `.cpp`
  and `.rs` files. Enter moves to the next line of your program, the RISC-V
  for that line is marked beside it, and the variables are shown with their
  values.
- `/to` shows a program in another language. `/use` makes the translation
  your program, and `/undo` takes that back.
- Write and paste code. `/new` starts a short program that already works,
  `/edit` changes the open one, and a pasted program opens in its language.
  Ctrl+S saves. Work that was not saved can be opened again next time.
- Type a RISC-V instruction to add it to the program and run it.
- Printing. `printf`, `puts` and `putchar` in C, `std::cout` in C++ and
  `println!` in Rust work, and so do the RISC-V `ecall` numbers that print.
  The text has its own Output view, `riscvsim run` shows it above the
  registers, and `--json` and the `mcp` tools have it in `printed`.
- New examples in C, C++, Rust and RISC-V, under `/examples`.
- `/` lists the commands. `/open` opens a file, `/finish` jumps to the
  answer, `/break` pauses before a line, and `/theme` picks dark or light
  colors.
- `riscvsim translate --annotate` accepts Rust, as well as C and C++.

### Changed
- Keys in the terminal screen. Enter moves forward, the left arrow goes back,
  Space plays or pauses, and Tab switches views. In a C, C++ or Rust program
  the right arrow moves one cycle. Letters now go into the input line, so the
  old one-letter keys are commands: `r` is `/restart`, `h` is `/hex`, `b` is
  `/break` and `q` is `/quit` or Ctrl+C.
- Green in the terminal screen now means only "this is happening now".
- C to C++ keeps your text and comments, and covers pointers, structs, enums
  and variables outside a function. riscvsim cannot run all of that C++ yet,
  so some of it is for reading and copying.
- C to Rust takes many more programs, and the Rust gives the same answer when
  a number overflows. A program it cannot translate exactly is refused, with
  the line and the reason.
- RISC-V that prints becomes C with `printf` and `putchar`.
- The installer at studyriscv.com checks the download against the checksum of
  the release. If they do not match, it installs nothing.

### Fixed
- Narrow windows show full register values, and long logs scroll.
- RV32 and RV64 finish older instructions before they report a misaligned
  jump. An older memory fault comes before a younger jump.
- Stepping back restores the log, also after a cycle limit or in a long run.
- RV64 jumps to high addresses in WebAssembly no longer wrap into the program.
- The local browser simulator loads its controls and styles offline, shows
  the name of the open file and keeps the register width after a reload.
  Reset is there on narrow screens.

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
