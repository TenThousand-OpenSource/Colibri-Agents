//! Zero-dependency lightweight syntax highlighter producing `egui::text::LayoutJob`
//! for Rust, JS/TS, HTML, CSS, Python, JSON, TOML/YAML, Shell, and Markdown.

use crate::views::theme::{
    accent_amber, accent_cyan, accent_emerald, accent_indigo, accent_rose, accent_violet,
    text_muted, text_primary, text_secondary,
};
use egui::text::LayoutJob;
use egui::{Color32, FontId, TextFormat};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxLang {
    Rust,
    JsTs,
    Python,
    Html,
    Css,
    Json,
    Config,
    Shell,
    Markdown,
    Plain,
}

impl SyntaxLang {
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_lowercase().as_str() {
            "rs" => Self::Rust,
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => Self::JsTs,
            "py" => Self::Python,
            "html" | "htm" | "xml" | "svg" => Self::Html,
            "css" | "scss" | "less" => Self::Css,
            "json" | "jsonc" => Self::Json,
            "toml" | "yaml" | "yml" | "ini" | "env" => Self::Config,
            "sh" | "zsh" | "bash" => Self::Shell,
            "md" | "markdown" => Self::Markdown,
            _ => Self::Plain,
        }
    }
}

fn fmt(font_id: &FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font_id.clone(),
        color,
        ..Default::default()
    }
}

fn is_keyword(lang: SyntaxLang, word: &str) -> bool {
    match lang {
        SyntaxLang::Rust => matches!(
            word,
            "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "impl" | "trait" | "use" | "mod"
                | "match" | "if" | "else" | "for" | "while" | "loop" | "in" | "return" | "async"
                | "await" | "move" | "ref" | "const" | "static" | "type" | "where" | "crate"
                | "super" | "self" | "Self" | "true" | "false" | "unsafe" | "extern" | "as"
        ),
        SyntaxLang::JsTs => matches!(
            word,
            "const" | "let" | "var" | "function" | "return" | "if" | "else" | "for" | "while"
                | "switch" | "case" | "break" | "continue" | "class" | "extends" | "new" | "this"
                | "async" | "await" | "try" | "catch" | "finally" | "throw" | "import" | "export"
                | "from" | "default" | "type" | "interface" | "true" | "false" | "null"
                | "undefined" | "typeof" | "instanceof"
        ),
        SyntaxLang::Python => matches!(
            word,
            "def" | "class" | "return" | "if" | "elif" | "else" | "for" | "while" | "in" | "not"
                | "and" | "or" | "import" | "from" | "as" | "with" | "try" | "except" | "finally"
                | "raise" | "async" | "await" | "yield" | "lambda" | "pass" | "break" | "continue"
                | "True" | "False" | "None" | "self"
        ),
        SyntaxLang::Css => matches!(
            word,
            "display" | "position" | "color" | "background" | "border" | "margin" | "padding"
                | "flex" | "grid" | "width" | "height" | "font" | "transition" | "transform"
                | "opacity" | "z-index" | "important" | "var" | "calc" | "media" | "keyframes"
        ),
        SyntaxLang::Json | SyntaxLang::Config => matches!(word, "true" | "false" | "null"),
        SyntaxLang::Shell => matches!(
            word,
            "if" | "then" | "else" | "fi" | "for" | "do" | "done" | "case" | "esac" | "export"
                | "local" | "echo" | "exit" | "return" | "cd" | "set"
        ),
        SyntaxLang::Html | SyntaxLang::Markdown | SyntaxLang::Plain => false,
    }
}

