//! A script's styles and settings, as its `[V4+ Styles]` (or SSA's `[V4 Styles]`) and
//! `[Script Info]` sections give them: what a renderer draws each event with, and the bold,
//! italic and underline flags WebVTT, having no styles, puts around each cue's text.

use crate::Script;

/// One style of a script, read through its section's `Format:` line. A column the line doesn't
/// name, or a value that isn't a number where one is wanted, takes the value
/// [`Style::default`] gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    /// Its name, which events give in their Style field.
    pub name: String,
    /// The font family it asks for.
    pub font_name: String,
    /// The font's size, in the script's pixels (its `PlayResY`).
    pub font_size: f64,
    /// The fill's colour, as ASS writes colours: 0xAABBGGRR, alpha 0 opaque and 0xFF clear.
    pub primary: u32,
    /// The colour karaoke fills with before its time.
    pub secondary: u32,
    /// The outline's colour (SSA's TertiaryColour).
    pub outline_colour: u32,
    /// The shadow's colour (BackColour).
    pub back: u32,
    /// Whether the text is bold.
    pub bold: bool,
    /// Whether the text is italic.
    pub italic: bool,
    /// Whether the text is underlined.
    pub underline: bool,
    /// Whether the text is struck out.
    pub strike_out: bool,
    /// Horizontal scale, in percent.
    pub scale_x: f64,
    /// Vertical scale, in percent.
    pub scale_y: f64,
    /// Extra space between letters, in the script's pixels.
    pub spacing: f64,
    /// Rotation, in degrees.
    pub angle: f64,
    /// 1 for an outline and shadow, 3 for an opaque box.
    pub border_style: i64,
    /// The outline's width, in the script's pixels.
    pub outline: f64,
    /// The shadow's distance, in the script's pixels.
    pub shadow: f64,
    /// Where the text sits, as a numeric keypad lays out 1 to 9: 1 bottom left, 5 centre, 9 top
    /// right. SSA's own numbers (1 to 3, plus 4 for the top, plus 8 for the middle) are turned
    /// into these.
    pub alignment: u8,
    /// Left margin, in the script's pixels.
    pub margin_l: i64,
    /// Right margin.
    pub margin_r: i64,
    /// Vertical margin: from the bottom for bottom text, from the top for top text.
    pub margin_v: i64,
    /// The Windows character set the font was chosen for.
    pub encoding: i64,
}

impl Default for Style {
    /// The style of an event whose style the script doesn't define: Arial 18, white with a
    /// black outline 2 wide and a shadow 2 deep, bottom centre, margins of 20.
    fn default() -> Self {
        Self {
            name: "Default".to_owned(),
            font_name: "Arial".to_owned(),
            font_size: 18.0,
            primary: 0x00FF_FFFF,
            secondary: 0x00FF_FF00,
            outline_colour: 0,
            back: 0,
            bold: false,
            italic: false,
            underline: false,
            strike_out: false,
            scale_x: 100.0,
            scale_y: 100.0,
            spacing: 0.0,
            angle: 0.0,
            border_style: 1,
            outline: 2.0,
            shadow: 2.0,
            alignment: 2,
            margin_l: 20,
            margin_r: 20,
            margin_v: 20,
            encoding: 1,
        }
    }
}

/// What a style turns on for its whole event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Flags {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
}

/// The settings of a script's `[Script Info]` section that change how it's drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// The width of the script's own frame, which positions and sizes are given in.
    pub play_res_x: u32,
    /// Its height.
    pub play_res_y: u32,
    /// How long lines wrap: 0 balanced with the top line wider, 1 at the end of the line, 2 not
    /// at all, 3 balanced with the bottom line wider.
    pub wrap_style: u8,
    /// Whether outline and shadow sizes scale with the frame, as text does.
    pub scaled_border_and_shadow: bool,
}

/// The `[Script Info]` settings of `script`. Without `PlayResX` or `PlayResY` the frame is
/// 384×288; with one, the other follows at 4:3, except that 1280 wide goes with 1024 high, as
/// renderers have long read them. A wrap style outside 0 to 3 is 0.
pub fn info(script: &Script) -> Info {
    let keys = ["playresx", "playresy", "wrapstyle", "scaledborderandshadow"];
    let [x, y, wrap, scaled] = info_values(script, keys);
    let size = |v: Option<&str>| {
        v.and_then(|v| leading_number(v).parse::<u32>().ok())
            .filter(|&v| v > 0)
    };
    let (play_res_x, play_res_y) = match (size(x), size(y)) {
        (Some(x), Some(y)) => (x, y),
        (Some(1280), None) => (1280, 1024),
        (Some(x), None) => (x, x.saturating_mul(3) / 4),
        (None, Some(1024)) => (1280, 1024),
        (None, Some(y)) => (y.saturating_mul(4) / 3, y),
        (None, None) => (384, 288),
    };
    let wrap_style = wrap
        .and_then(|w| leading_number(w).parse::<u8>().ok())
        .filter(|&w| w <= 3)
        .unwrap_or(0);
    let scaled_border_and_shadow = scaled.is_some_and(|v| v.eq_ignore_ascii_case("yes"));
    Info {
        play_res_x: play_res_x.max(1),
        play_res_y: play_res_y.max(1),
        wrap_style,
        scaled_border_and_shadow,
    }
}

