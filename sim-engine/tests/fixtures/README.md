# Lifter corpus

`lift_corpus.json` is the input of `corpus_round_trips` in `tests/asm_lift.rs`.
Each program is lifted to C with `lift_to_c` and compiled back with `c_to_asm`.
Programs whose tests read only a0 also have to end the same way as the original
(same halt kind, a0, data segment and checked memory). Programs whose tests
read other registers only have to compile back.

Regenerate it from the repository root after the homepage examples or the C
translator tests change:

```
node_modules/.bin/tsx sim-engine/tests/fixtures/gen_lift_corpus.mts > sim-engine/tests/fixtures/lift_corpus.json
```

`gen_lift_corpus.mts` reads only public inputs:

- the homepage examples (`frontend/src/content/c-asm.json`)
- every C program written as a string literal in `sim-engine/tests/c_*.rs`

Site lesson, exercise and challenge solutions are not published with this
crate. In the private repository they are in `private-content/lift-corpus/`
(`corpus.json` and its generator `gen.mts`). The test adds that file when it
exists and skips it silently otherwise.