/// Builds a syntax-highlighted `LayoutJob` for `code` using extension `ext`.
pub fn highlight_code_layout_job(code: &str, ext: &str, font_size: f32, wrap_width: f32) -> LayoutJob {
    let lang = SyntaxLang::from_extension(ext);
    let font_id = FontId::monospace(font_size);
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;

    let comment_col = text_muted();
    let string_col = accent_emerald();
    let kw_col = accent_violet();
    let num_col = accent_amber();
    let type_col = accent_cyan();
    let tag_col = accent_rose();
    let fn_col = accent_indigo();

    if lang == SyntaxLang::Plain {
        job.append(code, 0.0, fmt(&font_id, text_primary()));
        return job;
    }

    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let rest = &code[i..];

        // Markdown headings
        if lang == SyntaxLang::Markdown
            && (i == 0 || bytes[i - 1] == b'\n')
            && rest.starts_with('#')
        {
            let end = rest.find('\n').map(|o| i + o).unwrap_or(len);
            job.append(&code[i..end], 0.0, fmt(&font_id, accent_cyan()));
            i = end;
            continue;
        }

        // Line comments: `//` (Rust/JS/CSS) or `#` (Python/Shell/Config)
        let is_slash_comment = matches!(lang, SyntaxLang::Rust | SyntaxLang::JsTs | SyntaxLang::Css | SyntaxLang::Json)
            && rest.starts_with("//");
        let is_hash_comment = matches!(lang, SyntaxLang::Python | SyntaxLang::Shell | SyntaxLang::Config)
            && rest.starts_with('#');
        if is_slash_comment || is_hash_comment {
            let end = rest.find('\n').map(|o| i + o).unwrap_or(len);
            job.append(&code[i..end], 0.0, fmt(&font_id, comment_col));
            i = end;
            continue;
        }

        // Block comments `/* ... */` or HTML comments `<!-- ... -->`
        if matches!(lang, SyntaxLang::Rust | SyntaxLang::JsTs | SyntaxLang::Css) && rest.starts_with("/*") {
            let end = rest.find("*/").map(|o| i + o + 2).unwrap_or(len);
            job.append(&code[i..end], 0.0, fmt(&font_id, comment_col));
            i = end;
            continue;
        }
        if lang == SyntaxLang::Html && rest.starts_with("<!--") {
            let end = rest.find("-->").map(|o| i + o + 3).unwrap_or(len);
            job.append(&code[i..end], 0.0, fmt(&font_id, comment_col));
            i = end;
            continue;
        }

        // HTML tags `<tag ...>`
        if lang == SyntaxLang::Html && bytes[i] == b'<' {
            let mut j = i + 1;
            if j < len && bytes[j] == b'/' {
                j += 1;
            }
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'!') {
                j += 1;
            }
            if j > i + 1 {
                job.append(&code[i..j], 0.0, fmt(&font_id, tag_col));
                i = j;
                continue;
            }
        }

        // Quoted strings `"..."`, `'...'`, `` `...` ``
        let b = bytes[i];
        if b == b'"' || (b == b'\'' && lang != SyntaxLang::Rust) || (b == b'`' && matches!(lang, SyntaxLang::JsTs | SyntaxLang::Markdown)) {
            let quote = b;
            let mut j = i + 1;
            while j < len {
                if bytes[j] == b'\\' && j + 1 < len {
                    j += 2;
                    continue;
                }
                if bytes[j] == quote || (quote != b'`' && bytes[j] == b'\n') {
                    j += usize::from(bytes[j] == quote);
                    break;
                }
                j += 1;
            }
            let color = if lang == SyntaxLang::Json && code[j..].trim_start().starts_with(':') {
                type_col
            } else {
                string_col
            };
            job.append(&code[i..j], 0.0, fmt(&font_id, color));
            i = j;
            continue;
        }

        // Numbers & CSS hex colors (`#38bdf8`)
        if b.is_ascii_digit() || (lang == SyntaxLang::Css && b == b'#' && i + 1 < len && bytes[i + 1].is_ascii_hexdigit()) {
            let mut j = i + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'.' || bytes[j] == b'_') {
                j += 1;
            }
            job.append(&code[i..j], 0.0, fmt(&font_id, num_col));
            i = j;
            continue;
        }

        // Identifiers, keywords, types, function calls
        if b.is_ascii_alphabetic() || b == b'_' || (lang == SyntaxLang::Css && b == b'@') {
            let mut j = i + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || (lang == SyntaxLang::Css && bytes[j] == b'-')) {
                j += 1;
            }
            let word = &code[i..j];
            let color = if is_keyword(lang, word) {
                kw_col
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && matches!(lang, SyntaxLang::Rust | SyntaxLang::JsTs | SyntaxLang::Python)
            {
                type_col
            } else if code[j..].starts_with('(') {
                fn_col
            } else {
                text_primary()
            };
            job.append(word, 0.0, fmt(&font_id, color));
            i = j;
            continue;
        }

        // Single char (UTF-8 safe step)
        let ch = rest.chars().next().unwrap();
        let next_i = i + ch.len_utf8();
        let sym_col = if matches!(ch, '{' | '}' | '(' | ')' | '[' | ']' | ';' | ':' | ',' | '=' | '>' | '<') {
            text_secondary()
        } else {
            text_primary()
        };
        job.append(&code[i..next_i], 0.0, fmt(&font_id, sym_col));
        i = next_i;
    }

    job
}
