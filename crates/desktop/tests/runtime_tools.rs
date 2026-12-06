mod common;

use colibri_ide_agent::{
    AgentWorkflowGraph, ExecutionPolicy, GraphStage, PermissionDecision, SecurityAndHooksConfig,
    ToolExecutor,
};
use colibri_ide_core::{LogStore, ThinkingMode};
use colibri_ide_llm::discover_local_models;
use colibri_ide_runtime::audio::{Waveform, synthesize_sequence_wav};
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::input::InputController;
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::{
    build_skills_prompt_section, discover_skills, expand_slash_skill, save_skill_to_disk,
};
use colibri_ide_runtime::terminal::TerminalManager;
use common::{make_fleet, spawn_mock_http, temp_dir};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;

#[test]
fn thinking_modes_map_to_colibri_protocol() {
    assert!(!ThinkingMode::Off.enable_thinking());
    assert_eq!(ThinkingMode::Off.reasoning_effort(), "none");
    assert!(ThinkingMode::Medium.enable_thinking());
    assert_eq!(ThinkingMode::Medium.reasoning_effort(), "medium");
    assert!(ThinkingMode::High.enable_thinking());
    assert_eq!(ThinkingMode::High.reasoning_effort(), "high");
    assert_eq!(ThinkingMode::XHigh.reasoning_effort(), "xhigh");
}

