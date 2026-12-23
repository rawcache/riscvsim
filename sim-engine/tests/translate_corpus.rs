//! Every C program of `fixtures/lift_corpus.json` through the source
//! translators: how many translate, and whether each result still gives the
//! same answer and prints the same text when it is compiled again.
//!
//! `TRANSLATE_REPORT=1` also prints why programs are refused, and
//! `TRANSLATE_DUMP=<folder>` writes every result and its answer down, for a
//! check with real compilers.

use sim_engine::{assemble, c_to_asm, c_to_cpp, c_to_rust, cpp_to_asm, cpp_to_rust, lift_to_c, rust_to_asm, LiftOptions, Pipeline, TranslateError};
use std::collections::BTreeMap;

/// How a run ended, a0, and what was printed.
type Answer = (Option<&'static str>, u32, String);

fn answer(asm: &str) -> Result<Answer, String> {
    let program = assemble(asm).map_err(|e| format!("does not assemble: {}", e[0].message))?;
    let mut p = Pipeline::new(program);
    p.run(sim_engine::DEFAULT_MAX_CYCLES);
    let halt = p.snapshot().halt.map(|h| h.kind);
    Ok((halt, p.registers()[10], String::from_utf8_lossy(p.printed()).into_owned()))
}

/// The C programs of the corpus that compile to RV32: name and source.
fn programs() -> Vec<(String, String)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/lift_corpus.json");
    let corpus: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    corpus["programs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| Some((e["id"].as_str()?.to_string(), e["c"].as_str()?.to_string())))
        .filter(|(_, c)| c_to_asm(c).is_ok())
        .collect()
}

#[derive(Default)]
struct Count {
    /// Of the files with the results.
    suffix: &'static str,
    translated: usize,
    compared: usize,
    mismatches: Vec<String>,
    refused: BTreeMap<String, Vec<String>>,
}

impl Count {
    /// `back` compiles the result again; without it only the count matters.
    fn add(&mut self, name: &str, want: &Answer, result: Result<String, TranslateError>, back: &dyn Fn(&str) -> Option<Result<String, TranslateError>>) {
        let text = match result {
            Ok(text) => text,
            Err(e) => return self.refused.entry(e.message).or_default().push(name.to_string()),
        };
        self.translated += 1;
        if let Some(folder) = std::env::var_os("TRANSLATE_DUMP").filter(|_| !self.suffix.is_empty() && want.0 == Some("complete")) {
            let file = |end: &str| std::path::Path::new(&folder).join(format!("{}{end}", name.replace([':', '.'], "_")));
            std::fs::write(file(&format!(".{}", self.suffix)), &text).unwrap();
            let answer = format!("{}{}", want.2, want.1 as i32);
            std::fs::write(file(&format!(".{}.want", self.suffix)), answer).unwrap();
        }
        let Some(asm) = back(&text) else { return };
        // Without an end within the limit there is no answer to compare.
        if want.0.is_none() {
            return;
        }
        self.compared += 1;
        match asm.map_err(|e| format!("line {}: {}", e.line, e.message)).and_then(|asm| answer(&asm)) {
            Ok(got) if got == *want => {}
            other => self.mismatches.push(format!("{name}: want {want:?}, got {other:?}\n{text}")),
        }
    }

    fn report(&self, direction: &str) {
        println!("{direction}: {} translate, {} compared, {} mismatches", self.translated, self.compared, self.mismatches.len());
        if std::env::var_os("TRANSLATE_REPORT").is_some() {
            let mut why: Vec<_> = self.refused.iter().collect();
            why.sort_by_key(|(_, names)| std::cmp::Reverse(names.len()));
            for (message, names) in why.iter().take(60) {
                let message: String = message.chars().take(150).collect();
                println!("  {:4}  {message}  [{}]", names.len(), names[0]);
            }
        }
    }
}

/// The C++ reader takes no pointers. What the translator writes is C again
/// without the few words that only C++ has.
fn as_c(cpp: &str) -> String {
    cpp.replace("std::", "").replace(" : int {", " {").replace("extern \"C\" ", "").replace("nullptr", "0").replace("(char *)\"", "\"").replace("<cstdio>", "<stdio.h>")
}

#[test]
fn corpus_translations_give_the_same_answers() {
    let programs = programs();
    let [mut cpp, mut rust, mut c, mut cpp_rust] = ["cpp", "rs", "", "from-cpp.rs"].map(|suffix| Count { suffix, ..Count::default() });
    for (name, source) in &programs {
        let asm = c_to_asm(source).unwrap();
        let want = answer(&asm).unwrap();
        cpp.add(name, &want, c_to_cpp(source), &|text| Some(cpp_to_asm(text).or_else(|_| c_to_asm(&as_c(text)))));
        // Through C++, for C++ that the reader takes.
        if let Some(text) = c_to_cpp(source).ok().filter(|text| cpp_to_asm(text).is_ok()) {
            cpp_rust.add(name, &want, cpp_to_rust(&text), &|text| Some(rust_to_asm(text)));
        }
        rust.add(name, &want, c_to_rust(source), &|text| Some(rust_to_asm(text)));
        let lifted = match lift_to_c(&asm, &LiftOptions::default()) {
            Ok(l) if l.complete => Ok(l.c),
            Ok(l) => Err(TranslateError { line: 0, message: l.warnings.first().map(|w| w.message.clone()).unwrap_or_default() }),
            Err(e) => Err(TranslateError { line: 0, message: e.message }),
        };
        c.add(name, &want, lifted, &|text| Some(c_to_asm(text)));
    }
    println!("{} programs", programs.len());
    cpp.report("C to C++");
    rust.report("C to Rust");
    c.report("RV32 to C");
    cpp_rust.report("C++ to Rust");
    let wrong: Vec<&String> = [&cpp, &rust, &c, &cpp_rust].iter().flat_map(|k| &k.mismatches).collect();
    assert!(wrong.is_empty(), "{} mismatches, the first:\n{}", wrong.len(), wrong[0]);
    // What translates today keeps translating. Raise these when more does.
    for (direction, count, least) in [("C to C++", &cpp, 417), ("C to Rust", &rust, 146), ("RV32 to C", &c, 430), ("C++ to Rust", &cpp_rust, 91)] {
        assert!(count.translated >= least, "{direction}: only {} programs translate, and {least} did before", count.translated);
        assert!(count.compared >= least, "{direction}: only {} results were compared", count.compared);
    }
}
