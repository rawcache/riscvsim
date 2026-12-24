# Limits and coverage

What `riscvsim` accepts, and where it stops. The numbers and the subset
lists below are checked against the engine's constants by
`cli/tests/readme_cli.rs`, so they cannot drift silently.

See also: [architecture](architecture.md), [testing](testing.md),
[lessons](lessons.md), [README](../../README.md#what-it-simulates)

## Instruction set

- **RV32IM** (default) and **RV64IM** (`--xlen=64`) support the base integer
  instructions and M (multiply, divide and remainder). RV64 adds `ld`, `sd`, `lwu` and the `*w` word forms.
- **Pseudo-instructions:** the common set (`li`, `la`, `mv`, `j`, `call`,
  `ret`, branch aliases and more).
- **Not supported:** A, F, D, C and every other extension; CSR
  instructions; privileged instructions and modes; interrupts. Using one
  is an assembly error. `fence` and `fence.i` are accepted and do nothing.
- **`ecall` prints and ends programs.** It looks at `a7`: five numbers
  print (see [Printing](#printing)), and any other number, also the 0 it
  starts with, ends the program. Other system calls are not supported. `ebreak` always ends it. Programs
  cannot read input, open files or ask for memory.
- **Input is source code:** RISC-V, or the parts of C, C++ and Rust
  [listed below](#translation-subsets). No ELF loading, no object files, no
  linker.

## Memory and run limits

| Item | Value |
| --- | --- |
| Code base | `0x00000000` |
| Data base (`.data`) | `0x10000000` |
| Initial `sp`, RV32 / RV64 | `0x7ffffffc` / `0x7ffffff0` |
| Default cycle limit | 1,000,000 (`--limit N` to change) |

## When execution stops

- A program finishes when it runs off the end of the instruction list or retires an `ecall` that does not print (see [Printing](#printing)). An `ebreak` stops at a breakpoint.
- For a misaligned jump, check that the destination is a multiple of four bytes. Earlier instructions can finish, but the faulting jump does not write its return address.
- For a cycle limit, check the loop counter and exit branch before increasing `--limit`. For a memory error, inspect the base register and offset on the reported line.

## Printing

An `ecall` that prints acts when it reaches write back, and the program goes
on after it. The numbers are the ones RARS uses:

| `a7` | What it prints |
| --- | --- |
| 1 | `a0` as a signed number |
| 4 | the text at the address in `a0`, up to its zero byte |
| 11 | `a0` as one character |
| 34 | `a0` in hex, without `0x` and without zeros in front |
| 36 | `a0` as an unsigned number |

On RV64 the numbers are 64 bits wide. A program stops with a message when it
prints more than 64 KB, or when a text has no zero byte within 4 KB.

- **C:** `printf` with fixed text and `%d %i %u %x %c %s %%`, also `%ld` and
  `%lld` on RV64, and `puts` and `putchar`. No widths and no `%f`. The result
  of `printf` cannot be used. The headers `stdio.h`, `stdlib.h`, `stdint.h`,
  `stdbool.h` and `string.h` can be included, but these three are the only
  functions from them that work.
- **C++:** `std::cout <<` with text, whole numbers, `char`, `bool` and
  `std::endl`, with or without `using namespace std;`, and `printf` as in C.
- **Rust:** `println!` and `print!` with fixed text, `{}` and `{name}`, for
  whole numbers up to 32 bits, `char`, `bool` and text in quotes.
- **Between languages:** printing is translated when it means the same.
  RISC-V becomes `printf` and `putchar` when the number in `a7` is certain.
  Otherwise the translation is refused with the reason.

`riscvsim run` shows the printed text above the registers. For C and C++ it
then says what `main` returned, and for Rust the number the program ended
with, if it has one. `--json` and the
`mcp` tools have it in the field `printed`.

## Resource limits

From [`sim-engine/src/limits.rs`](../../sim-engine/src/limits.rs). Each
one produces a plain-English error that names it.

| Constant | Value |
| --- | --- |
| `MAX_SOURCE_BYTES` | 1048576 |
| `MAX_LINE_LENGTH` | 16384 |
| `MAX_NESTING_DEPTH` | 64 |
| `MAX_STRUCT_BYTES` | 1048576 |
| `MAX_LABELS` | 65536 |
| `MAX_STRING_LITERAL_BYTES` | 8192 |
| `MAX_INSTRUCTIONS` | 131072 |
| `MAX_DATA_BYTES` | 4194304 |

## Translation subsets

The translators are built into the engine; no compiler is needed.
`riscvsim translate --subset c|cpp|rust` prints the same lists.
[How translations between languages work](../../sim-engine/docs/translation.md)
says what changes on the way and what is refused.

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

### C: supported

- char, short, int, long, long long, signed and unsigned (char is unsigned; ILP32 on RV32, LP64 on RV64)
- casts & sizeof
- character literals
- local variables & fixed arrays
- block scopes & shadowing
- pointers: & and *, arithmetic scaled by element size, arrays decay to pointers, pointer parameters & results
- pointer casts, void * & pointer-width integer casts
- globals with constant initializers
- string literals (read-only data)
- enums & typedef
- structs & unions: nesting, arrays, pointers & ->, copies, {...} and .member initializers, by-value arguments & results
- arithmetic, comparisons, bitwise & compound assignment, && || !
- if/else
- while/for/do-while
- switch with fallthrough
- break/continue (also continue inside switch)
- functions (up to 7 integer args)
- void functions & (void) parameter lists
- recursion
- prototypes without a body call hand-written assembly (psABI)
- #define/#undef/#if/#ifdef
- #include of stdio.h, stdlib.h, stdint.h, stdbool.h & string.h
- printing with printf (%d, %i, %u, %x, %c, %s, %%, and %ld & %lld on RV64), puts & putchar
- to C++: also structs, unions, enums, typedefs, pointers, globals & text
- to Rust: also unsigned types & all for loops

### C: not supported yet

- function pointers & pointers to arrays
- bit-fields, flexible array members, anonymous members & function pointers in structs
- variable-length arrays
- floats & other decimal numbers
- goto
- 64-bit integers on RV32
- scanf & all other library functions
- other headers
- widths in printf, such as %5d
- to C++: reading a union member other than the one written last
- to Rust: structs, unions, enums, typedefs, pointers, text in variables, globals, long, bool & %x (they compile to assembly)
- to Rust: arrays without first values & variables that may be read before they are set

### C++: supported

- int/bool variables
- C integer types, casts & sizeof
- fixed arrays
- enums, typedef, structs & unions (with '.', copies, {...} initializers, by-value arguments & results)
- local auto with initializer
- true/false
- and/or/not
- arithmetic & control flow incl. do-while & switch
- functions (up to 7 int/bool args, including void helpers)
- recursion
- #define/#if preprocessor
- #include of iostream, cstdio, cstdlib, cstdint & cstring
- printing with std::cout, std::endl, printf, puts & putchar

### C++: not supported yet

- classes & inheritance
- templates
- polymorphism
- overloading
- pointers & references
- globals
- std::string & text in variables
- floats & other decimal numbers
- std::cin, scanf & the rest of the standard library
- other headers
- widths in printf, such as %5d
- enums, structs & unions in C or Rust output (they compile to assembly)
- C integer types other than int in Rust output

### Rust: supported

- i32/bool values
- u32, i16, u16, i8, u8 & char
- let/let mut
- fixed local arrays
- arithmetic & control flow
- while/loop/for ranges
- functions (up to 7 scalar args)
- recursion
- fixed text in quotes
- printing with println! & print! ({} and {name})
- std::process::exit as the one line of main

### Rust: not supported yet

- references & lifetimes
- structs/enums/traits (C and C++ enums, structs & unions do not translate to Rust)
- generics
- closures & match
- heap collections
- String
- floats & other decimal numbers
- widths & formats such as {:5} & {:?}
- other macros & the rest of the standard library
