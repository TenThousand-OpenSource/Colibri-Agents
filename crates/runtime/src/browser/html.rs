use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserLink {
    pub text: String,
    pub href: String,
}

pub fn normalize_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.starts_with("localhost")
        || trimmed.starts_with("127.0.0.1")
        || trimmed.starts_with("0.0.0.0")
        || trimmed.starts_with(':')
    {
        if let Some(port) = trimmed.strip_prefix(':') {
            format!("http://127.0.0.1:{port}")
        } else {
            format!("http://{trimmed}")
        }
    } else {
        format!("https://{trimmed}")
    }
}

pub fn parse_html_summary(html: &str, base_url: &str) -> (String, String, Vec<BrowserLink>) {
    let title_re = Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap();
    let title = title_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| decode_entities(m.as_str()).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| base_url.to_string());

    let link_re = Regex::new(r#"(?is)<a\s+[^>]*href\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#).unwrap();
    let tag_re = Regex::new(r"(?is)<[^>]+>").unwrap();
    let mut links = Vec::new();
    for cap in link_re.captures_iter(html).take(80) {
        let href_raw = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        if href_raw.is_empty() || href_raw.starts_with('#') || href_raw.starts_with("javascript:") {
            continue;
        }
        let text = decode_entities(&tag_re.replace_all(
            cap.get(2).map(|m| m.as_str()).unwrap_or(""),
            "",
        ))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
        let resolved = resolve_href(base_url, href_raw);
        links.push(BrowserLink {
            text: if text.is_empty() { resolved.clone() } else { text },
            href: resolved,
        });
    }

    let drop_re = Regex::new(r"(?is)<(script|style|noscript|svg)[^>]*>.*?</(script|style|noscript|svg)>").unwrap();
    let cleaned = drop_re.replace_all(html, "\n");
    let block_re = Regex::new(r"(?i)</(p|div|h1|h2|h3|h4|h5|h6|li|tr|br|section|article|header|footer)>").unwrap();
    let spaced = block_re.replace_all(&cleaned, "\n");
    let decoded = decode_entities(&tag_re.replace_all(&spaced, " "));

    let readable: Vec<String> = decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();

    (title, readable.join("\n"), links)
}

fn resolve_href(base: &str, href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    if let Ok(base_u) = reqwest::Url::parse(base)
        && let Ok(joined) = base_u.join(href)
    {
        return joined.to_string();
    }
    href.to_string()
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}
