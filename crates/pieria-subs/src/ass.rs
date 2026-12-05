//! ASS and SSA scripts (the SSA v4 and ASS v4+ formats). A script is a
//! header, its `[Events]` section's dialogue lines, and any other lines after the header, which
//! ASS writers put after the events. Each `Dialogue:` line has ten fields: Layer (or SSA's
//! `Marked=`), Start, End, Style, Name, MarginL, MarginR, MarginV, Effect and Text, the last
//! running to the end of the line, commas and all.

use pieria_core::{Error, Limits};

use crate::lines::Line;
use crate::{Event, Script, Subtitles, time};

/// The events and script of an ASS or SSA file, in the file's order. A dialogue line that isn't
/// UTF-8 is left out; other lines that aren't are kept with their bad bytes replaced.
pub(crate) fn parse(lines: &[Line<'_>]) -> Subtitles {
    let end = header_end(lines);
    let header = owned(lines.get(..end).unwrap_or_default());
    let mut trailer = Vec::new();
    let mut events = Vec::new();
    for line in lines.get(end..).unwrap_or_default() {
        match line.text.strip_prefix("Dialogue:") {
            Some(fields) if line.valid => {
                if let Some(mut event) = dialogue(fields) {
                    event.read_order = crate::lines::count(events.len());
                    events.push(event);
                }
            }
            Some(_) => {}
            None => trailer.push(line.text.clone().into_owned()),
        }
    }
    Subtitles {
        script: Some(Script { header, trailer }),
        events,
    }
}

/// Where the header ends: after the `Format:` line of the `[Events]` section, or, in a script
/// without one, at its first dialogue line.
fn header_end(lines: &[Line<'_>]) -> usize {
    let mut in_events = false;
    for (i, line) in lines.iter().enumerate() {
        if line.text.starts_with("Dialogue:") {
            return i;
        }
        let text = line.text.trim();
        if text.starts_with('[') {
            in_events = text.eq_ignore_ascii_case("[Events]");
        } else if in_events && text.starts_with("Format:") {
            return i.saturating_add(1);
        }
    }
    lines.len()
}

/// The event a dialogue line's fields (after `Dialogue:`) give; None if it has fewer than ten
/// fields or its times can't be read.
fn dialogue(fields: &str) -> Option<Event> {
    let fields: Vec<&str> = fields.trim_start().splitn(10, ',').collect();
    let [layer, start, end, style, name, l, r, v, effect, text] = fields.as_slice() else {
        return None;
    };
    let start = time::ass(start)?;
    let end = time::ass(end)?;
    Some(event(
        layer,
        start,
        end.saturating_sub(start),
        [style, name, l, r, v, effect],
        text,
    ))
}

/// The event a Matroska `S_TEXT/ASS` or `S_TEXT/SSA` block holds, shown from `start_ns` for
/// `duration_ns`: its fields are ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV,
/// Effect and Text (Matroska's subtitle specification, "SSA/ASS subtitles").
pub(crate) fn block(text: &str, start_ns: i64, duration_ns: i64) -> Option<Event> {
    let fields: Vec<&str> = text.splitn(9, ',').collect();
    let [order, layer, style, name, l, r, v, effect, text] = fields.as_slice() else {
        return None;
    };
    let mut event = event(
        layer,
        start_ns,
        duration_ns,
        [style, name, l, r, v, effect],
        text,
    );
    event.read_order = order.trim().parse().ok()?;
    Some(event)
}

fn event(layer: &str, start_ns: i64, duration_ns: i64, fields: [&&str; 6], text: &str) -> Event {
    let [style, name, l, r, v, effect] = fields.map(|f| (*f).to_owned());
    let layer = layer.trim();
    let layer = layer.strip_prefix("Marked=").unwrap_or(layer);
    Event {
        start_ns,
        duration_ns: duration_ns.max(0),
        read_order: 0,
        layer: layer.trim().parse().unwrap_or(0),
        style,
        name,
        margin_l: l,
        margin_r: r,
        margin_v: v,
        effect,
        text: text.trim_end_matches(['\r', '\n']).to_owned(),
    }
}

/// The script a Matroska ASS or SSA track's CodecPrivate holds: its header, with any lines
/// after the `[Events]` section's `Format:` line, dialogue included, as its trailer.
pub(crate) fn script(private: &[u8], limits: &Limits) -> Result<Script, Error> {
    let text = crate::lines::decode(private);
    let lines = crate::lines::split(&text, limits)?;
    let end = header_end(&lines);
    Ok(Script {
        header: owned(lines.get(..end).unwrap_or_default()),
        trailer: owned(lines.get(end..).unwrap_or_default()),
    })
}

fn owned(lines: &[Line<'_>]) -> Vec<String> {
    lines.iter().map(|l| l.text.clone().into_owned()).collect()
}

#[cfg(test)]
mod tests;
