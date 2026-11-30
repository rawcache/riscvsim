<h1 align="center">riscvsim</h1>

<p align="center">A RISC-V pipeline simulator for the terminal, part of StudyRISC-V at <a href="https://studyriscv.com">studyriscv.com</a>.</p>

<p align="center"><strong>It shows what happens to every instruction in every cycle, and says why in plain English: each forward, stall and thrown-away guess.</strong></p>

<p align="center">
  <a href="../../actions/workflows/ci.yml"><img alt="CI" src="../../actions/workflows/ci.yml/badge.svg"></a>
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue">
  <img alt="Platforms: macOS, Linux" src="https://img.shields.io/badge/platforms-macOS%20%7C%20Linux-lightgrey">
  <img alt="ISA: RV32IM, RV64IM" src="https://img.shields.io/badge/ISA-RV32IM%20%7C%20RV64IM-informational">
  <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-orange">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#see-it-work">Demo</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#limits">Limits</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="#contributing">Contributing</a>
</p>

`riscvsim` runs RV32IM and RV64IM assembly on a five-stage pipeline
(IF, ID, EX, MEM, WB) and explains each cycle. It also translates a
documented subset of C, C++ and Rust to RISC-V assembly, with no compiler
installed.

## Install

```sh
curl -fsSL https://studyriscv.com/install.sh | sh
```

Then run the first lesson:

```sh
riscvsim demo
```

The script downloads the archive for your system from the latest release
into `~/.local/bin` (set `RISCVSIM_INSTALL_DIR` to change it). Prebuilt
archives for macOS (arm64, x86_64) and Linux (x86_64), with a `SHA256SUMS`
file to check them against, are on the [releases page](../../releases).
Each release also attaches an `install.sh` that checks the checksum before
installing; its template is
[`.github/release/install.sh`](.github/release/install.sh). To build and
install from this repository instead:

```sh
cargo install --path cli
```

## See it work

### The first ten seconds

`riscvsim demo` on a terminal is interactive. This is the whole output when
it is piped (`riscvsim demo | cat`); a test checks that this block matches
the real output byte for byte:

```text
  riscvsim › demo 1 · Your first instructions
  Watch five instructions move through the five stages.

   1  # Each line is one instruction. Every cycle, each one
   2  # moves one stage to the right: IF, ID, EX, MEM, WB.
   3  # Registers are x0 to x31 (x0 is always 0). Each also has
   4  # an ABI name, such as sp for x2; these lessons use x names.
   5  addi x5, x0, 6     # x5 = 0 + 6
   6  addi x6, x0, 7     # x6 = 0 + 7
   7  addi x7, x0, 100   # x7 = 100
   8  addi x10, x0, 1    # x10 = 1
   9  add  x11, x5, x6   # x11 = 6 + 7 = 13

  cycle 1
    IF addi x5, x0, 6  ID ·  EX ·  MEM ·  WB ·
    › The first instruction, addi, is fetched from memory.

  cycle 2
    IF addi x6, x0, 7  ID addi x5, x0, 6  EX ·  MEM ·  WB ·
    › addi x5 is decoded and reads its source registers.

  cycle 3
    IF addi x7, x0, 100  ID addi x6, x0, 7  EX addi x5, x0, 6  MEM ·  WB ·
    › addi x5 is computing in the ALU; everything else moves one stage on.

  cycle 4
    IF addi x10,x0,1  ID addi x7,x0…  EX addi x6,x0,7  MEM addi x5,x0,6  WB ·
    › addi x6 is computing in the ALU; everything else moves one stage on.

  cycle 5
    IF add x11,x5…  ID addi x10…  EX addi x7,x0…  MEM addi x6,x0…  WB addi x5…
    ✓ x5 = 6
    › addi finishes and writes x5 = 6.

  cycle 6
    IF ·  ID add x11,x5,x6  EX addi x10,x0,1  MEM addi x7,x0…  WB addi x6,x0,7
    ✓ x6 = 7
    › addi finishes and writes x6 = 7.

  cycle 7
    IF ·  ID ·  EX add x11, x5, x6  MEM addi x10, x0, 1  WB addi x7, x0, 100
    ✓ x7 = 100
    › addi finishes and writes x7 = 100.

  cycle 8
    IF ·  ID ·  EX ·  MEM add x11, x5, x6  WB addi x10, x0, 1
    ✓ x10 = 1
    › addi finishes and writes x10 = 1.

  cycle 9
    IF ·  ID ·  EX ·  MEM ·  WB add x11, x5, x6
    ✓ x11 = 13
    ✓ add writes x11 = 13, and the program is finished.

  ✓ 9 cycles · 5 instructions · CPI 1.80 · 0 stalls · 0 mispredictions
    Ends with x5 = 6 · x6 = 7 · x7 = 100 · x10 = 1 · x11 = 13
    No stalls: every instruction moved one stage each cycle.

  Next: riscvsim demo 2 (Waiting for memory)
```

