use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn openfox_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_openfox"))
}

fn fixtures_repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../openfox-graph/tests/fixtures")
}

fn send_json(stdin: &mut impl Write, value: serde_json::Value) {
    let line = serde_json::to_string(&value).unwrap();
    writeln!(stdin, "{line}").unwrap();
    stdin.flush().unwrap();
}

fn read_json_line(stdout: &mut BufReader<impl std::io::Read>) -> serde_json::Value {
    let mut line = String::new();
    loop {
        line.clear();
        let n = stdout.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF from mcp server");
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // MCP stdio frames are JSON lines
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            return v;
        }
    }
}

#[test]
fn mcp_stdio_initialize_tools_list_and_graph_query_round_trip() {
    let mut child = Command::new(openfox_bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn openfox mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // initialize
    send_json(
        &mut stdin,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }
        }),
    );
    let init = read_json_line(&mut stdout);
    assert_eq!(init["id"], 1);
    assert!(
        init["result"]["serverInfo"]["name"].is_string(),
        "serverInfo.name missing: {init}"
    );
    assert!(init["result"]["capabilities"]["tools"].is_object());

    // initialized notification
    send_json(
        &mut stdin,
        serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );

    // tools/list
    send_json(
        &mut stdin,
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    );
    let list = read_json_line(&mut stdout);
    assert_eq!(list["id"], 2);
    let tools = list["result"]["tools"].as_array().expect("tools array");
    let names: Vec<String> = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "openfox_graph_query",
        "openfox_graph_impact",
        "openfox_graph_context",
        "openfox_review_local",
        "openfox_explore_symbol",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing tool {expected} in {names:?}"
        );
    }
    assert_eq!(names.len(), 5, "expected exactly 5 tools, got {names:?}");

    // one call round-trip against a fixture graph (source fixtures)
    let repo = fixtures_repo();
    assert!(repo.exists(), "fixture repo missing: {}", repo.display());
    send_json(
        &mut stdin,
        serde_json::json!({
            "jsonrpc":"2.0","id":3,"method":"tools/call",
            "params":{
                "name":"openfox_graph_query",
                "arguments":{"repo": repo.display().to_string(), "pattern":"greet", "limit": 10}
            }
        }),
    );
    let call = read_json_line(&mut stdout);
    assert_eq!(call["id"], 3);
    assert!(
        call["result"]["isError"] != serde_json::json!(true),
        "tool call errored: {call}"
    );
    let text = call["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    let payload: serde_json::Value = serde_json::from_str(text).expect("json payload");
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["tool"], "openfox_graph_query");
    assert!(
        payload["count"].as_u64().unwrap() >= 1,
        "expected >=1 match: {payload}"
    );

    // close stdin so server exits cleanly
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "mcp server exited nonzero: {status}");
}

#[test]
fn mcp_graph_impact_returns_structured_error_before_graph_built() {
    let mut child = Command::new(openfox_bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn openfox mcp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    send_json(
        &mut stdin,
        serde_json::json!({
            "jsonrpc": "2.0","id": 1,"method":"initialize",
            "params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0"}}
        }),
    );
    let _init = read_json_line(&mut stdout);
    send_json(
        &mut stdin,
        serde_json::json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    );

    // point at an empty temp dir (no graphable source files) => graph not built
    let empty = std::env::temp_dir().join(format!("openfox-mcp-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();

    send_json(
        &mut stdin,
        serde_json::json!({
            "jsonrpc":"2.0","id":2,"method":"tools/call",
            "params":{"name":"openfox_graph_impact","arguments":{"repo": empty.display().to_string(), "symbol":"missing_fn"}}
        }),
    );
    let resp = read_json_line(&mut stdout);
    assert_eq!(resp["id"], 2);
    // structured error: isError true and payload has code/message
    assert_eq!(
        resp["result"]["isError"],
        serde_json::json!(true),
        "expected structured tool error, got {resp}"
    );
    let text = resp["result"]["content"][0]["text"].as_str().expect("text");
    let payload: serde_json::Value = serde_json::from_str(text).expect("json payload");
    assert_eq!(payload["status"], "error");
    assert_eq!(payload["code"], "graph_not_built");
    assert!(
        payload["message"]
            .as_str()
            .unwrap()
            .contains("no graphable source files")
    );

    drop(stdin);
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&empty);
}