/// The values of `keys` (lower case) in `script`'s `[Script Info]` section, the last of each
/// where one is given twice; keys are matched without case.
fn info_values<'a, const N: usize>(script: &'a Script, keys: [&str; N]) -> [Option<&'a str>; N] {
    let mut values = [None; N];
    let mut in_info = false;
    for line in &script.header {
        let line = line.trim();
        if line.starts_with('[') {
            in_info = line.eq_ignore_ascii_case("[Script Info]");
            continue;
        }
        let Some((key, value)) = line.split_once(':').filter(|_| in_info) else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if let Some(i) = keys.iter().position(|k| *k == key)
            && let Some(slot) = values.get_mut(i)
        {
            *slot = Some(value.trim());
        }
    }
    values
}

/// The Y'CbCr matrix a script's colours are meant to be coded with, as its `YCbCr Matrix`
/// setting names it (`TV.601`, `PC.709` and the like: a matrix, and TV for the narrow range or
/// PC for the full one), so that they match the video's colours where it was made. Renderers
/// made for VSFilter's scripts code colours with BT.601's narrow range where the setting is
/// missing; libass, through ffmpeg, does so too for values it doesn't know
/// (`docs/observations/subtitle-burn-in.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YcbcrMatrix {
    /// `None`: the video's own matrix and range.
    Video,
    /// BT.601's (`TV.601`, `PC.601`), and where the setting is missing or unknown.
    Bt601 {
        /// Whether the full range (`PC`) rather than the narrow one (`TV`).
        full_range: bool,
    },
    /// BT.709's (`TV.709`, `PC.709`).
    Bt709 {
        /// Whether the full range.
        full_range: bool,
    },
    /// The FCC's of 47 CFR 73.682 (`TV.FCC`, `PC.FCC`): KR 0.30, KB 0.11.
    Fcc {
        /// Whether the full range.
        full_range: bool,
    },
    /// SMPTE 240M's (`TV.240M`, `PC.240M`): KR 0.212, KB 0.087.
    Smpte240m {
        /// Whether the full range.
        full_range: bool,
    },
}

/// The `YCbCr Matrix` setting of `script` ([`YcbcrMatrix`]).
pub fn ycbcr_matrix(script: &Script) -> YcbcrMatrix {
    let [value] = info_values(script, ["ycbcr matrix"]);
    let value = value.unwrap_or_default().to_ascii_lowercase();
    if value == "none" {
        return YcbcrMatrix::Video;
    }
    let (range, matrix) = value.split_once('.').unwrap_or_default();
    let full_range = match range {
        "tv" => false,
        "pc" => true,
        _ => return YcbcrMatrix::Bt601 { full_range: false },
    };
    match matrix {
        "601" => YcbcrMatrix::Bt601 { full_range },
        "709" => YcbcrMatrix::Bt709 { full_range },
        "fcc" => YcbcrMatrix::Fcc { full_range },
        "240m" => YcbcrMatrix::Smpte240m { full_range },
        _ => YcbcrMatrix::Bt601 { full_range: false },
    }
}

/// The styles of `script`'s `[V4+ Styles]` or `[V4 Styles]` section, in the script's order,
/// read through the section's `Format:` line.
pub fn styles(script: &Script) -> Vec<Style> {
    let mut styles = Vec::new();
    each_style(script, |value, ssa| {
        if let Some(style) = style(value, ssa) {
            styles.push(style);
        }
    });
    styles
}

/// Calls `f` with each style line of `script`'s styles section, as a lookup of its values by
/// column name, and whether the section is SSA's.
fn each_style<'a>(script: &'a Script, mut f: impl FnMut(&dyn Fn(&str) -> Option<&'a str>, bool)) {
    let mut section = None;
    let mut columns: Vec<String> = Vec::new();
    for line in &script.header {
        let line = line.trim();
        if line.starts_with('[') {
            let name = line.to_ascii_lowercase();
            section = match name.as_str() {
                "[v4+ styles]" => Some(false),
                "[v4 styles]" => Some(true),
                _ => None,
            };
            continue;
        }
        let Some(ssa) = section else {
            continue;
        };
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
            f(&value, ssa);
        }
    }
}

