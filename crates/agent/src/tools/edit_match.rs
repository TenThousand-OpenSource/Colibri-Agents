//! Smart text-edit matching and actionable mismatch diagnostics for `edit_file` and `multi_edit`.
//!
//! Matching order:
//! 1. Exact substring match.
//! 2. Line-ending (`\r\n` vs `\n`) normalized exact match.
//! 3. Unique contiguous line-trimmed match (handles minor indentation/trailing-space drift).
//!
//! On mismatch, inspects whether `replacement` is ALREADY present in the file (preventing
//! redundant edit retry loops) and otherwise shows the closest matching numbered lines.

use std::collections::HashSet;

pub(crate) fn apply_smart_edit(
    old: &str,
    target: &str,
    replacement: &str,
) -> Result<(String, String), String> {
    if target.is_empty() {
        return Err("`target` cannot be empty.".to_string());
    }

    // 1. Exact match
    let exact_count = old.matches(target).count();
    if exact_count > 0 {
        return Ok((
            old.replacen(target, replacement, 1),
            format!("replaced 1 of {exact_count} match"),
        ));
    }

    let uses_crlf = old.contains("\r\n");
    let old_lf = if uses_crlf {
        old.replace("\r\n", "\n")
    } else {
        old.to_string()
    };
    let target_lf = target.replace("\r\n", "\n");
    let repl_lf = replacement.replace("\r\n", "\n");

    // 2. CRLF/LF normalized exact match
    let norm_count = old_lf.matches(&target_lf).count();
    if norm_count > 0 {
        let updated_lf = old_lf.replacen(&target_lf, &repl_lf, 1);
        let updated = if uses_crlf {
            updated_lf.replace('\n', "\r\n")
        } else {
            updated_lf
        };
        return Ok((
            updated,
            format!("replaced 1 of {norm_count} match (line-ending normalized)"),
        ));
    }

    // 3. Unique contiguous line-trimmed match (tolerant of indentation / trailing whitespace drift)
    if let Some(updated_lf) = try_unique_trimmed_line_replace(&old_lf, &target_lf, &repl_lf) {
        let updated = if uses_crlf {
            updated_lf.replace('\n', "\r\n")
        } else {
            updated_lf
        };
        return Ok((updated, "replaced 1 unique trimmed-line match".to_string()));
    }

    // 4. Not found: build an actionable diagnostic so the agent never loops blindly
    Err(build_mismatch_diagnostic(&old_lf, &target_lf, &repl_lf))
}

fn try_unique_trimmed_line_replace(
    old_lf: &str,
    target_lf: &str,
    repl_lf: &str,
) -> Option<String> {
    let had_trailing_nl = old_lf.ends_with('\n');
    let old_lines: Vec<&str> = old_lf.lines().collect();
    let target_lines: Vec<&str> = target_lf.lines().collect();
    if target_lines.is_empty()
        || target_lines.iter().all(|l| l.trim().is_empty())
        || target_lines.len() > old_lines.len()
    {
        return None;
    }

    let mut match_starts = Vec::new();
    for start in 0..=(old_lines.len() - target_lines.len()) {
        if old_lines[start..start + target_lines.len()]
            .iter()
            .zip(target_lines.iter())
            .all(|(a, b)| a.trim() == b.trim())
        {
            match_starts.push(start);
            if match_starts.len() > 1 {
                return None; // Ambiguous — refuse to guess
            }
        }
    }
    let start = match_starts.first().copied()?;

    // Compute leading whitespace adjustment from the first non-empty line
    let first_non_empty_off = target_lines
        .iter()
        .position(|l| !l.trim().is_empty())
        .unwrap_or(0);
    let old_indent = leading_ws(old_lines[start + first_non_empty_off]);
    let target_indent = leading_ws(target_lines[first_non_empty_off]);

    let adjusted_repl: Vec<String> = if repl_lf.is_empty() {
        Vec::new()
    } else {
        repl_lf
            .lines()
            .map(|line| {
                if line.trim().is_empty() {
                    String::new()
                } else if let Some(rest) = line.strip_prefix(target_indent) {
                    format!("{old_indent}{rest}")
                } else {
                    line.to_string()
                }
            })
            .collect()
    };

    let mut out_lines: Vec<String> = Vec::with_capacity(old_lines.len());
    out_lines.extend(old_lines[..start].iter().map(|s| (*s).to_string()));
    out_lines.extend(adjusted_repl);
    out_lines.extend(
        old_lines[start + target_lines.len()..]
            .iter()
            .map(|s| (*s).to_string()),
    );

    let mut out = out_lines.join("\n");
    if had_trailing_nl {
        out.push('\n');
    }
    Some(out)
}

