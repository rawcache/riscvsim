// Generates lift_corpus.json for tests/asm_lift.rs (Run U1): public inputs only. See README.md.
//
//   node_modules/.bin/tsx sim-engine/tests/fixtures/gen_lift_corpus.mts > sim-engine/tests/fixtures/lift_corpus.json
//
// Sources: the three homepage examples (frontend/src/content/c-asm.json) and every C program
// written as a string literal in sim-engine/tests/c_*.rs. Site lesson, exercise and challenge
// solutions are never written here: they live in private-content/lift-corpus/.
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const fe = (p: string) => join(root, "frontend/src", p);

interface Entry {
  id: string;
  source: string;
  /** "a0": compare a0, halt kind and memory; "registers": the tests read other registers (compile-checked only). */
  interface: "a0" | "registers";
  /** One program per test case (assembly), or one C program. */
  asm?: string[];
  c?: string;
  /** Memory the tests check: [address, bytes]. */
  mem: Array<[number, number]>;
}
const out: Entry[] = [];
const regIsA0 = (r: string) => ["a0", "x10"].includes(r.trim().toLowerCase());

// homepage
const ex = JSON.parse(readFileSync(fe("content/c-asm.json"), "utf8"));
const homes: any[] = Array.isArray(ex) ? ex : (Object.values(ex).find(Array.isArray) as any[]);
for (const e of homes) out.push({ id: `homepage:${e.id}`, source: "homepage", interface: "a0", asm: [e.asm], mem: [] });

// C translator fixtures: Rust string literals in tests/c_*.rs that define main
const decode = (s: string) =>
  s.replace(/\\(n|t|r|0|\\|"|'|x[0-9a-fA-F]{2}|\n\s*)/g, (_m, e: string) =>
    e === "n" ? "\n" : e === "t" ? "\t" : e === "r" ? "\r" : e === "0" ? "\0" : e.startsWith("x") ? String.fromCharCode(parseInt(e.slice(1), 16)) : e.startsWith("\n") ? "" : e,
  );
const tdir = join(root, "sim-engine/tests");
for (const f of readdirSync(tdir).filter((n) => /^c_.*\.rs$/.test(n)).sort()) {
  const text = readFileSync(join(tdir, f), "utf8");
  const seen = new Set<string>();
  let k = 0;
  const lits = [
    ...[...text.matchAll(/r#"([\s\S]*?)"#/g)].map((m) => m[1]),
    ...[...text.matchAll(/(?<![r#\w])"((?:[^"\\]|\\[\s\S])*)"/g)].map((m) => decode(m[1])),
  ];
  for (const c of lits) {
    if (!/\bint\s+main\s*\(/.test(c) || seen.has(c)) continue;
    seen.add(c);
    out.push({ id: `c_fixture:${f.replace(/\.rs$/, "")}:${k++}`, source: "c_fixture", interface: "a0", c, mem: [] });
  }
}

process.stdout.write(`${JSON.stringify({ problems_without_reference: 0, programs: out }, null, 1)}\n`);
