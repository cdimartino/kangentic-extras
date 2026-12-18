//! Stdio transport. Only the process launcher supplies filesystem and write capabilities.
use super::*;
use crate::workflow::{ASTRA, LAYER, PROMPT_REVISION, STAGES, SURFACES};
use std::io::{self, BufRead, Read, Write};
mod public;
mod tools;

const LIMIT: u64 = 64 * 1024;
const PROTOCOL: &str = "2025-06-18";

pub fn serve(
    data: &Path,
    state: &Path,
    root: &Path,
    config: Option<&Path>,
    writes: bool,
) -> io::Result<()> {
    Server {
        engine: Engine::snapshot(data, state),
        root,
        config,
        writes,
    }
    .run(io::stdin().lock(), io::stdout().lock())
}

pub(super) struct Server<'a> {
    pub(super) engine: Engine<'a>,
    pub(super) root: &'a Path,
    pub(super) config: Option<&'a Path>,
    pub(super) writes: bool,
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    New,
    Negotiated,
    Ready,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

impl Server<'_> {
    pub(super) fn run(&self, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        let mut monitor = crate::health::Monitor::default();
        let mut phase = Phase::New;
        let mut line = Vec::new();
        loop {
            line.clear();
            if input
                .by_ref()
                .take(LIMIT + 1)
                .read_until(b'\n', &mut line)?
                == 0
            {
                return Ok(());
            }
            let response = if line.len() as u64 > LIMIT {
                if !line.ends_with(b"\n") {
                    input.skip_until(b'\n')?;
                }
                error(&Value::Null, -32600, "Frame too large")
            } else if !line.ends_with(b"\n") {
                error(&Value::Null, -32700, "Incomplete frame")
            } else {
                match config::parse::<Value>(&line) {
                    Ok(request) => self.dispatch(&mut monitor, &mut phase, &request),
                    Err(_) => error(&Value::Null, -32700, "Parse error"),
                }
            };
            if !response.is_null() {
                serde_json::to_writer(&mut output, &response)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
    }
    fn dispatch(
        &self,
        monitor: &mut crate::health::Monitor,
        phase: &mut Phase,
        r: &Value,
    ) -> Value {
        let id = &r["id"];
        let invalid = error(&Value::Null, -32600, "Invalid request");
        if r["jsonrpc"] != "2.0"
            || !r["method"].is_string()
            || r.as_object()
                .unwrap()
                .keys()
                .any(|k| !matches!(k.as_str(), "jsonrpc" | "id" | "method" | "params"))
        {
            return invalid;
        }
        let method = r["method"].as_str().unwrap();
        let empty = json!({});
        let p = r.get("params").unwrap_or(&empty);
        let metadata_only = p
            .as_object()
            .is_some_and(|o| o.iter().all(|(k, v)| k == "_meta" && v.is_object()));
        if r.get("id").is_none() {
            if method == "notifications/initialized" && *phase == Phase::Negotiated && metadata_only
            {
                *phase = Phase::Ready;
            }
            return Value::Null;
        }
        if !(id.is_i64()
            || id.is_u64()
            || id
                .as_str()
                .is_some_and(|s| s.len() <= 128 && !s.contains(char::is_control)))
        {
            return invalid;
        }
        let bad = error(id, -32602, "Invalid params");
        if !p.is_object() || p.get("_meta").is_some_and(|m| !m.is_object()) {
            return bad;
        }
        let result = match method {
            "initialize" if *phase == Phase::New => {
                if p.as_object().unwrap().keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "protocolVersion" | "capabilities" | "clientInfo" | "_meta"
                    )
                }) || p["protocolVersion"].as_str().is_none_or(str::is_empty)
                    || !p["capabilities"].is_object()
                    || !p["clientInfo"]["name"].is_string()
                    || !p["clientInfo"]["version"].is_string()
                {
                    return bad;
                }
                *phase = Phase::Negotiated;
                json!({"protocolVersion":PROTOCOL,"capabilities":{"tools":{"listChanged":false}},
                    "serverInfo":{"name":"kextra","version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => empty,
            _ if *phase != Phase::Ready => return error(id, -32002, "Not initialized"),
            "tools/list" if metadata_only => json!({"tools":tools::catalog(self.writes)}),
            "tools/list" => return bad,
            "tools/call" => {
                let Some(name) = p["name"].as_str() else {
                    return bad;
                };
                if p.as_object()
                    .unwrap()
                    .keys()
                    .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
                {
                    return bad;
                }
                let args = p.get("arguments").unwrap_or(&empty);
                let Some(tool) = tools::catalog(self.writes)
                    .iter()
                    .find(|t| t["name"] == name)
                else {
                    return bad;
                };
                if !tools::valid(&tool["inputSchema"], args) {
                    return bad;
                }
                let mut body = match self.call(name, args, monitor) {
                    Ok(v) => v,
                    Err(Error::RemovalPolicy { .. }) => json!({"error":"blocked"}),
                    Err(Error::Cycle(_)) => json!({"error":"cycle"}),
                    Err(e) => json!({"error":e}),
                };
                body["version"] = json!(1);
                json!({"content":[{"type":"text","text":body.to_string()}],
                "structuredContent":body,"isError":body.get("error").is_some()||body["failed"]==true})
            }
            _ => return error(id, -32601, "Method not found"),
        };
        json!({"jsonrpc":"2.0","id":id,"result":result})
    }
}
