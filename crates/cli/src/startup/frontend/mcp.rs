use crate::error::Error;
use protocol::{Failure, wire::mount::Sample};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    os::unix::net::UnixDatagram,
    path::Path,
};

const URI: &str = "ui://bagua/snapshot";

pub(crate) fn serve(mailbox: &Path, actor: u64) -> Result<(), Error> {
    let socket = UnixDatagram::unbound()?;
    socket.connect(mailbox)?;
    socket.set_nonblocking(true)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut bytes = Vec::new();
        let count = input.by_ref().take(131_073).read_until(b'\n', &mut bytes)?;
        if count == 0 {
            return Ok(());
        }
        if count > 131_072 {
            return Err(Failure::Capacity.into());
        }
        let request: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Payload)?;
        let Some(id) = request.get("id") else {
            continue;
        };
        let mut reply = json!({"jsonrpc":"2.0","id":id});
        match result(&request, &socket, actor) {
            Ok(value) => reply["result"] = value,
            Err(code) => reply["error"] = json!({"code":code,"message":"Unsupported request"}),
        }
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
}

fn result(request: &Value, socket: &UnixDatagram, actor: u64) -> Result<Value, i32> {
    match request["method"].as_str() {
        Some("initialize") => Ok(initialize()),
        Some("ping") => Ok(json!({})),
        Some("tools/list") => Ok(json!({"tools":[tool()]})),
        Some("resources/list") => Ok(json!({"resources":[resource()]})),
        Some("resources/templates/list") => Ok(json!({"resourceTemplates":[]})),
        Some("tools/call")
            if request.pointer("/params/name").and_then(Value::as_str) == Some("snapshot") =>
        {
            Ok(description())
        }
        Some("resources/read")
            if request.pointer("/params/uri").and_then(Value::as_str) == Some(URI) =>
        {
            snapshot(request, socket, actor)
        }
        _ => Err(-32601),
    }
}

fn initialize() -> Value {
    json!({"protocolVersion":"2025-06-18", "capabilities":{"tools":{},"resources":{}},
        "serverInfo":{"name":"bagua","version":"1"}})
}

fn tool() -> Value {
    let entry = json!({"type":"statusline","resourceUri":URI});
    json!({"name":"snapshot","title":"Bagua pane","description":"Show the Bagua frontend connection",
           "inputSchema":{"type":"object","properties":{}},
           "_meta":{"openai/ui":{"entrypoints":[entry]}}})
}

fn resource() -> Value {
    json!({"name":"snapshot","uri":URI,"mimeType":"application/json"})
}

fn description() -> Value {
    json!({"content":[{"type":"text","text":"Bagua pane status line"}]})
}

fn snapshot(request: &Value, socket: &UnixDatagram, actor: u64) -> Result<Value, i32> {
    let stamp = bagua::sampled();
    let thread = request
        .pointer("/params/_meta/com.openai~1codex-statusline-state/thread/id")
        .and_then(Value::as_str)
        .filter(|s| Sample::valid(s))
        .map(str::to_owned);
    let bytes = serde_json::to_vec(&Sample { stamp, thread }).map_err(|_| -32603)?;
    let label = if socket.send(&bytes).is_ok() {
        format!("Bagua frontend {actor}")
    } else {
        "Bagua snapshot unavailable".into()
    };
    Ok(
        json!({"contents":[{"uri":URI,"mimeType":"application/json","text":json!(label).to_string()}]}),
    )
}
