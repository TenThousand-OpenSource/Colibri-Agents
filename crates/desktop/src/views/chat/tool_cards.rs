//! Collapsible tool execution cards with human-readable headlines, inline diffs,
//! approval buttons, and smart Open-in-Editor vs Open-in-Browser routing.

use super::ChatAction;
use crate::views::theme::{
    self, accent_amber, accent_cyan, accent_emerald, accent_rose, bg_code, text_muted,
    text_secondary,
};
use colibri_ide_agent::{AgentFleet, ToolExecutionCard, ToolRunStatus, parse_json_tolerant};
use colibri_ide_core::ellipsis;
use egui::{Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::Path;

pub(super) fn render_tool_card(
    ui: &mut Ui,
    chat_id: &str,
    agent_id: &str,
    fleet: &AgentFleet,
    item_idx: usize,
    tool_idx: usize,
    card: &ToolExecutionCard,
) -> Option<ChatAction> {
    let mut action = None;
    ui.add_space(6.0);
    let tc_color = match card.status {
        ToolRunStatus::PendingApproval => accent_amber(),
        ToolRunStatus::Running => accent_cyan(),
        ToolRunStatus::Done => accent_emerald(),
        ToolRunStatus::Denied | ToolRunStatus::Error => accent_rose(),
    };
    egui::Frame::new()
        .fill(bg_code())
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(tc_color.r(), tc_color.g(), tc_color.b(), 95),
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let arrow = if card.collapsed { "▶" } else { "▼" };
                let (headline, tip) = tool_card_headline(card);
                if ui
                    .button(
                        RichText::new(format!("{arrow} {headline}"))
                            .size(12.0)
                            .monospace()
                            .strong()
                            .color(tc_color),
                    )
                    .on_hover_text(tip)
                    .clicked()
                {
                    fleet.toggle_tool_collapsed(chat_id, agent_id, item_idx, tool_idx);
                }
                let st = match card.status {
                    ToolRunStatus::PendingApproval => "Awaiting Approval",
                    ToolRunStatus::Running => "Running...",
                    ToolRunStatus::Done => "Done",
                    ToolRunStatus::Denied => "Denied",
                    ToolRunStatus::Error => "Error",
                };
                theme::pill_badge(ui, st, tc_color);

                let browser_url = card
                    .touched_file
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                    .or_else(|| {
                        card.name
                            .starts_with("browser_")
                            .then(|| {
                                let args = parse_json_tolerant(&card.arguments).ok()?;
                                args.get("url")
                                    .and_then(serde_json::Value::as_str)
                                    .map(str::trim)
                                    .filter(|u| !u.is_empty())
                                    .map(str::to_string)
                            })
                            .flatten()
                    });

                if let Some(url) = browser_url {
                    if ui
                        .small_button("Open")
                        .on_hover_text(format!("Open {url} in built-in Browser"))
                        .clicked()
                    {
                        action = Some(ChatAction::OpenUrlInBrowser(url));
                    }
                } else if let Some(ref tf) = card.touched_file
                    && ui
                        .small_button("Open")
                        .on_hover_text(format!("Open {} in editor", tf.display()))
                        .clicked()
                {
                    action = Some(ChatAction::OpenFileInInspector(tf.clone()));
                }
                if card.status == ToolRunStatus::PendingApproval {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(egui::Button::new(RichText::new("Deny").color(Color32::WHITE)).fill(accent_rose()))
                            .clicked()
                        {
                            fleet.resolve_approval(&card.id, false);
                        }
                        if ui
                            .add(egui::Button::new(RichText::new("✓ Approve").color(Color32::WHITE)).fill(accent_emerald()))
                            .clicked()
                        {
                            fleet.resolve_approval(&card.id, true);
                        }
                    });
                }
            });

            if !card.collapsed {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("args: {}", card.arguments))
                        .size(11.0)
                        .monospace()
                        .color(text_muted()),
                );
                if let Some(ref diff) = card.diff {
                    ui.add_space(4.0);
                    theme::render_diff_block(ui, diff);
                }
                if !card.output.is_empty() {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("tool_out", &card.id, tool_idx))
                        .auto_shrink([false, false])
                        .max_height(180.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(&card.output)
                                    .size(11.5)
                                    .monospace()
                                    .color(text_secondary()),
                            );
                        });
                }
            }
        });
    action
}

