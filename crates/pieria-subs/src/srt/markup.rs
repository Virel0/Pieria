//! SubRip's HTML-like tags as ASS markup, as ffmpeg converts them, which Melete's output has
//! always had: `<i>`, `<b>`, `<u>` and `<s>` become `{\i1}`…`{\i0}` and the like, `<font>`'s
//! colour, size and face become `\c`, `\fs` and `\fn` (put back to the enclosing `<font>`'s
//! when it closes), `<br>` a line break, and any other well-formed tag is dropped. ASS override
//! blocks are kept only from the first one that sets an alignment (`{\an8}`) on, the one kind
//! SubRip files commonly carry on purpose; other braces are text, escaped as `\{`.

use crate::colours;

/// The ASS markup for SubRip text with `\n` between its lines.
pub(super) fn to_ass(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fonts: Vec<Vec<Attribute>> = Vec::new();
    let mut aligned = false;
    let mut rest = text;
    // Once no `}` is left, later braces don't search the rest of the text for one again.
    let mut closes = true;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some((tag, after)) = Tag::read(rest)
        {
            tag.apply(&mut fonts, &mut out);
            rest = after;
            continue;
        }
        let block = (closes && rest.starts_with("{\\")).then(|| rest.split_once('}'));
        closes &= block != Some(None);
        if let Some((block, after)) = block.flatten() {
            let alignment = block
                .strip_prefix("{\\an")
                .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
            aligned |= alignment;
            if aligned {
                out.push_str(block);
                out.push('}');
            }
            rest = after;
            continue;
        }
        if c == '{' {
            // Braces that aren't an override block are text: escaped, as WebVTT text is.
            out.push_str("\\{");
        } else if c == '\n' {
            out.push_str("\\N");
        } else {
            out.push(c);
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
    out
}

/// A tag: `<name attributes>` or `</name>`.
struct Tag<'a> {
    name: String,
    closing: bool,
    attributes: &'a str,
}

impl<'a> Tag<'a> {
    /// The tag at the start of `text` and what follows it: a name of ASCII letters and digits,
    /// then `>`, or white space and attributes without a `<` up to the `>`.
    fn read(text: &'a str) -> Option<(Self, &'a str)> {
        let body = text.strip_prefix('<')?;
        let (closing, body) = match body.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, body),
        };
        let length = body.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let (name, after) = body.split_at_checked(length)?;
        if name.is_empty() || !after.starts_with(['>', ' ', '\t']) {
            return None;
        }
        // Up to the first of either, so a tag that never closes isn't searched past the next.
        let (attributes, rest) = after.split_at_checked(after.find(['<', '>'])?)?;
        let rest = rest.strip_prefix('>')?;
        let tag = Self {
            name: name.to_ascii_lowercase(),
            closing,
            attributes,
        };
        Some((tag, rest))
    }

    fn apply(&self, fonts: &mut Vec<Vec<Attribute>>, out: &mut String) {
        let on = if self.closing { '0' } else { '1' };
        match self.name.as_str() {
            "i" | "b" | "u" | "s" => {
                out.push_str("{\\");
                out.push_str(&self.name);
                out.push(on);
                out.push('}');
            }
            "br" => out.push_str("\\N"),
            "font" if self.closing => close_font(fonts, out),
            "font" => {
                let font = attributes(self.attributes);
                for attribute in &font {
                    attribute.write(out);
                }
                fonts.push(font);
            }
            _ => {}
        }
    }
}

/// What a `<font>` tag sets.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Attribute {
    Size(u32),
    /// 0xBBGGRR.
    Colour(u32),
    Face(String),
}

impl Attribute {
    fn write(&self, out: &mut String) {
        let tag = match self {
            Self::Size(size) => format!("{{\\fs{size}}}"),
            Self::Colour(bgr) => format!("{{\\c&H{bgr:X}&}}"),
            Self::Face(face) => format!("{{\\fn{face}}}"),
        };
        out.push_str(&tag);
    }

