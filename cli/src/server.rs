//! Minimal localhost HTTP server for `riscvsim serve`.
//!
//! Hand-rolled on std::net so the binary stays dependency-light and fully
//! self-contained. The session (assembled program + pipeline state) lives in
//! memory only — when this process exits, the session is gone.

use crate::Paint;
use sim_engine::{assemble, assemble64, Pipeline, Pipeline64};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// The simulator UI. cli/web/index.html is a generated asset (the hosted
/// studyriscv.com/simulator/ page in remote mode); do not edit it by hand.
const INDEX_HTML: &str = include_str!("../web/index.html");

struct State {
    file: String,
    source: String,
    sim: Sim,
}

/// First line that marks a program as RV64, the same marker the browser
/// simulator uses for saved programs.
pub const XLEN_MARKER: &str = "# xlen=64";

/// True when the program's first line is the RV64 marker.
pub fn has_xlen_marker(source: &str) -> bool {
    source.lines().next().is_some_and(|l| l.trim() == XLEN_MARKER)
}

/// The source as the page should see it: an RV64 program starts with the
/// marker line (added here when missing; the user's file is not touched).
pub fn page_source(source: &str, xlen: u32) -> String {
    if xlen == 64 && !has_xlen_marker(source) {
        format!("{XLEN_MARKER}\n{source}")
    } else {
        source.to_string()
    }
}

/// The program being served: an RV32 or an RV64 pipeline.
pub enum Sim {
    Rv32(Box<Pipeline>),
    Rv64(Box<Pipeline64>),
}

impl Sim {
    pub fn xlen(&self) -> u32 {
        match self {
            Sim::Rv32(_) => 32,
            Sim::Rv64(_) => 64,
        }
    }

    fn instructions(&self) -> usize {
        match self {
            Sim::Rv32(p) => p.program().instrs.len(),
            Sim::Rv64(p) => p.program().instrs.len(),
        }
    }

    fn halted(&self) -> bool {
        match self {
            Sim::Rv32(p) => p.halted(),
            Sim::Rv64(p) => p.halted(),
        }
    }

    fn step_cycle(&mut self) {
        match self {
            Sim::Rv32(p) => p.step_cycle(),
            Sim::Rv64(p) => p.step_cycle(),
        }
    }

    fn step_back(&mut self) {
        match self {
            Sim::Rv32(p) => {
                p.step_back();
            }
            Sim::Rv64(p) => {
                p.step_back();
            }
        }
    }

    fn reset(&mut self) {
        match self {
            Sim::Rv32(p) => p.reset(),
            Sim::Rv64(p) => p.reset(),
        }
    }

    fn read_memory(&self, addr: u64, len: usize) -> Vec<u8> {
        match self {
            Sim::Rv32(p) => p.read_memory(addr as u32, len),
            Sim::Rv64(p) => p.read_memory(addr, len),
        }
    }

    /// `[{ addr, text, line }]`; RV64 addresses are 16-digit hex strings,
    /// as in the browser engine.
    fn listing_json(&self) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = match self {
            Sim::Rv32(p) => p
                .program()
                .instrs
                .iter()
                .map(|i| serde_json::json!({ "addr": i.addr, "text": i.text, "line": i.line }))
                .collect(),
            Sim::Rv64(p) => p
                .program()
                .instrs
                .iter()
                .map(|i| serde_json::json!({ "addr": hex64(i.addr), "text": i.text, "line": i.line }))
                .collect(),
        };
        serde_json::Value::Array(rows)
    }

    fn snapshot_json(&self) -> String {
        match self {
            Sim::Rv32(p) => serde_json::to_string(&p.snapshot()).unwrap_or_else(|_| "{}".to_string()),
            Sim::Rv64(p) => snapshot64_json(&p.snapshot()).to_string(),
        }
    }
}

/// `0x` + exactly 16 lowercase hex digits.
fn hex64(value: u64) -> String {
    format!("0x{value:016x}")
}

/// Stage latch members that hold 64-bit machine words in an RV64 snapshot:
/// register values, operands, results, addresses, data, the immediate and
/// the branch target. Register indices (`rs1`, `rs2`, `rd`), `size`,
/// `taken`, `alu_op`, `access` and `kind` keep their JSON types.
const LATCH64_WORDS: [&str; 10] = [
    "rs1_value", "rs2_value", "imm", "operand_a", "operand_b", "result", "target", "address", "data", "value",
];

