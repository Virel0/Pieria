//! 3GPP timed text, MP4's `tx3g` subtitles (3GPP TS 26.245). The sample description gives the
//! default style, alignment and fonts (section 5.16), which become the script's Default style;
//! each sample is a 16-bit length, that many bytes of text (UTF-8, or UTF-16 after a big-endian
//! byte-order mark), then modifier boxes (section 5.17). Of those, `styl`'s style records,
//! which bold, italicise, underline, resize or colour runs of characters, become ASS overrides,
//! as ffmpeg writes them; highlighting, karaoke, links, text boxes, blinking and wrapping
//! aren't read.

use pieria_core::{Error, Limits};

use crate::ass_out::EVENT_FORMAT;
use crate::lines::count;
use crate::{Event, Script, Subtitles, in_start_order};

/// One sample of a `tx3g` track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample<'a> {
    /// When it's shown, in nanoseconds.
    pub start_ns: i64,
    /// For how long, in nanoseconds.
    pub duration_ns: i64,
    /// Its data.
    pub data: &'a [u8],
}

/// A style record (section 5.16): the fields after the character range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Style {
    font: u16,
    /// Bold 1, italic 2, underline 4.
    face: u8,
    size: u8,
    rgba: [u8; 4],
}

impl Style {
    fn read(record: &[u8]) -> Option<Self> {
        let &[font_hi, font_lo, face, size, r, g, b, a] = record.get(..8)? else {
            return None;
        };
        Some(Self {
            font: u16::from_be_bytes([font_hi, font_lo]),
            face,
            size,
            rgba: [r, g, b, a],
        })
    }

    /// The colour as ASS writes it, `&HAABBGGRR` with its alpha turned to transparency.
    fn ass_colour(self) -> u32 {
        let [r, g, b, a] = self.rgba.map(u32::from);
        (255 - a) << 24 | b << 16 | g << 8 | r
    }
}

/// The subtitles of a `tx3g` track whose sample description's data, after its data reference
/// index, is `entry`, from its `samples`, within `limits`. Empty samples, which clear the
/// screen between events, and samples whose text isn't valid are left out.
pub fn from_tx3g<'a>(
    entry: &[u8],
    samples: impl IntoIterator<Item = Sample<'a>>,
    limits: &Limits,
) -> Result<Subtitles, Error> {
    let fixed = entry.get(..30).ok_or(Error::Truncated {
        at: count(entry.len()),
    })?;
    let (justify, rest) = fixed.split_at(4).1.split_at(2);
    let (background, rest) = rest.split_at(4);
    let default = rest
        .get(12..)
        .and_then(Style::read)
        .ok_or(Error::Truncated { at: 30 })?;
    let fonts = font_table(entry.get(30..).unwrap_or_default());
    let mut events = Vec::new();
    for sample in samples {
        limits.elements(count(events.len()).saturating_add(1), 0)?;
        if let Some(text) = sample_text(sample.data, default, &fonts) {
            events.push(Event::plain(sample.start_ns, sample.duration_ns, text));
        }
    }
    let background = Style {
        rgba: background.try_into().unwrap_or([0; 4]),
        ..default
    };
    let header = header(justify, default, background.ass_colour(), &fonts);
    Ok(Subtitles {
        script: Some(Script {
            header,
            trailer: Vec::new(),
        }),
        events: in_start_order(events),
    })
}

/// The script header for the sample description's defaults: its font, size, colours, face and
/// alignment as the Default style.
fn header(justify: &[u8], default: Style, background: u32, fonts: &[(u16, String)]) -> Vec<String> {
    let font = fonts
        .iter()
        .find(|(id, _)| *id == default.font)
        .map_or("Arial", |(_, name)| name.as_str());
    let flag = |bit: u8| if default.face & bit != 0 { -1 } else { 0 };
    // Horizontal: 0 left, 1 centre, -1 right; vertical: 0 top, 1 middle, -1 bottom.
    let column = match justify.first() {
        Some(0) => 1,
        Some(0xFF) => 3,
        _ => 2,
    };
    let row = match justify.get(1) {
        Some(0) => 6,
        Some(1) => 3,
        _ => 0,
    };
    let primary = default.ass_colour();
    let style = format!(
        "Style: Default,{font},{},&H{primary:x},&H{primary:x},&H{background:x},&H{background:x},\
         {},{},{},0,100,100,0,0,1,1,0,{},10,10,10,1",
        default.size,
        flag(1),
        flag(2),
        flag(4),
        column + row
    );
    let mut lines: Vec<String> = crate::ass_out::DEFAULT_HEADER
        .iter()
        .map(|&l| l.to_owned())
        .collect();
    if let Some(line) = lines.iter_mut().find(|l| l.starts_with("Style: ")) {
        *line = style;
    }
    lines.push(EVENT_FORMAT.to_owned());
    lines
}

