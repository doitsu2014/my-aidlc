//! MCP over stdio: five tools work; the gates are not exposed.
mod common;
use common::*;
use serde_json::json;

#[test]
fn lists_exactly_five_tools_without_gates() {
    let root = tmp();
    let r = mcp(
        &root,
        &[
            init(),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        ],
    );
    let names: Vec<&str> = r[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["start", "status", "next", "report", "ask"]);
}

#[test]
fn ask_records_questions_over_stdio() {
    let root = tmp();
    let r = mcp(
        &root,
        &[
            init(),
            call(1, "start", json!({"title": "Ask intent"})),
            call(
                2,
                "ask",
                json!({"id": "ask-intent", "context": "No linker.", "questions": [{"text": "Install it?", "options": ["Yes", "No"]}]}),
            ),
            call(3, "ask", json!({"id": "ask-intent", "questions": []})),
        ],
    );
    assert_eq!(
        r[2]["result"]["structuredContent"]["questions"], 1,
        "{}",
        r[2]
    );
    assert_eq!(r[3]["result"]["isError"], true, "{}", r[3]);
    let q: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(".dtech-aidlc/intents/ask-intent/questions.json"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (q["stage"].as_str(), q["context"].as_str()),
        (Some("plan"), Some("No linker."))
    );
}

#[test]
fn start_next_report_over_stdio() {
    let root = tmp();
    let r = mcp(
        &root,
        &[init(), call(1, "start", json!({"title": "MCP intent"}))],
    );
    let started = &r[1]["result"]["structuredContent"];
    assert_eq!(started["id"], "mcp-intent");
    write_artifact(&root, "mcp-intent", "plan");
    let r = mcp(
        &root,
        &[
            init(),
            call(2, "next", json!({})),
            call(3, "report", json!({"stage": "plan"})),
            call(4, "status", json!({"id": "mcp-intent"})),
        ],
    );
    assert_eq!(
        r[1]["result"]["structuredContent"]["agent"],
        "dtech-aidlc-planner"
    );
    assert_eq!(r[2]["result"]["isError"], false);
    assert_eq!(r[2]["result"]["structuredContent"]["status"], "ready");
    assert_eq!(
        r[3]["result"]["structuredContent"]["stages"][0]["status"],
        "ready"
    );
}

#[test]
fn extensions_have_mcp_cli_parity_and_surface_errors() {
    let root = tmp();
    let started = mcp(
        &root,
        &[init(), call(1, "start", json!({"title":"MCP extension"}))],
    );
    let id = started[1]["result"]["structuredContent"]["id"]
        .as_str()
        .unwrap();
    let dir = root.join(".dtech-aidlc/templates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plan.md"), "## Extra\nGuidance").unwrap();
    let result = mcp(&root, &[init(), call(2, "next", json!({"id":id}))]);
    let brief = &result[1]["result"]["structuredContent"];
    assert_eq!(brief["headings"][5], "Extra");
    assert!(brief["template"].as_str().unwrap().contains("## Extra"));
    std::fs::write(dir.join("plan.md"), "## Problem\nconflict").unwrap();
    let result = mcp(&root, &[init(), call(3, "next", json!({"id":id}))]);
    assert_eq!(result[1]["result"]["isError"], true);
    assert!(result[1]["result"]["structuredContent"]["error"]
        .as_str()
        .unwrap()
        .contains("duplicate template heading"));
}

#[test]
fn gate_tools_are_unknown_and_errors_are_tool_errors() {
    let root = tmp();
    let r = mcp(
        &root,
        &[
            init(),
            call(1, "approve", json!({"id": "x", "stage": "plan"})),
            call(2, "report", json!({"stage": "plan"})),
            call(3, "start", json!({"title": 5})),
        ],
    );
    assert_eq!(r[1]["error"]["code"], -32602);
    assert!(r[1]["error"]["message"]
        .as_str()
        .unwrap()
        .contains("Unknown tool: approve"));
    assert_eq!(r[2]["result"]["isError"], true);
    assert!(r[2]["result"]["structuredContent"]["error"]
        .as_str()
        .unwrap()
        .contains("no open intent"));
    assert!(r[3]["result"]["structuredContent"]["error"]
        .as_str()
        .unwrap()
        .contains("title must be a string"));
}

#[test]
fn version_flag_prints_the_cargo_version() {
    for program in [
        env!("CARGO_BIN_EXE_dtech-aidlc"),
        env!("CARGO_BIN_EXE_dtech-aidlc-mcp"),
    ] {
        let out = std::process::Command::new(program)
            .arg("--version")
            .output()
            .unwrap();
        let name = std::path::Path::new(program).file_stem().unwrap();
        assert!(out.status.success(), "{program}: {out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("{} {}\n", name.to_string_lossy(), env!("CARGO_PKG_VERSION"))
        );
    }
}
