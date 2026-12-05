//! Which of a video's attached files are fonts, and how they're offered to players: anime
//! releases carry the fonts their styled subtitles use. An attachment is a font when its stored
//! media type mentions one or its name ends as a font file's does; it's offered under its own
//! name less any folders, with a media type Pieria picks from a fixed list, never the stored one
//! as it is, so a file can't make a player treat it as something else.

/// The most fonts taken from one video.
pub const MAX_FONTS: usize = 200;

/// The media types fonts are offered as.
pub const FONT_TYPES: [&str; 6] = [
    "font/ttf",
    "font/otf",
    "font/collection",
    "font/woff",
    "font/woff2",
    "font/sfnt",
];

/// An attached font, as it's offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Font {
    /// The attachment's stream index, after the file's streams, as ffprobe numbers it; fonts
    /// are saved under a name made from it (`font12`), never their stored name.
    pub index: usize,
    /// Its stored name without folders or control characters, at most 255 characters; only
    /// ever shown or handed to a renderer, never used as a path.
    pub file_name: String,
    /// One of [`FONT_TYPES`].
    pub mime_type: &'static str,
    /// Its size in bytes.
    pub size: u64,
}

/// The fonts among a video's attachments, given as (stream index, stored name, stored media
/// type, size); at most [`MAX_FONTS`].
pub fn fonts<'a>(
    attachments: impl IntoIterator<Item = (usize, &'a str, &'a str, u64)>,
) -> Vec<Font> {
    attachments
        .into_iter()
        .filter_map(|(index, name, media_type, size)| {
            let stored_type = media_type.to_ascii_lowercase();
            let stored_name = name.to_ascii_lowercase();
            let is_font = stored_type.contains("font")
                || [".ttf", ".otf", ".ttc", ".woff", ".woff2"]
                    .iter()
                    .any(|end| stored_name.ends_with(end));
            if !is_font {
                return None;
            }
            let file_name = bare_name(name, index);
            let mime_type = font_type(&file_name.to_ascii_lowercase(), &stored_type);
            Some(Font {
                index,
                file_name,
                mime_type,
                size,
            })
        })
        .take(MAX_FONTS)
        .collect()
}

/// The type a font is offered as: from its name's ending, else from words in its stored type,
/// else `font/sfnt`.
fn font_type(name: &str, stored: &str) -> &'static str {
    const BY_NAME: [(&str, &str); 6] = [
        (".ttf", "font/ttf"),
        (".otf", "font/otf"),
        (".ttc", "font/collection"),
        (".otc", "font/collection"),
        (".woff", "font/woff"),
        (".woff2", "font/woff2"),
    ];
    const BY_TYPE: [(&str, &str); 7] = [
        ("woff2", "font/woff2"),
        ("woff", "font/woff"),
        ("collection", "font/collection"),
        ("opentype", "font/otf"),
        ("otf", "font/otf"),
        ("truetype", "font/ttf"),
        ("ttf", "font/ttf"),
    ];
    let named = BY_NAME.iter().find(|(end, _)| name.ends_with(end));
    let typed = || BY_TYPE.iter().find(|(word, _)| stored.contains(word));
    named.or_else(typed).map_or("font/sfnt", |&(_, kind)| kind)
}

/// The last part of a stored name, without folders or control characters, at most 255
/// characters, trimmed; `font{index}` when nothing's left or it's `.` or `..`.
fn bare_name(stored: &str, index: usize) -> String {
    let last = stored.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = last.chars().filter(|c| !c.is_control()).take(255).collect();
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        format!("font{index}")
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_fonts_by_type_or_name() {
        let found = fonts([
            (3, "Main.TTF", "application/x-truetype-font", 10),
            (4, "cover.jpg", "image/jpeg", 20),
            (5, "sign.otf", "application/octet-stream", 30),
            (6, "notes.txt", "text/plain", 40),
            (7, "../../etc/odd\u{7}.woff2", "font/woff2", 50),
            (8, "..", "font/sfnt", 60),
            (9, "Collection", "font/collection", 70),
        ]);
        let summary: Vec<(usize, &str, &str)> = found
            .iter()
            .map(|f| (f.index, f.file_name.as_str(), f.mime_type))
            .collect();
        assert_eq!(
            summary,
            vec![
                (3, "Main.TTF", "font/ttf"),
                (5, "sign.otf", "font/otf"),
                (7, "odd.woff2", "font/woff2"),
                (8, "font8", "font/sfnt"),
                (9, "Collection", "font/collection"),
            ]
        );
        assert!(found.iter().all(|f| FONT_TYPES.contains(&f.mime_type)));
    }

    #[test]
    fn takes_at_most_two_hundred() {
        let many = (0..300).map(|i| (i, "a.ttf", "font/ttf", 1));
        assert_eq!(fonts(many).len(), MAX_FONTS);
    }
}
