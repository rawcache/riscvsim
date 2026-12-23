//! `riscvsim mcp`: a Model Context Protocol server on stdin and stdout.
//!
//! JSON-RPC 2.0, one message per line. Stdout carries only responses;
//! anything else goes to stderr. Three tools, all on the same loader and
//! engine as `riscvsim run`: `assemble`, `run` and `check`.

use crate::run::{self, Finished, Outcome};
use crate::term::Paint;
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};
use std::process::ExitCode;

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_MAX_CYCLES: u64 = 10_000;

/// Serve until stdin closes.
pub fn serve() -> ExitCode {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(&line) {
            let mut out = stdout.lock();
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

/// One line in, at most one line out.
pub fn handle_line(line: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(line) {
        Ok(message) => handle(&message),
        Err(_) => Some(error(Value::Null, -32700, "Parse error")),
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn handle(message: &Value) -> Option<Value> {
    let Some(obj) = message.as_object() else {
        return Some(error(Value::Null, -32600, "Invalid Request"));
    };
    // A notification (no id) never gets a reply; neither does a response.
    let id = obj.get("id")?.clone();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        if obj.contains_key("result") || obj.contains_key("error") {
            return None;
        }
        return Some(error(id, -32600, "Invalid Request"));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => reply(id, initialize(&params)),
        "ping" => reply(id, json!({})),
        "tools/list" => reply(id, json!({ "tools": tools() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, -32602, "tools/call needs params.name"));
            };
            let empty = Value::Object(Map::new());
            let args = params.get("arguments").unwrap_or(&empty);
            match call(name, args) {
                Some(result) => reply(id, result),
                None => error(id, -32602, &format!("Unknown tool: {name}")),
            }
        }
        _ => error(id, -32601, "Method not found"),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked.filter(|v| PROTOCOL_VERSIONS.contains(v)).unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "riscvsim", "version": crate::VERSION },
    })
}

fn tools() -> Value {
    let source = json!({ "type": "string", "description": "RISC-V assembly source, one instruction per line" });
    let isa = json!({ "type": "string", "enum": ["rv32", "rv64"], "description": "register width: rv32 (RV32IM, the default) or rv64 (RV64IM)" });
    let max_cycles = json!({ "type": "integer", "minimum": 1, "default": DEFAULT_MAX_CYCLES, "description": "stop after this many cycles" });
    json!([
        {
            "name": "assemble",
            "description": "Assemble a RISC-V program without running it. Returns the instruction count, or the assembler errors with their line numbers.",
            "inputSchema": {
                "type": "object",
                "properties": { "source": source, "isa": isa },
                "required": ["source"],
                "additionalProperties": false,
            },
        },
        {
            "name": "run",
            "description": "Assemble and run a RISC-V program on a 5-stage pipeline (forwarding, load-use stalls, branch prediction). Returns the nonzero registers at the end (x name and ABI name), cycles, instructions retired, CPI, stalls and flushes.",
            "inputSchema": {
                "type": "object",
                "properties": { "source": source, "isa": isa, "max_cycles": max_cycles },
                "required": ["source"],
                "additionalProperties": false,
            },
        },
        {
            "name": "check",
            "description": "Run a RISC-V program and compare final registers with expected values, like riscvsim run --expect. Returns pass or fail per register with the actual value.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": source,
                    "isa": isa,
                    "expect": {
                        "type": "object",
                        "description": "register name (x0 to x31, or an ABI name such as a0) to expected integer value",
                        "additionalProperties": { "type": "integer" },
                    },
                },
                "required": ["source", "expect"],
                "additionalProperties": false,
            },
        },
    ])
}

/// A tool error: a message for the agent, `isError: true`.
fn tool_error(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

fn tool_ok(text: String, data: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": data, "isError": false })
}

/// Run a tool. `None` for an unknown tool name.
fn call(name: &str, args: &Value) -> Option<Value> {
    let result = match name {
        "assemble" => assemble_tool(args),
        "run" => run_tool(args),
        "check" => check_tool(args),
        _ => return None,
    };
    Some(result.unwrap_or_else(|message| tool_error(&message)))
}

fn allow_only(args: &Value, keys: &[&str]) -> Result<(), String> {
    let Some(obj) = args.as_object() else {
        return Err("arguments must be an object".into());
    };
    match obj.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown argument '{k}'; this tool takes {}", keys.join(", "))),
        None => Ok(()),
    }
}

fn source_arg(args: &Value) -> Result<&str, String> {
    args.get("source").and_then(Value::as_str).ok_or_else(|| "missing 'source': the assembly program as a string".into())
}

