#![allow(dead_code)]

use colibri_ide_agent::AgentFleet;
use colibri_ide_core::LogStore;
use colibri_ide_llm::ColibriClient;
use colibri_ide_runtime::browser::TestingBrowser;
use colibri_ide_runtime::monitor::SystemMonitor;
use colibri_ide_runtime::screen::ScreenManager;
use colibri_ide_runtime::skills::{Skill, discover_skills};
use colibri_ide_runtime::terminal::TerminalManager;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "colibri-ide-test-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn make_fleet(
    ws: &Path,
) -> (AgentFleet, TestingBrowser, TerminalManager, Arc<Mutex<Vec<Skill>>>) {
    let logs = LogStore::new();
    let client = ColibriClient::new(logs.clone());
    let monitor = SystemMonitor::new();
    let screen = ScreenManager::new(logs.clone());
    let browser = TestingBrowser::new(logs.clone());
    let terminal = TerminalManager::new(ws.to_path_buf(), logs.clone());
    let skills = Arc::new(Mutex::new(discover_skills(ws)));
    let fleet = AgentFleet::new(
        Some(ws.to_path_buf()),
        "qwen4",
        client,
        logs,
        monitor,
        screen,
        browser.clone(),
        terminal.clone(),
        skills.clone(),
    );
    (fleet, browser, terminal, skills)
}

pub async fn spawn_mock_http<F>(handler: F) -> String
where
    F: Fn(usize, String) -> String + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counter = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let len = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..len]).into_owned();
                let _ = sock.write_all(h(n, req).as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://127.0.0.1:{}", addr.port())
}

pub fn sse(chunks: &[serde_json::Value]) -> String {
    let mut body = String::new();
    for c in chunks {
        body.push_str(&format!("data: {c}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
