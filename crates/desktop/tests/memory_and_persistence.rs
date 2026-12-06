mod common;

use colibri_ide_agent::{
    AgentFleet, ToolExecutor, compact_api_messages, extract_fallback_tool_calls,
    parse_json_tolerant,
};
use colibri_ide_core::LogStore;
use colibri_ide_llm::ColibriClient;
use colibri_ide_memory::{MemoryHub, MemoryKind, PgVectorConfig};
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::discover_skills;
use colibri_ide_runtime::terminal::TerminalManager;
use common::{make_fleet, temp_dir};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

#[test]
fn workspace_and_model_switch_initialize_new_chats() {
    let ws1 = temp_dir("switch-ws1");
    let ws2 = temp_dir("switch-ws2");
    let (fleet, _, _, _) = make_fleet(&ws1);
    let chat1 = fleet.snapshot_chats()[0].id.clone();

    // Same workspace keeps current chat
    assert_eq!(fleet.switch_workspace(&chat1, ws1.clone(), "qwen4"), chat1);
    assert_eq!(fleet.snapshot_chats().len(), 1);

    // Switching to another workspace initializes a brand-new chat
    let chat2 = fleet.switch_workspace(&chat1, ws2.clone(), "qwen4");
    assert_ne!(chat2, chat1);
    assert_eq!(fleet.snapshot_chats().len(), 2);
    assert_eq!(fleet.get_chat(&chat2).unwrap().workspace, Some(ws2.clone()));
    assert_eq!(fleet.get_chat(&chat1).unwrap().workspace, Some(ws1.clone()));

    // Same model keeps current chat
    assert_eq!(fleet.switch_model(&chat2, "qwen4", Some(ws2.clone())), chat2);
    assert_eq!(fleet.snapshot_chats().len(), 2);

    // Switching to a different model initializes a brand-new chat
    let chat3 = fleet.switch_model(&chat2, "Qwen4-Next", Some(ws2.clone()));
    assert_ne!(chat3, chat2);
    assert_eq!(fleet.snapshot_chats().len(), 3);
    assert_eq!(fleet.get_chat(&chat3).unwrap().model_id, "Qwen4-Next");
    assert_eq!(fleet.get_chat(&chat2).unwrap().model_id, "qwen4");

    // A fresh chat with no model bound yet binds its first model in place
    let blank = fleet.create_chat(Some(ws1.clone()), "", None);
    let same = fleet.switch_model(&blank, "Qwen4-Init", Some(ws1.clone()));
    assert_eq!(same, blank);
    assert_eq!(fleet.get_chat(&blank).unwrap().model_id, "Qwen4-Init");

    let _ = std::fs::remove_dir_all(&ws1);
    let _ = std::fs::remove_dir_all(&ws2);
}


