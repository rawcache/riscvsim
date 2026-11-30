# The six lessons

`riscvsim demo` is a short course on the pipeline. Each lesson is a few
lines of assembly, played one cycle at a time with a sentence per cycle.
The lessons are defined in [`cli/src/lessons.rs`](../src/lessons.rs);
each one lists the register values it must end with, and the tests check
them.

See also: [architecture](architecture.md) · [testing](testing.md) ·
[limits](limits.md) · [README](../../README.md#see-it-work)

```sh
riscvsim demo --list      # the list
riscvsim demo 3           # by number
riscvsim demo loops       # or by name
```

| # | Name (`demo <name>`) | What it teaches | Ends with |
| --- | --- | --- | --- |
| 1 | Your first instructions (`first-steps`) | Five independent instructions each move one stage per cycle through IF, ID, EX, MEM and WB. Registers, `x0`, ABI names. | `x11 = 13`, 9 cycles, no stalls |
| 2 | Waiting for memory (`load-use`) | A load gets its value in MEM, one stage after the ALU, so an `add` that needs it right away waits one cycle. Also shows where `.data` starts. | `x7 = 41`, `x10 = 42`, one stall |
| 3 | Skipping the wait (`forwarding`) | Each instruction uses the result just computed; forwarding hands it from EX/MEM or MEM/WB to EX, so nothing waits. | `x6 = 8`, `x7 = 13`, no stalls |
| 4 | Guessing wrong (`branches`) | The pipeline guesses a branch at fetch and checks it in EX. A wrong guess throws away the instructions fetched behind it. | `x6 = 3`, `x7 = 99` |
| 5 | Loops (`loops`) | Adds 1 to 10 while a counter counts down. The loop branch is guessed wrong twice: once before the predictor learns it, and once at the exit. | `x5 = 0`, `x6 = 55`, 2 mispredictions |
| 6 | Wide values, RV64 (`wide-values`) | RV64 registers hold 64 bits; the word form `addw` keeps only the low 32 bits and sign-extends them. | `x7 = 5`, `x10 = -1` |

On a terminal the lessons are interactive: `Enter` next cycle, `a`
autoplay, `+`/`-` speed, `b` back, `r` restart, `q` quit. Piped, each
lesson prints as plain text; the README shows lesson 1 exactly as
printed.

## Reporting a lesson problem

If a sentence is wrong or unclear, open an issue with the "Lesson or
website problem" form and include the lesson number and the cycle.