fn build_mismatch_diagnostic(old_lf: &str, target_lf: &str, repl_lf: &str) -> String {
    let old_lines: Vec<&str> = old_lf.lines().collect();

    // Check if the desired replacement is ALREADY in the file
    if !repl_lf.trim().is_empty() {
        if let Some(byte_idx) = old_lf.find(repl_lf) {
            let line_idx = old_lf[..byte_idx].bytes().filter(|&b| b == b'\n').count();
            let span = repl_lf.lines().count().clamp(1, 6);
            let excerpt = format_excerpt(&old_lines, line_idx, span);
            return format!(
                "Notice: the exact `replacement` text is ALREADY present at line {} (this edit may already be applied). Current lines:\n{excerpt}",
                line_idx + 1
            );
        }
        let repl_lines: Vec<&str> = repl_lf.lines().collect();
        if !repl_lines.is_empty()
            && repl_lines.len() <= old_lines.len()
            && let Some(line_idx) = (0..=(old_lines.len() - repl_lines.len())).find(|&s| {
                old_lines[s..s + repl_lines.len()]
                    .iter()
                    .zip(repl_lines.iter())
                    .all(|(a, b)| a.trim() == b.trim())
            })
        {
            let excerpt = format_excerpt(&old_lines, line_idx, repl_lines.len().clamp(1, 6));
            return format!(
                "Notice: matching `replacement` lines are ALREADY present at line {} (this edit may already be applied). Current lines:\n{excerpt}",
                line_idx + 1
            );
        }
    }

    // Find the closest matching line in the file to help the agent correct its target immediately
    let target_non_empty: Vec<&str> = target_lf
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some((best_line, best_score)) = find_closest_line(&old_lines, &target_non_empty)
        && best_score >= 0.28
    {
        let span = target_non_empty.len().clamp(1, 6);
        let excerpt = format_excerpt(&old_lines, best_line, span);
        return format!(
            "Closest matching lines in file:\n{excerpt}\nVerify the exact lines above or call `read_file` before retrying."
        );
    }

    "Re-read file to confirm exact lines.".to_string()
}

fn find_closest_line(old_lines: &[&str], target_lines: &[&str]) -> Option<(usize, f32)> {
    if old_lines.is_empty() || target_lines.is_empty() {
        return None;
    }
    // Prefer the most distinctive (longest) target line as anchor
    let anchor = target_lines
        .iter()
        .copied()
        .max_by_key(|l| l.chars().count())?;
    let anchor_grams = char_bigrams(&anchor.to_lowercase());
    if anchor_grams.is_empty() {
        return None;
    }

    let mut best: Option<(usize, f32)> = None;
    for (idx, line) in old_lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let score = dice_similarity(&anchor_grams, &char_bigrams(&trimmed.to_lowercase()));
        if best.is_none_or(|(_, s)| score > s) {
            best = Some((idx, score));
        }
    }
    best
}

fn char_bigrams(s: &str) -> HashSet<(char, char)> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 2 {
        return HashSet::new();
    }
    chars.windows(2).map(|w| (w[0], w[1])).collect()
}

fn dice_similarity(a: &HashSet<(char, char)>, b: &HashSet<(char, char)>) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f32;
    (2.0 * inter) / (a.len() + b.len()) as f32
}

fn format_excerpt(lines: &[&str], center_start: usize, span: usize) -> String {
    let from = center_start.saturating_sub(2);
    let to = (center_start + span + 2).min(lines.len());
    lines[from..to]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{:>5} | {l}", from + i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

fn leading_ws(s: &str) -> &str {
    let idx = s
        .char_indices()
        .find(|&(_, c)| !c.is_whitespace())
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    &s[..idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_indentation_tolerant_edits_succeed() {
        let src = "export const ITEMS = [\n    'One',\n    'Two',\n];\n";
        let (out, _) = apply_smart_edit(src, "  'Two',", "  'Three',").unwrap();
        assert_eq!(out, "export const ITEMS = [\n    'One',\n    'Three',\n];\n");
    }

    #[test]
    fn crlf_file_matches_lf_target_and_preserves_crlf() {
        let src = "a = 1\r\nb = 2\r\nc = 3\r\n";
        let (out, _) = apply_smart_edit(src, "b = 2\nc = 3", "b = 20\nc = 30").unwrap();
        assert_eq!(out, "a = 1\r\nb = 20\r\nc = 30\r\n");
    }

    #[test]
    fn already_applied_replacement_reports_line_and_excerpt() {
        let src = "export const PRICING_INCLUDES = [\n  'Продуктовая стратегия',\n  'Кликабельный прототип',\n  'UI/UX-дизайн',\n  'Full-stack-разработка',\n];\n";
        let err = apply_smart_edit(src, "  'UI/UX-дизай',", "  'UI/UX-дизайн',").unwrap_err();
        assert!(err.contains("ALREADY present at line 4"), "got: {err}");
        assert!(err.contains("UI/UX-дизайн"), "got: {err}");
    }

    #[test]
    fn mismatch_reports_closest_matching_lines() {
        let src = "const alpha = 1;\nconst beta = 'hello world';\nconst gamma = 3;\n";
        let err = apply_smart_edit(src, "const beta = 'hello wrld';", "const beta = 'hi';")
            .unwrap_err();
        assert!(err.contains("Closest matching lines"), "got: {err}");
        assert!(err.contains("const beta = 'hello world';"), "got: {err}");
    }
}