/// An RV64 snapshot in the shape the browser's RV64 engine hands the page:
/// every register, PC, address, forwarded value and latch word is a
/// 16-digit hex string (a JS Number cannot hold 64 bits), and `xlen` is 64.
fn snapshot64_json(snap: &sim_engine::Snapshot64) -> serde_json::Value {
    use serde_json::Value;
    let mut v = serde_json::to_value(snap).unwrap_or(Value::Null);
    fn hexify(v: &mut Value) {
        if let Some(n) = v.as_u64() {
            *v = Value::String(hex64(n));
        }
    }
    /// Like `hexify`, and a negative number (the signed immediate) becomes
    /// its two's-complement bit pattern, as the browser engine package does.
    fn hexify_word(v: &mut Value) {
        if let Some(n) = v.as_u64() {
            *v = Value::String(hex64(n));
        } else if let Some(n) = v.as_i64() {
            *v = Value::String(hex64(n as u64));
        }
    }
    if let Value::Object(map) = &mut v {
        map.insert("xlen".into(), Value::from(64));
        map.get_mut("pc").map(hexify);
        if let Some(Value::Array(regs)) = map.get_mut("registers") {
            regs.iter_mut().for_each(hexify);
        }
        if let Some(Value::Array(stages)) = map.get_mut("stages") {
            for st in stages {
                st.get_mut("pc").map(hexify);
                if let Some(Value::Object(latch)) = st.get_mut("latch") {
                    for key in LATCH64_WORDS {
                        latch.get_mut(key).map(hexify_word);
                    }
                }
            }
        }
        if let Some(view) = map.get_mut("view") {
            if let Some(Value::Array(fw)) = view.get_mut("forwards") {
                fw.iter_mut().for_each(|f| {
                    f.get_mut("value").map(hexify);
                });
            }
            if let Some(Value::Array(fl)) = view.get_mut("flushed") {
                fl.iter_mut().for_each(|f| {
                    f.get_mut("pc").map(hexify);
                });
            }
            if let Some(p) = view.get_mut("predictor").filter(|p| p.is_object()) {
                p.get_mut("pc").map(hexify);
            }
            if let Some(Value::Array(ws)) = view.get_mut("reg_writes") {
                for w in ws {
                    w.get_mut("before").map(hexify);
                    w.get_mut("after").map(hexify);
                }
            }
        }
    }
    v
}

/// The ports `serve` tries when none is given: 4200, then the next ten.
pub const DEFAULT_PORTS: std::ops::Range<u16> = 4200..4211;

/// How `riscvsim serve` should behave.
pub struct ServeOpts {
    /// The port the user asked for with --port, if any.
    pub port: Option<u16>,
    /// Open the page in the default browser (only on a real terminal).
    pub open: bool,
    /// Log each request (-v).
    pub verbose: bool,
}

/// The result of finding a port to listen on.
pub struct Bound {
    pub listener: TcpListener,
    pub port: u16,
    /// Set when the first default port was busy and another one was used.
    pub moved_from: Option<u16>,
}

/// Why `serve` could not listen.
#[derive(Debug, PartialEq, Eq)]
pub enum BindError {
    /// The port the user asked for is in use; `suggest` is a free one.
    Busy { port: u16, suggest: Option<u16> },
    /// None of the default ports were free.
    AllBusy { first: u16, last: u16 },
    /// The port could not be used for another reason (for example a
    /// privileged port).
    Denied { port: u16 },
}

impl BindError {
    /// Plain-English message and a next step, for diag-style output.
    pub fn explain(&self) -> (String, String) {
        match self {
            BindError::Busy { port, suggest } => (
                format!("port {port} is already in use by another program"),
                match suggest {
                    Some(free) => format!("try another port: riscvsim serve --port {free}"),
                    None => "leave out --port and riscvsim picks a free one".into(),
                },
            ),
            BindError::AllBusy { first, last } => (
                format!("ports {first} to {last} are all in use"),
                "choose one yourself: riscvsim serve --port 8080".into(),
            ),
            BindError::Denied { port } => (
                format!("this system does not allow listening on port {port}"),
                "pick a port above 1024: riscvsim serve --port 8080".into(),
            ),
        }
    }
}

