//! MCP stdio server: newline-delimited JSON-RPC on stdin/stdout for one project.
//!
//! [`protocol`] owns JSON-RPC framing and the lifecycle methods; [`tools`] is the tool
//! registry that both `tools/list` and `tools/call` read; [`arguments`] holds the typed
//! argument readers and the tool result envelope shared by every tool family.
use std::{
    io::{self, BufRead, Write},
    path::Path,
    process::ExitCode,
};

use anyhow::Result;
use serde_json::{Value, json};

mod arguments;
mod protocol;
mod tools;

use protocol::{error_response, handle_message};

#[derive(Default)]
struct ProtocolState {
    initialize_seen: bool,
    initialized: bool,
    developer: unone_engine::DeveloperProtocol,
}

pub fn serve(project: &Path) -> Result<ExitCode> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    let mut line = String::new();
    let mut state = ProtocolState::default();

    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim_start_matches('\u{feff}');
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(message) => handle_message(message, project, &mut state),
            Err(error) => Some(error_response(
                None,
                -32700,
                "Parse error",
                json!({"error": error.to_string()}),
            )),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }

    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::tools::{self, bundle_install_arguments, definitions as tool_definitions};
    use super::{ProtocolState, handle_message};
    use serde_json::{Value, json};
    use std::{fs, path::Path};
    use tempfile::tempdir;

    /// Runs one registered tool the way `tools/call` does, on a fresh connection.
    fn call_tool(project: &Path, name: &str, arguments: &Value) -> Value {
        tools::find(name).expect("registered tool").invoke(
            project,
            &mut unone_engine::DeveloperProtocol::default(),
            arguments.clone(),
        )
    }

    fn initialized() -> ProtocolState {
        ProtocolState {
            initialize_seen: true,
            initialized: true,
            developer: unone_engine::DeveloperProtocol::default(),
        }
    }

    #[test]
    fn tools_list_and_tools_call_read_one_registry() {
        let mut state = initialized();
        let listed = handle_message(
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
            Path::new("."),
            &mut state,
        )
        .unwrap();
        let names: Vec<String> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect();
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "tool names must be unique: {names:?}");
        // Every listed tool dispatches to its own handler: an unadvertised argument reaches
        // that tool's validation instead of "Unknown tool", and no handler body runs.
        for name in &names {
            let reply = handle_message(
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                    "params": {"name": name, "arguments": {"__probe__": true}}}),
                Path::new("."),
                &mut state,
            )
            .unwrap();
            assert!(reply.get("error").is_none(), "{name}: {reply}");
            let result: Value =
                serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            let expected = if name == "unone_session" {
                "DEVELOPER_REQUEST_INVALID"
            } else {
                "MCP_ARGUMENT_UNKNOWN"
            };
            assert_eq!(result["diagnostics"][0]["code"], expected, "{name}: {result}");
        }
        // An unknown name lists every tool exactly once. Its order is UNKNOWN_TOOL_ORDER's,
        // compared here only as a set.
        let unknown = handle_message(
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "unone_missing"}}),
            Path::new("."),
            &mut state,
        )
        .unwrap();
        let mut available: Vec<String> = unknown["error"]["data"]["available"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap().to_string())
            .collect();
        available.sort();
        assert_eq!(available, unique);
    }

    #[test]
    fn ui_preview_fixture_mcp_uses_the_same_save_restore_and_path_contract() {
        let dir=tempdir().unwrap();
        fs::write(dir.path().join("project.unone.json"),r#"{"name":"MCP fixture","entry_script":"main.luau"}"#).unwrap();
        fs::write(dir.path().join("save.json"),r#"{"screen":"saved"}"#).unwrap();
        fs::write(dir.path().join("main.luau"),r#"return {start=function(api)
            local saved=api.save.get();local name=if saved then saved.screen else "fresh"
            api.ui.setRoot({kind="screen",id=name,node="fixture",children={{kind="text",id=name,text=name,rect={x=10,y=70,width=60,height=10}}}})
            end,update=function()end}"#).unwrap();
        let result=call_tool(dir.path(),"unone_ui_preview",&json!({"save_fixture":"save.json","strict":true}));
        let body:serde_json::Value=serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["isError"],false,"{body}");assert_eq!(body["value"]["screen"],"saved");
        let result=call_tool(dir.path(),"unone_ui_preview",&json!({"save_fixture":"../save.json"}));
        let body:serde_json::Value=serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["diagnostics"][0]["code"],"UI_SAVE_FIXTURE_PATH_INVALID");
        let result=call_tool(dir.path(),"unone_ui_preview",&json!({"save_fixture":false}));
        assert_eq!(result["isError"],true);
    }

    #[test]
    fn advertised_argument_contract_rejects_typos_including_no_argument_tools() {
        for name in ["unone_run", "unone_systems_list", "unone_project_inspect"] {
            let reply = call_tool(Path::new("."), name, &json!({"typo":true}));
            assert_eq!(reply["isError"],true,"{reply}");
            let result: serde_json::Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(result["diagnostics"][0]["code"],"MCP_ARGUMENT_UNKNOWN","{reply}");
        }
    }

    fn first_diagnostic(reply: &Value) -> Value {
        let result: Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        result["diagnostics"][0].clone()
    }

    #[test]
    fn advertised_integer_bounds_are_enforced_and_name_the_field_and_range() {
        let out_of_range = [
            ("unone_ui_preview", json!({"cols": 15}), "arguments.cols must be between 16 and 400; got 15."),
            ("unone_ui_preview", json!({"cols": 401}), "arguments.cols must be between 16 and 400; got 401."),
            ("unone_ui_preview", json!({"rows": 7}), "arguments.rows must be between 8 and 200; got 7."),
            ("unone_ui_preview", json!({"rows": 201}), "arguments.rows must be between 8 and 200; got 201."),
            ("unone_find", json!({"need": "fog", "offline": true, "limit": 0}), "arguments.limit must be between 1 and 20; got 0."),
            ("unone_find", json!({"need": "fog", "offline": true, "limit": 21}), "arguments.limit must be between 1 and 20; got 21."),
            ("unone_perf", json!({"frames": 0}), "arguments.frames must be at least 1; got 0."),
            ("unone_test", json!({"rollback": 0}), "arguments.rollback must be between 1 and 64; got 0."),
            ("unone_test", json!({"rollback": 65}), "arguments.rollback must be between 1 and 64; got 65."),
        ];
        for (tool, arguments, explanation) in out_of_range {
            let reply = call_tool(Path::new("."), tool, &arguments);
            assert_eq!(reply["isError"], true, "{tool} {arguments}: {reply}");
            let diagnostic = first_diagnostic(&reply);
            assert_eq!(diagnostic["code"], "MCP_ARGUMENT_INVALID", "{tool} {arguments}");
            assert_eq!(diagnostic["explanation"], explanation, "{tool} {arguments}");
            assert_eq!(diagnostic["facts"]["field"], arguments.as_object().unwrap().keys().find(|key| *key != "need" && *key != "offline").unwrap().as_str());
        }
        // Each bound itself is accepted: the call gets past argument checking.
        let at_bounds = [
            ("unone_ui_preview", json!({"cols": 16, "rows": 8})),
            ("unone_ui_preview", json!({"cols": 400, "rows": 200})),
            ("unone_find", json!({"need": "fog", "offline": true, "limit": 1})),
            ("unone_find", json!({"need": "fog", "offline": true, "limit": 20})),
            ("unone_perf", json!({"frames": 1})),
        ];
        for (tool, arguments) in at_bounds {
            let reply = call_tool(Path::new("."), tool, &arguments);
            assert_ne!(first_diagnostic(&reply)["code"], "MCP_ARGUMENT_INVALID", "{tool} {arguments}: {reply}");
        }
    }

    #[test]
    fn only_tools_that_can_reach_beyond_the_project_declare_an_open_world() {
        for tool in tool_definitions() {
            let open = matches!(tool["name"].as_str().unwrap(), "unone_find" | "unone_plugin_call");
            assert_eq!(tool["annotations"]["openWorldHint"], open, "{}", tool["name"]);
        }
    }

    #[test]
    fn initialize_requires_initialized_notification_before_tools() {
        let mut state = ProtocolState::default();
        let initialize = handle_message(
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "1"}
                }
            }),
            Path::new("."),
            &mut state,
        )
        .unwrap();
        assert_eq!(initialize["result"]["protocolVersion"], "2025-11-25");
        assert!(
            handle_message(
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
                Path::new("."),
                &mut state,
            )
            .is_none()
        );
        let listed = handle_message(
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            Path::new("."),
            &mut state,
        )
        .unwrap();
        assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), tool_definitions().len());
    }

    #[test]
    fn platform_snapshot_tool_executes_and_returns_the_snapshot_shape() {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("project.unone.json"),
            r#"{"name":"McpSnapshot","entry_script":"main.luau"}"#,
        )
        .unwrap();
        fs::write(dir.path().join("main.luau"), "return {}\n").unwrap();

        let reply = call_tool(dir.path(), "unone_platform_snapshot", &json!({}));
        assert_eq!(reply["isError"], false, "{reply}");
        let result: serde_json::Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["value"]["schema_version"], 1);
        assert!(result["value"]["renderers"].is_array());
        assert!(result["value"]["project_systems"].is_object());
    }

    #[test]
    fn prepare_inspect_rejects_non_desktop_targets_without_touching_the_project() {
        let dir = tempdir().unwrap();
        let reply = call_tool(
            dir.path(),
            "unone_project_prepare_inspect",
            &json!({"target": "android-x86_64"}),
        );
        assert_eq!(reply["isError"], true, "{reply}");
        let result: serde_json::Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["value"]["schema"], "unone.project-prepare-preflight.v1");
        assert_eq!(
            result["diagnostics"][0]["code"],
            "PROJECT_PREPARE_TARGET_UNSUPPORTED"
        );
        assert!(!dir.path().join(".unone").exists());
    }

    #[test]
    fn tool_definitions_are_deterministic_and_semantic() {
        let tools = tool_definitions();
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.first(), Some(&"unone_session"));
        assert_eq!(names.last(), Some(&"unone_bundle_install"));
        assert!(names.contains(&"unone_asset_describe"));
        assert!(names.contains(&"unone_asset_usages"));
        let usages = tools.iter().find(|tool| tool["name"] == "unone_asset_usages").unwrap();
        assert_eq!(usages["annotations"]["readOnlyHint"], true);
        assert!(names.contains(&"unone_project_sync"));
        assert!(names.contains(&"unone_project_prepare_inspect"));
        assert!(names.contains(&"unone_platform_snapshot"));
        let plugin_list = tools.iter().find(|tool| tool["name"] == "unone_plugin_list").unwrap();
        assert!(plugin_list["description"].as_str().unwrap().contains("optional"));
        let project_init = tools.iter().find(|tool| tool["name"] == "unone_project_init").unwrap();
        assert_eq!(project_init["annotations"]["readOnlyHint"], false);
        let asset_init = tools.iter().find(|tool| tool["name"] == "unone_asset_init").unwrap();
        assert_eq!(asset_init["inputSchema"]["type"], "object");
        assert_eq!(
            asset_init["inputSchema"]["properties"]["kind"]["enum"]
                .as_array()
                .unwrap()
                .len(),
            unone_engine::SUPPORTED_ASSET_KINDS.len()
        );
        let prepare = tools
            .iter()
            .find(|tool| tool["name"] == "unone_project_prepare_inspect")
            .unwrap();
        assert_eq!(prepare["annotations"]["readOnlyHint"], true);
        assert_eq!(
            prepare["inputSchema"]["properties"]["target"]["enum"],
            json!(["web", "windows"])
        );
        let bundle_install = tools
            .iter()
            .find(|tool| tool["name"] == "unone_bundle_install")
            .unwrap();
        assert_eq!(
            bundle_install["inputSchema"]["oneOf"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(bundle_install["inputSchema"].get("required").is_none());
        assert_eq!(
            bundle_install["inputSchema"]["oneOf"][0]["properties"]["all"]["const"],
            false
        );
        assert_eq!(
            bundle_install["inputSchema"]["oneOf"][1]["properties"]["all"]["const"],
            true
        );
        assert_eq!(
            bundle_install["inputSchema"]["properties"]["all"]["type"],
            "boolean"
        );
        assert!(
            bundle_install["inputSchema"]["properties"]["all"]
                .get("const")
                .is_none()
        );
    }

    #[test]
    fn unknown_method_returns_json_rpc_error() {
        let mut state = initialized();
        let response = handle_message(
            json!({"jsonrpc": "2.0", "id": "x", "method": "unknown"}),
            Path::new("."),
            &mut state,
        )
        .unwrap();
        assert_eq!(response["error"]["code"], -32601);
    }

    #[test]
    fn run_rejects_conflicting_input_modes_with_semantic_tool_error() {
        let result = call_tool(
            Path::new("."),
            "unone_run",
            &json!({
                "action": "Right",
                "input_sequence": [{"actions": {"Right": true}}]
            }),
        );
        assert_eq!(result["isError"], true);
        let payload: serde_json::Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["diagnostics"][0]["code"], "MCP_ARGUMENT_CONFLICT");
    }

    #[test]
    fn bundle_install_arguments_keep_id_false_and_all_false_meanings() {
        assert_eq!(
            bundle_install_arguments(&json!({"id": "content"})).unwrap(),
            (Some("content".to_string()), false)
        );
        assert_eq!(
            bundle_install_arguments(&json!({"id": "content", "all": false})).unwrap(),
            (Some("content".to_string()), false)
        );
        assert_eq!(
            bundle_install_arguments(&json!({"all": true})).unwrap(),
            (None, true)
        );
        assert_eq!(
            bundle_install_arguments(&json!({"all": false})).unwrap(),
            (None, false)
        );
    }

    #[test]
    fn bundle_install_arguments_reject_wrong_types() {
        for arguments in [json!({"id": 7}), json!({"all": "yes"})] {
            let error = bundle_install_arguments(&arguments).unwrap_err();
            assert_eq!(error.code, "MCP_ARGUMENT_INVALID");
        }
    }
}
