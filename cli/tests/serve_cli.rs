//! `riscvsim serve`: the panel, port handling, the embedded page, Ctrl-C.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

// Each server listens on a port the system picks (`--port 0`) and the test
// reads it from the panel. The tests never probe for a free port
// themselves: on macOS a probe socket could leak into a child another test
// was spawning at that moment (socket creation and close-on-exec are two
// steps there), and the leaked copy then held the port: the server could
// not bind it, or requests queued on a socket nobody accepted and were
// reset.

/// `riscvsim` in a fixed environment, whatever the shell running the tests
/// has set: no color, a UTF-8 locale (LC_ALL and LC_CTYPE override LANG, so
/// all three are set), an ordinary terminal type, no update check and no
/// browser.
fn command(args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_riscvsim"));
    cmd.args(args)
        .env_remove("CLICOLOR_FORCE")
        .env("RISCVSIM_NO_UPDATE_CHECK", "1")
        .env("RISCVSIM_NO_OPEN", "1")
        .env("NO_COLOR", "1")
        .env("LANG", "en_US.UTF-8")
        .env("LC_ALL", "en_US.UTF-8")
        .env("LC_CTYPE", "en_US.UTF-8")
        .env("TERM", "xterm-256color")
        .stdin(Stdio::null());
    cmd
}

/// A running `riscvsim serve`. Dropping it (for example when an assertion
/// fails) kills the process, so a failed test never leaves a server behind.
struct Server {
    child: Child,
    port: u16,
    /// The panel, up to and including the "Press Ctrl-C" line.
    panel: Vec<String>,
    /// Everything printed after the panel, line by line.
    rest: mpsc::Receiver<String>,
}