/// Bind to the loopback interface only, so nothing outside this computer
/// can reach the session.
fn listen(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
}

/// Find a port: exactly the requested one, or the first free default.
pub fn bind(requested: Option<u16>, defaults: std::ops::Range<u16>) -> Result<Bound, BindError> {
    if let Some(port) = requested {
        return match listen(port) {
            // Port 0 means "any free port": report the one the system chose.
            Ok(listener) => {
                let port = listener.local_addr().map_or(port, |a| a.port());
                Ok(Bound { listener, port, moved_from: None })
            }
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(BindError::Denied { port }),
            Err(_) => Err(BindError::Busy { port, suggest: free_port_near(port) }),
        };
    }
    let first = defaults.start;
    let last = defaults.end.saturating_sub(1);
    for port in defaults {
        if let Ok(listener) = listen(port) {
            let moved_from = (port != first).then_some(first);
            return Ok(Bound { listener, port, moved_from });
        }
    }
    Err(BindError::AllBusy { first, last })
}

fn free_port_near(port: u16) -> Option<u16> {
    (1..=20u16)
        .filter_map(|d| port.checked_add(d))
        .find(|p| listen(*p).is_ok())
}

/// The friendly panel printed once the server is listening.
pub fn panel(p: &Paint, label: &str, instructions: usize, port: u16, moved_from: Option<u16>, opening: bool) -> Vec<String> {
    let mut lines = vec![String::new(), p.heading("serve"), String::new()];
    lines.push(format!(
        "  {} {} {} {}",
        p.ok_mark(),
        p.bold(label),
        p.dot(),
        crate::run::plural(instructions as u64, "instruction")
    ));
    if let Some(busy) = moved_from {
        lines.push(format!("  {} port {busy} was busy, so this uses {port} instead", p.warn_mark()));
    }
    lines.push(format!(
        "  {} {}{}",
        p.status(p.chevron()),
        p.bold(&format!("http://127.0.0.1:{port}/")),
        if opening { p.gray("  opening your browser...") } else { String::new() }
    ));
    lines.push(String::new());
    lines.push(format!("  {}", p.gray("Only this computer can see it. The session lives in memory.")));
    lines.push(format!("  Press {} to stop.", p.status("Ctrl-C")));
    lines
}

/// Open `url` with the platform's standard opener, quietly. Any failure is
/// ignored: the address is already on screen.
fn open_browser(url: &str) {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

pub fn serve(
    source: String,
    sim: Sim,
    label: &str,
    opts: &ServeOpts,
    paint: Paint,
) -> Result<(), BindError> {
    let bound = bind(opts.port, DEFAULT_PORTS)?;
    let port = bound.port;
    let opening = opts.open;
    let file = label.to_string();
    let label = if sim.xlen() == 64 { format!("{label} {} RV64", paint.dot()) } else { label.to_string() };
    for line in panel(&paint, &label, sim.instructions(), port, bound.moved_from, opening) {
        println!("{line}");
    }
    let _ = std::io::stdout().flush();
    if opening {
        open_browser(&format!("http://127.0.0.1:{port}/"));
    }

    crate::progress::catch_interrupt();
    let listener = bound.listener;
    // Poll so Ctrl-C is noticed promptly without a signal-unsafe exit.
    let _ = listener.set_nonblocking(true);
    let source = page_source(&source, sim.xlen());
    let state = Arc::new(Mutex::new(State { file, source, sim }));
    let paint = Arc::new(paint);
    let verbose = opts.verbose;

    loop {
        if crate::progress::interrupted() {
            println!();
            println!("  {} Stopped the server. See you next time.", paint.ok_mark());
            return Ok(());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let state = Arc::clone(&state);
                let paint = Arc::clone(&paint);
                std::thread::spawn(move || {
                    let _ = handle_connection(stream, &state, &paint, verbose);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)),
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    state: &Mutex<State>,
    paint: &Paint,
    verbose: bool,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    // A connection that closes without a request (a readiness probe or a
    // browser's speculative preconnect) gets no response and no log line.
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut content_length = 0usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header
            .to_ascii_lowercase()
            .strip_prefix("content-length:")
            .map(str::trim)
            .and_then(|v| v.parse::<usize>().ok())
        {
            content_length = value.min(1 << 20);
        }
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }
    let body = String::from_utf8_lossy(&body).to_string();

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };

    let (status, content_type, payload) = route(&method, &path, &query, &body, state);
    if verbose {
        println!("  {}", paint.gray(&format!("{method} {path} {}", status.split(' ').next().unwrap_or(status))));
    }

    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        payload.len()
    );
    stream.write_all(response.as_bytes())?;
    stream.write_all(payload.as_bytes())?;
    Ok(())
}

