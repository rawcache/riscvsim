//! `riscvsim mcp`: an MCP server on stdin/stdout, one JSON-RPC message per
//! line, for AI agents.

use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

const PROG: &str = "addi x1, x0, 10\naddi x2, x0, 20\nadd x3, x1, x2\n";

/// Send these lines, close stdin, and return every stdout line as JSON.
fn session(lines: &[String]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_riscvsim"))
        .arg("mcp")
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1")
        .env_remove("CLICOLOR_FORCE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start riscvsim mcp");
    {
        let mut stdin = child.stdin.take().unwrap();
        for line in lines {
            writeln!(stdin, "{line}").unwrap();
        }
    }
    let out = child.wait_with_output().expect("riscvsim mcp exits");
    assert_eq!(out.status.code(), Some(0), "exit 0 on EOF");
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("stdout line is not JSON: {l}")))
        .collect()
}

fn one(message: Value) -> Value {
    let replies = session(&[message.to_string()]);
    assert_eq!(replies.len(), 1, "{replies:?}");
    replies.into_iter().next().unwrap()
}

fn call(id: u64, tool: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": tool, "arguments": arguments } })
}

fn init(version: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": version, "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } } })
}

#[test]
fn initialize_echoes_a_known_protocol_and_names_the_server() {
    for v in ["2025-06-18", "2025-03-26", "2024-11-05"] {
        let r = one(init(v));
        assert_eq!(r["jsonrpc"], "2.0");
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], v);
    }
    let r = one(init("1999-01-01"));
    let result = &r["result"];
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["capabilities"], json!({ "tools": {} }));
    assert_eq!(result["serverInfo"], json!({ "name": "riscvsim", "version": env!("CARGO_PKG_VERSION") }));
}

#[test]
fn notifications_get_no_reply_and_ping_returns_empty() {
    let replies = session(&[
        init("2025-06-18").to_string(),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        json!({ "jsonrpc": "2.0", "id": "p", "method": "ping" }).to_string(),
    ]);
    assert_eq!(replies.len(), 2, "{replies:?}");
    assert_eq!(replies[0]["id"], 1);
    assert_eq!(replies[1], json!({ "jsonrpc": "2.0", "id": "p", "result": {} }));
}

#[test]
fn tools_list_has_three_tools_with_strict_schemas() {
    let r = one(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["assemble", "run", "check"]);
    let required = [json!(["source"]), json!(["source"]), json!(["source", "expect"])];
    for (tool, req) in tools.iter().zip(required) {
        assert!(tool["description"].as_str().is_some_and(|d| !d.is_empty()));
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], req, "{}", tool["name"]);
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"]["isa"]["enum"], json!(["rv32", "rv64"]));
    }
    let run = &tools[1]["inputSchema"]["properties"]["max_cycles"];
    assert_eq!((run["type"].as_str(), run["default"].as_u64(), run["minimum"].as_u64()), (Some("integer"), Some(10000), Some(1)));
}

#[test]
fn run_returns_final_registers_and_stats() {
    let r = one(call(3, "run", json!({ "source": PROG })));
    let result = &r["result"];
    assert_eq!(result["isError"], false);
    let data = &result["structuredContent"];
    let regs = data["registers"].as_array().unwrap();
    let x3 = regs.iter().find(|v| v["name"] == "x3").expect("x3 in registers");
    assert_eq!(x3["value"], 30);
    assert_eq!(x3["abi"], "gp");
    assert!(regs.iter().all(|v| v["value"] != 0), "only nonzero registers");
    assert_eq!(data["instructions"], 3);
    for key in ["cycles", "cpi", "stalls", "flushes"] {
        assert!(data[key].is_number(), "{key}");
    }
    let text = result["content"][0]["text"].as_str().unwrap();
    assert_eq!(result["content"][0]["type"], "text");
    assert!(text.contains("x3") && text.contains("30") && !text.contains('\x1b'), "{text}");
}

#[test]
fn assemble_counts_instructions() {
    let r = one(call(4, "assemble", json!({ "source": PROG, "isa": "rv64" })));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["structuredContent"]["instructions"], 3);
}

#[test]
fn check_passes_and_fails_with_the_actual_value() {
    let r = one(call(5, "check", json!({ "source": PROG, "expect": { "x3": 30 } })));
    assert_eq!(r["result"]["isError"], false);
    assert_eq!(r["result"]["structuredContent"]["pass"], true);
    assert_eq!(r["result"]["structuredContent"]["checks"][0]["pass"], true);

    let r = one(call(6, "check", json!({ "source": PROG, "expect": { "x3": 31 } })));
    let result = &r["result"];
    assert_eq!(result["isError"], false, "a failed check is a normal result");
    assert_eq!(result["structuredContent"]["pass"], false);
    let c = &result["structuredContent"]["checks"][0];
    assert_eq!((c["register"].as_str(), c["pass"].as_bool(), c["actual"].as_str()), (Some("x3"), Some(false), Some("30")));
    assert!(result["content"][0]["text"].as_str().unwrap().contains("x3 expected 31, got 30"));

    let r = one(call(7, "check", json!({ "source": PROG, "expect": { "q9": 1 } })));
    assert_eq!(r["result"]["isError"], true, "an unknown register is an error");
}

#[test]
fn assembler_errors_are_tool_errors_with_line_numbers() {
    for tool in ["assemble", "run"] {
        let r = one(call(8, tool, json!({ "source": "addi x1, x0\n" })));
        let result = &r["result"];
        assert_eq!(result["isError"], true, "{tool}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("line 1"), "{tool}: {text}");
    }
}

#[test]
fn protocol_errors() {
    let r = one(json!({ "jsonrpc": "2.0", "id": 9, "method": "resources/list" }));
    assert_eq!(r["id"], 9);
    assert_eq!(r["error"], json!({ "code": -32601, "message": "Method not found" }));
    let r = one(call(10, "fly", json!({})));
    assert_eq!(r["error"]["code"], -32602);
    let replies = session(&["{not json".to_string()]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], Value::Null);
    assert_eq!(replies[0]["error"]["code"], -32700);
}

#[test]
fn printed_text_is_in_every_answer_about_a_run() {
    let prints = "li a0, 15\nli a7, 1\necall\nli a0, 10\nli a7, 11\necall\nli a0, 3\n";
    for (source, printed, part) in [(prints, "15\n", true), (PROG, "", false)] {
        for isa in ["rv32", "rv64"] {
            let r = one(call(1, "run", json!({ "source": source, "isa": isa })));
            assert_eq!(r["result"]["structuredContent"]["printed"], printed);
            assert_eq!(r["result"]["content"][0]["text"].as_str().unwrap().contains("It printed:\n15\n"), part);
        }
        let r = one(call(2, "check", json!({ "source": source, "expect": { "x0": 0 } })));
        assert_eq!(r["result"]["structuredContent"]["printed"], printed);
    }
    // Also when the program stops with an error afterwards.
    let r = one(call(3, "run", json!({ "source": format!("{prints}lw t0, 1(zero)\n") })));
    assert_eq!(r["result"]["isError"], true);
    assert!(r["result"]["content"][0]["text"].as_str().unwrap().contains("It printed:\n15"), "{r}");
}
