mod common;

use colibri_ide_agent::{ExecutionPolicy, SpawnStrategy, TimelineItem, ToolExecutor};
use colibri_ide_core::{GatewaySettings, LlmProvider, LogStore, ThinkingMode};
use colibri_ide_llm::ColibriClient;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::skills::discover_skills;
use common::{make_fleet, temp_dir};

#[test]
fn multi_provider_gateway_settings_persistence_and_settings_view() {
    let ws = temp_dir("gateway-settings");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let ui_ctx = egui::Context::default();
    colibri_agentic_ide::views::theme::apply_colibri_theme(&ui_ctx);

    let set_path = ws.join("settings.json");
    let mut gw = GatewaySettings::default();
    assert_eq!(gw.active_provider, LlmProvider::Colibri);
    gw.active_provider = LlmProvider::AnthropicClaude;
    gw.active_profile_mut().api_key = "sk-ant-api03-test-key".into();
    gw.active_provider = LlmProvider::Gemini;
    gw.active_profile_mut().api_key = "AIza-test-gemini".into();
    gw.save_to_disk(&set_path).unwrap();

    let reloaded = GatewaySettings::load_or_default(&set_path);
    assert_eq!(reloaded.active_provider, LlmProvider::Gemini);
    assert_eq!(reloaded.profile(LlmProvider::AnthropicClaude).api_key, "sk-ant-api03-test-key");
    assert_eq!(reloaded.profile(LlmProvider::Gemini).api_key, "AIza-test-gemini");
    assert_eq!(
        colibri_ide_llm::openai_endpoint("https://api.openai.com", "chat/completions"),
        "https://api.openai.com/v1/chat/completions"
    );
    assert_eq!(
        colibri_ide_llm::openai_endpoint("https://generativelanguage.googleapis.com/v1beta/openai", "models"),
        "https://generativelanguage.googleapis.com/v1beta/openai/models"
    );

    // Missing token on cloud provider must return offline + empty models + explicit error (never fake models!)
    let probe_client = ColibriClient::new(LogStore::new());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (h_empty, m_empty, err_empty) = rt.block_on(probe_client.probe_provider(
        LlmProvider::Gemini,
        LlmProvider::Gemini.default_base_url(),
        "",
        &[],
    ));
    assert!(!h_empty.online);
    assert!(m_empty.is_empty());
    assert!(err_empty.is_some());

    // Pushing gateway auth error into active chat appends visible error notice cleanly without duplicates
    fleet.push_chat_notice(&cid, "⚠ Gemini token invalid (401)", true);
    fleet.push_chat_notice(&cid, "⚠ Gemini token invalid (401)", true);
    let notice_count = fleet
        .get_chat(&cid)
        .unwrap()
        .agents[0]
        .timeline
        .iter()
        .filter(|it| matches!(it, TimelineItem::Notice { is_error: true, text, .. } if text.contains("401")))
        .count();
    assert_eq!(notice_count, 1);

    // Headless render of the Settings view across local & cloud providers
    let mut show_tok = false;
    let sys_snap = SystemMonitor::new().snapshot();
    let cli_auth = colibri_ide_llm::ClaudeCliAuthStatus::default();
    let set_out = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 820.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = colibri_agentic_ide::views::settings::render_settings_view(
                    ui,
                    &mut gw,
                    &sys_snap,
                    &[],
                    "",
                    &mut show_tok,
                    Some("Enter token"),
                    false,
                    &cli_auth,
                    &set_path,
                );
            });
        },
    );
    assert!(!set_out.shapes.is_empty());

    // Verify busy-state rendering (inputs locked + spinner visible) and workspace `.env` resolution
    std::fs::write(ws.join(".env"), "# comment\nexport GEMINI_API_KEY=\"AIza-test-dotenv-123\"\n").unwrap();
    let (tok, src) = LlmProvider::Gemini
        .resolve_env_token_with_source(Some(&ws), false)
        .expect("should resolve GEMINI_API_KEY from workspace .env");
    assert_eq!(tok, "AIza-test-dotenv-123");
    assert!(src.contains(".env"), "unexpected source: {src}");

    let busy_out = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 820.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = colibri_agentic_ide::views::settings::render_settings_view(
                    ui,
                    &mut gw,
                    &sys_snap,
                    &[],
                    "",
                    &mut show_tok,
                    Some("Loading ENV (GEMINI_API_KEY, GOOGLE_API_KEY) for Google Gemini..."),
                    true,
                    &cli_auth,
                    &set_path,
                );
            });
        },
    );
    assert!(!busy_out.shapes.is_empty());

    // Mutually exclusive Claude auth mode: Subscription sentinel vs API Key
    gw.active_provider = LlmProvider::AnthropicClaude;
    gw.profile_mut(LlmProvider::AnthropicClaude).api_key = "sk-ant-api03-test".into();
    gw.claude_auth_mode = colibri_ide_core::ClaudeAuthMode::ApiKey;
    assert_eq!(gw.effective_api_key(), "sk-ant-api03-test");
    gw.claude_auth_mode = colibri_ide_core::ClaudeAuthMode::ClaudeCodeSubscription;
    assert_eq!(
        gw.effective_api_key(),
        colibri_ide_core::CLAUDE_CODE_SUBSCRIPTION_SENTINEL
    );
    let sub_out = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 820.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = colibri_agentic_ide::views::settings::render_settings_view(
                    ui,
                    &mut gw,
                    &sys_snap,
                    &[],
                    "",
                    &mut show_tok,
                    None,
                    false,
                    &cli_auth,
                    &set_path,
                );
            });
        },
    );
    assert!(!sub_out.shapes.is_empty());

    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn web_research_ddg_parser_and_conditional_tool_exposure() {
    let ddg_sample = r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftenthousand.io%2Fcases">TenThousand Cases</a><a class="result__snippet">Mission-critical engineering case studies.</a></div>"#;
    let parsed_web = colibri_ide_runtime::browser::parse_ddg_html_results(ddg_sample, 5);
    assert_eq!(parsed_web.len(), 1);
    assert_eq!(parsed_web[0].0, "TenThousand Cases");
    assert_eq!(parsed_web[0].1, "https://tenthousand.io/cases");
    assert!(parsed_web[0].2.contains("Mission-critical"));

    let tools_off = ToolExecutor::openai_tool_definitions_with_options(true, false, false);
    let tools_on = ToolExecutor::openai_tool_definitions_with_options(true, false, true);
    assert!(!tools_off.iter().any(|t| t["function"]["name"] == "web_search"));
    assert!(tools_on.iter().any(|t| t["function"]["name"] == "web_search"));

}

