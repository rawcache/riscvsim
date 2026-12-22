<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo-light.svg" width="72" alt="riscvsim logo">
  </picture>
</p>

<h1 align="center">riscvsim</h1>

<p align="center">A RISC-V simulator with a real five-stage pipeline. The engine behind <a href="https://studyriscv.com">studyriscv.com</a>.</p>

<p align="center">
  <a href="../../releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/rawcache/riscvsim"></a>
  <a href="../../actions/workflows/ci.yml"><img alt="CI status" src="https://img.shields.io/github/actions/workflow/status/rawcache/riscvsim/ci.yml?branch=main&label=ci"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue"></a>
</p>

<p align="center">
  <a href="https://studyriscv.com">Website</a>&nbsp;&nbsp;|&nbsp;&nbsp;<a href="https://studyriscv.com/learn/">Learn</a>&nbsp;&nbsp;|&nbsp;&nbsp;<a href="https://studyriscv.com/docs/">Docs</a>&nbsp;&nbsp;|&nbsp;&nbsp;<a href="#install">Install</a>&nbsp;&nbsp;|&nbsp;&nbsp;<a href="#use-with-ai-agents">Use with agents</a>&nbsp;&nbsp;|&nbsp;&nbsp;<a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <img src="assets/demo.svg" width="760" alt="A terminal running riscvsim: the start screen with the logo banner and the version, then the first cycle of riscvsim demo, which lists five instructions and shows the first one being fetched.">
</p>

## Install

**macOS with Homebrew**

```sh
brew install rawcache/riscvsim/riscvsim
```

**macOS and Linux**

```sh
curl -fsSL https://studyriscv.com/install.sh | sh
```

**Windows PowerShell** (there is no prebuilt Windows binary yet, so this builds from source and needs Rust and Git)

```powershell
irm https://studyriscv.com/install.ps1 | iex
```

Check it works: `riscvsim --version`

Prebuilt archives and their checksums are on the [releases page](../../releases).

## Quick start

```sh
riscvsim demo
```

Follow six short lessons that move real instructions through the pipeline one cycle at a time. No input file is needed.

### Run your first program

Save these three instructions as `sum.s`. The first two put 10 and 20 into registers. The third adds them and writes 30 to `t2`.

```asm
addi t0, zero, 10
addi t1, zero, 20
add t2, t0, t1
```

```sh
riscvsim run sum.s
```

```text
✓ sum.s · 3 instructions · RV32IM 5-stage pipeline

  reg  abi   hex            decimal
  x2   sp    0x7ffffffc  2147483644
● x5   t0    0x0000000a          10
● x6   t1    0x00000014          20
● x7   t2    0x0000001e          30
  ● changed by the program; other rows kept their starting value

✓ program complete
  7 cycles · 3 instructions · CPI 2.33 · 0 stalls · 0 mispredictions
```

Read the row marked with a dot for each changed register. Here `x7` and `t2` name the same register. Its value is `0x0000001e` in hexadecimal and 30 in decimal.

Add `--expect` to check final registers. You can repeat the flag, and the exit code is 0 only if every check matches (1 if any does not).

```sh
riscvsim run sum.s --expect t2=30
```

```text
✓ sum.s · 3 instructions · RV32IM 5-stage pipeline

  reg  abi   hex            decimal
  x2   sp    0x7ffffffc  2147483644
● x5   t0    0x0000000a          10
● x6   t1    0x00000014          20
● x7   t2    0x0000001e          30
  ● changed by the program; other rows kept their starting value

✓ program complete
  7 cycles · 3 instructions · CPI 2.33 · 0 stalls · 0 mispredictions

✓ t2 = 30
```

### Step through the same program

Run `riscvsim serve sum.s` to open the program in a local browser. Press **Step** once to fetch the first instruction. Use **Back** to undo a cycle, **Run** to finish and **Reset** to start over. Stop the server with **Ctrl+C** in the terminal.

For a terminal view, run `riscvsim tui sum.s`. Press **S** to skip the tour or **Enter** at the welcome prompt. Use **→** and **←** to move one cycle at a time, **Space** to run or pause, **R** to reset and **Q** to quit.

To run with 64-bit registers, use `riscvsim run sum.s --xlen=64 --expect t2=30`.

## Commands

| Command | What it does |
| --- | --- |
| `run` | Run a program and show changed registers and pipeline statistics |
| `run --expect` | Check a result such as `--expect a0=55` and return a failing exit code for a mismatch |
| `demo` | Six short lessons on the pipeline, cycle by cycle (`--list` shows them) |
| `tui` | Step through the pipeline and rewind in your terminal |
| `translate` | Translate a documented subset of C, C++ and Rust to RV32 or RV64 assembly, and lift RV32 assembly back to C |
| `serve` | Open the simulator in your browser without an account |
| `mcp` | An MCP server that lets an AI agent assemble, run and check programs |
| `doctor` | Check the install, copies on PATH and updates |
| `completions` | Tab completion for bash, zsh or fish |
| *(none)* | `riscvsim` on its own opens the interactive session |

Every command has `--help` with examples. Use `--xlen=64` with `run`, `tui` or `serve` for 64-bit registers. Colors turn off with `NO_COLOR=1`, `--no-color` or when output is piped.