fn xlen_arg(args: &Value) -> Result<u32, String> {
    match args.get("isa") {
        None | Some(Value::Null) => Ok(32),
        Some(v) => match v.as_str() {
            Some("rv32") => Ok(32),
            Some("rv64") => Ok(64),
            _ => Err(format!("'isa' must be \"rv32\" or \"rv64\", but found {v}")),
        },
    }
}

fn isa_name(xlen: u32) -> &'static str {
    if xlen == 64 {
        "RV64IM"
    } else {
        "RV32IM"
    }
}

/// Assembler errors as one message, a line per error.
fn assembly_failed(errors: &[(usize, String)]) -> String {
    let n = errors.len();
    let mut text = format!("assembly failed with {n} error{}; nothing was run", if n == 1 { "" } else { "s" });
    for (line, message) in errors {
        text.push_str(&format!("\nline {line}: {message}"));
    }
    text
}

fn assemble_tool(args: &Value) -> Result<Value, String> {
    allow_only(args, &["source", "isa"])?;
    let (source, xlen) = (source_arg(args)?, xlen_arg(args)?);
    let built = crate::machine::build(source, xlen).map_err(|e| assembly_failed(&e))?;
    let n = built.listing.len();
    Ok(tool_ok(
        format!("assembled {} for {}", run::plural(n as u64, "instruction"), isa_name(xlen)),
        json!({ "ok": true, "isa": isa_name(xlen), "instructions": n }),
    ))
}

/// Run to the end; a fault or the cycle limit is a tool error.
fn run_to_end(source: &str, xlen: u32, limit: u64) -> Result<Finished, String> {
    let f = run::run_quiet(source, xlen, limit).map_err(|e| assembly_failed(&e))?;
    // What was printed before the error is often what explains it.
    let printed = match run::printed_part(&f.printed, &Paint::fixed(false, true)) {
        part if part.is_empty() => part,
        part => format!("\n\n{}", part.trim_end()),
    };
    match &f.outcome {
        Outcome::Complete => Ok(f),
        Outcome::Fault(message) => Err(format!(
            "the program stopped with an error after {}: {message}{printed}",
            run::plural(f.totals.cycles, "cycle")
        )),
        Outcome::Limit | Outcome::Interrupted => Err(format!(
            "cycle limit reached after {}; the program may loop forever (raise max_cycles){printed}",
            run::plural(limit, "cycle")
        )),
    }
}

fn stats_json(f: &Finished) -> Value {
    let t = &f.totals;
    let cpi = (t.instructions > 0).then(|| ((t.cycles as f64 / t.instructions as f64) * 100.0).round() / 100.0);
    json!({
        "cycles": t.cycles,
        "instructions": t.instructions,
        "cpi": cpi,
        "stalls": t.stalls,
        "flushes": t.flushes,
        "mispredictions": t.mispredictions,
    })
}

fn stats_text(f: &Finished) -> String {
    let plain = Paint::fixed(false, true);
    format!(
        "{} {} {}",
        run::summary_lines(&f.totals, &plain, usize::MAX).join(" "),
        plain.dot(),
        match f.totals.flushes {
            1 => "1 flush".to_string(),
            n => format!("{} flushes", crate::term::group_thousands(n)),
        }
    )
}

fn run_tool(args: &Value) -> Result<Value, String> {
    allow_only(args, &["source", "isa", "max_cycles"])?;
    let (source, xlen) = (source_arg(args)?, xlen_arg(args)?);
    let limit = match args.get("max_cycles") {
        None | Some(Value::Null) => DEFAULT_MAX_CYCLES,
        Some(v) => v
            .as_u64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| format!("'max_cycles' must be a whole number of at least 1, but found {v}"))?,
    };
    let f = run_to_end(source, xlen, limit)?;
    let registers: Vec<Value> = (1..32)
        .filter(|&i| f.regs[i] != 0)
        .map(|i| {
            json!({
                "name": format!("x{i}"),
                "abi": run::ABI_NAMES[i],
                "value": run::signed(f.regs[i], xlen),
                "hex": run::hex(f.regs[i], xlen),
            })
        })
        .collect();
    let plain = Paint::fixed(false, true);
    let mut text = format!(
        "{} program complete, {}\n\n",
        isa_name(xlen),
        run::plural(f.program_len as u64, "instruction")
    );
    text.push_str(&run::printed_part(&f.printed, &plain));
    let table = run::register_table(&f.initial, &f.regs, xlen, &plain);
    text.push_str(&table.join("\n"));
    text.push_str("\n\n");
    text.push_str(&stats_text(&f));
    let mut data = json!({ "isa": isa_name(xlen), "status": "complete", "printed": f.printed, "registers": registers });
    if let (Some(d), Some(s)) = (data.as_object_mut(), stats_json(&f).as_object()) {
        d.extend(s.clone());
    }
    Ok(tool_ok(text, data))
}