On a terminal: `Enter` next cycle, `a` autoplay, `+`/`-` speed, `b` back,
`r` restart, `q` quit. When a lesson ends, `Enter` starts the next one.

### The interactive simulator

`riscvsim tui` in a 100x30 terminal, after `Enter` and four presses of `n`
(cycle 4: `addi x2` gets `x1` forwarded from EX/MEM). This is plain text
captured from the running binary, kept in
[`.github/assets/tui-100x30.txt`](.github/assets/tui-100x30.txt); on a
real terminal it is in color.

```text
 ❯_ riscvsim v0.2.0  ·  add-forward.s  ·  cycle 4  ·  pc 0x0000000c                              ✕
╭ source · add-forward.s ────────────╮╭────────────────────────────────────────────────────────────╮
│  1 # each add uses the previous re…││  Pipeline    Registers · Memory                            │
│  2 addi x1, x0, 5 ‹MEM›            ││ IF  Fetch     —                                            │
│▶ 3 addi x2, x1, 3 ‹EX›             ││ ID  Decode    add x3, x2, x1                    0x00000008 │
│  4 add  x3, x2, x1 ‹ID›            ││ EX  Execute   addi x2, x1, 3            ◂ x1=5 from EX/MEM │
│                                    ││ MEM Memory    addi x1, x0, 5                    0x00000000 │
│                                    ││ WB  Writeback —                                            │
│                                    ││                                                            │
│                                    ││› addi x2 needs x1 from addi x1, so it is forwarded from the│
│                                    ││  EX/MEM pipeline register and nobody waits.                │
│                                    ││forward x1: EX/MEM → EX (rs1)                               │
│                                    ││                                                            │
│                                    ││                                                            │
│                                    ││                                                            │
│                                    ││                                                            │
│                                    ││                                                            │
│                                    ││cycles 4 · instr 0 · CPI - · stalls 0 · flushed 0           │
╰────────────────────────────────────╯╰────────────────────────────────────────────────────────────╯
╭ terminal ────────────────────────────────────────────────────────────────────────────────────────╮
│> riscvsim tui add-forward.s                                                                      │
│Loading add-forward.s...                                                                          │
│Assembling program...                                                                             │
│✓ assembled 3 instructions                                                                        │
│                                                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 [ Assemble ]  [ ◀ Back ]  [ Step ▶ ]  [ ▶ Run ]  [ ⟲ Reset ]
 speed ├━━━━━━━●───────┤ 10 cyc/s sample ▾ add-forward.s
> Press Enter for commands
 cycle 4, pc 0x0000000c          → step · ← back · space run · +/- speed 10 cyc/s · ? help · q quit
```

## Why it exists

- **It explains every cycle.** A pipeline diagram shows where each
  instruction is; `riscvsim` also says why. It writes one
  line per cycle saying what moved, what was forwarded and from where, what
  waited and for which register, and what a wrong branch guess threw away.