/// Start `riscvsim serve ARGS --port 0 --no-open` and wait until it accepts
/// connections on the port its panel shows.
fn start(args: &[&str]) -> Server {
    let mut full = vec!["serve"];
    full.extend_from_slice(args);
    full.extend_from_slice(&["--port", "0", "--no-open"]);
    let mut child = command(&full).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().expect("spawn riscvsim");
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut panel = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let done = line.contains("Ctrl-C");
        panel.push(line.trim_end().to_string());
        if done {
            break;
        }
    }
    // Keep reading, so the server never blocks on a full pipe and tests can
    // see what it logs.
    let (send, rest) = mpsc::channel();
    std::thread::spawn(move || {
        for line in reader.lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let port = panel.iter().find_map(|l| address_port(l));
    let mut server = Server { child, port: port.unwrap_or(0), panel, rest };
    if port.is_none() {
        let (code, err) = server.stop();
        panic!("serve printed no address (exit {code}):\n{}\n{err}", server.panel.join("\n"));
    }
    wait_ready(server.port);
    server
}

/// The port in a panel line `› http://127.0.0.1:PORT/`.
fn address_port(line: &str) -> Option<u16> {
    let rest = line.split("http://127.0.0.1:").nth(1)?;
    rest.split('/').next()?.parse().ok().filter(|p| *p != 0)
}

/// Readiness probe: connect (and hang up) until the server accepts, or fail
/// after 5 seconds.
fn wait_ready(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    while TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_err() {
        assert!(Instant::now() < deadline, "server on port {port} never accepted a connection");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Server {
    fn get(&self, path: &str) -> String {
        request(self.port, &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n"))
    }

    fn post(&self, path: &str, body: &str) -> String {
        request(
            self.port,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    /// The next line the server prints after its panel (5-second limit).
    fn next_line(&self) -> String {
        self.rest.recv_timeout(Duration::from_secs(5)).expect("the server printed nothing")
    }

    /// Ctrl-C, then the exit code and stderr. Called only after every
    /// request has its whole response.
    fn stop(&mut self) -> (i32, String) {
        let _ = Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                let mut err = String::new();
                if let Some(mut e) = self.child.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                return (status.code().unwrap_or(-1), err);
            }
            assert!(Instant::now() < deadline, "serve did not stop on Ctrl-C");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Send one whole request and read the whole response: the headers, then
/// exactly Content-Length bytes of body (or up to EOF without one).
fn request(port: u16, raw: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw.as_bytes()).expect("send the request");
    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).expect("read the response headers") == 0 {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse::<usize>().ok();
        }
        let end = line == "\r\n";
        response.push_str(&line);
        if end {
            break;
        }
    }
    let mut body = Vec::new();
    match length {
        Some(n) => {
            body.resize(n, 0);
            reader.read_exact(&mut body).expect("read the response body");
        }
        None => {
            reader.read_to_end(&mut body).expect("read the response body");
        }
    }
    response.push_str(&String::from_utf8(body).expect("UTF-8 response"));
    response
}

#[test]
fn serves_a_sample_with_a_friendly_panel_and_stops_on_ctrl_c() {
    let started = Instant::now();
    let mut server = start(&[]);
    let ready = started.elapsed();
    let port = server.port;
    let text = server.panel.join("\n");
    assert!(text.contains("  riscvsim › serve"), "{text}");
    assert!(text.contains(&format!("› http://127.0.0.1:{port}/")), "{text}");
    assert!(!text.contains("opening your browser"), "{text}");
    assert!(text.contains("Press Ctrl-C to stop."), "{text}");
    assert!(!text.contains('\x1b'));
    // Generous bound for loaded CI machines; the real figure is reported.
    assert!(ready < Duration::from_millis(1500), "took {ready:?}");

    // Requests are quiet by default.
    let session = server.get("/api/session");
    assert!(session.starts_with("HTTP/1.1 200"), "{session}");

    let (code, _) = server.stop();
    #[cfg(unix)]
    assert_eq!(code, 0);
    let _ = code;
}

#[test]
fn busy_requested_port_is_explained() {
    let hold = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = hold.local_addr().unwrap().port();
    let out = command(&["serve", "--port", &port.to_string(), "--no-open"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains(&format!("error: port {port} is already in use by another program")), "{err}");
    assert!(err.contains("try another port: riscvsim serve --port "), "{err}");
    drop(hold);
}

#[test]
fn embedded_page_is_served_when_present() {
    let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("web/index.html");
    let Ok(expected) = std::fs::read_to_string(&page) else {
        eprintln!("skipped: cli/web/index.html is not present in this checkout");
        return;
    };
    assert!(
        !expected.contains(r#""/src/"#),
        "local page requires hosted files"
    );
    assert!(
        !expected.contains("../src/pipeline-sim.ts"),
        "script tag leaked into the bundle"
    );
    assert!(expected.len() > 1000, "the embedded page looks empty");
    assert!(expected.contains("<html"), "not an HTML page");
    let mut server = start(&[]);
    let response = server.get("/");
    let _ = server.stop();
    assert!(response.starts_with("HTTP/1.1 200"), "{}", &response[..80.min(response.len())]);
    assert!(response.ends_with(&expected), "served page differs from cli/web/index.html");
}

#[test]
fn verbose_logs_requests() {
    let mut server = start(&["-v"]);
    let _ = server.get("/api/snapshot");
    // The readiness probe sent no request, so it is not logged.
    let logged = server.next_line();
    let _ = server.stop();
    assert_eq!(logged.trim(), "GET /api/snapshot 200");
}

fn json_body(response: &str) -> serde_json::Value {
    let body = response.split("\r\n\r\n").nth(1).expect("a body");
    serde_json::from_str(body).expect("json")
}

/// Serve `source` (written to a temp file) with extra args; return the
/// session JSON, a snapshot after 6 cycles, and the panel.
fn serve_session(name: &str, source: &str, extra: &[&str]) -> (serde_json::Value, serde_json::Value, String) {
    let dir = std::env::temp_dir().join(format!("riscvsim-serve-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.s"));
    std::fs::write(&file, source).unwrap();
    let mut args = vec![file.to_str().unwrap()];
    args.extend_from_slice(extra);
    let mut server = start(&args);
    let panel = server.panel.join("\n");
    let session = json_body(&server.get("/api/session"));
    let snap = json_body(&server.post("/api/step", r#"{"cycles":6}"#));
    let (code, _) = server.stop();
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source, "the user's file is never changed");
    let _ = std::fs::remove_dir_all(&dir);
    (session, snap, panel)
}

const RV64_PROGRAM: &str = "addi x5, x0, 1\nslli x5, x5, 40\naddi x6, x5, 5\n";

#[test]
fn rv32_session_stays_rv32() {
    let (session, snap, panel) = serve_session("rv32", "addi x5, x0, 5\naddi x6, x5, 3\n", &[]);
    assert_eq!(session["xlen"], 32);
    assert_eq!(session["source"], "addi x5, x0, 5\naddi x6, x5, 3\n");
    assert!(session["listing"][0]["addr"].is_u64());
    assert!(snap["registers"][5].is_u64(), "RV32 values stay numbers: {snap}");
    assert!(!panel.contains("RV64"), "{panel}");
}

#[test]
fn xlen_64_opens_in_the_page_as_rv64() {
    let (session, snap, panel) = serve_session("rv64", RV64_PROGRAM, &["--xlen=64"]);
    assert_eq!(session["file"], "rv64.s");
    assert!(panel.contains("rv64.s · RV64 · 3 instructions"), "{panel}");
    assert_eq!(session["xlen"], 64);
    let source = session["source"].as_str().unwrap();
    assert_eq!(source, format!("# xlen=64\n{RV64_PROGRAM}"), "the page reads the marker");
    // listing lines match the source the page shows (the marker is line 1)
    assert_eq!(session["listing"][0]["line"], 2);
    assert_eq!(session["listing"][0]["addr"], "0x0000000000000000");
    assert_eq!(snap["xlen"], 64);
    assert_eq!(snap["registers"][5], "0x0000010000000000", "{snap}");
    assert!(snap["pc"].as_str().is_some_and(|pc| pc.len() == 18));
}

#[test]
fn marker_line_alone_means_rv64_and_is_not_doubled() {
    let marked = format!("# xlen=64\n{RV64_PROGRAM}");
    let (session, snap, _) = serve_session("marked", &marked, &[]);
    assert_eq!(session["xlen"], 64);
    assert_eq!(session["source"], marked.as_str());
    assert_eq!(snap["registers"][5], "0x0000010000000000");
}

#[test]
fn rv64_program_without_the_flag_explains_what_to_do() {
    let dir = std::env::temp_dir().join(format!("riscvsim-serve-hint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("wide.s");
    std::fs::write(&file, "ld x5, 0(x6)\n").unwrap();
    // --port 0 keeps it off the shared default ports even if it got as far
    // as listening.
    let out = command(&["serve", file.to_str().unwrap(), "--port", "0", "--no-open"]).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("RV64"), "{err}");
}

#[test]
fn assemble_follows_the_page_width_or_the_marker() {
    let mut server = start(&[]);
    let wide = r#"{"source":"addi x5, x0, 1\naddw x6, x5, x5\n","xlen":64}"#;
    let ok = json_body(&server.post("/api/assemble", wide));
    assert_eq!(ok["ok"], true, "{ok}");
    assert!(ok["listing"][0]["addr"].is_string(), "RV64 listing: {ok}");
    let marked = r##"{"source":"# xlen=64\naddw x6, x5, x5\n"}"##;
    assert_eq!(json_body(&server.post("/api/assemble", marked))["ok"], true);
    let narrow = r#"{"source":"addw x6, x5, x5\n","xlen":32}"#;
    let err = json_body(&server.post("/api/assemble", narrow));
    assert_eq!(err["ok"], false, "addw is not RV32: {err}");
    let plain = json_body(&server.post("/api/assemble", r#"{"source":"addi x5, x0, 1\n"}"#));
    assert!(plain["listing"][0]["addr"].is_u64(), "{plain}");
    let _ = server.stop();
}
