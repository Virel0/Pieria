//! The bold, italic and underline flags of a script's styles, which WebVTT, having no styles,
//! puts around each cue's text.

use crate::Script;

/// What a style turns on for its whole event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
}

/// The styles of `script`'s `[V4+ Styles]` or `[V4 Styles]` section, by name, read through
/// the section's `Format:` line.
pub(crate) fn read(script: &Script) -> Vec<(String, Flags)> {
    let mut styles = Vec::new();
    let mut in_styles = false;
    let mut columns: Vec<String> = Vec::new();
    for line in &script.header {
        let line = line.trim();
        if line.starts_with('[') {
            let section = line.to_ascii_lowercase();
            in_styles = section == "[v4+ styles]" || section == "[v4 styles]";
            continue;
        }
        if !in_styles {
            continue;
        }
        if let Some(format) = line.strip_prefix("Format:") {
            columns = format
                .split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .collect();
        } else if let Some(values) = line.strip_prefix("Style:") {
            let values: Vec<&str> = values.split(',').map(str::trim).collect();
            let value = |name: &str| {
                columns
                    .iter()
                    .position(|c| c == name)
                    .and_then(|i| values.get(i).copied())
            };
            let on = |name: &str| {
                value(name)
                    .and_then(|v| v.parse::<i64>().ok())
                    .is_some_and(|v| v != 0)
            };
            let flags = Flags {
                bold: on("bold"),
                italic: on("italic"),
                underline: on("underline"),
            };
            if let Some(name) = value("name") {
                styles.push((name.to_owned(), flags));
            }
        }
    }
    styles
}

/// The flags of the style `name` (a leading `*`, an old marker, ignored), or of the `Default`
/// style when there's none of that name.
pub(crate) fn find(styles: &[(String, Flags)], name: &str) -> Flags {
    let name = name.trim().trim_start_matches('*');
    let named = |wanted: &str| styles.iter().find(|(n, _)| n == wanted).map(|&(_, f)| f);
    named(name).or_else(|| named("Default")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_flags_through_the_format_line() {
        let script = Script {
            header: [
                "[V4+ Styles]",
                "Format: Name, Fontname, Bold, Italic, Underline",
                "Style: Default,Arial,0,-1,0",
                "Style: All,Arial,1,1,1",
                "[Events]",
                "Style: Not,Arial,1,1,1",
            ]
            .map(String::from)
            .to_vec(),
            trailer: Vec::new(),
        };
        let styles = read(&script);
        let italic = Flags {
            italic: true,
            ..Flags::default()
        };
        assert_eq!(find(&styles, "Default"), italic);
        assert!(find(&styles, "*All").bold && find(&styles, "All").underline);
        assert_eq!(
            find(&styles, "Not"),
            italic,
            "unknown styles fall back to Default"
        );
        let ssa = Script {
            header: [
                "[V4 Styles]",
                "Format: Name, Bold, Italic",
                "Style: Default,-1,0",
            ]
            .map(String::from)
            .to_vec(),
            trailer: Vec::new(),
        };
        assert!(find(&read(&ssa), "Default").bold);
        assert_eq!(find(&[], "Default"), Flags::default());
    }
}
