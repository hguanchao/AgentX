/// Reads `KEY=value` from a dotenv-style file, preserving simple values.
pub(crate) fn get_value(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let Some((_, name, value)) = split_assignment(line) else {
            continue;
        };
        if name == key {
            let trimmed = value.trim();
            let unquoted = if trimmed.len() >= 2
                && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
                    || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
            {
                &trimmed[1..trimmed.len() - 1]
            } else {
                trimmed
            };
            return Some(unquoted.to_string());
        }
    }
    None
}

/// Replaces an existing key in place or appends it, keeping comments/other lines.
pub(crate) fn set_value(content: &str, key: &str, value: &str) -> String {
    let eol = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in content.lines() {
        if let Some((prefix, name, _)) = split_assignment(line) {
            if name == key {
                if !replaced {
                    lines.push(format!("{prefix}{key}={value}"));
                    replaced = true;
                }
                continue;
            }
        }
        lines.push(line.to_string());
    }
    if !replaced {
        lines.push(format!("{key}={value}"));
    }
    let mut output = lines.join(eol);
    if !output.is_empty() {
        output.push_str(eol);
    }
    output
}

/// Returns (indentation/export prefix, key, raw value slice).
fn split_assignment(line: &str) -> Option<(&str, &str, &str)> {
    let indent_len = line.len() - line.trim_start().len();
    let trimmed = line.trim_start();
    let (prefix_len, rest) = if let Some(after) = trimmed.strip_prefix("export ") {
        (indent_len + "export ".len(), after)
    } else {
        (indent_len, trimmed)
    };
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    Some((&line[..prefix_len], name, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_in_place_and_keeps_comments() {
        let input = "# comment\nGEMINI_API_KEY=old\nGOOGLE_CLOUD_PROJECT=p\n\nexport OTHER=1\n";
        let output = set_value(input, "GEMINI_API_KEY", "new-key");
        assert!(output.contains("# comment"));
        assert!(output.contains("GEMINI_API_KEY=new-key"));
        assert!(output.contains("GOOGLE_CLOUD_PROJECT=p"));
        assert!(output.contains("\nexport OTHER=1\n"));
        assert_eq!(
            get_value(&output, "GEMINI_API_KEY").as_deref(),
            Some("new-key")
        );
        assert_eq!(get_value(&output, "OTHER").as_deref(), Some("1"));
    }

    #[test]
    fn appends_missing_key_and_handles_crlf() {
        let input = "A=1\r\nB=2\r\n";
        let output = set_value(input, "C", "3");
        assert_eq!(output, "A=1\r\nB=2\r\nC=3\r\n");
    }

    #[test]
    fn duplicate_keys_are_collapsed() {
        let output = set_value("A=1\nA=2\n", "A", "9");
        assert_eq!(output, "A=9\n");
    }
}
