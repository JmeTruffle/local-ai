//! TEST-ONLY stand-in for PrismML `llama-server`, built only with the
//! `fake-server` feature for integration tests. It is never bundled.
//!
//! Behaviour switches are read from `fake-behavior.txt` next to the
//! executable (the environment is cleared by the launcher, as in production).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HELP: &str = include_str!("../fixtures/llama-server-help-b12368.txt");
const VERSION: &str = include_str!("../fixtures/llama-server-version-b12368.txt");

struct Config {
    port: u16,
    model: String,
    ctx: u64,
    api_key: Option<String>,
    behavior: HashMap<String, String>,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            eprint!("{VERSION}");
            return ExitCode::SUCCESS;
        }
        Some("--help") => {
            print!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Some("--sleep-child") => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        Some("--own-sleeper") => return own_sleeper(),
        _ => {}
    }
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let behavior = read_behavior();
    let config = Arc::new(Config {
        port: value("--port").and_then(|p| p.parse().ok()).unwrap_or(9931),
        model: value("--model").unwrap_or_default(),
        ctx: value("--ctx-size")
            .and_then(|c| c.parse().ok())
            .unwrap_or(0),
        api_key: std::env::var("LLAMA_API_KEY").ok(),
        behavior,
    });
    eprintln!("fake llama-server: loading model");
    if let Some(count) = config
        .behavior
        .get("stderr_flood")
        .and_then(|n| n.parse::<usize>().ok())
    {
        let line = "y".repeat(10_000);
        for _ in 0..count {
            eprintln!("{line}");
        }
    }
    if config.behavior.contains_key("spawn_child")
        && let Ok(exe) = std::env::current_exe()
        && let Ok(child) = Command::new(exe)
            .arg("--sleep-child")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    {
        let _ = std::fs::write("fake-child.pid", child.id().to_string());
    }
    if config.behavior.contains_key("exit_during_load") {
        std::thread::sleep(Duration::from_millis(100));
        eprintln!("fatal: cudaMalloc failed: out of memory");
        return ExitCode::from(2);
    }
    if config.behavior.contains_key("never_listen") {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    let Ok(listener) = TcpListener::bind(("127.0.0.1", config.port)) else {
        eprintln!("error: couldn't bind HTTP server socket");
        return ExitCode::from(1);
    };
    let started = Instant::now();
    let load = Duration::from_millis(number(&config, "load_ms").unwrap_or(300));
    if let Some(ms) = number(&config, "exit_after_ready_ms") {
        std::thread::spawn(move || {
            std::thread::sleep(load + Duration::from_millis(ms));
            eprintln!("fake llama-server: crashing");
            std::process::exit(3);
        });
    }
    for stream in listener.incoming().flatten() {
        let config = Arc::clone(&config);
        std::thread::spawn(move || handle(stream, &config, started.elapsed() >= load));
    }
    ExitCode::SUCCESS
}

/// Starts a sleeper through the application's own process code (Job Object
/// with kill-on-close on Windows), prints its PID and waits forever. Tests kill
/// this process abruptly and expect the OS to take the sleeper down with it.
fn own_sleeper() -> ExitCode {
    let Ok(exe) = std::env::current_exe() else {
        return ExitCode::from(1);
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::from(1);
    };
    runtime.block_on(async {
        let base = local_ai_lib::runtime::process::ProbeCommand {
            env: ["SystemRoot", "PATH"]
                .iter()
                .filter_map(|name| std::env::var_os(name).map(|v| ((*name).into(), v)))
                .collect(),
            cwd: std::env::temp_dir(),
        };
        let Ok(child) =
            local_ai_lib::runtime::process::spawn(&exe, &["--sleep-child".into()], &base)
        else {
            return ExitCode::from(1);
        };
        let Some(pid) = child.id() else {
            return ExitCode::from(1);
        };
        println!("{pid}");
        let _ = std::io::stdout().flush();
        let _keep = child;
        std::future::pending::<ExitCode>().await
    })
}

fn number(config: &Config, key: &str) -> Option<u64> {
    config.behavior.get(key).and_then(|v| v.parse().ok())
}

fn read_behavior() -> HashMap<String, String> {
    let path = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("fake-behavior.txt")))
        .unwrap_or_else(|| PathBuf::from("fake-behavior.txt"));
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| match line.split_once('=') {
            Some((k, v)) => (k.trim().to_owned(), v.trim().to_owned()),
            None => (line.trim().to_owned(), String::new()),
        })
        .collect()
}

fn handle(stream: TcpStream, config: &Config, ready: bool) {
    let mut reader = BufReader::new(&stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");
    if config.behavior.contains_key("record_auth")
        && headers.contains_key("authorization")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("auth-requests.log")
    {
        let _ = writeln!(file, "{path}");
    }
    let origin = headers.get("origin").cloned();
    let (status, body) = match path {
        "/health" if ready => ("200 OK", r#"{"status":"ok"}"#.to_owned()),
        "/health" => (
            "503 Service Unavailable",
            r#"{"error":{"code":503,"message":"Loading model"}}"#.to_owned(),
        ),
        "/props" => {
            let authorised = config.behavior.contains_key("ignore_api_key")
                || match (&config.api_key, headers.get("authorization")) {
                    (Some(key), Some(given)) => given == &format!("Bearer {key}"),
                    (None, _) => true,
                    _ => false,
                };
            if authorised {
                let model = if config.behavior.contains_key("wrong_model") {
                    "/elsewhere/other.gguf".to_owned()
                } else {
                    config.model.clone()
                };
                let body = format!(
                    r#"{{"model_path":{},"default_generation_settings":{{"n_ctx":{}}}}}"#,
                    json_string(&model),
                    config.ctx
                );
                ("200 OK", body)
            } else {
                (
                    "401 Unauthorized",
                    r#"{"error":{"code":401,"message":"Invalid API Key"}}"#.to_owned(),
                )
            }
        }
        _ => ("404 Not Found", r#"{"error":"not found"}"#.to_owned()),
    };
    let cors = match origin {
        Some(origin)
            if config.behavior.contains_key("cors_any")
                || origin.starts_with("http://localhost")
                || origin.starts_with("http://127.0.0.1") =>
        {
            format!("Access-Control-Allow-Origin: {origin}\r\n")
        }
        _ => String::new(),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{cors}\r\n{body}",
        body.len()
    );
    let mut stream = stream;
    let _ = stream.write_all(response.as_bytes());
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
