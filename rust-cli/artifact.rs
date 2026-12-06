//! Artifact contract: every required `## ` section exists and has content other than
//! HTML comments (the template's hints).

/// Validate a template fragment against standard headings and return its headings.
pub fn extension_headings(text: &str, standard: &[&str]) -> Result<Vec<String>, String> {
    let mut headings = Vec::new();
    let mut seen: std::collections::HashSet<String> =
        standard.iter().map(|h| h.to_lowercase()).collect();
    let mut current = false;
    let mut body = String::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("## ") {
            if current && !check(&format!("## x\n{body}"), &["x"]).is_empty() {
                return Err("template extension contains an empty section".into());
            }
            let name = name.trim();
            if name.is_empty() {
                return Err("template extension has an empty heading".into());
            }
            if !seen.insert(name.to_lowercase()) {
                return Err(format!("duplicate template heading: ## {name}"));
            }
            headings.push(name.to_owned());
            current = true;
            body.clear();
        } else if line.starts_with("# ") {
            return Err("template extension must not contain a top-level title".into());
        } else if !current {
            if !line.trim().is_empty() && !line.contains("<!--") && !line.contains("-->") {
                return Err("template extension has content before its first ## heading".into());
            }
        } else {
            body.push_str(line);
            body.push('\n');
        }
    }
    if headings.is_empty() {
        return Err("template extension must add at least one ## section".into());
    }
    if !check(&format!("## x\n{body}"), &["x"]).is_empty() {
        return Err("template extension contains an empty section".into());
    }
    Ok(headings)
}

/// The `## ` headings of a markdown text, in order.
pub fn headings(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect()
}

/// Problems with an artifact, one line each. Empty means the artifact is complete.
pub fn check(text: &str, required: &[&str]) -> Vec<String> {
    let text = strip_comments(text);
    // (heading in lowercase, body without whitespace); a `# ` title ends the current section
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            sections.push((h.trim().to_lowercase(), String::new()));
        } else if line.starts_with("# ") {
            sections.push((String::new(), String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line.trim());
        }
    }
    required
        .iter()
        .filter_map(
            |h| match sections.iter().find(|(name, _)| *name == h.to_lowercase()) {
                None => Some(format!("missing section: ## {h}")),
                Some((_, body)) if body.is_empty() => Some(format!("empty section: ## {h}")),
                _ => None,
            },
        )
        .collect()
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        rest = match rest[start..].find("-->") {
            Some(end) => &rest[start + end + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQ: [&str; 2] = ["Problem", "Outcome"];

    #[test]
    fn complete_artifact_passes() {
        let t = "# Intent: x\n\n## Problem\nSlow.\n\n## Outcome\n### Detail\n- fast\n";
        assert!(check(t, &REQ).is_empty());
    }

    #[test]
    fn template_hints_do_not_count_as_content() {
        let t = "## Problem\n<!-- what hurts -->\n\n## Outcome\n<!--\nmulti\nline -->\n";
        assert_eq!(
            check(t, &REQ),
            ["empty section: ## Problem", "empty section: ## Outcome"]
        );
    }

    #[test]
    fn missing_section_is_named_and_case_is_ignored() {
        assert_eq!(
            check("## problem\nx\n", &REQ),
            ["missing section: ## Outcome"]
        );
    }
}
