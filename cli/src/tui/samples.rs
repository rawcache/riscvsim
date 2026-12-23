//! Built-in sample programs. The first four are the SAME programs the
//! browser simulator ships (see the samples embedded in cli/web/index.html);
//! keep the two lists in sync when one of them changes. The last one is an
//! RV64 program for the terminal tools (`xlen: 64`).

use super::code::Lang;

pub struct Sample {
    pub name: &'static str,
    pub file: &'static str,
    pub source: &'static str,
    /// Register width the sample is written for: 32 or 64.
    pub xlen: u32,
}

pub const SAMPLES: &[Sample] = &[
    Sample {
        name: "Add + forwarding",
        file: "add-forward.s",
        source: "# each add uses the previous result (watch the forwarded values travel)
addi t0, zero, 5
addi t1, t0, 3
add  t2, t1, t0
",
        xlen: 32,
    },
    Sample {
        name: "Load-use stall",
        file: "load-use.s",
        source: "# the add needs t1 one cycle before the load can deliver it (one stall)
.data
value:  .word 41

.text
addi t3, zero, 1
la   t0, value
lw   t1, 0(t0)
add  t2, t1, t3
",
        xlen: 32,
    },
    Sample {
        name: "Branch prediction",
        file: "branch-loop.s",
        source: "# a 3x loop: the predictor misses cold, learns, then misses the exit
addi t0, zero, 3
addi t1, zero, 0
loop:
addi t1, t1, 1
addi t0, t0, -1
bne  t0, zero, loop
addi t2, zero, 99
",
        xlen: 32,
    },
    Sample {
        name: "Array sum",
        file: "array-sum.s",
        source: "# sum four words from memory into a0
.data
readings: .word 12, 7, 31, 4

.text
la   t0, readings
addi t1, x0, 4
addi t2, x0, 0
loop:
lw   t3, 0(t0)
add  t2, t2, t3
addi t0, t0, 4
addi t1, t1, -1
bne  t1, x0, loop
mv   a0, t2
ecall
",
        xlen: 32,
    },
    RV64_SAMPLE,
];

/// The RV64 sample: 64-bit values, and what the word instructions (addw)
/// do to them.
pub const RV64_SAMPLE: Sample = Sample {
    name: "64-bit values",
    file: "wide-values.s",
    source: "# RV64 registers hold 64 bits; build 0x0000_0100_0000_0005
addi x5, x0, 1     # x5 = 1
slli x5, x5, 40    # x5 = 1 << 40
addi x6, x5, 5     # x6 = 0x0000_0100_0000_0005
addw x7, x6, x0    # addw keeps the low 32 bits: 5
addi x10, x0, -1   # -1 sets all 64 bits
",
    xlen: 64,
};

/// A program in the examples list.
pub struct Example {
    pub title: &'static str,
    pub what: &'static str,
    /// The file name, without its ending.
    pub stem: &'static str,
    /// The language it is written in.
    pub lang: Lang,
    pub source: &'static str,
    pub xlen: u32,
    /// The languages it can open in, its own among them. A test checks that
    /// the engine translates it, and that the answer stays the same.
    pub langs: &'static [Lang],
    /// What the program ends with. Tests hold every language to it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub answer: i64,
}

/// How many of [`EXAMPLES`] are about the processor. They come first.
pub const PROCESSOR_EXAMPLES: usize = 4;

const fn processor(title: &'static str, what: &'static str, stem: &'static str, sample: usize, langs: &'static [Lang], answer: i64) -> Example {
    let Sample { source, xlen, .. } = SAMPLES[sample];
    Example { title, what, stem, lang: Lang::Asm, source, xlen, langs, answer }
}

const fn program(title: &'static str, what: &'static str, stem: &'static str, source: &'static str, langs: &'static [Lang], answer: i64) -> Example {
    Example { title, what, stem, lang: Lang::C, source, xlen: 32, langs, answer }
}

const ASM_ONLY: &[Lang] = &[Lang::Asm];
const ALL: &[Lang] = &Lang::ALL;

pub const EXAMPLES: &[Example] = &[
    processor("Add and pass it on", "one result feeds the next", "add-forward", 0, ASM_ONLY, 13),
    processor("Wait for memory", "why a load can cost a cycle", "load-use", 1, ASM_ONLY, 42),
    processor("Guess a branch", "what happens at the end of a loop", "branch-loop", 2, ASM_ONLY, 99),
    processor("Add up a list", "a loop that reads memory", "array-sum", 3, &[Lang::C, Lang::Asm], 54),
    program("Hello", "print text and a number", "hello", HELLO, ALL, 0),
    program("Sum 1 to 5", "a loop", "sum", SUM, ALL, 15),
    program("Factorial", "a function that calls itself", "factorial", FACTORIAL, ALL, 120),
    program("Greatest common divisor", "a loop with a remainder", "gcd", GCD, ALL, 6),
    program("Bubble sort", "loops inside loops", "bubble-sort", BUBBLE, ALL, 12345),
    program("Binary search", "halving a sorted list", "binary-search", SEARCH, ALL, 5),
    program("Prime numbers", "a function called in a loop", "primes", PRIMES, ALL, 10),
    processor("64-bit values", "numbers too big for 32 bits", "wide-values", 4, ASM_ONLY, -1),
];

const HELLO: &str = "#include <stdio.h>

int main() {
    int age = 20;
    printf(\"Hello!\\n\");
    printf(\"Next year you will be %d.\\n\", age + 1);
    return 0;
}
";

const SUM: &str = "// Add up the numbers from 1 to 5.
int main() {
    int sum = 0;
    for (int i = 1; i <= 5; i++) {
        sum += i;
    }
    return sum;
}
";

const FACTORIAL: &str = "// A function that calls itself: 5 * 4 * 3 * 2 * 1.
int factorial(int n) {
    if (n <= 1) {
        return 1;
    }
    return n * factorial(n - 1);
}

int main() {
    return factorial(5);
}
";

const GCD: &str = "// The largest number that divides both 48 and 18.
int main() {
    int a = 48;
    int b = 18;
    while (b != 0) {
        int rest = a % b;
        a = b;
        b = rest;
    }
    return a;
}
";

const BUBBLE: &str = "// Sort 5, 3, 4, 1, 2, then pack them into one number.
int main() {
    int list[5] = {5, 3, 4, 1, 2};
    for (int end = 0; end < 4; end++) {
        for (int i = 0; i < 4 - end; i++) {
            if (list[i] > list[i + 1]) {
                int kept = list[i];
                list[i] = list[i + 1];
                list[i + 1] = kept;
            }
        }
    }
    int packed = 0;
    for (int at = 0; at < 5; at++) {
        packed = packed * 10 + list[at];
    }
    return packed;
}
";

const SEARCH: &str = "// Find 23 in a sorted list by halving it. The answer is its index.
int main() {
    int list[8] = {2, 5, 8, 12, 16, 23, 38, 56};
    int low = 0;
    int high = 7;
    while (low <= high) {
        int middle = (low + high) / 2;
        if (list[middle] == 23) {
            return middle;
        }
        if (list[middle] < 23) {
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    return -1;
}
";

const PRIMES: &str = "// Count the prime numbers up to 30.
int is_prime(int n) {
    for (int d = 2; d < n; d++) {
        if (n % d == 0) {
            return 0;
        }
    }
    return 1;
}

int main() {
    int count = 0;
    for (int n = 2; n < 31; n++) {
        if (is_prime(n)) {
            count++;
        }
    }
    return count;
}
";