#[test]
fn hybrid_memory_repo_map_vector_search_and_episodic_persistence() {
    let ws = temp_dir("mem-ws");
    let data_dir = temp_dir("mem-data");
    std::fs::write(
        ws.join("auth.rs"),
        "pub struct AuthSession { pub token: String }\npub fn refresh_oauth_token(old: &str) -> String { format!(\"new:{old}\") }\n",
    )
    .unwrap();

    let hub = MemoryHub::new(data_dir.clone(), LogStore::new());
    let (files, chunks) = hub.reindex_workspace(&ws);
    assert!(files >= 1 && chunks >= 1);

    let map = hub.repo_map(&ws, 2000);
    assert!(map.contains("auth.rs") && map.contains("refresh_oauth_token"));

    let hits = hub.search_code(&ws, "refresh oauth token", 5);
    assert!(!hits.is_empty());
    assert_eq!(hits[0].rel_path, "auth.rs");

    hub.store_memory(
        &ws,
        MemoryKind::Decision,
        "Use embedded hybrid vector index",
        "Keep local-first BM25 + dense cosine search with optional PostgreSQL pgvector sync.",
        vec!["memory".into(), "vectors".into()],
        vec!["auth.rs".into()],
    )
    .unwrap();

    // Reload from disk in a brand-new MemoryHub instance
    let hub2 = MemoryHub::new(data_dir.clone(), LogStore::new());
    let mem_hits = hub2.search_memories(Some(&ws), "hybrid vector pgvector", 5);
    assert_eq!(mem_hits.len(), 1);
    assert_eq!(mem_hits[0].entry.title, "Use embedded hybrid vector index");

    let sql = PgVectorConfig::default().bootstrap_sql();
    assert!(sql.contains("CREATE EXTENSION IF NOT EXISTS vector") && sql.contains("hnsw"));

    let _ = std::fs::remove_dir_all(&ws);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn owner_personalization_auto_learning_markdown_mirror_and_recall() {
    use colibri_ide_memory::{detect_explicit_preference_signal, parse_distilled_memory};

    let data_dir = temp_dir("owner-mem");
    let hub = MemoryHub::new(data_dir.clone(), LogStore::new());

    // 1. Instant 0-token heuristic captures Russian/English explicit preferences & corrections
    let sig = detect_explicit_preference_signal("Всегда делай GUI на чистом Rust без WebView и без лишнего раздувания")
        .expect("should detect explicit owner preference");
    assert_eq!(sig.0, MemoryKind::Preference);
    let saved = hub.learn_owner_memory(sig.0, sig.1, sig.2, sig.3).unwrap();
    assert!(saved.is_some());

    // 2. Deduplication prevents storing duplicate copies of the same preference
    let dup = hub
        .learn_owner_memory(
            MemoryKind::Preference,
            "Pure Rust GUI no WebView",
            "Всегда делай GUI на чистом Rust без WebView и без лишнего раздувания",
            vec![],
        )
        .unwrap();
    assert!(dup.is_none());

    // 3. Background LLM distillation JSON parser extracts structured owner rules
    let distilled = parse_distilled_memory(
        r#"{"learned": true, "kind": "feedback", "title": "Skip Python agent frameworks", "rule": "Never pull Python CrewAI or LangGraph into the native Rust IDE; implement orchestration natively in Rust with SQLite.", "tags": ["rust", "sqlite"]}"#,
    )
    .expect("should parse distilled JSON");
    assert_eq!(distilled.0, MemoryKind::Feedback);
    hub.learn_owner_memory(distilled.0, distilled.1, distilled.2, distilled.3)
        .unwrap();

    // 4. Human-readable Claude-style Markdown folder & MEMORY.md index are created automatically
    let mem_dir = hub.owner_memory_dir();
    let index_md = std::fs::read_to_string(mem_dir.join("MEMORY.md")).unwrap();
    assert!(index_md.contains("Owner Memory Index (2 memories)"));
    assert!(index_md.contains("Skip Python agent frameworks"));

    // 5. Smart contextual recall pulls ONLY relevant owner preferences for a short prompt
    let recall = hub.build_relevant_owner_recall("добавь sql базу данных без python", 3);
    assert!(recall.contains("Skip Python agent frameworks"));

    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn sqlite_wal_fts5_blob_vectors_and_chat_persistence() {
    let ws = temp_dir("sqlite-ws");
    let data_dir = temp_dir("sqlite-data");
    let db_file = data_dir.join("colibri.db");

    // 1. MemoryHub opens real SQLite 3 file with FTS5 + binary vector BLOBs
    let hub = MemoryHub::new(data_dir.clone(), LogStore::new());
    let saved = hub
        .store_memory(
            &ws,
            MemoryKind::Architecture,
            "SQLite WAL + FTS5 Engine",
            "Persist chats and hybrid binary f32 vectors in a single local SQLite database.",
            vec!["sqlite".into(), "fts5".into(), "vectors".into()],
            vec!["crates/memory/src/sqlite.rs".into()],
        )
        .unwrap();

    // Verify genuine SQLite 3 file header on disk!
    let header = std::fs::read(&db_file).unwrap();
    assert!(header.starts_with(b"SQLite format 3\0"), "colibri.db must be a real SQLite 3 database");

    // 2. Reopen in a fresh MemoryHub and verify FTS5 + vector hybrid search & delete
    let hub2 = MemoryHub::new(data_dir.clone(), LogStore::new());
    let hits = hub2.search_memories(Some(&ws), "sqlite fts5 binary vectors", 5);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entry.id, saved.id);
    assert!(hub2.db_stats().1 >= 1 && hub2.db_stats().2 > 0);
    assert!(hub2.delete_memory(&saved.id).unwrap());
    assert!(hub2.list_memories(Some(&ws)).is_empty());

    // 3. Persist & restore chats directly in SQLite `colibri.db`
    let logs = LogStore::new();
    let mk_fleet = || {
        AgentFleet::new(
            None,
            "qwen4",
            ColibriClient::new(logs.clone()),
            logs.clone(),
            SystemMonitor::new(),
            ScreenManager::new(logs.clone()),
            TestingBrowser::new(logs.clone()),
            TerminalManager::new(ws.clone(), logs.clone()),
            Arc::new(Mutex::new(discover_skills(&ws))),
        )
    };
    let f1 = mk_fleet();
    f1.enable_persistence(db_file.clone());
    let c1 = f1.snapshot_chats()[0].id.clone();
    f1.rename_chat(&c1, "SQLite Persisted Chat".into(), true);
    let _c2 = f1.create_chat(Some(ws.clone()), "Qwen4-35B", Some("Second SQLite Chat".into()));

    let f2 = mk_fleet();
    let restored = f2.enable_persistence(db_file.clone());
    assert_eq!(restored, 2);
    let chats = f2.snapshot_chats();
    assert_eq!(chats[0].title, "SQLite Persisted Chat");
    assert_eq!(chats[1].title, "Second SQLite Chat");

    let _ = std::fs::remove_dir_all(&ws);
    let _ = std::fs::remove_dir_all(&data_dir);
}

#[test]
fn chat_persistence_rename_and_optional_initial_workspace() {
    let ws = temp_dir("persist-ws");
    let state_file = temp_dir("persist-state").join("chats.json");
    let logs = LogStore::new();
    let make_empty = || {
        AgentFleet::new(
            None,
            "qwen4",
            ColibriClient::new(logs.clone()),
            logs.clone(),
            SystemMonitor::new(),
            ScreenManager::new(logs.clone()),
            TestingBrowser::new(logs.clone()),
            TerminalManager::new(ws.clone(), logs.clone()),
            Arc::new(Mutex::new(discover_skills(&ws))),
        )
    };

    let fleet = make_empty();
    let c1 = fleet.snapshot_chats()[0].id.clone();
    assert!(fleet.get_chat(&c1).unwrap().workspace.is_none());
    assert_eq!(fleet.get_chat(&c1).unwrap().workspace_label(), "No workspace");

    fleet.enable_persistence(state_file.clone());
    // Binding workspace to empty initial chat updates it in place
    assert_eq!(fleet.switch_workspace(&c1, ws.clone(), "qwen4"), c1);
    assert_eq!(fleet.get_chat(&c1).unwrap().workspace, Some(ws.clone()));

    // User rename locks title so LLM auto-title will NOT overwrite it
    fleet.rename_chat(&c1, "My Custom Architecture Chat".into(), true);
    fleet.rename_chat(&c1, "LLM Overwrite Attempt".into(), false);
    assert_eq!(fleet.get_chat(&c1).unwrap().title, "My Custom Architecture Chat");

    // Restore into a brand-new fleet instance
    let restored_fleet = make_empty();
    let count = restored_fleet.enable_persistence(state_file.clone());
    assert_eq!(count, 1);
    let restored = restored_fleet.get_chat(&c1).unwrap();
    assert_eq!(restored.title, "My Custom Architecture Chat");
    assert!(restored.user_renamed);
    assert_eq!(restored.workspace, Some(ws.clone()));

    let _ = std::fs::remove_dir_all(&ws);
    let _ = std::fs::remove_dir_all(state_file.parent().unwrap());
}

#[tokio::test]
async fn checkpoints_multi_edit_context_compaction_and_json_repair() {
    let ws = temp_dir("cp-ws");
    let file = ws.join("lib.rs");
    std::fs::write(&file, "fn alpha() -> i32 { 1 }\nfn beta() -> i32 { 2 }\n").unwrap();

    let (fleet, browser, terminal, skills) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let exec = ToolExecutor::new(
        ws.clone(),
        LogStore::new(),
        ScreenManager::new(LogStore::new()),
        browser,
        terminal,
        skills,
        Arc::new(AsyncMutex::new(())),
    )
    .with_chat_id(cid.clone())
    .with_services(
        fleet.memory().clone(),
        fleet.audio().clone(),
        fleet.input().clone(),
        fleet.mobile().clone(),
        fleet.processes().clone(),
        fleet.checkpoints().clone(),
    );

    let out = exec
        .execute(
            "multi_edit",
            &json!({
                "path": "lib.rs",
                "edits": [
                    { "target": "1", "replacement": "10" },
                    { "target": "2", "replacement": "20" }
                ]
            })
            .to_string(),
        )
        .await;
    assert!(out.ok, "multi_edit failed: {}", out.output);
    assert!(std::fs::read_to_string(&file).unwrap().contains("10"));

    // Rewind checkpoint restores original file contents cleanly
    let cps = fleet.list_chat_checkpoints(&cid);
    assert_eq!(cps.len(), 1);
    assert_eq!(fleet.rewind_chat_checkpoint(&cid, &cps[0].id).unwrap(), 1);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "fn alpha() -> i32 { 1 }\nfn beta() -> i32 { 2 }\n"
    );

    // Context compaction keeps system prompt byte-identical at index 0
    let mut msgs = vec![json!({"role": "system", "content": "STABLE_SYS"})];
    for i in 0..14 {
        msgs.push(json!({"role": "user", "content": format!("Step {i}: {}", "x".repeat(400))}));
    }
    let (compacted, dropped) = compact_api_messages(&msgs, 900, 4);
    assert!(dropped > 0);
    assert_eq!(compacted[0]["content"].as_str(), Some("STABLE_SYS"));

    // Tolerant JSON repair + inline `<tool_call>` fallback recovery
    let repaired = parse_json_tolerant("```json\n{\"path\": \"lib.rs\",}\n```").unwrap();
    assert_eq!(repaired["path"].as_str(), Some("lib.rs"));
    let tcs = extract_fallback_tool_calls("Let me inspect:\n<tool_call>{\"name\":\"repo_map\",\"arguments\":{\"max_chars\":1000}}</tool_call>");
    assert_eq!(tcs.len(), 1);
    assert_eq!(tcs[0].name, "repo_map");

    let _ = std::fs::remove_dir_all(&ws);
}

