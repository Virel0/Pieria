//! Colour for host HEVC fragments. Preserve MP4 boxes as stored. For Matroska
//! reverse the conversion documented in `matroska/colour.rs` (RFC 9559 Colour,
//! H.265 D.2.28 and D.2.35). In-band SEI remains part of the video samples.

use pieria_core::Error;
use pieria_fmp4::ExtraBox;
use pieria_probe::Colour;

use super::unsupported;

fn invalid() -> Error {
    unsupported("incomplete or unrepresentable HEVC colour metadata")
}

pub(super) fn mp4(
    entry: &pieria_mp4::Entry,
    colour: Option<Colour>,
) -> Result<Vec<ExtraBox>, Error> {
    let mut boxes = Vec::new();
    if let Some(body) = entry.atom(b"colr") {
        match body {
            [b'n', b'c', b'l', b'x', ..] if body.len() == 11 => (),
            [b'n', b'c', b'l', b'c', ..] if body.len() == 10 => (),
            _ => return Err(invalid()),
        }
        boxes.push(ExtraBox {
            kind: *b"colr",
            body: body.to_vec(),
        });
    } else if let Some(c) = colour {
        boxes.push(nclx(c));
    }
    for (kind, len) in [(*b"mdcv", 24), (*b"clli", 4), (*b"pasp", 8)] {
        if let Some(body) = entry.atom(&kind) {
            if body.len() != len {
                return Err(invalid());
            }
            boxes.push(ExtraBox {
                kind,
                body: body.to_vec(),
            });
        }
    }
    Ok(boxes)
}

fn nclx(c: Colour) -> ExtraBox {
    let mut body = b"nclx".to_vec();
    for code in [c.primaries, c.transfer, c.matrix] {
        body.extend_from_slice(&u16::from(code).to_be_bytes());
    }
    body.push(if c.full_range == Some(true) { 0x80 } else { 0 });
    ExtraBox {
        kind: *b"colr",
        body,
    }
}

pub(super) fn matroska(
    container: Option<pieria_mkv::Colour>,
    stream: Option<Colour>,
) -> Result<Vec<ExtraBox>, Error> {
    let mut boxes = Vec::new();
    let Some(c) = container else {
        return Ok(stream.into_iter().map(nclx).collect());
    };
    let code = |value, fallback| match value {
        2 => Ok(fallback),
        _ => u8::try_from(value).map_err(|_| invalid()),
    };
    let fallback = stream.unwrap_or(Colour {
        primaries: 2,
        transfer: 2,
        matrix: 2,
        full_range: None,
    });
    let description = Colour {
        primaries: code(c.primaries, fallback.primaries)?,
        transfer: code(c.transfer_characteristics, fallback.transfer)?,
        matrix: code(c.matrix_coefficients, fallback.matrix)?,
        full_range: match c.range {
            0 => fallback.full_range,
            1 => Some(false),
            2 => Some(true),
            _ => return Err(invalid()),
        },
    };
    if fallback.transfer != 2 && fallback.transfer != description.transfer {
        return Err(unsupported("conflicting HEVC transfer characteristics"));
    }
    boxes.push(nclx(description));
    if let Some(mastering) = c.mastering {
        boxes.push(mdcv(mastering)?);
    }
    if c.max_cll.is_some() || c.max_fall.is_some() {
        let mut body = Vec::new();
        // CTA-861.3 uses zero for unknown.
        for value in [c.max_cll, c.max_fall] {
            let n = u16::try_from(value.unwrap_or(0)).map_err(|_| invalid())?;
            body.extend_from_slice(&n.to_be_bytes());
        }
        boxes.push(ExtraBox {
            kind: *b"clli",
            body,
        });
    }
    Ok(boxes)
}

fn mdcv(m: pieria_mkv::Mastering) -> Result<ExtraBox, Error> {
    let mut body = Vec::with_capacity(24);
    for v in [
        m.green_x, m.green_y, m.blue_x, m.blue_y, m.red_x, m.red_y, m.white_x, m.white_y,
    ] {
        let v = v.filter(|x| (0.0..=1.0).contains(x)).ok_or_else(invalid)?;
        body.extend_from_slice(&((v * 50_000.0).round() as u16).to_be_bytes());
    }
    for v in [m.luminance_max, m.luminance_min] {
        let v = v
            .filter(|x| (0.0..=f64::from(u32::MAX) / 10_000.0).contains(x))
            .ok_or_else(invalid)?;
        body.extend_from_slice(&((v * 10_000.0).round() as u32).to_be_bytes());
    }
    Ok(ExtraBox {
        kind: *b"mdcv",
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_or_out_of_range_mastering_is_not_silently_dropped() {
        let mut m = pieria_mkv::Mastering::default();
        assert!(mdcv(m).is_err());
        m.green_x = Some(f64::NAN);
        assert!(mdcv(m).is_err());
    }

    #[test]
    fn full_range_hlg_uses_the_nclx_range_bit() {
        let c = Colour {
            primaries: 9,
            transfer: 18,
            matrix: 9,
            full_range: Some(true),
        };
        assert_eq!(nclx(c).body, b"nclx\0\x09\0\x12\0\x09\x80");
    }
}