    /// Which of the three it is, for finding the enclosing tag's value.
    fn kind(&self) -> u8 {
        match self {
            Self::Size(_) => 0,
            Self::Colour(_) => 1,
            Self::Face(_) => 2,
        }
    }
}

/// The attributes of a `<font>` tag that set something valid, in their order: `name=value`
/// pairs, the value in double quotes or up to the next white space.
fn attributes(mut text: &str) -> Vec<Attribute> {
    let mut found = Vec::new();
    loop {
        text = text.trim_start();
        let Some((name, rest)) = text.split_once('=') else {
            break;
        };
        let (value, rest) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_once([' ', '\t']).unwrap_or((rest, "")),
        };
        text = rest;
        // A name holding white space is a word before it, not this attribute's name.
        if name.contains([' ', '\t']) {
            continue;
        }
        let attribute = match name.to_ascii_lowercase().as_str() {
            "size" => size(value).map(Attribute::Size),
            "color" => colours::parse(value).map(|rgb| Attribute::Colour(colours::to_bgr(rgb))),
            "face" => Some(Attribute::Face(value.to_owned())),
            _ => None,
        };
        found.extend(attribute);
    }
    found
}

/// A font size: digits, after a sign that's ignored.
fn size(value: &str) -> Option<u32> {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    digits.get(..end)?.parse().ok()
}

/// Closes the innermost `<font>`: each thing it set goes back to the enclosing tag's value, or
/// to the style's, in the order size, colour, face.
fn close_font(fonts: &mut Vec<Vec<Attribute>>, out: &mut String) {
    let Some(closed) = fonts.pop() else {
        return;
    };
    for kind in 0..3 {
        if !closed.iter().any(|a| a.kind() == kind) {
            continue;
        }
        let outer = fonts
            .iter()
            .rev()
            .find_map(|font| font.iter().find(|a| a.kind() == kind));
        match outer {
            Some(attribute) => attribute.write(out),
            None => out.push_str(
                ["{\\fs}", "{\\c}", "{\\fn}"]
                    .get(usize::from(kind))
                    .copied()
                    .unwrap_or_default(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_tags_into_overrides() {
        assert_eq!(
            to_ass("Hello <i>there</i>, <B>bold</B>\n<u>u</u> <s>s</s>"),
            "Hello {\\i1}there{\\i0}, {\\b1}bold{\\b0}\\N{\\u1}u{\\u0} {\\s1}s{\\s0}"
        );
        assert_eq!(to_ass("a<br>b"), "a\\Nb");
        assert_eq!(to_ass("<v Bob>x</v> <ruby>r<rt>t</rt></ruby>"), "x rt");
        // Not tags: kept as they are.
        assert_eq!(to_ass("<c.x>c a<b <3 > 1 < 2"), "<c.x>c a<b  1 < 2");
    }

    #[test]
    fn fonts_set_and_restore() {
        assert_eq!(
            to_ass("<font size=\"20\" face=\"Arial\" color=\"red\">a</font>"),
            "{\\fs20}{\\fnArial}{\\c&HFF&}a{\\fs}{\\c}{\\fn}"
        );
        assert_eq!(
            to_ass("<font color=red>a<font color=blue>b</font>c</font>d"),
            "{\\c&HFF&}a{\\c&HFF0000&}b{\\c&HFF&}c{\\c}d"
        );
        assert_eq!(
            to_ass("<font color=\"#12345\" size=abc>x</font> <font color='red'>q</font>"),
            "x q"
        );
        assert_eq!(
            to_ass("<font size=\"+2\">p</font></font>"),
            "{\\fs2}p{\\fs}"
        );
    }

    #[test]
    fn keeps_overrides_only_from_an_alignment_on() {
        assert_eq!(to_ass("{\\b1}x {\\pos(1,2)}y"), "x y");
        assert_eq!(
            to_ass("{\\pos(1,2)}p {\\an8}m {\\i1}q"),
            "p {\\an8}m {\\i1}q"
        );
        assert_eq!(to_ass("{braces} {\\a6}l {\\b1"), "\\{braces} l \\{\\b1");
    }
}
