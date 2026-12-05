//! WebVTT cue text as ASS markup, as ffmpeg converts it: `<i>`, `<b>` and `<u>` become ASS's
//! overrides; classes, voices, languages, ruby and timestamps are dropped, keeping their text;
//! character references become their characters, `&nbsp;` ASS's hard space (`\h`). ASS's own
//! markup characters are escaped so they show as written: `{` as `\{{}` and a backslash with a
//! word joiner (U+2060) after it, so it can't start a `\N`.

/// The ASS markup for cue text with `\n` between its lines.
pub(super) fn to_ass(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
        match c {
            '<' => {
                // A tag runs to its `>`, or to the end of the text.
                let (tag, after) = rest.split_once('>').unwrap_or((rest, ""));
                rest = after;
                tag_to_ass(tag, &mut out);
            }
            '&' => match reference(rest) {
                Some((value, after)) => {
                    rest = after;
                    match value {
                        '\u{A0}' => out.push_str("\\h"),
                        other => push_escaped(other, &mut out),
                    }
                }
                None => out.push('&'),
            },
            '\n' => out.push_str("\\N"),
            other => push_escaped(other, &mut out),
        }
    }
    out
}

fn push_escaped(c: char, out: &mut String) {
    match c {
        '{' => out.push_str("\\{{}"),
        '\\' => out.push_str("\\\u{2060}"),
        other => out.push(other),
    }
}

/// `<i>`, `<b>` and `<u>`, opening or closing, as ASS overrides; other tags give nothing.
fn tag_to_ass(tag: &str, out: &mut String) {
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, tag),
    };
    let name = tag.split(['.', ' ', '\t', '\n']).next().unwrap_or_default();
    if matches!(name, "i" | "b" | "u") {
        out.push_str("{\\");
        out.push_str(name);
        out.push(if closing { '0' } else { '1' });
        out.push('}');
    }
}

/// The character reference at the start of `text` (after its `&`), and what follows its `;`:
/// the named ones WebVTT's first specification listed, `&quot;` and `&apos;`, and numeric ones.
fn reference(text: &str) -> Option<(char, &str)> {
    let (end, _) = text.char_indices().take(12).find(|&(_, c)| c == ';')?;
    let (name, rest) = text.split_at_checked(end)?;
    let value = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => '\u{A0}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|&c| c != '\0')?
        }
    };
    Some((value, rest.get(1..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_tags_into_overrides_and_drops_the_rest() {
        assert_eq!(
            to_ass(
                "<v Bob>Hello</v> <c.yellow>col</c> <i>it</i> <b>b</b> <u>u</u>\n<ruby>漢<rt>kan</rt></ruby> <00:01.500>k <lang en>en</lang>"
            ),
            "Hello col {\\i1}it{\\i0} {\\b1}b{\\b0} {\\u1}u{\\u0}\\N漢kan k en"
        );
        // A tag cut short by the end of the text is still a tag, as the spec's tokenizer reads it.
        assert_eq!(to_ass("open <i"), "open {\\i1}");
    }

    #[test]
    fn reads_references_and_escapes_ass_markup() {
        assert_eq!(
            to_ass("&amp; &lt;x&gt; &nbsp;nb &quot;&#39;&#x41; &eacute; & ;"),
            "& <x> \\hnb \"'A &eacute; & ;"
        );
        assert_eq!(to_ass("{\\i1}x\\N"), "\\{{}\\\u{2060}i1}x\\\u{2060}N");
        assert_eq!(to_ass("&#123;&#0;"), "\\{{}&#0;");
    }
}
