# How translations between languages work

One rule comes first: a translation gives the same answer as the program it
came from, or it is refused with the reason. `tests/translate_corpus.rs`
translates every C program of the corpus, compiles the result again and
compares the answers. It also holds the number of programs that translate, so
that number cannot drop unnoticed.

## C to Rust

- **Numbers.** `int`, `unsigned int`, `short`, `unsigned short`,
  `signed char` and `unsigned char` become `i32`, `u32`, `i16`, `u16`, `i8`
  and `u8`. `char` is unsigned, as on RISC-V, and becomes `u8`. `long` is
  refused, because its size depends on the target.
- **Overflow.** Plain `+` stops a Rust program that goes past the largest
  number, and RISC-V does not. So the translator works out how large each
  value can get. Where it cannot overflow the plain operator stays;
  everywhere else it writes `a.wrapping_add(b)` and its family.
- **Loops.** `for (int i = a; i <= b; i++)` becomes `for i in a..=b` when `b`
  stays the same, only the loop changes `i`, nothing uses `i` after it, and
  `b` is known to be below the largest `int`. Every other `for` becomes
  `while`, with the step written before each `continue` as well.
- **Main.** When `main` returns a number, its code moves to
  `fn answer() -> i32`, and `fn main()` ends the program with
  `std::process::exit(answer())`. A `main` that can only return 0 becomes a
  plain `fn main()`.
- **Division by 0.** RISC-V gives -1, C leaves it open, and Rust stops the
  program. A division by a fixed 0 is refused; any other stays a division.
- **An index outside its list.** C leaves this open as well, and Rust stops.
- **Refused:** pointers, strings, variables outside of functions, structs,
  unions, enums, typedefs, `long`, a list without first values, and a variable
  that may be read before it is set.

## C to C++

C++ takes most C as it is, so the text and the comments of the program stay.
These places change:

- a cast where C converts by itself and C++ does not: from `void *`, between
  pointer types, from text in quotes to `char *`, and from a number to an enum;
- a cast in a list for a number that might not fit;
- `++`, `--` and `+=` on an enum, which are written out;
- `{.y = 2, .x = 1}`, which is put in order;
- names that are words of C++, such as `class` and `new`;
- a declaration in front of a call to a function that comes later;
- a type from inside a struct, which is `Outer::Inner` outside of it;
- `return 0;` where a function could end without a result.

**Unions.** C reads the bytes of a union as whichever member is asked for. C++
only has the member that was written last. A program that reads one member and
writes another is refused, also when the program itself keeps track of which
one is valid.

## The line map

`translate_annotated` says for each instruction which source line it came
from, for C, C++ and Rust.
