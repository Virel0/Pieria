//! The pixels' shape: a source's pictures shown as wide as they were, whatever size they're
//! scaled to.
//!
//! Melete's commands scale with ffmpeg's `scale=-2:H` and set no shape, and ffmpeg then writes the
//! source's display shape for the new size, in the stream and the container: 720 × 576 pictures of
//! 64:45 pixels scaled to 480 high come out 600 × 480 of 64:45, and 1920 × 1080 ones of square
//! pixels scaled to 854 × 480, whose width was rounded, of 1280:1281 (ffmpeg 8, observed). So does
//! this.

use pieria_remux::File;

/// The shape, width to height, to write for pictures of `video` in `file`'s track `track` once
/// they're `size`: none where the source says none, and where the pixels come out square, which
/// is how a player takes a stream that says nothing.
pub(crate) fn written(
    (file, track): (&File<'_>, u64),
    video: &pieria_probe::Video,
    size: [u32; 2],
) -> Option<[u16; 2]> {
    let source = [video.width, video.height];
    let shape = displayed(file, track, source).or(video
        .sample_aspect_ratio
        .map(|(w, h)| [u64::from(w), u64::from(h)]))?;
    kept(shape, source, size)
}

/// Whether `file` itself says how track `track`'s pictures are shown, whatever their stream says.
pub(crate) fn by_container(file: &File<'_>, track: u64) -> bool {
    displayed(file, track, [1, 1]).is_some()
}

/// The shape a Matroska file's display size gives pictures of `source` size: the file's word
/// counts before the stream's, as for ffmpeg. A size in centimetres or inches gives the same.
fn displayed(file: &File<'_>, track: u64, source: [u32; 2]) -> Option<[u64; 2]> {
    let File::Matroska(mkv) = file else {
        return None;
    };
    let track = mkv.tracks.iter().find(|t| t.number == track)?;
    let video = track.video.as_ref()?;
    let (width, height) = video.display_width.zip(video.display_height)?;
    let [w, h] = source.map(u64::from);
    Some([width.checked_mul(h)?, height.checked_mul(w)?])
}

/// `shape` pixels of a picture of `from` size, once it's scaled to `to`, in lowest terms or the
/// nearest that fit the 16 bits a stream has for each; none where they're square.
fn kept(shape: [u64; 2], from: [u32; 2], to: [u32; 2]) -> Option<[u16; 2]> {
    let [shape_w, shape_h] = shape.map(u128::from);
    let ([from_w, from_h], [to_w, to_h]) = (from.map(u128::from), to.map(u128::from));
    let wide = shape_w.checked_mul(from_w)?.checked_mul(to_h)?;
    let high = shape_h.checked_mul(from_h)?.checked_mul(to_w)?;
    if wide == 0 || high == 0 {
        return None;
    }
    // Continued fractions: each step's fraction is the nearest with terms that small.
    let (mut a, mut b) = (wide, high);
    let ([mut last_w, mut last_h], [mut now_w, mut now_h]) = ([0u128, 1], [1u128, 0]);
    let mut fits = None;
    while b != 0 {
        let whole = a / b;
        let next_w = whole.saturating_mul(now_w).saturating_add(last_w);
        let next_h = whole.saturating_mul(now_h).saturating_add(last_h);
        let (Ok(w), Ok(h)) = (u16::try_from(next_w), u16::try_from(next_h)) else {
            break;
        };
        if w > 0 && h > 0 {
            fits = Some([w, h]);
        }
        (last_w, last_h, now_w, now_h) = (now_w, now_h, next_w, next_h);
        (a, b) = (b, a % b);
    }
    fits.filter(|[w, h]| w != h)
}

#[cfg(test)]
mod tests;
