# Limits and coverage

What `riscvsim` accepts, and where it stops. The numbers and the subset
lists below are checked against the engine's constants by
`cli/tests/readme_cli.rs`, so they cannot drift silently.

See also: [architecture](architecture.md) · [testing](testing.md) ·
[lessons](lessons.md) · [README](../../README.md#what-it-simulates)

## Instruction set

- **RV32IM** (default) and **RV64IM** (`--xlen=64`): the
  file's first line): the base integer instructions and M (multiply,
  divide, remainder). RV64 adds `ld`, `sd`, `lwu` and the `*w` word forms.
- **Pseudo-instructions:** the common set (`li`, `la`, `mv`, `j`, `call`,
  `ret`, branch aliases and more); the README lists them all.
- **Not supported:** A, F, D, C and every other extension; CSR
  instructions; privileged instructions and modes; interrupts. Using one
  is an assembly error. `fence` and `fence.i` are accepted and do nothing.
- **No system calls.** `ecall` or `ebreak` reaching WB ends the program.
- **Input is assembly source.** No ELF loading, no object files, no linker.

## Memory and run limits

| Item | Value |
| --- | --- |
| Code base | `0x00000000` |
| Data base (`.data`) | `0x10000000` |
| Initial `sp`, RV32 / RV64 | `0x7ffffffc` / `0x7ffffff0` |
| Default cycle limit | 1,000,000 (`--limit N` to change) |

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

### C: not supported yet

- function pointers & pointers to arrays
- bit-fields, flexible array members, anonymous members & function pointers in structs
- variable-length arrays
- floats
- goto
- 64-bit integers on RV32
- #include & standard library calls
- enums, structs & unions in C++ or Rust output (they compile to assembly)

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

### C++: not supported yet

- classes & inheritance
- templates
- polymorphism
- overloading
- pointers & references
- globals
- strings
- floats
- standard library
- enums, structs & unions in C or Rust output (they compile to assembly)

### Rust: supported

- i32/bool values
- let/let mut
- fixed local arrays
- arithmetic & control flow
- while/loop/for ranges
- functions (up to 7 scalar args)
- recursion

### Rust: not supported yet

- references & lifetimes
- structs/enums/traits (C and C++ enums, structs & unions do not translate to Rust)
- generics
- closures & match
- heap collections
- strings
- floats
- macros & standard library
