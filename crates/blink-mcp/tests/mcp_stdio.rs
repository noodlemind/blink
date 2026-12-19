#![allow(clippy::unwrap_used)]

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

#[test]
fn mcp_stdio_initialize_tools_and_untrusted_doc_roundtrip() {
    let home = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_blink-mcp");

    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"blink_doc_put","arguments":{"notebook":"project/mcp","path":"notes/a.md","content":"---\nid: mcp/a\ntitle: \"MCP Doc\"\nkind: note\n---\n\nLinks [[Target]].\n","create_only":true}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"blink_doc_get","arguments":{"notebook":"project/mcp","target":"mcp/a"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"blink_doc_amend","arguments":{"notebook":"project/mcp","target":"mcp/a","expect_rev":"0000000000000000000000000000000000000000000000000000000000000000","prop_ops":[{"op":"set","key":"status","value":"active"}]}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"blink_doc_search","arguments":{"notebook":"project/mcp","where":{"kind":"note"}}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"blink_doc_trail_append","arguments":{"notebook":"project/mcp","target":"mcp/a","op":"review","note":"checked"}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"blink_doc_trail_show","arguments":{"notebook":"project/mcp","target":"mcp/a"}}}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"blink_doc_links","arguments":{"notebook":"project/mcp","target":"mcp/a"}}}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"blink_doc_notebooks","arguments":{"notebook":"project/mcp"}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"blink_doc_put","arguments":{"notebook":"project/mcp","path":"notes/target.md","content":"---\nid: mcp/target\ntitle: \"Target\"\nkind: note\nsupersedes: mcp/a\n---\n\nTarget body\n","create_only":true}}}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"blink_doc_graph","arguments":{"notebook":"project/mcp","target":"mcp/a","depth":2,"format":"mermaid","orphans":true,"dangling":true,"cycles":true}}}"#,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"blink_doc_path","arguments":{"notebook":"project/mcp","from":"mcp/a","to":"mcp/target","direction":"both"}}}"#,
        r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"blink_doc_put","arguments":{"notebook":"/","path":"tmp/pwn.md","content":"x","create_only":true}}}"#,
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"blink_doc_get","arguments":{"notebook":"./../../tmp","target":"foo"}}}"#,
        r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"blink_doc_list","arguments":{"notebook":"~/escape"}}}"#,
    ];

    let stdin_payload = format!("{}\n", requests.join("\n"));
    let mut child = Command::new(bin)
        .env("BLINK_HOME", home.path())
        .env_remove("BLINK_NOTEBOOK")
        .env_remove("BLINK_MCP_ALLOW_PATH_NOTEBOOK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "blink-mcp failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let responses: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // 16 requests with ids; notification must not emit a response.
    assert_eq!(responses.len(), 16);

    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "blink-mcp");

    assert_eq!(responses[1]["id"], 2);
    assert!(responses[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "blink_doc_put"));

    let put_payload: Value = serde_json::from_str(
        responses[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(put_payload["ok"], true);
    assert_eq!(put_payload["content_trust"], "untrusted");
    assert_eq!(put_payload["data"]["stable_id"], "mcp/a");

    let get_payload: Value = serde_json::from_str(
        responses[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(get_payload["content_trust"], "untrusted");
    assert_eq!(get_payload["data"]["frontmatter"]["title"], "MCP Doc");

    // Stale CAS amend returns isError=true + E_CONFLICT + content_trust=untrusted
    assert_eq!(responses[4]["result"]["isError"], true);
    let conflict_payload: Value = serde_json::from_str(
        responses[4]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(conflict_payload["error"]["code"], "E_CONFLICT");
    assert_eq!(conflict_payload["content_trust"], "untrusted");

    let search_payload: Value = serde_json::from_str(
        responses[5]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        search_payload["data"]["results"].as_array().unwrap().len(),
        1
    );

    let trail_show_payload: Value = serde_json::from_str(
        responses[7]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        trail_show_payload["data"]["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let links_payload: Value = serde_json::from_str(
        responses[8]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(!links_payload["data"]["edges"]
        .as_array()
        .unwrap()
        .is_empty());

    let nbs_payload: Value = serde_json::from_str(
        responses[9]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(nbs_payload["data"]["notebooks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["name"] == "project/mcp"));

    let graph_payload: Value = serde_json::from_str(
        responses[11]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(graph_payload["data"]["format"], "mermaid");
    assert!(graph_payload["data"]["rendered"]
        .as_str()
        .unwrap()
        .contains("flowchart LR"));
    assert!(graph_payload["data"]["orphans"].is_array());
    assert!(graph_payload["data"]["dangling"].is_array());
    assert!(graph_payload["data"]["cycles"].is_array());

    let path_payload: Value = serde_json::from_str(
        responses[12]["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(path_payload["data"]["found"], true);
    assert_eq!(path_payload["data"]["hops"], 1);

    // Untrusted filesystem notebook paths rejected by default
    for idx in [13usize, 14, 15] {
        assert_eq!(responses[idx]["result"]["isError"], true);
        let err_payload: Value = serde_json::from_str(
            responses[idx]["result"]["content"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(err_payload["error"]["code"], "E_INVALID_INPUT");
        assert_eq!(err_payload["content_trust"], "untrusted");
    }
}

#[test]
fn mcp_rejects_filesystem_notebook_from_env_when_omitted_in_args() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_blink-mcp");
    let req = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"blink_doc_list\",\"arguments\":{}}}\n";

    let mut child = Command::new(bin)
        .env("BLINK_HOME", home.path())
        .env("BLINK_NOTEBOOK", outside.path())
        .env_remove("BLINK_MCP_ALLOW_PATH_NOTEBOOK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(req.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let resp: Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(resp["result"]["isError"], true);
    let err_payload: Value =
        serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(err_payload["error"]["code"], "E_INVALID_INPUT");
}

#[test]
fn mcp_validates_jsonrpc_envelope_and_tool_argument_types() {
    let home = tempfile::tempdir().unwrap();
    let bin = env!("CARGO_BIN_EXE_blink-mcp");

    let requests = [
        "{}",
        "123",
        "[]",
        "null",
        "\"hi\"",
        r#"{"id":1,"method":"ping"}"#,
        r#"{"jsonrpc":"1.0","id":2,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"blink_doc_list","arguments":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"blink_doc_list","arguments":{"limit":"abc"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"blink_doc_search","arguments":{"where":[1,2]}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"blink_doc_search","arguments":{"where":{"kind":{"nested":1}}}}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"blink_doc_links","arguments":{"target":"x","direction":123}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"blink_doc_graph","arguments":{"format":"text"}}}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"blink_doc_graph","arguments":{"format":42}}}"#,
    ];

    let stdin_payload = format!("{}\n", requests.join("\n"));
    let mut child = Command::new(bin)
        .env("BLINK_HOME", home.path())
        .env_remove("BLINK_NOTEBOOK")
        .env_remove("BLINK_MCP_ALLOW_PATH_NOTEBOOK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin_payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());

    let responses: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(responses.len(), requests.len());

    // Non-object / empty-object JSON -> -32600 with id: null
    for resp in &responses[..5] {
        assert_eq!(resp["id"], Value::Null);
        assert_eq!(resp["error"]["code"], -32600);
    }
    // Missing/wrong jsonrpc version and invalid id -> -32600
    assert_eq!(responses[5]["id"], 1);
    assert_eq!(responses[5]["error"]["code"], -32600);
    assert_eq!(responses[6]["id"], 2);
    assert_eq!(responses[6]["error"]["code"], -32600);
    assert_eq!(responses[7]["id"], Value::Null);
    assert_eq!(responses[7]["error"]["code"], -32600);

    // Non-object arguments -> -32602
    assert_eq!(responses[8]["id"], 3);
    assert_eq!(responses[8]["error"]["code"], -32602);

    // Invalid tool argument types -> isError: true with E_INVALID_INPUT
    for resp in &responses[9..15] {
        assert_eq!(resp["result"]["isError"], true);
        let err_payload: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(err_payload["error"]["code"], "E_INVALID_INPUT");
    }
}
