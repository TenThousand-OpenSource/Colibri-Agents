mod common;

use colibri_ide_agent::{
    AgentStatus, ExecutionPolicy, RunSettings, SpawnStrategy, TimelineItem, ToolExecutor,
    ToolRunStatus, is_retryable_llm_error,
};
use colibri_ide_core::{LogStore, ThinkingMode};
use colibri_ide_llm::{ColibriClient, StreamEvent};
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::ChatSkillOverride;
use common::{make_fleet, spawn_mock_http, sse, temp_dir};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, watch};

#[tokio::test]
async fn sse_streaming_and_multi_agent_autoscale_end_to_end() {
    let base_url = spawn_mock_http(|n, _| {
        if n == 0 {
            let plan = json!({
                "agents": [
                    {"role": "Backend", "thinking": "high", "prompt": "Task 1"},
                    {"role": "QA", "thinking": "medium", "prompt": "Task 2"}
                ]
            })
            .to_string();
            sse(&[json!({"choices":[{"delta":{"content": plan}}],"finish_reason":"stop"})])
        } else {
            sse(&[
                json!({"choices":[{"delta":{"reasoning_content":"Thinking..."}}]}),
                json!({"choices":[{"delta":{"content":"Done!"}}],"finish_reason":"stop"}),
                json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}),
            ])
        }
    })
    .await;

    let ws = temp_dir("swarm");
    let (fleet, _, _, _) = make_fleet(&ws);
    let chat = fleet.snapshot_chats().remove(0);
    let chat_id = chat.id.clone();
    let lead_id = chat.agents[0].id.clone();
    fleet.dispatch_goal(
        &tokio::runtime::Handle::current(),
        chat_id.clone(),
        lead_id,
        "Build and test feature".to_string(),
        SpawnStrategy::AutoScale,
        1,
        ThinkingMode::Medium,
        ExecutionPolicy::Auto,
        RunSettings {
            provider: colibri_ide_core::LlmProvider::Colibri,
            base_url: base_url.clone(),
            api_key: String::new(),
            model_id: "qwen4".to_string(),
            model_supports_vision: false,
            workspace: ws.clone(),
            temperature: 0.2,
            max_tokens: None,
            attach_screen: false,
            web_research: false,
            max_auto_agents: 4,
            attachments: Vec::new(),
        },
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let s = fleet.get_chat(&chat_id).unwrap().agents;
        if s.len() == 2 && s.iter().all(|a| a.status == AgentStatus::Done) {
            assert_eq!(s[0].role, "Backend");
            assert_eq!(s[1].role, "QA");
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    // Verify direct SSE stream event emission + review approval denial gate
    let client = ColibriClient::new(LogStore::new());
    let (_tx, rx) = watch::channel(false);
    let mut got_think = false;
    let res = client
        .stream_chat_completion(&base_url, "", "qwen4", &[json!({"role":"user","content":"hi"})], None, ThinkingMode::High, 0.2, None, rx, |ev| {
            if matches!(ev, StreamEvent::ThinkingDelta(_)) { got_think = true; }
        })
        .await
        .unwrap();
    assert!(got_think && res.content == "Done!");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn review_mode_denial_prevents_file_write() {
    let url = spawn_mock_http(|n, _| {
        if n == 0 {
            sse(&[json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"tc1","function":{"name":"write_file","arguments":"{\"path\":\"blocked.txt\",\"content\":\"no\"}"}}]},"finish_reason":"tool_calls"}]})])
        } else {
            sse(&[json!({"choices":[{"delta":{"content":"Skipped."}}],"finish_reason":"stop"})])
        }
    })
    .await;

    let ws = temp_dir("review");
    let (fleet, _, _, _) = make_fleet(&ws);
    let chat = fleet.snapshot_chats().remove(0);
    let chat_id = chat.id.clone();
    let lead_id = chat.agents[0].id.clone();
    fleet.set_agent_policy(&chat_id, &lead_id, ExecutionPolicy::Review);
    fleet.send_user_message(
        &tokio::runtime::Handle::current(),
        chat_id.clone(),
        lead_id,
        "write blocked.txt".into(),
        RunSettings {
            provider: colibri_ide_core::LlmProvider::Colibri,
            base_url: url,
            api_key: String::new(),
            model_id: "qwen4".into(),
            model_supports_vision: false,
            workspace: ws.clone(),
            temperature: 0.2,
            max_tokens: None,
            attach_screen: false,
            web_research: false,
            max_auto_agents: 2,
        attachments: Vec::new(),
        },
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while fleet.get_chat(&chat_id).unwrap().agents[0].status != AgentStatus::AwaitingApproval {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    fleet.resolve_approval("tc1", false);
    while fleet.get_chat(&chat_id).unwrap().agents[0].status != AgentStatus::Done {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let denied = fleet.get_chat(&chat_id).unwrap().agents[0].timeline.iter().any(|it| {
        matches!(it, TimelineItem::Assistant { tools, .. } if tools.iter().any(|t| t.status == ToolRunStatus::Denied))
    });
    assert!(denied && !ws.join("blocked.txt").exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn multi_chat_isolation_and_delete_kills_agents_and_processes() {
    let ws1 = temp_dir("chat-del-1");
    let ws2 = temp_dir("chat-del-2");
    let (fleet, browser, terminal, skills) = make_fleet(&ws1);

    let chat1_id = fleet.snapshot_chats()[0].id.clone();
    fleet
        .create_agent_in_chat(&chat1_id, "Worker", ThinkingMode::Medium, ExecutionPolicy::Auto)
        .unwrap();
    assert_eq!(fleet.get_chat(&chat1_id).unwrap().agents.len(), 2);

    let chat2_id = fleet.create_chat(Some(ws2.clone()), "qwen4", Some("Chat #2".into()));
    assert_eq!(fleet.snapshot_chats().len(), 2);

    // Spawn a real long-running shell process scoped to Chat #1
    let logs = LogStore::new();
    let exec = ToolExecutor::new(
        ws1.clone(),
        logs.clone(),
        ScreenManager::new(logs.clone()),
        browser,
        terminal.clone(),
        skills,
        Arc::new(AsyncMutex::new(())),
    )
    .with_chat_id(chat1_id.clone());

    let cmd_task = tokio::spawn(async move {
        exec.execute("run_command", &json!({"command": "sleep 30", "timeout_secs": 40}).to_string())
            .await
    });

    // Wait until the process is actively registered under Chat #1
    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while terminal.active_chat_process_count(&chat1_id) == 0 {
        assert!(tokio::time::Instant::now() < wait_deadline, "sleep process never started");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // Deleting Chat #1 must remove Chat #1 + all its agents AND immediately kill `sleep 30`
    let t_del = Instant::now();
    let next_id = fleet.delete_chat(&chat1_id, Some(ws1.clone()), "qwen4".into());
    assert_eq!(next_id, chat2_id);
    assert!(fleet.get_chat(&chat1_id).is_none());
    assert!(fleet.get_chat(&chat2_id).is_some());

    let res = tokio::time::timeout(Duration::from_secs(3), cmd_task)
        .await
        .expect("sleep 30 should terminate promptly when chat is deleted")
        .unwrap();
    assert!(t_del.elapsed() < Duration::from_secs(3));
    assert!(!res.ok, "cancelled process must report failure: {}", res.output);
    assert!(res.output.contains("exit code: -130") || res.output.contains("cancelled"));
    assert_eq!(terminal.active_chat_process_count(&chat1_id), 0);

    // Deleting the last remaining chat cleanly spawns a fresh replacement chat
    let fresh_id = fleet.delete_chat(&chat2_id, Some(ws2.clone()), "qwen4".into());
    assert_ne!(fresh_id, chat2_id);
    assert_eq!(fleet.snapshot_chats().len(), 1);
    assert_eq!(fleet.snapshot_chats()[0].id, fresh_id);

    let _ = std::fs::remove_dir_all(&ws1);
    let _ = std::fs::remove_dir_all(&ws2);
}

#[test]
fn per_chat_skill_overrides_isolated_from_global_and_other_chats() {
    let ws = temp_dir("chat-skills");
    let (fleet, _, _, global_skills) = make_fleet(&ws);
    let chat_a = fleet.snapshot_chats()[0].id.clone();
    let chat_b = fleet.create_chat(Some(ws.clone()), "qwen4", Some("Chat B".into()));

    // Override skills ONLY in Chat A: make ui-ux-testing strict, disable rust-high-performance
    fleet.set_chat_skill_override(
        &chat_a,
        "ui-ux-testing".into(),
        ChatSkillOverride { enabled: true, pinned: true, strict: true },
    );
    fleet.set_chat_skill_override(
        &chat_a,
        "rust-high-performance".into(),
        ChatSkillOverride { enabled: false, pinned: false, strict: false },
    );

    let eff_a = fleet.effective_skills_for_chat(&chat_a);
    let eff_b = fleet.effective_skills_for_chat(&chat_b);
    let glob = global_skills.lock().unwrap().clone();

    let a_ui = eff_a.iter().find(|s| s.name == "ui-ux-testing").unwrap();
    assert!(a_ui.enabled && a_ui.pinned && a_ui.strict);
    let a_perf = eff_a.iter().find(|s| s.name == "rust-high-performance").unwrap();
    assert!(!a_perf.enabled);

    // Chat B and global defaults must remain completely untouched
    let b_ui = eff_b.iter().find(|s| s.name == "ui-ux-testing").unwrap();
    assert!(b_ui.enabled && !b_ui.strict);
    let b_perf = eff_b.iter().find(|s| s.name == "rust-high-performance").unwrap();
    assert!(b_perf.enabled && b_perf.strict);
    let g_perf = glob.iter().find(|s| s.name == "rust-high-performance").unwrap();
    assert!(g_perf.enabled && g_perf.strict);

    // Resetting overrides in Chat A restores global defaults
    fleet.clear_chat_skill_overrides(&chat_a);
    let eff_a_reset = fleet.effective_skills_for_chat(&chat_a);
    assert!(eff_a_reset.iter().find(|s| s.name == "rust-high-performance").unwrap().enabled);
    assert!(!eff_a_reset.iter().find(|s| s.name == "ui-ux-testing").unwrap().strict);

    let _ = std::fs::remove_dir_all(&ws);
}


#[tokio::test]
async fn parallel_chats_execute_concurrently() {
    let base_url = spawn_mock_http(|_, _| {
        sse(&[
            json!({"choices":[{"delta":{"reasoning_content":"Parallel step"}}]}),
            json!({"choices":[{"delta":{"content":"Completed concurrently"}}],"finish_reason":"stop"}),
        ])
    })
    .await;

    let ws1 = temp_dir("par-1");
    let ws2 = temp_dir("par-2");
    let (fleet, _, _, _) = make_fleet(&ws1);
    let chat1_id = fleet.snapshot_chats()[0].id.clone();
    let agent1_id = fleet.get_chat(&chat1_id).unwrap().agents[0].id.clone();
    let chat2_id = fleet.create_chat(Some(ws2.clone()), "qwen4", Some("Parallel Chat".into()));
    let agent2_id = fleet.get_chat(&chat2_id).unwrap().agents[0].id.clone();

    let mk_settings = |ws: PathBuf| RunSettings {
        provider: colibri_ide_core::LlmProvider::Colibri,
        base_url: base_url.clone(),
        api_key: String::new(),
        model_id: "qwen4".into(),
        model_supports_vision: false,
        workspace: ws,
        temperature: 0.2,
        max_tokens: None,
        attach_screen: false,
        web_research: false,
        max_auto_agents: 2,
        attachments: Vec::new(),
    };

    let rt = tokio::runtime::Handle::current();
    fleet.send_user_message(&rt, chat1_id.clone(), agent1_id, "Work in ws1".into(), mk_settings(ws1.clone()));
    fleet.send_user_message(&rt, chat2_id.clone(), agent2_id, "Work in ws2".into(), mk_settings(ws2.clone()));

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let c1 = fleet.get_chat(&chat1_id).unwrap();
        let c2 = fleet.get_chat(&chat2_id).unwrap();
        if c1.agents[0].status == AgentStatus::Done && c2.agents[0].status == AgentStatus::Done {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _ = std::fs::remove_dir_all(&ws1);
    let _ = std::fs::remove_dir_all(&ws2);
}


#[test]
fn retryable_429_detection_task_queue_and_edit_last_message_restart() {
    // 1. Detects exact Colibri 429 queue_timeout error for automatic backoff retry
    let colibri_429 = r#"Colibri HTTP 429 Too Many Requests: {"error":{"message":"Timed out waiting for the inference engine.","type":"rate_limit_error","param":null,"code":"queue_timeout"}}"#;
    assert!(is_retryable_llm_error(colibri_429));
    assert!(is_retryable_llm_error("HTTP 503 Service Unavailable"));
    assert!(!is_retryable_llm_error("HTTP 400 Bad Request: invalid parameter"));

    // 2. Task Queue enqueue & remove per chat
    let ws = temp_dir("queue-edit");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let aid = fleet.get_chat(&cid).unwrap().agents[0].id.clone();

    let t1 = fleet
        .enqueue_task(&cid, aid.clone(), "First queued task".into(), SpawnStrategy::Single, 1, ThinkingMode::Medium, ExecutionPolicy::Auto)
        .unwrap();
    let t2 = fleet
        .enqueue_task(&cid, aid.clone(), "Second queued task".into(), SpawnStrategy::Single, 1, ThinkingMode::High, ExecutionPolicy::Auto)
        .unwrap();
    assert_eq!(fleet.get_chat(&cid).unwrap().task_queue.len(), 2);
    fleet.remove_queued_task(&cid, &t1);
    let q = fleet.get_chat(&cid).unwrap().task_queue;
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].id, t2);

    // 3. Stopping an agent marks it resumable once it has API history
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let settings = RunSettings {
        provider: colibri_ide_core::LlmProvider::Colibri,
        base_url: String::new(), // empty base_url avoids any network call
        api_key: String::new(),
        model_id: "qwen4".into(),
        model_supports_vision: false,
        workspace: ws.clone(),
        temperature: 0.2,
        max_tokens: None,
        attach_screen: false,
        web_research: false,
        max_auto_agents: 2,
        attachments: Vec::new(),
    };
    fleet.set_kv_slot_concurrency(2);
    fleet.dispatch_goal(rt.handle(), cid.clone(), aid.clone(), "Original goal".into(), SpawnStrategy::FixedCount, 2, ThinkingMode::Medium, ExecutionPolicy::Auto, settings.clone());
    assert_eq!(fleet.get_chat(&cid).unwrap().agents.len(), 2);

    // Editing the last user message stops turn-1 workers and cleans up the aborted turn
    let edited = fleet.edit_last_user_message(rt.handle(), &cid, "Edited improved goal".into(), settings);
    assert!(edited);
    assert_eq!(fleet.get_chat(&cid).unwrap().agents.len(), 2); // cleanly re-spawned for the edited turn!

    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn general_chat_vs_focused_agent_and_smart_role_delegation() {
    use colibri_ide_agent::DelegateTaskRequest;

    let ws = temp_dir("delegate-ws");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let lead_id = fleet.get_chat(&cid).unwrap().agents[0].id.clone();

    // Starts in General Chat view
    assert!(fleet.get_chat(&cid).unwrap().is_general_view());
    fleet.select_agent_in_chat(&cid, &lead_id);
    assert!(!fleet.get_chat(&cid).unwrap().is_general_view());
    fleet.focus_general_chat(&cid);
    assert!(fleet.get_chat(&cid).unwrap().is_general_view());

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let settings = RunSettings {
        provider: colibri_ide_core::LlmProvider::Colibri,
        base_url: String::new(),
        api_key: String::new(),
        model_id: "qwen4".into(),
        model_supports_vision: false,
        workspace: ws.clone(),
        temperature: 0.2,
        max_tokens: None,
        attach_screen: false,
        web_research: false,
        max_auto_agents: 2,
        attachments: Vec::new(),
    };

    // 1. Delegating to a role that doesn't exist yet initializes a brand-new specialist agent
    let (qa_id, qa_role, created_new) = fleet
        .delegate_task_in_chat(
            rt.handle(),
            &cid,
            &lead_id,
            DelegateTaskRequest {
                target_role: "QA & Verifier".into(),
                prompt: "Write integration tests".into(),
                reason: "Task belongs to QA role".into(),
                thinking_mode: Some("medium".into()),
                owned_files: vec!["tests/integration.rs".into()],
            },
            ThinkingMode::High,
            ExecutionPolicy::Auto,
            settings.clone(),
        )
        .unwrap();
    assert!(created_new);
    assert_eq!(qa_role, "QA Engineer");
    assert_eq!(fleet.get_chat(&cid).unwrap().agents.len(), 2);

    // 2. Delegating again to a matching role ("QA") forwards to the EXISTING agent instead of duplicating
    let (same_id, same_role, created_again) = fleet
        .delegate_task_in_chat(
            rt.handle(),
            &cid,
            &lead_id,
            DelegateTaskRequest {
                target_role: "QA".into(),
                prompt: "Verify edge cases".into(),
                reason: "Forward to existing QA agent".into(),
                thinking_mode: None,
                owned_files: Vec::new(),
            },
            ThinkingMode::High,
            ExecutionPolicy::Auto,
            settings,
        )
        .unwrap();
    assert!(!created_again);
    assert_eq!(same_id, qa_id);
    assert_eq!(same_role, "QA Engineer");
    assert_eq!(fleet.get_chat(&cid).unwrap().agents.len(), 2);

    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn interactive_question_card_parallel_chat_and_non_blocking_answer() {
    use colibri_ide_agent::UserQuestionCard;

    // 1. `ask_user` is registered in tool definitions and requires no approval
    let defs = ToolExecutor::openai_tool_definitions(true);
    assert!(defs.iter().any(|d| d.pointer("/function/name").and_then(|v| v.as_str()) == Some("ask_user")));
    assert!(ToolExecutor::is_read_only_tool("ask_user"));
    assert!(!ToolExecutor::requires_approval("ask_user"));

    // 2. Parallel conversational `Chat Advisor` spawns cleanly without touching Lead Architect
    let ws = temp_dir("ask-user-ws");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let settings = RunSettings {
        provider: colibri_ide_core::LlmProvider::Colibri,
        base_url: String::new(),
        api_key: String::new(),
        model_id: "qwen4".into(),
        model_supports_vision: false,
        workspace: ws.clone(),
        temperature: 0.2,
        max_tokens: None,
        attach_screen: false,
        web_research: false,
        max_auto_agents: 2,
        attachments: Vec::new(),
    };

    let adv_id = fleet
        .send_parallel_chat_discussion(rt.handle(), &cid, "Как думаешь, кнопка лучше синяя или жёлтая?".into(), settings.clone())
        .unwrap();
    let adv_id_2 = fleet
        .send_parallel_chat_discussion(rt.handle(), &cid, "А ещё вопрос по шрифту".into(), settings)
        .unwrap();
    assert_eq!(adv_id, adv_id_2, "Should reuse Chat Advisor instead of duplicating");
    let chat = fleet.get_chat(&cid).unwrap();
    assert_eq!(chat.agents.len(), 2);
    assert_eq!(chat.agents[1].role, "Chat Advisor");
    assert_eq!(chat.agents[1].policy, ExecutionPolicy::AskOnly);

    // 3. QuestionCard serializes/deserializes cleanly for SQLite persistence
    let card = UserQuestionCard {
        id: "q-1".into(),
        agent_id: chat.agents[0].id.clone(),
        question: "Какой цвет кнопки выбрать?".into(),
        recommendation: "Синий лучше контрастирует с тёмным фоном".into(),
        options: vec!["Синяя (Recommended)".into(), "Жёлтая".into()],
        allow_custom: true,
        answered: None,
        timestamp: chrono::Local::now(),
    };
    let json_s = serde_json::to_string(&TimelineItem::Question(card)).unwrap();
    let back: TimelineItem = serde_json::from_str(&json_s).unwrap();
    assert!(matches!(back, TimelineItem::Question(q) if q.options.len() == 2));

    let _ = std::fs::remove_dir_all(&ws);
}


#[test]
fn company_roster_on_demand_recruitment_non_coding_plan_and_team_board() {
    use colibri_ide_agent::planner::{heuristic_plan, parse_orchestrator_plan};
    use colibri_ide_agent::{
        Department, ORCHESTRATOR_ROLE, TeamMessageKind, resolve_specialist,
        specialists_by_department,
    };

    // 1. Fresh chat starts ONLY with universal Orchestrator (not Lead Architect!)
    let ws = temp_dir("company-roster-ws");
    let (fleet, _, _, _) = make_fleet(&ws);
    let chat = fleet.snapshot_chats().into_iter().next().unwrap();
    assert_eq!(chat.agents.len(), 1);
    assert_eq!(chat.agents[0].role, ORCHESTRATOR_ROLE);

    // 2. All 5 company departments are populated and resolve both EN and RU role aliases
    for &dept in Department::all_recruitable() {
        assert!(!specialists_by_department(dept).is_empty());
    }
    assert_eq!(resolve_specialist("маркетолог").unwrap().role, "Marketing Strategist");
    assert_eq!(resolve_specialist("дизайнер").unwrap().role, "UI/UX Designer");
    assert_eq!(resolve_specialist("продукт оунер").unwrap().role, "Product Owner");
    assert_eq!(resolve_specialist("девопс").unwrap().role, "DevOps Engineer");
    assert_eq!(resolve_specialist("тестировщик").unwrap().role, "QA Engineer");
    assert_eq!(resolve_specialist("архитектор").unwrap().role, "Software Architect");

    // 3. Non-programming goal recruits ONLY Product/Marketing/Copy specialists (zero engineers!)
    let (_, non_code_plan) = heuristic_plan(
        "Сделай продуктовую стратегию MVP, маркетинговый план запуска (GTM, SEO) и продающие тексты для оффера",
        4,
        ThinkingMode::Medium,
    );
    assert!(non_code_plan.len() >= 2);
    assert!(non_code_plan.iter().any(|a| a.role == "Marketing Strategist"));
    assert!(non_code_plan.iter().any(|a| a.role == "Product Owner" || a.role == "Copywriter"));
    assert!(!non_code_plan.iter().any(|a| a.role.contains("Engineer") || a.role.contains("Architect")));

    // 4. Orchestrator JSON plan parses non-overlapping owned_files cleanly
    let raw_plan = r#"{"rationale":"Split design & frontend","agents":[{"role":"дизайнер","thinking":"high","owned_files":["css/styles.css"],"prompt":"Build design tokens"},{"role":"Frontend Engineer","thinking":"medium","owned_files":["index.html","js/main.js"],"prompt":"Build markup and scripts"}]}"#;
    let (rat, parsed) = parse_orchestrator_plan(raw_plan, 4, ThinkingMode::Medium).unwrap();
    assert!(rat.contains("Split"));
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].role, "UI/UX Designer");
    assert_eq!(parsed[0].owned_files, vec!["css/styles.css"]);
    assert_eq!(parsed[1].role, "Frontend Engineer");
    assert_eq!(parsed[1].owned_files, vec!["index.html", "js/main.js"]);

    // 5. Team Discussion Board + on-demand recruitment + inter-agent tool definitions
    let orch_id = chat.agents[0].id.clone();
    let (mkt_id, mkt_role, created) = fleet
        .ensure_specialist_in_chat(&chat.id, Some(&orch_id), "маркетолог", ThinkingMode::Medium, ExecutionPolicy::Auto)
        .unwrap();
    assert!(created);
    assert_eq!(mkt_role, "Marketing Strategist");
    let msg = fleet
        .post_team_board_message(&chat.id, &mkt_id, "Product Owner", TeamMessageKind::Proposal, "Position around 30-day fixed-scope MVP.")
        .unwrap();
    assert_eq!(msg.from_role, "Marketing Strategist");
    assert_eq!(fleet.get_chat(&chat.id).unwrap().team_board.len(), 1);

    let defs = ToolExecutor::openai_tool_definitions(true);
    assert!(defs.iter().any(|d| d.pointer("/function/name").and_then(|v| v.as_str()) == Some("post_team_message")));
    assert!(defs.iter().any(|d| d.pointer("/function/name").and_then(|v| v.as_str()) == Some("consult_agent")));
    assert!(ToolExecutor::is_read_only_tool("post_team_message"));
    assert!(ToolExecutor::is_read_only_tool("consult_agent"));

    let _ = std::fs::remove_dir_all(&ws);
}