### Assembly to C

`riscvsim translate --from rv32 --to c prog.s` lifts RV32 assembly to C that
the C translator compiles back to a program with the same result. The C goes
to stdout. A function it cannot express (a computed jump, say) is kept whole
as commented assembly, each warning goes to stderr with its line, and the
exit code is 3 instead of 0.

```sh
riscvsim translate --from c --to rv32 add.c -o add.s
riscvsim translate --from rv32 --to c add.s
```

```c
int main() {
    int a = 7;
    int b = 5;
    return a + b;
}
```

A program with no `main` that returns (the simulator's style, ending in `ecall`
or running off its end) keeps every register it writes as a local of the same
name, such as `int t0 = 5;`, and ends with a comment listing the registers it
leaves set. RV64 assembly (`--from rv64 --to c`) still gives annotated pseudocode.

## Use with AI agents

`riscvsim mcp` is a Model Context Protocol server, so a coding agent can assemble, run and check RISC-V programs on the same engine as `riscvsim run`, on your computer, with nothing uploaded. The quickest setup is to paste this prompt into your agent:

```text
Set up studyriscv for me. Follow the instructions at studyriscv.com/docs/setup.md
```

Or connect it yourself.

**Claude Code**

```sh
claude mcp add riscvsim -- riscvsim mcp
```

**Codex**, in `~/.codex/config.toml`:

```toml
[mcp_servers.riscvsim]
command = "riscvsim"
args = ["mcp"]
```

**Cursor**, under `mcpServers` in `~/.cursor/mcp.json`:

```json
"riscvsim": { "command": "riscvsim", "args": ["mcp"] }
```

The server has three tools:

- `assemble`: assemble a program, or show its errors with line numbers
- `run`: run it and return the final registers, cycles, CPI, stalls and flushes
- `check`: compare final registers with expected values, like `--expect`

## What it simulates

This is a teaching simulator for assembly source. It models one five-stage pipeline. It does not boot an operating system or load ELF binaries. See [supported instructions and limits](cli/docs/limits.md).

| Stage | What happens |
| --- | --- |
| IF | Fetch the instruction at the program counter. |
| ID | Decode the instruction and read its source registers. |
| EX | Compute a result or address, or decide where a branch goes. |
| MEM | Read or write data memory for a load or store. |
| WB | Write the result to the destination register and retire the instruction. |

The three instructions in `sum.s` take seven cycles. The first needs five cycles to reach WB. The next two finish one cycle apart because their stages overlap. Cycles per instruction (CPI) is 7 divided by 3, or 2.33.

- **Instruction sets.** RV32IM (the default) and RV64IM (`--xlen=64`): the base integer instructions plus multiply and divide, with the common pseudo-instructions.
- **Pipeline.** Five stages: IF, ID, EX, MEM, WB. Forwarding lets the add in `sum.s` use both inputs before they have both reached WB.
- **Load-use stalls.** An instruction that needs a value loaded by the instruction right before it waits 1 cycle (a load-use stall).
- **Branch prediction and flushes.** Branches and jumps resolve in EX. A wrong guess throws away the 2 instructions fetched behind it, a 2-cycle penalty. The predictor is a 16-entry direct-mapped branch target buffer with a 2-bit counter per entry.
- **Statistics.** Every run reports cycles, instructions, CPI, stalls and mispredictions, counted cycle by cycle.
- **Memory.** Code starts at `0x00000000` and data (`.data`) at `0x10000000`. The stack pointer starts at `0x7ffffffc` on RV32 and `0x7ffffff0` on RV64. A run stops after 1,000,000 cycles unless `--limit N` says otherwise.

### When execution stops

- A program finishes when it runs off the end of the instruction list or retires `ecall`. Here `ecall` ends execution without performing a system call. An `ebreak` stops at a breakpoint.
- For a misaligned jump, check that the destination is a multiple of four bytes. Earlier instructions can finish, but the faulting jump does not write its return address.
- For a cycle limit, check the loop counter and exit branch before increasing `--limit`. For a memory error, inspect the base register and offset on the reported line.

The [hosted simulator](https://studyriscv.com) runs the engine as WebAssembly. With `riscvsim serve`, the CLI runs the engine locally and the browser displays its state.

## Build from source

Install a stable Rust toolchain from [rustup.rs](https://rustup.rs). Run these commands from the repository root to build the CLI and test all three Rust projects.

```sh
cargo build --release --locked --manifest-path cli/Cargo.toml
cargo test --locked --manifest-path sim-engine/Cargo.toml
cargo test --locked --manifest-path cli/Cargo.toml
cargo test --locked --manifest-path rust-core/Cargo.toml
```

The binary lands in `cli/target/release/riscvsim`. To build it and put it on your PATH in one step, run `cargo install --path cli`.

See the [testing guide](cli/docs/testing.md) for randomized stress tests, browser controls and WebAssembly checks.

## Contributing

Issues and pull requests are welcome; open an issue on the [issues page](../../issues), and see [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md) for the setup and the checklist. Before a pull request, run `cargo test` in `cli`, `sim-engine` and `rust-core`. Please report security problems privately, as described in [`.github/SECURITY.md`](.github/SECURITY.md).

## License

riscvsim is released under the [MIT License](LICENSE).