/// Formats a human-readable tool card label showing the concrete filename/target/command
/// (e.g. `📄 css/styles.css:1-120` instead of bare `read_file`) plus a full tooltip.
fn tool_card_headline(card: &ToolExecutionCard) -> (String, String) {
    let parsed = parse_json_tolerant(&card.arguments).ok();
    let arg_str = |key: &str| -> Option<String> {
        parsed
            .as_ref()
            .and_then(|v| v.get(key))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let file_target = card
        .touched_file
        .as_ref()
        .map(|p| p.display().to_string())
        .or_else(|| arg_str("path"));

    match card.name.as_str() {
        "read_file" | "outline_file" | "write_file" | "edit_file" | "multi_edit" => {
            let icon = match card.name.as_str() {
                "read_file" => "📄",
                "outline_file" => "🧩",
                "write_file" => "📝",
                _ => "✏",
            };
            if let Some(full) = file_target {
                let short = short_display_path(&full);
                let range_suffix = if card.name == "read_file" {
                    let s = parsed.as_ref().and_then(|v| v.get("start_line")).and_then(|v| v.as_u64());
                    let e = parsed.as_ref().and_then(|v| v.get("end_line")).and_then(|v| v.as_u64());
                    match (s, e) {
                        (Some(a), Some(b)) => format!(":{a}-{b}"),
                        (Some(a), None) => format!(":{a}+"),
                        _ => String::new(),
                    }
                } else {
                    String::new()
                };
                (format!("{icon} {short}{range_suffix}"), format!("{} · {full}", card.name))
            } else {
                (format!("{icon} {}", card.name), card.name.clone())
            }
        }
        "list_dir" => {
            let dir = arg_str("path").unwrap_or_else(|| ".".to_string());
            (format!("📁 {}", ellipsis(&short_display_path(&dir), 32)), format!("list_dir · {dir}"))
        }
        "find_files" => {
            let pat = arg_str("pattern").unwrap_or_else(|| "*".to_string());
            (format!("🔍 {}", ellipsis(&pat, 30)), format!("find_files · {pat}"))
        }
        "grep_search" | "code_search" | "memory_search" => {
            let q = arg_str("pattern").or_else(|| arg_str("query")).unwrap_or_default();
            if q.is_empty() {
                (format!("🔎 {}", card.name), card.name.clone())
            } else {
                (format!("🔎 \"{}\"", ellipsis(&q, 28)), format!("{} · {q}", card.name))
            }
        }
        "run_command" | "start_process" => {
            let cmd = arg_str("command").unwrap_or_default();
            if cmd.is_empty() {
                (format!("💻 {}", card.name), card.name.clone())
            } else {
                (format!("💻 $ {}", ellipsis(&cmd, 34)), format!("{} · {cmd}", card.name))
            }
        }
        "browser_navigate" => {
            let url = arg_str("url").unwrap_or_default();
            (format!("🌐 {}", ellipsis(&url, 34)), format!("browser_navigate · {url}"))
        }
        "delegate_task" | "consult_agent" => {
            let target = arg_str("target_role").unwrap_or_else(|| "specialist".to_string());
            (format!("🤝 → {target}"), format!("{} · {target}", card.name))
        }
        _ => (format!("⚙ {}", card.name), card.name.clone()),
    }
}

fn short_display_path(raw: &str) -> String {
    let p = Path::new(raw);
    let comps: Vec<&str> = p
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .filter(|s| *s != "/" && *s != ".")
        .collect();
    match comps.as_slice() {
        [] => raw.to_string(),
        [only] => (*only).to_string(),
        [.., parent, file] => format!("{parent}/{file}"),
    }
}