/// One style from its values by column name; None without a name.
fn style<'a>(value: &dyn Fn(&str) -> Option<&'a str>, ssa: bool) -> Option<Style> {
    let base = Style::default();
    let number = |name: &str, default: f64| {
        value(name)
            .and_then(|v| leading_number(v).parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    let whole = |name: &str, default: i64| {
        value(name)
            .and_then(|v| leading_number(v).parse::<i64>().ok())
            .unwrap_or(default)
    };
    let on = |name: &str| whole(name, 0) != 0;
    let colour_of = |name: &str, default: u32| value(name).map_or(default, colour);
    let alignment = whole("alignment", 2);
    let alignment = if ssa {
        from_ssa_alignment(alignment)
    } else {
        u8::try_from(alignment).ok().filter(|a| (1..=9).contains(a))
    };
    Some(Style {
        name: value("name")?.to_owned(),
        font_name: value("fontname").map_or(base.font_name, str::to_owned),
        font_size: number("fontsize", base.font_size),
        primary: colour_of("primarycolour", base.primary),
        secondary: colour_of("secondarycolour", base.secondary),
        outline_colour: value("outlinecolour")
            .or_else(|| value("tertiarycolour"))
            .map_or(base.outline_colour, colour),
        back: colour_of("backcolour", base.back),
        bold: on("bold"),
        italic: on("italic"),
        underline: on("underline"),
        strike_out: on("strikeout"),
        scale_x: number("scalex", base.scale_x),
        scale_y: number("scaley", base.scale_y),
        spacing: number("spacing", base.spacing),
        angle: number("angle", base.angle),
        border_style: whole("borderstyle", base.border_style),
        outline: number("outline", base.outline).max(0.0),
        shadow: number("shadow", base.shadow).max(0.0),
        alignment: alignment.unwrap_or(base.alignment),
        margin_l: whole("marginl", base.margin_l),
        margin_r: whole("marginr", base.margin_r),
        margin_v: whole("marginv", base.margin_v),
        encoding: whole("encoding", base.encoding),
    })
}

/// SSA's alignment (1 to 3 across, plus 4 for the top or 8 for the middle) as a keypad number.
fn from_ssa_alignment(value: i64) -> Option<u8> {
    let across = u8::try_from(value & 3).ok().filter(|&a| a > 0)?;
    Some(match value {
        v if v & 4 != 0 => across + 6,
        v if v & 8 != 0 => across + 3,
        _ => across,
    })
}

/// The number at the start of `value`: an optional sign, digits and a decimal part.
fn leading_number(value: &str) -> &str {
    let value = value.trim();
    let sign = usize::from(value.starts_with(['-', '+']));
    let mut seen_point = false;
    let end = value
        .char_indices()
        .skip(sign)
        .find(|&(_, c)| {
            let point = c == '.' && !seen_point;
            seen_point |= point;
            !(c.is_ascii_digit() || point)
        })
        .map_or(value.len(), |(i, _)| i);
    value.get(..end).unwrap_or_default()
}

/// An ASS colour or alpha value as 0xAABBGGRR: `&H` and hexadecimal digits, with or without
/// the `&`s around them, or a decimal number; 0 when it's neither. Digits past the eighth are
/// ignored.
pub fn colour(value: &str) -> u32 {
    let value = value.trim().trim_start_matches('&');
    let hex = value.strip_prefix(['H', 'h']);
    let (digits, radix) = match hex {
        Some(rest) => (rest, 16),
        None => (value, 10),
    };
    let end = digits
        .char_indices()
        .find(|&(_, c)| !c.is_digit(radix))
        .map_or(digits.len(), |(i, _)| i);
    let digits = digits.get(..end).unwrap_or_default();
    if radix == 16 {
        let digits = digits.get(..8).unwrap_or(digits);
        u32::from_str_radix(digits, 16).unwrap_or(0)
    } else {
        leading_number(value).parse::<i64>().map_or(0, |v| v as u32)
    }
}

/// The flags of every style of `script`, by name.
pub(crate) fn read(script: &Script) -> Vec<(String, Flags)> {
    // WebVTT output keeps its own reading of the flags, a whole number other than 0 being on,
    // so converting a file gives what it always has.
    let mut flags = Vec::new();
    each_style(script, |value, _| {
        let on = |name: &str| {
            value(name)
                .and_then(|v| v.parse::<i64>().ok())
                .is_some_and(|v| v != 0)
        };
        if let Some(name) = value("name") {
            let style = Flags {
                bold: on("bold"),
                italic: on("italic"),
                underline: on("underline"),
            };
            flags.push((name.to_owned(), style));
        }
    });
    flags
}

/// The flags of the style `name` (a leading `*`, an old marker, ignored), or of the `Default`
/// style when there's none of that name.
pub(crate) fn find(styles: &[(String, Flags)], name: &str) -> Flags {
    let name = name.trim().trim_start_matches('*');
    let named = |wanted: &str| styles.iter().find(|(n, _)| n == wanted).map(|&(_, f)| f);
    named(name).or_else(|| named("Default")).unwrap_or_default()
}

#[cfg(test)]
mod tests;