#[test]
fn discover_local_models_finds_synthetic_and_real_snapshots() {
    let root = temp_dir("models");
    let q = root.join("Qwen4-Test.colibri");
    std::fs::create_dir_all(&q).unwrap();
    std::fs::write(q.join("config.json"), r#"{"model_type":"qwen4_moe","max_position_embeddings":131072,"vision_config":{}}"#).unwrap();
    std::fs::write(q.join("gguf.json"), r#"{"gguf":"a.gguf"}"#).unwrap();

    let found = discover_local_models(std::slice::from_ref(&root));
    let m = found.iter().find(|m| m.id == "Qwen4-Test").unwrap();
    assert_eq!(m.family, "qwen4_moe");
    assert!(m.supports_vision);
    assert!(m.is_gguf);
    let _ = std::fs::remove_dir_all(&root);

    let real = PathBuf::from("/Users/chukhlov/colibri-models");
    if real.is_dir() {
        let all = discover_local_models(std::slice::from_ref(&real));
        assert!(all.iter().any(|m| m.id.contains("Qwen4")));
    }
}

#[tokio::test]
async fn run_command_executes_git_pipelines_fast_without_hanging() {
    let repo = PathBuf::from("/Users/chukhlov/apps/colibri");
    let ws = if repo.join(".git").exists() { repo } else { std::env::current_dir().unwrap() };
    let logs = LogStore::new();
    let terminal = TerminalManager::new(ws.clone(), logs.clone());
    let exec = ToolExecutor::new(
        ws.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        TestingBrowser::new(logs.clone()),
        terminal.clone(),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AsyncMutex::new(())),
    );

    let t0 = Instant::now();
    let out = exec
        .execute("run_command", &json!({"command": "git status -sb && git branch -a | head -n 5 && git log --oneline -3", "timeout_secs": 15}).to_string())
        .await;
    assert!(out.ok, "git pipeline failed: {}", out.output);
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert!(out.output.contains("exit code: 0"));
    assert!(!terminal.snapshot_tabs().iter().find(|t| t.title == "Agent Executions").unwrap().lines.is_empty());
}

#[tokio::test]
async fn terminal_cd_and_debug_inspect_work_without_deadlock() {
    let ws = temp_dir("term");
    let sub = ws.join("sub");
    std::fs::create_dir_all(&sub).unwrap();

    let logs = LogStore::new();
    let terminal = TerminalManager::new(ws.clone(), logs.clone());
    let exec = ToolExecutor::new(
        ws.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        TestingBrowser::new(logs.clone()),
        terminal.clone(),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AsyncMutex::new(())),
    );

    let tid = terminal.snapshot_tabs()[0].id.clone();
    terminal.run_in_tab(&tokio::runtime::Handle::current(), tid, "cd sub".to_string());
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(std::fs::canonicalize(&terminal.snapshot_tabs()[0].cwd).unwrap(), std::fs::canonicalize(&sub).unwrap());

    let tcs = exec.execute("debug_inspect", &json!({"mode": "toolchains"}).to_string()).await;
    assert!(tcs.ok && tcs.output.contains("git") && tcs.output.contains("cargo"));

    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn claude_skills_save_discover_load_and_slash_expand() {
    let ws = temp_dir("skills");
    let saved = save_skill_to_disk(
        &ws,
        false,
        "rust-check",
        "Run cargo checks",
        "run_command, read_file",
        "# Steps\n1. Run cargo test",
        true,
        true,
    )
    .unwrap();
    assert!(saved.ends_with(".claude/skills/rust-check/SKILL.md"));

    let skills = discover_skills(&ws);
    let custom = skills.iter().find(|s| s.name == "rust-check").unwrap();
    assert_eq!(custom.allowed_tools, vec!["run_command", "read_file"]);
    assert!(custom.pinned && custom.strict);

    let (expanded, act) = expand_slash_skill("/rust-check check workspace", &skills);
    assert_eq!(act.as_deref(), Some("rust-check"));
    assert!(expanded.contains("Run cargo test"));
    assert!(build_skills_prompt_section(&skills).contains("MANDATORY ARCHITECTURE GUARDRAILS"));
    assert!(build_skills_prompt_section(&skills).contains("rust-check"));

    let logs = LogStore::new();
    let exec = ToolExecutor::new(
        ws.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        TestingBrowser::new(logs.clone()),
        TerminalManager::new(ws.clone(), logs.clone()),
        Arc::new(Mutex::new(skills)),
        Arc::new(AsyncMutex::new(())),
    );
    let loaded = exec.execute("load_skill", &json!({"name": "rust-check"}).to_string()).await;
    assert!(loaded.ok && loaded.output.contains("Run cargo test"));
    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn rust_architecture_skills_are_strictly_enforced_in_every_workspace() {
    use colibri_ide_agent::planner::{build_planner_prompt, build_system_prompt};

    // 1. Built-in Rust architecture skills are registered & marked strict in every workspace
    let rust_ws = temp_dir("external-rust-repo");
    std::fs::write(rust_ws.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
    let skills = discover_skills(&rust_ws);
    for expected in [
        "rust-clean-architecture",
        "rust-high-performance",
        "rust-scalability-reliability",
        "rust-verification-gate",
    ] {
        let sk = skills
            .iter()
            .find(|s| s.name == expected)
            .unwrap_or_else(|| panic!("Missing embedded strict skill `{expected}`"));
        assert!(sk.enabled && sk.pinned && sk.strict, "Skill `{expected}` must be enabled+pinned+strict");
    }

    // 2. Inside a Rust workspace, Agent system prompt strictly enforces all 4 Rust skills
    //    while non-Rust workspaces skip them to keep prompts fast & lean!
    let sys_prompt = build_system_prompt("Lead Architect", &rust_ws, ExecutionPolicy::Auto, &skills);
    assert!(sys_prompt.contains("MANDATORY ARCHITECTURE GUARDRAILS (STRICT COMPLIANCE REQUIRED)"));
    assert!(sys_prompt.contains("[STRICT] rust-clean-architecture"));
    assert!(sys_prompt.contains("[STRICT] rust-high-performance"));
    assert!(sys_prompt.contains("[STRICT] rust-scalability-reliability"));
    assert!(sys_prompt.contains("[STRICT] rust-verification-gate"));

    let plan_prompt = build_planner_prompt("Build async cache service", &rust_ws, 4, 2, &skills);
    assert!(plan_prompt.contains("Build async cache service"));
    let _ = std::fs::remove_dir_all(&rust_ws);

    // 3. Inside colibri-agentic-ide itself, workspace .claude/skills/ takes priority cleanly
    let ide_root = PathBuf::from("/Users/chukhlov/apps/colibri-agentic-ide");
    let ide_skills = discover_skills(&ide_root);
    let clean = ide_skills.iter().find(|s| s.name == "rust-clean-architecture").unwrap();
    assert!(clean.path.is_some(), "Workspace .claude/skills/ file must override builtin");

    // 4. All 4 dedicated QA/Testing skills are connected as on-demand skills in every workspace
    for qa in ["test-planner", "functional-testing", "ui-ux-testing", "e2e-testing"] {
        let sk = skills
            .iter()
            .find(|s| s.name == qa)
            .unwrap_or_else(|| panic!("Missing embedded testing skill `{qa}`"));
        assert!(sk.enabled && !sk.strict, "Testing skill `{qa}` should be enabled and on-demand by default");
        assert!(sys_prompt.contains(&format!("`{qa}`")), "System prompt catalog must advertise `{qa}`");
    }

    let (expanded, activated) = expand_slash_skill("/test-planner audit payment flow", &skills);
    assert_eq!(activated.as_deref(), Some("test-planner"));
    assert!(expanded.contains("Feature Discovery & Test Planning Workflow"));
    assert!(expanded.contains("audit payment flow"));
}

#[tokio::test]
async fn fs_and_command_tools_work_with_diffs() {
    let ws = temp_dir("fs");
    let logs = LogStore::new();
    let exec = ToolExecutor::new(
        ws.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        TestingBrowser::new(logs.clone()),
        TerminalManager::new(ws.clone(), logs.clone()),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AsyncMutex::new(())),
    );
    assert!(exec.execute("write_file", &json!({"path": "a.rs", "content": "fn main() { println!(\"v1\"); }\n"}).to_string()).await.ok);
    let edit = exec.execute("edit_file", &json!({"path": "a.rs", "target": "v1", "replacement": "v2"}).to_string()).await;
    assert!(edit.ok);
    assert!(edit.diff.unwrap().contains("+fn main() { println!(\"v2\"); }"));
    assert!(exec.execute("grep_search", &json!({"pattern": "v2"}).to_string()).await.output.contains("a.rs:1:"));
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn built_in_browser_navigation_dom_and_api_devtools() {
    let url = spawn_mock_http(|_, req| {
        if req.starts_with("POST /api/ping") {
            let b = r#"{"ok":true}"#;
            format!("HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
        } else {
            let html = "<!DOCTYPE html><html><head><title>App</title></head><body><h1>Hi</h1><a href=\"/next\">Next</a></body></html>";
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len())
        }
    })
    .await;

    let ws = temp_dir("browser");
    let logs = LogStore::new();
    let exec = ToolExecutor::new(
        ws.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        TestingBrowser::new(logs.clone()),
        TerminalManager::new(ws.clone(), logs.clone()),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(AsyncMutex::new(())),
    );
    let nav = exec.execute("browser_navigate", &json!({"url": url, "visual": false}).to_string()).await;
    assert!(nav.ok && nav.output.contains("App") && nav.output.contains("Hi"));
    assert!(exec.execute("browser_inspect", &json!({"mode": "links"}).to_string()).await.output.contains("[Next]"));
    let api = exec.execute("browser_http_request", &json!({"method": "POST", "url": format!("{url}/api/ping"), "body": "{}"}).to_string()).await;
    assert!(api.ok && api.output.contains("HTTP 201"));
    assert!(exec.execute("browser_inspect", &json!({"mode": "network"}).to_string()).await.output.contains("/api/ping"));
    let _ = std::fs::remove_dir_all(&ws);
}


#[tokio::test]
async fn background_process_stdin_logs_and_killed_on_chat_delete() {
    let ws = temp_dir("bg-proc");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();

    let info = fleet
        .processes()
        .start_process(
            &tokio::runtime::Handle::current(),
            Some(cid.clone()),
            "read line; echo GOT:$line; sleep 30".into(),
            ws.clone(),
        )
        .unwrap();

    fleet.processes().send_input(&info.id, "hello-pty\n".into()).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let (_, lines) = fleet.processes().read_logs(&info.id, 20).unwrap();
        if lines.iter().any(|l| l.contains("GOT:hello-pty")) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "never received echoed stdout");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // Deleting chat must kill the background process immediately
    let _ = fleet.delete_chat(&cid, Some(ws.clone()), "qwen4".into());
    let kill_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let (st, _) = fleet.processes().read_logs(&info.id, 10).unwrap();
        if !st.running {
            break;
        }
        assert!(tokio::time::Instant::now() < kill_deadline, "bg process did not stop on chat delete");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn audio_wav_synthesis_input_kill_switch_graph_and_security_rules() {
    // 1. Pure-Rust WAV synthesis
    let wav = synthesize_sequence_wav(&[(440.0, 80), (660.0, 80)], Waveform::Sine, 0.5);
    assert!(wav.len() > 44);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");

    // 2. Computer-use Emergency Kill-Switch blocks all input immediately
    let input = InputController::new(LogStore::new());
    input.trigger_emergency_stop();
    assert!(input.is_emergency_stopped());
    assert!(input.mouse_move(10.0, 10.0).unwrap_err().contains("Emergency Kill-Switch"));
    assert!(input.keyboard_type("test").unwrap_err().contains("Emergency Kill-Switch"));
    input.reset_emergency_stop();
    assert!(!input.is_emergency_stopped());

    // 3. LangGraph-style state graph cyclic verification & plan approval
    let mut g = AgentWorkflowGraph { plan_mode: true, ..Default::default() };
    g.transition(GraphStage::Plan, "planning");
    g.transition(GraphStage::AwaitingPlanApproval, "plan ready");
    g.approve_plan();
    assert_eq!(g.stage, GraphStage::Implement);
    assert_eq!(g.on_verification_result(2), GraphStage::Repair);
    assert_eq!(g.on_verification_result(0), GraphStage::Done);

    // 4. Granular security policy rules
    let sec = SecurityAndHooksConfig::with_safe_defaults();
    assert_eq!(sec.evaluate_tool("run_command", "{\"command\":\"rm -rf /\"}"), PermissionDecision::Deny);
    assert_eq!(sec.evaluate_tool("run_command", "{\"command\":\"git push --force\"}"), PermissionDecision::Ask);
    assert_eq!(sec.evaluate_tool("run_command", "{\"command\":\"cargo test\"}"), PermissionDecision::Allow);
}

#[test]
fn mobile_bridge_parses_ios_simctl_android_adb_uiautomator_and_skill() {
    use colibri_ide_runtime::mobile::android::{parse_adb_devices_output, parse_uiautomator_xml};
    use colibri_ide_runtime::mobile::ios::parse_ios_simctl_json;
    use colibri_ide_runtime::mobile::MobilePlatform;
    use colibri_ide_runtime::terminal::enriched_path;

    // 1. iOS simctl JSON parser
    let simctl_json = r#"{
        "devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-18-2": [
                {"udid": "UDID-1", "name": "iPhone 16 Pro", "state": "Booted", "isAvailable": true},
                {"udid": "UDID-2", "name": "iPhone SE", "state": "Shutdown", "isAvailable": false}
            ]
        }
    }"#;
    let ios_devs = parse_ios_simctl_json(simctl_json).unwrap();
    assert_eq!(ios_devs.len(), 1);
    assert_eq!(ios_devs[0].platform, MobilePlatform::Ios);
    assert_eq!(ios_devs[0].name, "iPhone 16 Pro");
    assert!(ios_devs[0].is_booted());

    // 2. Android adb devices parser
    let adb_out = "List of devices attached\nemulator-5554\tdevice product:sdk_gphone64_arm64 model:Pixel_8_API_35 transport_id:1\n";
    let and_devs = parse_adb_devices_output(adb_out);
    assert_eq!(and_devs.len(), 1);
    assert_eq!(and_devs[0].id, "emulator-5554");
    assert_eq!(and_devs[0].name, "Pixel 8 API 35");
    assert!(and_devs[0].is_booted());

    // 3. Android uiautomator XML parser + exact tap center calculation
    let xml = r#"<hierarchy><node class="android.widget.Button" text="Sign In" resource-id="com.app:id/btn_login" clickable="true" bounds="[100,400][500,520]" /></hierarchy>"#;
    let nodes = parse_uiautomator_xml(xml);
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].role, "Button");
    assert_eq!(nodes[0].text, "Sign In");
    assert_eq!(nodes[0].resource_id, "btn_login");
    assert_eq!(nodes[0].center(), (300, 460));

    // 4. Android SDK in enriched_path when present on macOS
    if dirs::home_dir().is_some_and(|h| h.join("Library/Android/sdk/platform-tools").is_dir()) {
        assert!(enriched_path().contains("platform-tools"));
    }

    // 5. Built-in `/mobile-test` skill is registered and slash-expands cleanly
    let ws = temp_dir("mob-skill");
    let skills = discover_skills(&ws);
    let (expanded, activated) = expand_slash_skill("/mobile-test test login flow", &skills);
    assert_eq!(activated.as_deref(), Some("mobile-test"));
    assert!(expanded.contains("mobile_ui_tree"));
    let _ = std::fs::remove_dir_all(&ws);
}