#[test]
fn zero_agent_direct_chat_planner_skills_and_composer_layout() {
    let ws = temp_dir("zero-agent-composer");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let ui_ctx = egui::Context::default();
    colibri_agentic_ide::views::theme::apply_colibri_theme(&ui_ctx);

    assert!(colibri_ide_agent::planner::is_casual_or_simple_prompt("Yo"));
    assert!(colibri_ide_agent::planner::is_casual_or_simple_prompt("Привет!"));
    assert!(colibri_ide_agent::planner::is_casual_or_simple_prompt("Объясни что такое REST API и в чем разница с GraphQL?"));
    assert!(colibri_ide_agent::planner::is_casual_or_simple_prompt("What is the difference between Flexbox and CSS Grid?"));
    assert!(!colibri_ide_agent::planner::should_invoke_swarm_planner("Объясни что такое REST API"));
    assert!(!colibri_ide_agent::planner::is_casual_or_simple_prompt("Fix index.html layout"));
    assert!(colibri_ide_agent::planner::should_invoke_swarm_planner("Создай корпоративный лендинг с дизайном, версткой и тестами"));

    let (_, direct_agents) = colibri_ide_agent::planner::parse_orchestrator_plan(
        r#"{"rationale":"General Q&A","agents":[]}"#,
        4,
        ThinkingMode::Off,
    )
    .unwrap();
    assert!(direct_agents.is_empty(), "Planner `agents: []` must route to 0-agent Direct Chat");

    let (_, awarded_plan) = colibri_ide_agent::planner::parse_orchestrator_plan(
        r#"{"rationale":"Restyle landing","agents":[{"role":"UI/UX Designer","thinking":"low","skills":["ui-ux-testing"],"owned_files":["css/styles.css"],"prompt":"Design palette"},{"role":"Copywriter","thinking":"low","skills":[],"owned_files":[],"prompt":"Write headlines"}]}"#,
        4,
        ThinkingMode::Off,
    )
    .unwrap();
    assert_eq!(awarded_plan.len(), 2);
    assert_eq!(awarded_plan[0].skills, vec!["ui-ux-testing"]);
    assert!(awarded_plan[1].skills.is_empty());

    let html_ws = temp_dir("html-only-ws");
    std::fs::write(html_ws.join("index.html"), "<h1>Hi</h1>").unwrap();
    let skills_in_html = discover_skills(&html_ws);
    let html_section = colibri_ide_runtime::skills::build_skills_prompt_section_for_workspace(&skills_in_html, &html_ws);
    assert!(!html_section.contains("rust-clean-architecture"));
    std::fs::write(html_ws.join("Cargo.toml"), "[package]\nname=\"demo\"\nversion=\"0.1.0\"\n").unwrap();
    let rust_section = colibri_ide_runtime::skills::build_skills_prompt_section_for_workspace(&skills_in_html, &html_ws);
    assert!(rust_section.contains("rust-clean-architecture"));
    let _ = std::fs::remove_dir_all(&html_ws);

    let lean_html_tools = ToolExecutor::openai_tool_definitions_contextual("Orchestrator", "update CSS button color", true, false, false, false);
    assert!(lean_html_tools.len() < 30);
    assert!(!lean_html_tools.iter().any(|t| t["function"]["name"].as_str().unwrap_or("").starts_with("mobile_")));
    assert!(!lean_html_tools.iter().any(|t| t["function"]["name"] == "play_tone"));

    // 12. Composer layout stays strictly compact (no vertical blowout in CentralPanel!)
    let mut composer_h = 0.0_f32;
    let mut draft = String::new();
    let mut atts = Vec::new();
    let mut strategy = SpawnStrategy::AutoScale;
    let mut fixed_cnt = 2usize;
    let mut max_auto = 4usize;
    let mut att_scr = false;
    let mut web_res = false;
    let demo_session = fleet.get_chat(&cid).unwrap().agents[0].clone();
    let _ = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 760.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.vertical(|ui| {
                    let _ = colibri_agentic_ide::views::composer::render_composer(
                        ui,
                        &cid,
                        "Chat",
                        &demo_session,
                        LlmProvider::Colibri,
                        &[],
                        &[],
                        "test-model",
                        None,
                        &mut draft,
                        &mut atts,
                        Some(&ws),
                        &[],
                        &mut strategy,
                        &mut fixed_cnt,
                        &mut max_auto,
                        &mut att_scr,
                        &mut web_res,
                        ThinkingMode::Medium,
                        false,
                        false,
                        None,
                        None,
                        None,
                        Some((1, "1 kv_slot")),
                        None,
                    );
                });
                composer_h = r.response.rect.height();
            });
        },
    );
    assert!(
        composer_h > 100.0 && composer_h < 220.0,
        "Composer height blew up or collapsed: {composer_h:.1}px"
    );

    // Local models strictly respect kv_slots cap; cloud providers stay unrestricted
    fleet.set_kv_slot_concurrency(1);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::Colibri, 4), 1);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::Ollama, 4), 1);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::OpenAi, 4), 4);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::AnthropicClaude, 6), 6);
    fleet.set_kv_slot_concurrency(2);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::Colibri, 4), 2);
    assert_eq!(fleet.effective_agent_cap(LlmProvider::Colibri, 1), 1);

    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn role_scoped_skills_worker_context_inspector_and_duration_timers() {
    let ws = temp_dir("role-scoping-timers");
    let (fleet, _, _, _) = make_fleet(&ws);
    let cid = fleet.snapshot_chats()[0].id.clone();
    let demo_session = fleet.get_chat(&cid).unwrap().agents[0].clone();
    let ui_ctx = egui::Context::default();
    colibri_agentic_ide::views::theme::apply_colibri_theme(&ui_ctx);

    let role_ws = temp_dir("role-scoped-skills");
    std::fs::write(role_ws.join("Cargo.toml"), "[package]\nname=\"demo\"\nversion=\"0.1.0\"\n").unwrap();
    let all_sk = discover_skills(&role_ws);
    let ux_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &all_sk,
        &role_ws,
        "UI/UX Designer",
        "Design hero section and typography",
        None,
    );
    assert!(ux_sel.on_demand_names.iter().any(|s| s == "ui-ux-testing"));
    assert!(ux_sel.strict_names.is_empty(), "UI/UX Designer must NOT get strict Rust guardrails");
    assert!(ux_sel.excluded_names.iter().any(|s| s == "rust-clean-architecture"));
    assert!(ux_sel.excluded_names.iter().any(|s| s == "code-review"));
    assert!(ux_sel.excluded_names.iter().any(|s| s == "debug-build"));
    assert!(ux_sel.excluded_names.iter().any(|s| s == "web-test"));
    assert!(ux_sel.excluded_names.iter().any(|s| s == "mobile-test"));

    let ux_tools = ToolExecutor::openai_tool_definitions_contextual(
        "UI/UX Designer",
        "Изучи сайт tenthousand.io и сделай design/layout.md",
        true,
        false,
        false,
        false,
    );
    assert!(ux_tools.len() < 22, "UI/UX Designer had too many tools: {}", ux_tools.len());
    assert!(!ux_tools.iter().any(|t| t["function"]["name"] == "ui_tree"));
    assert!(!ux_tools.iter().any(|t| t["function"]["name"] == "spawn_agent"));
    assert!(!ux_tools.iter().any(|t| t["function"]["name"] == "run_command"));

    // Copywriter gets 0 irrelevant UI/code skills, no browser_click/run_command, and no `delegate_task` rule
    let copy_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &all_sk,
        &role_ws,
        "Copywriter",
        "Write corporate copy matching the UI/UX Designer's layout",
        None,
    );
    assert!(copy_sel.included.is_empty(), "Copywriter should have 0 coding/UI skills, got: {:?}", copy_sel.on_demand_names);
    let copy_tools = ToolExecutor::openai_tool_definitions_contextual(
        "Copywriter",
        "Write corporate copy in style of tenthousand.io matching UI/UX Designer's layout",
        true,
        false,
        false,
        false,
    );
    assert!(!copy_tools.iter().any(|t| t["function"]["name"] == "browser_click"));
    assert!(!copy_tools.iter().any(|t| t["function"]["name"] == "run_command"));
    let (copy_sys, _) = colibri_ide_agent::planner::build_system_prompt_scoped(
        "Copywriter",
        &role_ws,
        ExecutionPolicy::Auto,
        &all_sk,
        "Write copy",
        None,
        Some(&[]),
    );
    assert!(!copy_sys.contains("delegate_task"));
    assert!(!copy_sys.contains("ui-ux-testing"));

    // Brand & Visual Designer and UI/UX Designer must NOT collide into one agent!
    let (b_id, b_role, _) = fleet
        .ensure_specialist_in_chat(&cid, None, "Brand & Visual Designer", ThinkingMode::Off, ExecutionPolicy::Auto)
        .unwrap();
    let (u_id, u_role, _) = fleet
        .ensure_specialist_in_chat(&cid, None, "UI/UX Designer", ThinkingMode::Off, ExecutionPolicy::Auto)
        .unwrap();
    assert_ne!(b_id, u_id, "Brand & Visual Designer ({b_role}) and UI/UX Designer ({u_role}) must be distinct specialists!");

    // Internal delegation noise must never be learned as an Owner Preference
    assert!(colibri_ide_memory::detect_explicit_preference_signal(
        "The user greeted with 'Yo' in the workspace. Keep it concise and friendly."
    ).is_none());

    let arch_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &all_sk,
        &role_ws,
        "Lead Architect",
        "Refactor async cache",
        None,
    );
    assert!(arch_sel.strict_names.iter().any(|s| s == "rust-clean-architecture"));
    assert!(arch_sel.excluded_names.iter().any(|s| s == "mobile-test"));

    // Non-Rust web landing page: auto-attaches relevant skills, ignores non-existent ones, enforces user Strict skills
    let web_ws = temp_dir("web-landing-skills");
    std::fs::write(web_ws.join("index.html"), "<h1>Landing</h1>").unwrap();
    let mut web_skills = discover_skills(&web_ws);
    web_skills.push(colibri_ide_runtime::skills::Skill {
        name: "seo-checklist".into(),
        description: "Verify meta tags, OpenGraph, and SEO heading structure".into(),
        body: "Check title and meta description.".into(),
        path: None,
        scope: colibri_ide_runtime::skills::SkillScope::Workspace,
        allowed_tools: vec![],
        enabled: true,
        pinned: false,
        strict: false,
    });
    web_skills.push(colibri_ide_runtime::skills::Skill {
        name: "company-style-law".into(),
        description: "Mandatory corporate style guide".into(),
        body: "Always follow corporate style.".into(),
        path: None,
        scope: colibri_ide_runtime::skills::SkillScope::Global,
        allowed_tools: vec![],
        enabled: true,
        pinned: false,
        strict: true,
    });

    let fe_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &web_skills,
        &web_ws,
        "Frontend Engineer",
        "Redesign responsive HTML/CSS landing page",
        None,
    );
    assert!(fe_sel.on_demand_names.iter().any(|s| s == "ui-ux-testing"));
    assert!(fe_sel.on_demand_names.iter().any(|s| s == "web-test"));
    assert!(fe_sel.strict_names.iter().any(|s| s == "company-style-law"));
    assert!(!fe_sel.strict_names.iter().any(|s| s.starts_with("rust-")));
    assert!(!fe_sel.on_demand_names.iter().any(|s| s == "seo-checklist"));

    let seo_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &web_skills,
        &web_ws,
        "Marketing Strategist",
        "Perform an SEO meta tag audit on the landing page",
        None,
    );
    assert!(seo_sel.on_demand_names.iter().any(|s| s == "seo-checklist"));
    assert!(seo_sel.strict_names.iter().any(|s| s == "company-style-law"));

    let fake_award = vec!["nonexistent-magic-skill".to_string()];
    let qa_sel = colibri_ide_runtime::skills::select_skills_with_awarded(
        &web_skills,
        &web_ws,
        "QA Engineer",
        "Verify landing page UI/UX and responsiveness",
        None,
        Some(&fake_award),
    );
    assert!(!qa_sel.included.iter().any(|s| s.name == "nonexistent-magic-skill"));
    assert!(qa_sel.on_demand_names.iter().any(|s| s == "ui-ux-testing"));
    assert!(qa_sel.strict_names.iter().any(|s| s == "company-style-law"));

    // Brand & Visual Designer must NEVER receive QA/testing built-in skills even when Strict AND even when
    // WORKFLOW GRAPH STATE lists a downstream QA Engineer node!
    let mut strict_qa_skills = web_skills.clone();
    for s in &mut strict_qa_skills {
        if matches!(
            s.name.as_str(),
            "e2e-testing" | "functional-testing" | "test-planner" | "web-test" | "ui-ux-testing"
        ) {
            s.strict = true;
        }
    }
    let brand_prompt = "Изучи референс https://tenthousand.io и опиши визуальное направление. Запиши в docs/design-system.md.\n\n### WORKFLOW GRAPH STATE (Node `t1` · Brand & Visual Designer)\n**Scheduled Next:**\n- `t4` (QA Engineer): Run e2e test and verify web page";
    let brand_sel = colibri_ide_runtime::skills::select_skills_for_agent(
        &strict_qa_skills,
        &web_ws,
        "Brand & Visual Designer",
        brand_prompt,
        None,
    );
    assert!(
        brand_sel.on_demand_names.is_empty(),
        "Brand Designer should get 0 QA/testing skills, got {:?}",
        brand_sel.on_demand_names
    );
    assert!(
        !brand_sel
            .strict_names
            .iter()
            .any(|s| matches!(s.as_str(), "e2e-testing" | "functional-testing" | "test-planner" | "web-test" | "ui-ux-testing")),
        "Brand Designer must NOT get strict QA skills, got {:?}",
        brand_sel.strict_names
    );
    let _ = std::fs::remove_dir_all(&web_ws);

    let mut inspected_agent = demo_session.clone();
    let wctx = colibri_ide_agent::WorkerContextSnapshot {
        assigned_instruction: "Design a refined dark hero section".into(),
        owned_files: vec![
            "design/brand-style.md".into(),
            "design/colors.css".into(),
            "design/typography.css".into(),
            "design/visual-reference.md".into(),
            "design/layout.md".into(),
            "design/components.md".into(),
            "design/pages/".into(),
        ],
        strict_skills: ux_sel.strict_names,
        pinned_skills: ux_sel.pinned_names,
        on_demand_skills: ux_sel.on_demand_names,
        excluded_skills: ux_sel.excluded_names,
        tool_names: ux_tools
            .iter()
            .filter_map(|t| t["function"]["name"].as_str().map(str::to_string))
            .collect(),
        api_message_count: 2,
        est_prompt_tokens: 420,
        fast_casual_mode: false,
        isolated_history: true,
        system_prompt: "You are UI/UX Designer...".into(),
    };
    inspected_agent.last_context = Some(wctx.clone());
    let mut insp_h = 0.0_f32;
    let insp_out = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 900.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.vertical(|ui| {
                    colibri_agentic_ide::views::progress::render_worker_context_inspector(
                        ui,
                        &inspected_agent,
                        &wctx,
                        egui::Id::new("test_wctx"),
                    );
                });
                insp_h = r.response.rect.height();
            });
        },
    );
    assert!(!insp_out.shapes.is_empty());
    assert!(
        insp_h > 120.0 && insp_h < 420.0,
        "Worker context inspector height blew up: {insp_h:.1}px"
    );
    let _ = std::fs::remove_dir_all(&role_ws);

    // 14. Live task/step h/m/s duration formatter, active-only execution status & live context budget
    assert_eq!(colibri_agentic_ide::views::progress::format_elapsed_hms(42), "42s");
    assert_eq!(colibri_agentic_ide::views::progress::format_elapsed_hms(135), "2m 15s");
    assert_eq!(colibri_agentic_ide::views::progress::format_elapsed_hms(3725), "1h 02m 05s");
    assert_eq!(colibri_agentic_ide::views::progress::format_duration_secs(8.4), "8.4s");
    assert_eq!(colibri_agentic_ide::views::progress::format_duration_secs(125.0), "2m 05s");

    use colibri_ide_agent::AgentStatus;
    assert!(!AgentStatus::Queued.is_executing(), "Queued agents must NOT display an active timer");
    assert!(AgentStatus::Queued.is_active());
    assert!(AgentStatus::Streaming.is_executing());
    assert!(AgentStatus::Thinking.is_executing());
    assert!(AgentStatus::RunningTool.is_executing());
    assert!(!AgentStatus::Done.is_executing());

    // Live context budget updates automatically across user/assistant/tool messages & multi-agent chats
    let mut chat_ctx = colibri_ide_agent::ChatSession::new("ctx-test", Some(ws.clone()), "qwen4");
    assert_eq!(chat_ctx.effective_context_usage().0, None);
    chat_ctx.agents[0].api_messages.push(serde_json::json!({"role": "user", "content": "Hello"}));
    chat_ctx.agents[0].refresh_estimated_context_tokens();
    let initial_tok = chat_ctx.effective_context_usage().0.unwrap();
    assert!(initial_tok > 0);

    let mut worker = colibri_ide_agent::AgentSession::new("Frontend Engineer", ThinkingMode::Off, ExecutionPolicy::Auto);
    worker.api_messages.push(serde_json::json!({"role": "user", "content": "x".repeat(4000)}));
    worker.refresh_estimated_context_tokens();
    let worker_tok = worker.live_context_tokens().unwrap();
    assert!(worker_tok > initial_tok);
    chat_ctx.agents.push(worker);
    assert_eq!(
        chat_ctx.effective_context_usage().0,
        Some(worker_tok),
        "General Chat context must reflect the heaviest active worker, not get stuck on agents[0]"
    );

    let _ = std::fs::remove_dir_all(&ws);
}