/// The boxes in `data`: each one's type and body.
fn boxes(mut data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    while let Some((&[s0, s1, s2, s3, t0, t1, t2, t3], rest)) = data.split_first_chunk::<8>() {
        let size = usize::try_from(u32::from_be_bytes([s0, s1, s2, s3])).unwrap_or(usize::MAX);
        let Some(body) = rest.get(..size.saturating_sub(8)).filter(|_| size >= 8) else {
            break;
        };
        found.push(([t0, t1, t2, t3], body));
        data = rest.get(body.len()..).unwrap_or_default();
    }
    found
}

/// The font table (`ftab`) among the sample description's boxes: font IDs and names.
fn font_table(data: &[u8]) -> Vec<(u16, String)> {
    let Some((_, body)) = boxes(data).into_iter().find(|(kind, _)| kind == b"ftab") else {
        return Vec::new();
    };
    let mut fonts = Vec::new();
    let mut rest = body.get(2..).unwrap_or_default();
    while let Some((&[hi, lo, length], after)) = rest.split_first_chunk::<3>() {
        let Some(name) = after.get(..usize::from(length)) else {
            break;
        };
        fonts.push((
            u16::from_be_bytes([hi, lo]),
            String::from_utf8_lossy(name).into_owned(),
        ));
        rest = after.get(name.len()..).unwrap_or_default();
    }
    fonts
}

/// A sample's text in ASS markup, with its style records as overrides; None when it's empty
/// or not valid in its encoding.
fn sample_text(data: &[u8], default: Style, fonts: &[(u16, String)]) -> Option<String> {
    let (&length, rest) = data.split_first_chunk::<2>()?;
    let length = usize::from(u16::from_be_bytes(length));
    let (bytes, modifiers) = rest.split_at_checked(length)?;
    let text = match bytes {
        [0xFE, 0xFF, utf16 @ ..] => {
            let units = utf16
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&p| u16::from_be_bytes(p));
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?
        }
        _ => std::str::from_utf8(bytes).ok()?.to_owned(),
    };
    if text.is_empty() {
        return None;
    }
    let runs: Vec<(usize, usize, Style)> = boxes(modifiers)
        .into_iter()
        .filter(|(kind, _)| kind == b"styl")
        .flat_map(|(_, body)| body.get(2..).unwrap_or_default().as_chunks::<12>().0)
        .filter_map(|&[s0, s1, e0, e1, ref style @ ..]| {
            let start = usize::from(u16::from_be_bytes([s0, s1]));
            let end = usize::from(u16::from_be_bytes([e0, e1]));
            Some((start, end, Style::read(style)?))
        })
        .collect();
    Some(styled(&text, &runs, default, fonts))
}

/// `text` with each run's overrides where it starts and `{\r}` where it ends, positions
/// counting characters.
fn styled(
    text: &str,
    runs: &[(usize, usize, Style)],
    default: Style,
    fonts: &[(u16, String)],
) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.chars().enumerate() {
        if at > 0 && runs.iter().any(|&(start, end, _)| end == at && end > start) {
            out.push_str("{\\r}");
        }
        for &(_, _, style) in runs
            .iter()
            .filter(|&&(start, end, _)| start == at && end > start)
        {
            overrides(style, default, fonts, &mut out);
        }
        match c {
            '\n' => out.push_str("\\N"),
            '{' => out.push_str("\\{{}"),
            '\\' => out.push_str("\\\u{2060}"),
            other => out.push(other),
        }
    }
    out
}

/// The overrides that set `style` where it differs from `default`, in ffmpeg's order: face,
/// size, colour, transparency, then font.
fn overrides(style: Style, default: Style, fonts: &[(u16, String)], out: &mut String) {
    for (bit, tag) in [(1, 'b'), (2, 'i'), (4, 'u')] {
        if style.face & bit != default.face & bit {
            let on = if style.face & bit != 0 { 1 } else { 0 };
            out.push_str(&format!("{{\\{tag}{on}}}"));
        }
    }
    if style.size != default.size {
        out.push_str(&format!("{{\\fs{}}}", style.size));
    }
    if style.rgba.get(..3) != default.rgba.get(..3) {
        out.push_str(&format!("{{\\1c&H{:X}&}}", style.ass_colour() & 0xFF_FFFF));
    }
    if style.rgba.get(3) != default.rgba.get(3) {
        out.push_str(&format!("{{\\1a&H{:02X}&}}", style.ass_colour() >> 24));
    }
    if style.font != default.font
        && let Some((_, name)) = fonts.iter().find(|(id, _)| *id == style.font)
    {
        out.push_str(&format!("{{\\fn{name}}}"));
    }
}

#[cfg(test)]
mod tests;