- **One engine, terminal and browser.** The terminal tool and the browser
  simulator at [studyriscv.com](https://studyriscv.com/simulator/) both use
  the same `sim-engine` crate, so a program takes the same number of cycles
  in both.
- **Scriptable checks.** `run --expect` checks final register values and
  sets the exit code; `run --json` prints the same result shape the browser
  uses. That is enough to grade an exercise in a shell script or in CI.

### Related tools

- **Ripes**: a graphical desktop simulator and assembly editor for RISC-V processor models.
- **RARS**: a RISC-V assembler and runtime simulator with an editor, written in Java.
- **Venus**: a RISC-V simulator for teaching that runs in the web browser.
- **Spike**: the RISC-V ISA simulator from the RISC-V software project, a functional model often used as a reference.

`riscvsim` is for learning how a pipeline behaves: a small, fixed
five-stage model, explained step by step in a terminal, with checks you can
script. It is not a full-system simulator and does not run operating
systems or ELF binaries.

## Commands

| Command | Example |
| --- | --- |
| `demo` | `riscvsim demo 2` (lesson 2: why a load makes the next instruction wait) |
| `demo --list` | `riscvsim demo --list` (six short lessons, from first instructions to 64-bit values) |
| `run` | `riscvsim run prog.s --watch t0` (registers, cycles, CPI, stalls) |
| `run --expect` | `riscvsim run hw1.s --expect a0=55 --expect x6=0x2a` (check final registers; exit 0 if all match, 1 if not) |
| `tui` | `riscvsim tui prog.s` (step, rewind, breakpoints with `b`, help with `?`; `--xlen=64` for RV64) |
| `translate` | `riscvsim translate --from c --to rv32 prog.c --annotate` |
| `serve` | `riscvsim serve prog.s` (the browser simulator, on this computer; `--xlen=64` for RV64) |
| `doctor` | `riscvsim doctor` (check the install, PATH and updates) |
| `completions` | `source <(riscvsim completions bash)` (also `zsh`, `fish`; completes commands, flags and lesson names) |
| *(none)* | `riscvsim` (the interactive session; `/help` lists its commands) |

Every command has `--help` with examples. Colors follow your terminal theme
and turn off with `NO_COLOR=1`, `--no-color` or when output is piped.

### Use it in a course or in CI

A submission that should leave 55 in `a0` (the sum 1 + 2 + ... + 10):

```sh
riscvsim run hw1.s --expect a0=55 && echo pass
```

The run prints the registers and statistics, then one line per check
(`✓ a0 = 55`, or `✗ a0 expected 56, got 55`), and exits with 0 only if
every check matches. `--expect` is repeatable and accepts register numbers
or ABI names (`x6`, `a0`) and decimal, negative or hex values (`42`, `-1`,
`0x2a`). For your own grader, `riscvsim run hw1.s --json` prints one JSON
object with the registers, the statistics and any error.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | ok |
| 1 | a problem with the program or input (assembly or translation error, trap, step limit, unreadable file, busy port) |
| 2 | usage error (unknown command or option, missing argument) |
| 130 | stopped with Ctrl-C |

## How it works

```mermaid
flowchart LR
    engine["sim-engine<br/>assemblers, pipelines, translators"]
    cli["cli<br/>the riscvsim binary"]
    core["rust-core<br/>WebAssembly bindings"]
    site["browser simulator<br/>studyriscv.com"]
    serve["riscvsim serve<br/>browser UI on 127.0.0.1"]
    engine --> cli
    engine --> core
    core --> site
    cli --> serve
```

- `sim-engine` assembles and runs programs. It is plain Rust.
- `cli` links the engine directly and builds `riscvsim`. `riscvsim serve`
  serves the browser UI from the binary and answers its requests with the
  engine running in the CLI, over HTTP bound to the loopback address.
- `rust-core` compiles the same engine to WebAssembly for the website.

The five stages, with the rules as the engine implements them
([`sim-engine/src/pipeline.rs`](sim-engine/src/pipeline.rs)):

```mermaid
flowchart LR
    IF["IF<br/>fetch; the branch target<br/>buffer predicts the next pc"]
    ID["ID<br/>decode, read registers;<br/>load-use check"]
    EX["EX<br/>ALU; forwarding into EX;<br/>branches and jumps resolve"]
    MEM["MEM<br/>loads and stores"]
    WB["WB<br/>write the register;<br/>ecall or ebreak ends the run"]
    IF --> ID --> EX --> MEM --> WB
```

- **Forwarding.** Results reach EX from the EX/MEM and MEM/WB pipeline
  registers. Loads are not forwarded from EX/MEM, because their value
  is not read until MEM.
- **Load-use stall.** If the instruction in EX is a load and the
  instruction in ID reads the register it loads, ID waits one cycle.
  This is the only stall.
- **Register file.** WB writes in the first half of a cycle and ID reads
  in the second half, so an instruction three places behind needs no
  forwarding.
- **Branches.** Predicted at fetch by a 16-entry direct-mapped branch
  target buffer with a 2-bit counter per entry. They resolve in EX; a wrong
  guess flushes IF and ID.

More detail is in [`cli/docs/architecture.md`](cli/docs/architecture.md).

## What it implements

**Instruction set.** RV32IM (the default) and RV64IM (`--xlen=64`): the
base integer instructions plus M (multiply and divide). RV64 adds `ld`,
`sd`, `lwu` and the word forms (`addw`, `addiw`, `subw`, `sllw`, `slliw`,
`srlw`, `srliw`, `sraw`, `sraiw`, `mulw`, `divw`, `divuw`, `remw`, `remuw`).
Pseudo-instructions: `nop`, `mv`, `li`, `la`, `not`, `neg`, `seqz`, `snez`,
`sltz`, `sgtz`, `beqz`, `bnez`, `bltz`, `bgez`, `blez`, `bgtz`, `bgt`,
`ble`, `bgtu`, `bleu`, `j`, `jr`, `ret`, `call`, `tail` (RV64 also `negw`
and `sext.w`).

**System calls.** There are none: when an `ecall` (or `ebreak`) reaches the
last stage, the program ends. A program also ends when it runs past its
last instruction. A misaligned or out-of-range load or store stops it with
an error.

**Pipeline.** Five stages: IF, ID, EX, MEM, WB. Results are forwarded from
the EX/MEM and MEM/WB pipeline registers into EX, so an instruction can use
the result of the one just before it without waiting. The one exception is
a load followed right away by an instruction that needs the loaded value:
that instruction waits 1 cycle (a load-use stall). Branches and jumps
resolve in EX; a wrong guess throws away the 2 instructions fetched behind
it, a 2-cycle penalty. The predictor is a 16-entry direct-mapped branch
target buffer with a 2-bit counter per entry; a branch not in it is guessed
not taken.

**Memory.** Code starts at `0x00000000` and data (`.data`) at `0x10000000`.
The stack pointer `x2` (`sp`) starts at `0x7ffffffc` on RV32 and
`0x7ffffff0` on RV64. A run stops after 1,000,000 cycles unless
`--limit N` says otherwise.

**Translation.** `riscvsim translate` compiles a documented subset of C,
C++ and Rust to RV32 or RV64 assembly, and lifts assembly back to C
pseudocode. `riscvsim translate --subset c|cpp|rust` lists exactly what
each one accepts.

A test checks the addresses, sizes and penalties in this section against
the engine's constants and measured runs.

## Limits

What it does not do:

- **Other extensions.** A (atomics), F and D (floating point), C
  (compressed) and the rest are not supported. Using one is an assembly
  error.
- **Privileged architecture.** No CSR instructions, no privileged
  instructions or modes, no interrupts and no trap handlers. `fence` and
  `fence.i` are accepted and do nothing.
- **Input format.** Assembly source only. It does not load ELF files or
  other binaries, and there is no linker.
- **System calls and I/O.** `ecall` ends the program; there are no
  console, file or exit-code system calls.
- **Translation is a subset.** No floats, no standard library or
  `#include`, no function pointers, no 64-bit integers on RV32, and in C++
  and Rust a much smaller subset than in C. The full lists are in
  [`cli/docs/limits.md`](cli/docs/limits.md).
- **Timing model.** One fixed five-stage in-order pipeline. There are no
  caches, no memory latency and no multi-cycle multiply or divide, so cycle
  counts describe this model, not a particular chip.

## FAQ

**Does translation need a compiler installed?**
No. The C, C++ and Rust translators are part of `sim-engine` and run inside
`riscvsim` (and in the browser). Nothing else needs to be installed.

**What exactly is the supported subset?**
`riscvsim translate --subset c` (or `cpp`, `rust`) prints it. The same lists
are in [`cli/docs/limits.md`](cli/docs/limits.md), where a test keeps them
in step with the source.

**Does anything leave my computer?**
Your programs do not. `riscvsim serve` binds to `127.0.0.1` only. Release
builds check for a newer release on GitHub's API at most once an hour, in
the background; `RISCVSIM_NO_UPDATE_CHECK=1` turns this off, and builds from
source never check.

**Which platforms are supported?**
Prebuilt archives are published for macOS (arm64, x86_64) and Linux
(x86_64), and CI tests on macOS and Linux. On other systems,
`cargo install --path cli` may work but is not tested.

**How do I script it?**
`riscvsim run prog.s --expect a0=55` for pass or fail through the exit code,
`riscvsim run prog.s --json` for a machine-readable result, and
`riscvsim translate ... -o out.s` to translate in a pipeline. Output is plain
text without color when piped.

**How accurate is the pipeline model?**
It is a textbook five-stage in-order pipeline. The final registers, memory
and outcome of randomly generated programs are compared with a separate
reference interpreter
([`sim-engine/tests/execution_differential.rs`](sim-engine/tests/execution_differential.rs)),
and the forwarding, stall and flush rules are pinned by unit tests. It does not model caches or a particular
processor, so do not use it to predict the timing of real hardware.

**How do I report a problem with a lesson or the website?**
Open an issue with the "Lesson or website problem" form. This tracker is
also where problems with [studyriscv.com](https://studyriscv.com) are
reported.

## Documentation

- [`cli/docs/architecture.md`](cli/docs/architecture.md): the engine, the CLI, the WebAssembly build and how data flows between them.
- [`cli/docs/testing.md`](cli/docs/testing.md): the test layers, what each guards, and the known gaps.
- [`cli/docs/limits.md`](cli/docs/limits.md): ISA coverage, resource limits and the full translation subsets.
- [`cli/docs/lessons.md`](cli/docs/lessons.md): the six lessons and what each teaches.
- [`CHANGELOG.md`](CHANGELOG.md): what changed in each release.

## Contributing

See [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md) for setup, the
test suites and the pull request checklist. Everyone taking part is asked to
follow the [code of conduct](.github/CODE_OF_CONDUCT.md).

## Security

Please report vulnerabilities privately, as described in
[`.github/SECURITY.md`](.github/SECURITY.md).

## License

MIT.

---

riscvsim is the terminal half of StudyRISC-V. The course, the lessons and
the browser simulator are at [studyriscv.com](https://studyriscv.com).