fn check_tool(args: &Value) -> Result<Value, String> {
    allow_only(args, &["source", "isa", "expect"])?;
    let (source, xlen) = (source_arg(args)?, xlen_arg(args)?);
    let expect = args
        .get("expect")
        .and_then(Value::as_object)
        .filter(|e| !e.is_empty())
        .ok_or("missing 'expect': an object of register names to expected values, such as {\"a0\": 55}")?;
    let mut checks = Vec::new();
    for (reg, value) in expect {
        if !(value.is_i64() || value.is_u64()) {
            return Err(format!("expect.{reg} must be an integer, but found {value}"));
        }
        // The same parsing and range rules as `riscvsim run --expect`.
        let check = run::parse_check(&format!("{reg}={value}")).map_err(|(message, hint)| match hint {
            Some(h) => format!("{message}; {h}"),
            None => message,
        })?;
        if !check.fits(xlen) {
            return Err(format!("expect.{reg}: {} does not fit in a {xlen}-bit register", check.text));
        }
        checks.push(check);
    }
    let f = run_to_end(source, xlen, DEFAULT_MAX_CYCLES)?;
    let (results, all) = run::check_results(&checks, &f.regs, xlen);
    let (lines, _) = run::check_lines(&checks, &f.regs, xlen, &Paint::fixed(false, true));
    let failed = results.as_array().map_or(0, |r| r.iter().filter(|c| c["pass"] == false).count());
    let headline = if all {
        format!("pass: {} matched", run::plural(checks.len() as u64, "register"))
    } else {
        format!("fail: {failed} of {} did not match", run::plural(checks.len() as u64, "register"))
    };
    let printed = run::printed_part(&f.printed, &Paint::fixed(false, true));
    let text = format!("{headline}\n{}\n\n{printed}{}", lines.join("\n"), stats_text(&f));
    let mut data = json!({ "pass": all, "checks": results, "printed": f.printed, "isa": isa_name(xlen) });
    if let (Some(d), Some(s)) = (data.as_object_mut(), stats_json(&f).as_object()) {
        d.extend(s.clone());
    }
    Ok(tool_ok(text, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROG: &str = "addi x1, x0, 10\naddi x2, x0, 20\nadd x3, x1, x2\n";

    fn call_tool(name: &str, args: Value) -> Value {
        let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        handle(&msg).unwrap()["result"].clone()
    }

    #[test]
    fn run_matches_the_engine_and_reports_stats() {
        let r = call_tool("run", json!({ "source": PROG }));
        assert_eq!(r["isError"], false);
        let regs = r["structuredContent"]["registers"].as_array().unwrap();
        let x3 = regs.iter().find(|v| v["name"] == "x3").unwrap();
        assert_eq!((x3["abi"].as_str(), x3["value"].as_i64()), (Some("gp"), Some(30)));
        assert_eq!(r["structuredContent"]["instructions"], 3);
        let text = r["content"][0]["text"].as_str().unwrap();
        assert!(!text.contains('\x1b') && text.contains("CPI") && text.contains("flushes"), "{text}");
    }

    #[test]
    fn rv64_and_limits() {
        let r = call_tool("run", json!({ "source": "li a0, -1\n", "isa": "rv64" }));
        let regs = r["structuredContent"]["registers"].as_array().unwrap().clone();
        let a0 = regs.iter().find(|v| v["abi"] == "a0").unwrap();
        assert_eq!((a0["hex"].as_str(), a0["value"].as_i64()), (Some("0xffff_ffff_ffff_ffff"), Some(-1)));
        let r = call_tool("run", json!({ "source": "loop: j loop\n", "max_cycles": 50 }));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("cycle limit"));
        let r = call_tool("run", json!({ "source": PROG, "max_cycles": 0 }));
        assert_eq!(r["isError"], true);
    }

    #[test]
    fn check_uses_expect_rules() {
        let r = call_tool("check", json!({ "source": PROG, "expect": { "gp": 30, "x1": 10 } }));
        assert_eq!(r["structuredContent"]["pass"], true);
        let r = call_tool("check", json!({ "source": PROG, "expect": { "x3": 31 } }));
        assert_eq!(r["isError"], false);
        assert_eq!(r["structuredContent"]["checks"][0]["actual"], "30");
        let r = call_tool("check", json!({ "source": PROG, "expect": { "x33": 1 } }));
        assert_eq!(r["isError"], true);
        let r = call_tool("check", json!({ "source": PROG, "expect": { "x3": 5_000_000_000u64 } }));
        assert_eq!(r["isError"], true);
    }

    #[test]
    fn interface_copy_is_calm() {
        let text = tools().to_string();
        assert!(!text.contains('!') && !text.contains('\u{2014}'));
    }
}
