//! Lightweight live web search via DuckDuckGo HTML endpoint (zero API keys needed).

use super::TestingBrowser;
use std::time::Duration;

impl TestingBrowser {
    /// Performs a lightweight live web search via DuckDuckGo HTML endpoint (no API key needed),
    /// returning `(title, url, snippet)` tuples for Web Research mode.
    pub async fn web_search(
        &self,
        query: &str,
        max_results: usize,
    ) -> Result<Vec<(String, String, String)>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Err("web_search requires a non-empty `query`".into());
        }
        let limit = max_results.clamp(1, 12);
        let resp = self
            .http
            .get("https://html.duckduckgo.com/html/")
            .query(&[("q", q)])
            .header(
                "User-Agent",
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
            )
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .map_err(|e| format!("Web search request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Web search HTTP {}", resp.status()));
        }
        let html = resp.text().await.unwrap_or_default();
        let results = parse_ddg_html_results(&html, limit);
        self.logs
            .info("browser", format!("web_search '{q}' -> {} result(s)", results.len()));
        Ok(results)
    }
}

pub fn parse_ddg_html_results(html: &str, limit: usize) -> Vec<(String, String, String)> {
    let link_re = regex::Regex::new(
        r#"(?is)<a[^>]*class="[^"]*result__a[^"]*"[^>]*href="([^"]+)"[^>]*>(.*?)</a>"#,
    )
    .ok();
    let snip_re = regex::Regex::new(
        r#"(?is)class="[^"]*result__snippet[^"]*"[^>]*>(.*?)</(?:a|div|span)>"#,
    )
    .ok();
    let tag_re = regex::Regex::new(r"(?is)<[^>]+>").ok();
    let Some(link_re) = link_re else {
        return Vec::new();
    };
    let clean = |s: &str| -> String {
        let no_tags = match &tag_re {
            Some(re) => re.replace_all(s, " ").into_owned(),
            None => s.to_string(),
        };
        no_tags
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#x27;", "'")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&nbsp;", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };

    let snippets: Vec<String> = match snip_re {
        Some(re) => re.captures_iter(html).map(|c| clean(&c[1])).collect(),
        None => Vec::new(),
    };

    let mut out = Vec::new();
    for (idx, cap) in link_re.captures_iter(html).enumerate() {
        let raw_href = clean(&cap[1]);
        let title = clean(&cap[2]);
        let href = unwrap_ddg_redirect(&raw_href);
        if title.is_empty() || !href.starts_with("http") {
            continue;
        }
        let snippet = snippets.get(idx).cloned().unwrap_or_default();
        out.push((title, href, snippet));
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn unwrap_ddg_redirect(raw: &str) -> String {
    let full = if raw.starts_with("//") {
        format!("https:{raw}")
    } else {
        raw.to_string()
    };
    if let Ok(parsed) = url::Url::parse(&full)
        && let Some((_, target)) = parsed.query_pairs().find(|(k, _)| k == "uddg")
    {
        return target.into_owned();
    }
    full
}