fn query_param(query: &str, key: &str) -> Option<u64> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            v.parse::<u64>().ok()
        } else {
            None
        }
    })
}

fn route(
    method: &str,
    path: &str,
    query: &str,
    body: &str,
    state: &Mutex<State>,
) -> (&'static str, &'static str, String) {
    const OK: &str = "200 OK";
    const JSON: &str = "application/json";

    match (method, path) {
        ("GET", "/") | ("GET", "/index.html") => (OK, "text/html; charset=utf-8", INDEX_HTML.to_string()),
        ("GET", "/api/session") => {
            let guard = state.lock().unwrap();
            (
                OK,
                JSON,
                serde_json::json!({
                    "file": guard.file,
                    "source": guard.source,
                    "listing": guard.sim.listing_json(),
                    "xlen": guard.sim.xlen(),
                })
                .to_string(),
            )
        }
        ("GET", "/api/snapshot") => {
            let guard = state.lock().unwrap();
            (OK, JSON, guard.sim.snapshot_json())
        }
        ("POST", "/api/step") => {
            let cycles = serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v.get("cycles").and_then(|c| c.as_u64()))
                .unwrap_or(1)
                .min(100_000);
            let mut guard = state.lock().unwrap();
            for _ in 0..cycles {
                if guard.sim.halted() {
                    break;
                }
                guard.sim.step_cycle();
            }
            (OK, JSON, guard.sim.snapshot_json())
        }
        ("POST", "/api/step_back") => {
            let mut guard = state.lock().unwrap();
            guard.sim.step_back();
            (OK, JSON, guard.sim.snapshot_json())
        }
        ("POST", "/api/reset") => {
            let mut guard = state.lock().unwrap();
            guard.sim.reset();
            (OK, JSON, guard.sim.snapshot_json())
        }
        ("POST", "/api/assemble") => {
            let request = serde_json::from_str::<serde_json::Value>(body).ok();
            let source = request
                .as_ref()
                .and_then(|v| v.get("source").and_then(|s| s.as_str()).map(str::to_string))
                .unwrap_or_default();
            // The page's width switch when it sends one; otherwise the page's
            // own rule: a first line of `# xlen=64` means RV64, else RV32.
            let wants_64 = match request.as_ref().and_then(|v| v.get("xlen")).and_then(|x| x.as_u64()) {
                Some(xlen) => xlen == 64,
                None => has_xlen_marker(&source),
            };
            let built = if wants_64 {
                assemble64(&source)
                    .map(|p| Sim::Rv64(Box::new(Pipeline64::new(p))))
                    .map_err(|e| serde_json::json!(e))
            } else {
                assemble(&source).map(|p| Sim::Rv32(Box::new(Pipeline::new(p)))).map_err(|e| serde_json::json!(e))
            };
            match built {
                Ok(sim) => {
                    let mut guard = state.lock().unwrap();
                    guard.sim = sim;
                    guard.source = source;
                    (
                        OK,
                        JSON,
                        serde_json::json!({
                            "ok": true,
                            "listing": guard.sim.listing_json(),
                        })
                        .to_string(),
                    )
                }
                Err(errors) => (OK, JSON, serde_json::json!({ "ok": false, "errors": errors }).to_string()),
            }
        }
        ("GET", "/api/memory") => {
            let addr = query_param(query, "addr").unwrap_or(0);
            let len = query_param(query, "len").unwrap_or(0).min(4096) as usize;
            let guard = state.lock().unwrap();
            let bytes = guard.sim.read_memory(addr, len);
            (OK, JSON, serde_json::json!({ "bytes": bytes }).to_string())
        }
        _ => (
            "404 Not Found",
            JSON,
            r#"{"error":"not found"}"#.to_string(),
        ),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    static PORTS: Mutex<()> = Mutex::new(());

    fn free_range(len: u16) -> std::ops::Range<u16> {
        // Find `len` consecutive free ports high up, away from the defaults.
        for start in (42000u16..60000).step_by(37) {
            if (start..start + len).all(|p| listen(p).is_ok()) {
                return start..start + len;
            }
        }
        panic!("no free port range");
    }

    #[test]
    fn binds_to_loopback_only() {
        let _guard = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        let bound = bind(None, free_range(3)).expect("bind");
        let addr = bound.listener.local_addr().unwrap();
        assert!(addr.ip().is_loopback(), "{addr}");
        assert_eq!(addr.ip(), std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn busy_default_port_moves_to_the_next_and_says_so() {
        let _guard = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        let range = free_range(3);
        let _hold = listen(range.start).unwrap();
        let bound = bind(None, range.clone()).expect("bind");
        assert_eq!(bound.port, range.start + 1);
        assert_eq!(bound.moved_from, Some(range.start));
    }

    #[test]
    fn busy_requested_port_is_explained_with_a_free_suggestion() {
        let _guard = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        let range = free_range(3);
        let _hold = listen(range.start).unwrap();
        let err = bind(Some(range.start), DEFAULT_PORTS).err().expect("must fail");
        let BindError::Busy { port, suggest } = err else { panic!("wrong error") };
        assert_eq!(port, range.start);
        assert!(suggest.is_some_and(|s| s > port));
        let (what, next) = BindError::Busy { port: 8080, suggest: Some(8081) }.explain();
        assert_eq!(what, "port 8080 is already in use by another program");
        assert_eq!(next, "try another port: riscvsim serve --port 8081");
    }

    #[test]
    fn port_zero_binds_a_free_port_and_reports_it() {
        let bound = bind(Some(0), DEFAULT_PORTS).expect("bind");
        assert_ne!(bound.port, 0);
        assert_eq!(bound.listener.local_addr().unwrap().port(), bound.port);
        assert_eq!(bound.moved_from, None);
    }

    #[test]
    fn all_default_ports_busy() {
        let _guard = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        let range = free_range(2);
        let _a = listen(range.start).unwrap();
        let _b = listen(range.start + 1).unwrap();
        assert!(matches!(bind(None, range), Err(BindError::AllBusy { .. })));
    }

    #[test]
    fn panel_snapshot_plain() {
        let p = Paint::fixed(false, true);
        assert_eq!(
            panel(&p, "add.s", 5, 4201, Some(4200), true).join("\n"),
            "\n  riscvsim › serve\n\n  \
             ✓ add.s · 5 instructions\n  \
             ! port 4200 was busy, so this uses 4201 instead\n  \
             › http://127.0.0.1:4201/  opening your browser...\n\n  \
             Only this computer can see it. The session lives in memory.\n  \
             Press Ctrl-C to stop."
        );
        let ascii = panel(&Paint::fixed(false, false), "add.s", 1, 4200, None, false).join("\n");
        assert!(ascii.is_ascii(), "{ascii}");
        assert!(ascii.contains("  riscvsim > serve"));
        assert!(ascii.contains("  > http://127.0.0.1:4200/\n"));
    }

    #[test]
    fn panel_snapshot_color() {
        let p = Paint::fixed(true, true);
        let text = panel(&p, "add.s", 5, 4200, None, false).join("\n");
        assert!(text.contains("\x1b[36m›\x1b[0m"), "{text:?}");
        assert!(text.contains("\x1b[32m✓\x1b[0m"));
        assert!(text.contains("\x1b[36mCtrl-C\x1b[0m"));
        for line in text.lines() {
            assert!(crate::term::visible_width(line) <= 78, "{line}");
        }
    }

    // ---- RV64 latch serialization (`/api/snapshot` and the step routes) ----

    /// Every snapshot the RV64 program produces, one per cycle, in order.
    fn rv64_snapshots(source: &str) -> Vec<sim_engine::Snapshot64> {
        let mut p = Pipeline64::new(assemble64(source).expect("assembles"));
        let mut out = vec![p.snapshot()];
        while !p.halted() && out.len() < 10_000 {
            p.step_cycle();
            out.push(p.snapshot());
        }
        out
    }

    /// The latch the page receives for (stage name, instruction text).
    fn served_latches(source: &str) -> std::collections::BTreeMap<(String, String), serde_json::Value> {
        let mut seen = std::collections::BTreeMap::new();
        for snap in rv64_snapshots(source) {
            let js = snapshot64_json(&snap);
            for st in js["stages"].as_array().unwrap() {
                if let Some(l) = st.get("latch") {
                    let key = (st["name"].as_str().unwrap().to_string(), st["text"].as_str().unwrap_or("").to_string());
                    seen.insert(key, l.clone());
                }
            }
        }
        seen
    }

    const BIG64: &str = ".data\nv: .dword 0\n.text\nla x2, v\nli x5, 0x20000000000001\nnop\nnop\nnop\n\
                         add x6, x5, x5\nsd x6, 0(x2)\nld x7, 0(x2)\naddi x8, x0, -2\nbeq x0, x0, end\naddi x9, x0, 1\nend:\naddi x0, x5, 1\n";

    #[test]
    fn rv64_latch_values_above_2_pow_53_are_exact_hex_strings() {
        let seen = served_latches(BIG64);
        let get = |stage: &str, text: &str| seen[&(stage.to_string(), text.to_string())].clone();
        // 2^53 + 1 and 2^54 + 2: a JS Number would round both.
        let id = get("ID", "add x6, x5, x5");
        assert_eq!(id, serde_json::json!({"kind": "id", "rs1": 5, "rs1_value": "0x0020000000000001", "rs2": 5, "rs2_value": "0x0020000000000001"}));
        let ex = get("EX", "add x6, x5, x5");
        assert_eq!(ex, serde_json::json!({"kind": "ex", "operand_a": "0x0020000000000001", "operand_b": "0x0020000000000001", "alu_op": "add", "result": "0x0040000000000002"}));
        let mem = get("MEM", "sd x6, 0(x2)");
        assert_eq!(mem["access"], "store");
        assert_eq!(mem["size"], 8);
        assert_eq!(mem["address"], "0x0000000010000000");
        assert_eq!(mem["data"], "0x0040000000000002");
        let wb = get("WB", "ld x7, 0(x2)");
        assert_eq!(wb, serde_json::json!({"kind": "wb", "rd": 7, "value": "0x0040000000000002"}));
        // The signed immediate crosses as its two's-complement bit pattern.
        assert_eq!(get("ID", "addi x8, x0, -2")["imm"], "0xfffffffffffffffe");
        // Branch: taken flag stays a boolean, the target is a word.
        let br = get("EX", "beq x0, x0, end");
        assert_eq!(br["taken"], true);
        assert!(br["target"].as_str().is_some_and(|t| t.len() == 18), "{br}");
        assert!(br.get("result").is_none());
        // x0 destination: WB has no rd and no value.
        assert_eq!(get("WB", "addi x0, x5, 1"), serde_json::json!({"kind": "wb"}));

        // Round trip: every word in every latch parses back to the engine's own value.
        for snap in rv64_snapshots(BIG64) {
            let js = snapshot64_json(&snap);
            let text = js.to_string();
            let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
            for (st, view) in parsed["stages"].as_array().unwrap().iter().zip(&snap.stages) {
                let Some(latch) = st.get("latch") else {
                    assert!(view.latch.is_none());
                    continue;
                };
                let engine = serde_json::to_value(view.latch.unwrap()).unwrap();
                for key in LATCH64_WORDS {
                    match (latch.get(key), engine.get(key)) {
                        (None, None) => {}
                        (Some(served), Some(raw)) => {
                            let s = served.as_str().unwrap_or_else(|| panic!("{key} is not a string: {served}"));
                            assert_eq!(s.len(), 18, "{key}: {s}");
                            let bits = u64::from_str_radix(&s[2..], 16).unwrap();
                            let want = raw.as_u64().unwrap_or_else(|| raw.as_i64().unwrap() as u64);
                            assert_eq!(bits, want, "{key}");
                        }
                        other => panic!("{key}: {other:?}"),
                    }
                }
                for key in ["kind", "rs1", "rs2", "rd", "size", "taken", "alu_op", "access"] {
                    assert_eq!(latch.get(key), engine.get(key), "{key}");
                }
            }
        }
    }

    #[test]
    fn rv32_snapshot_with_latch_is_unchanged() {
        let source = "addi x5, x0, 5\naddi x6, x5, 3\nsw x6, 0(x0)\nlw x7, 0(x0)\n";
        let mut sim = Sim::Rv32(Box::new(Pipeline::new(assemble(source).unwrap())));
        let mut saw_latch = false;
        while !sim.halted() {
            sim.step_cycle();
            let Sim::Rv32(p) = &sim else { unreachable!() };
            let served = sim.snapshot_json();
            assert_eq!(served, serde_json::to_string(&p.snapshot()).unwrap());
            let v: serde_json::Value = serde_json::from_str(&served).unwrap();
            for st in v["stages"].as_array().unwrap() {
                if let Some(l) = st.get("latch") {
                    saw_latch = true;
                    for key in LATCH64_WORDS {
                        if let Some(x) = l.get(key) {
                            assert!(x.is_number(), "{key}: {x}");
                        }
                    }
                }
            }
        }
        assert!(saw_latch);
    }

    /// `snapshot64_json` exactly as it was before latches were serialized.
    fn snapshot64_json_before(snap: &sim_engine::Snapshot64) -> serde_json::Value {
        use serde_json::Value;
        let mut v = serde_json::to_value(snap).unwrap_or(Value::Null);
        fn hexify(v: &mut Value) {
            if let Some(n) = v.as_u64() {
                *v = Value::String(hex64(n));
            }
        }
        if let Value::Object(map) = &mut v {
            map.insert("xlen".into(), Value::from(64));
            map.get_mut("pc").map(hexify);
            if let Some(Value::Array(regs)) = map.get_mut("registers") {
                regs.iter_mut().for_each(hexify);
            }
            if let Some(Value::Array(stages)) = map.get_mut("stages") {
                for st in stages {
                    st.get_mut("pc").map(hexify);
                }
            }
            if let Some(view) = map.get_mut("view") {
                if let Some(Value::Array(fw)) = view.get_mut("forwards") {
                    fw.iter_mut().for_each(|f| {
                        f.get_mut("value").map(hexify);
                    });
                }
                if let Some(Value::Array(fl)) = view.get_mut("flushed") {
                    fl.iter_mut().for_each(|f| {
                        f.get_mut("pc").map(hexify);
                    });
                }
                if let Some(p) = view.get_mut("predictor").filter(|p| p.is_object()) {
                    p.get_mut("pc").map(hexify);
                }
                if let Some(Value::Array(ws)) = view.get_mut("reg_writes") {
                    for w in ws {
                        w.get_mut("before").map(hexify);
                        w.get_mut("after").map(hexify);
                    }
                }
            }
        }
        v
    }

    #[test]
    fn rv64_snapshot_without_latch_is_byte_identical_to_before() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sim-engine/tests/pipeline_corpus");
        let mut programs = 0;
        let mut cycles = 0;
        // Sorted: read_dir order differs between file systems.
        let mut paths: Vec<_> = std::fs::read_dir(&dir).expect("corpus").map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            if !path.to_string_lossy().ends_with(".rv64.s") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let Ok(program) = assemble64(&source) else { continue };
            programs += 1;
            let mut p = Pipeline64::new(program);
            loop {
                let mut snap = p.snapshot();
                snap.stages.iter_mut().for_each(|s| s.latch = None);
                assert_eq!(snapshot64_json(&snap).to_string(), snapshot64_json_before(&snap).to_string(), "{}", path.display());
                cycles += 1;
                if p.halted() || snap.cycle >= 2_000 {
                    break;
                }
                p.step_cycle();
            }
        }
        assert!(programs >= 20 && cycles > programs, "{programs} programs, {cycles} cycles");
    }
}