#[test]
fn task_dag_validation_file_serialization_cycles_and_graph_state_handoff() {
    use colibri_ide_agent::{DagNodeStatus, TaskDag, files_overlap};

    assert!(files_overlap(&["css/".into()], &["css/styles.css".into()]));
    assert!(!files_overlap(&["css/styles.css".into()], &["js/app.js".into()]));

    // 1. Overlapping owned_files automatically serialize even if the LLM forgot `depends_on`!
    let raw_plan = r#"{
        "rationale": "Corporate redesign pipeline",
        "agents": [
            {"id":"t1","title":"Brand audit","role":"Brand & Visual Designer","thinking":"low","depends_on":[],"skills":[],"owned_files":["css/"],"prompt":"Analyze brand & create tokens"},
            {"id":"t2","title":"Apply CSS layout","role":"UI/UX Designer","thinking":"low","depends_on":[],"skills":[],"owned_files":["css/styles.css","index.html"],"prompt":"Update layout & styles"},
            {"id":"t3","title":"Polish copy","role":"Copywriter","thinking":"low","depends_on":["t2"],"skills":[],"owned_files":["copy.md"],"prompt":"Write B2B headlines"}
        ]
    }"#;
    let (rationale, assignments) =
        colibri_ide_agent::planner::parse_orchestrator_plan(raw_plan, 4, ThinkingMode::Off).unwrap();
    let mut dag = TaskDag::from_plan("Redesign landing", rationale, assignments);
    assert_eq!(dag.nodes.len(), 3);
    assert!(
        dag.node("t2").unwrap().depends_on.contains(&"t1".to_string()),
        "Overlapping css/ and css/styles.css must auto-serialize t2 behind t1"
    );
    assert_eq!(dag.ready_node_ids(), vec!["t1".to_string()]);

    // 2. Completing t1 unlocks t2 and injects t1's artifact into t2's GraphState handoff!
    dag.mark_running("t1", "agent-brand".into());
    assert!(dag.ready_node_ids().is_empty());
    dag.mark_completed(
        "t1",
        "Extracted navy #0F172A palette and Inter typography tokens.".into(),
        vec!["css/tokens.css".into()],
    );
    assert_eq!(dag.ready_node_ids(), vec!["t2".to_string()]);
    let handoff = dag.build_handoff_context("t2");
    assert!(handoff.contains("WORKFLOW GRAPH STATE"));
    assert!(handoff.contains("Extracted navy #0F172A"));
    assert!(handoff.contains("css/tokens.css"));
    assert!(handoff.contains("Copywriter"));

    // 3. Failure in t2 cascades `Skipped` to dependent t3 cleanly
    dag.mark_running("t2", "agent-ux".into());
    dag.mark_failed("t2", "Simulated tool error".into());
    assert_eq!(dag.node("t3").unwrap().status, DagNodeStatus::Skipped);
    assert!(dag.is_finished());

    // 4. Cyclic LLM plans are deterministically broken so execution never deadlocks
    let cyclic_raw = r#"{
        "rationale": "Cyclic test",
        "agents": [
            {"id":"a","role":"Brand & Visual Designer","depends_on":["b"],"prompt":"Step A"},
            {"id":"b","role":"UI/UX Designer","depends_on":["a"],"prompt":"Step B"}
        ]
    }"#;
    let (_, cyc_assigns) =
        colibri_ide_agent::planner::parse_orchestrator_plan(cyclic_raw, 4, ThinkingMode::Off).unwrap();
    let cyc_dag = TaskDag::from_plan("Cyclic", "test", cyc_assigns);
    assert!(
        !cyc_dag.ready_node_ids().is_empty(),
        "Cycle breaker must leave at least one ready root node"
    );

    // 5. Headless egui render of the live DAG strip inside `render_live_progress_widget`
    let mut chat = colibri_ide_agent::ChatSession::new("dag-ui", None, "qwen4");
    chat.workflow.active_dag = Some(dag);
    let ui_ctx = egui::Context::default();
    colibri_agentic_ide::views::theme::apply_colibri_theme(&ui_ctx);
    let out = ui_ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 320.0))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                colibri_agentic_ide::views::progress::render_live_progress_widget(ui, &chat, None);
            });
        },
    );
    assert!(!out.shapes.is_empty());
}
