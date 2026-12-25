//! A stand-in for Ollama (and an OpenAI-compatible server), for the scenes: it lists the models it's given and answers a chat on them, by a tool call
//! where it's told to.
//!
//!   fake-ollama PORT NAME[=DIGEST]... [--call WORDS TOOL ARGUMENTS] [--log FILE]
//!
//! --call: a message holding WORDS is answered with a call of the tool whose name ends with TOOL, then by what came of
//! it; as many as are given, and all that match are called at once. --log: every chat asked of it, a line of JSON each.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use serde_json::{Value, json};

struct Setup {
    models: Vec<(String, String)>,
    calls: Vec<[String; 3]>,
    log: Option<String>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().and_then(|p| p.parse().ok()).expect("fake-ollama PORT NAME...");
    let mut setup = Setup { models: Vec::new(), calls: Vec::new(), log: None };
    while let Some(arg) = args.next() {
        let mut next = || args.next().expect("an argument after it");
        match arg.as_str() {
            "--call" => setup.calls.push([next(), next(), next()]),
            "--log" => setup.log = Some(next()),
            name => {
                let (name, digest) = name.split_once('=').unwrap_or((name, name));
                setup.models.push((name.to_owned(), format!("sha256:{digest}")));
            }
        }
    }
    let setup = Arc::new(setup);
    for stream in TcpListener::bind(("127.0.0.1", port)).expect("its port").incoming().flatten() {
        let setup = Arc::clone(&setup);
        std::thread::spawn(move || {
            let _ = answer(&setup, stream);
        });
    }
}

fn answer(setup: &Setup, mut stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let asked: Value = serde_json::from_slice(&body).unwrap_or_default();
    let (kind, text) = match path.as_str() {
        "/v1/chat/completions" => ("text/event-stream", chat(setup, &asked)),
        "/api/show" => (
            "application/json",
            json!({"capabilities": ["completion", "tools"], "model_info": {"general.architecture": "sample",
                   "sample.context_length": 32768}, "parameters": "num_ctx 32768"})
            .to_string(),
        ),
        "/api/tags" => {
            let listed = |(name, digest): &(String, String)| json!({"name": name, "model": name, "digest": digest, "size": 1});
            ("application/json", json!({"models": setup.models.iter().map(listed).collect::<Vec<_>>()}).to_string())
        }
        "/v1/models" => {
            let listed: Vec<Value> = setup.models.iter().map(|(name, _)| json!({"id": name, "context_length": 32768})).collect();
            ("application/json", json!({"object": "list", "data": listed}).to_string())
        }
        "/api/version" => ("application/json", json!({"version": "0.13.0"}).to_string()),
        _ => ("application/json", json!({"models": []}).to_string()),
    };
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len())
}

/// What a message says, its text parts joined.
fn said(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        parts => parts.as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
    }
}

fn chat(setup: &Setup, asked: &Value) -> String {
    if let Some(log) = &setup.log
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log)
    {
        let _ = writeln!(file, "{asked}");
    }
    let said_so_far = asked["messages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let last = said_so_far.last().cloned().unwrap_or_default();
    let text = said(&last);
    let named: Vec<&str> = asked["tools"].as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str()).collect();
    let tools: Vec<Value> = setup.calls.iter()
        .filter(|[words, ..]| last["role"] == "user" && text.contains(words.as_str()))
        .filter_map(|[_, tool, arguments]| Some((named.iter().find(|n| n.ends_with(tool.as_str()))?, arguments)))
        .enumerate()
        .map(|(i, (name, arguments))| {
            json!({"index": i, "id": format!("call_{}", i + 1), "type": "function", "function": {"name": name, "arguments": arguments}})
        })
        .collect();
    let (delta, end) = if !tools.is_empty() {
        (json!({"tool_calls": tools}), "tool_calls")
    } else if last["role"] == "tool" {
        let results = said_so_far.iter().rev().take_while(|m| m["role"] == "tool").map(said).collect::<Vec<_>>();
        (json!({"content": results.into_iter().rev().collect::<Vec<_>>().join("\n\n")}), "stop")
    } else {
        (json!({"content": format!("Answered by {}.", asked["model"].as_str().unwrap_or("a model"))}), "stop")
    };
    let chunk = |delta: Value, end: Value| {
        json!({"id": "chat_1", "object": "chat.completion.chunk", "created": 1, "model": asked["model"],
               "choices": [{"index": 0, "delta": delta, "finish_reason": end}],
               "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110}})
    };
    format!("data: {}\n\ndata: {}\n\ndata: [DONE]\n\n", chunk(delta, Value::Null), chunk(json!({}), json!(end)))
}
