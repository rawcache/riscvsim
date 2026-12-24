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
  <img src="assets/terminal.svg" width="760" alt="riscvsim stepping through a three-line program: the current line, the registers and the five pipeline stages change each cycle.">
</p>

Write a small program in C, C++, Rust or RISC-V, then watch a processor run it one step at a time. riscvsim shows where every instruction is, which registers change, and says in plain words why an instruction has to wait.

It runs in your terminal, works offline and needs no account.

## Install

**macOS with Homebrew**

```sh
brew install rawcache/riscvsim/riscvsim
```

**macOS and Linux**

```sh
curl -fsSL https://studyriscv.com/install.sh | sh
```

<details>
<summary><b>Windows, or download it yourself</b></summary>

**Windows PowerShell** (there is no prebuilt Windows binary yet, so this builds from source and needs Rust and Git)

```powershell
irm https://studyriscv.com/install.ps1 | iex
```

Downloads for macOS and Linux, with checksums, are on the [releases page](../../releases).

</details>

## Quick start

```sh
riscvsim
```

Choose **Step through an example** and press **Enter** to move forward. There is nothing to memorize: the bottom line always shows the keys you can use.

| Key | What it does |
| --- | --- |
| `Enter` | Move to the next line or instruction |
| `←` | Go back |
| `Space` | Play or pause |
| `Tab` | Switch between RISC-V, registers, memory and other languages |
| `Shift+Tab` | Move between your code and the result |
| `/` | See every command |

To open your own file, run `riscvsim tui sum.c`. It also takes `.cpp`, `.rs` and `.s`.

New to processors? `riscvsim demo` teaches the pipeline in [six short lessons](cli/docs/lessons.md).

<details>
<summary>See lesson 1</summary>

<p align="center">
  <img src="assets/demo.svg" width="760" alt="riscvsim demo in a terminal: lesson 1 lists five instructions and shows the first one being fetched.">
</p>

</details>

## Run a program and check the answer

Save this as `sum.c`. It adds 10 and 20.

```c
int main() {
    int a = 10;
    int b = 20;
    return a + b;
}
```

```sh
riscvsim run sum.c
```

The output starts with the answer, and the registers follow:

```text
✓ sum.c · C · 17 instructions · RV32IM 5-stage pipeline

main returned 30
```

`.cpp` and `.rs` files work the same way. In RISC-V, the program is `sum.s`:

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

Add `--expect` to test a result. It is handy for homework and scripts: the exit code is 0 only if every check matches (1 if any does not).

```sh
riscvsim run sum.s --expect t2=30
```

The last line is then:

```text
✓ t2 = 30
```

## Languages

riscvsim translates code itself, so you do not need a compiler.

| From | To |
| --- | --- |
| C, C++ and Rust | RISC-V (32-bit or 64-bit), and each other |
| 32-bit RISC-V | C |

```sh
riscvsim translate --from c --to rv32 sum.c
```

Each language is a teaching subset, not the whole language. Printing works with `printf`, `std::cout` and `println!`. When something is not supported, riscvsim names the line and the reason instead of guessing. See [what each language supports](cli/docs/limits.md#translation-subsets).

## Commands

| Command | What it does |
| --- | --- |
| *(none)* | Open riscvsim and choose what to do |
| `tui` | Open a file and step through it |
| `run` | Run a program and show the registers it changed |
| `demo` | Six short lessons on the pipeline |
| `translate` | Turn one language into another |
| `serve` | Open the simulator in your browser, from your own computer |
| `mcp` | Let an AI agent run and check RISC-V programs |
| `doctor` | Check your install and look for updates |
| `completions` | Tab completion for bash, zsh or fish |

Every command has `--help` with examples. Add `--xlen=64` for 64-bit registers.

## Use with AI agents

`riscvsim mcp` lets a coding agent assemble, run and check RISC-V programs on your computer. Nothing is uploaded. Paste this into your agent:

```text
Set up studyriscv for me. Follow the instructions at studyriscv.com/docs/setup.md
```

<details>
<summary><b>Set it up by hand</b></summary>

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

</details>

## What it simulates

riscvsim models one processor with a classic five-stage pipeline. It supports the RV32IM and RV64IM instruction sets: whole-number math, memory, branches, multiply and divide.

| Stage | What happens |
| --- | --- |
| IF | Fetch the next instruction |
| ID | Decode it and read its registers |
| EX | Do the math, or decide where a branch goes |
| MEM | Read or write memory |
| WB | Write the result to a register |

<details>
<summary><b>Exact behavior and numbers</b></summary>

- **Pipeline.** Five stages: IF, ID, EX, MEM, WB. Forwarding passes a result straight to the instruction that needs it.
- **Waiting for memory.** An instruction that needs a value loaded by the one right before it waits 1 cycle (a load-use stall).
- **Branches.** Branches and jumps are decided in EX. A wrong guess throws away the 2 instructions fetched behind it, a 2-cycle penalty. The predictor is a 16-entry direct-mapped branch target buffer with a 2-bit counter per entry.
- **Memory.** Code starts at `0x00000000` and data (`.data`) at `0x10000000`. The stack pointer starts at `0x7ffffffc` on RV32 and `0x7ffffff0` on RV64.
- **Limit.** A run stops after 1,000,000 cycles unless you pass `--limit N`.

</details>

It is made for learning, so it does not boot an operating system or load compiled programs. A program prints and ends with `ecall`; other system calls are not supported. See [all supported instructions and limits](cli/docs/limits.md).

The same engine runs the free lessons and simulator at [studyriscv.com](https://studyriscv.com).

## Build from source

You need a stable [Rust toolchain](https://rustup.rs).

```sh
cargo install --path cli
```

See [how the code is organized](cli/docs/architecture.md) and [how it is tested](cli/docs/testing.md).

## Contributing

Bug reports, lesson fixes and small pull requests are welcome. Start with an [issue](../../issues) or the [contributing guide](.github/CONTRIBUTING.md). Please report security problems [privately](.github/SECURITY.md).

## License

riscvsim is released under the [MIT License](LICENSE).
