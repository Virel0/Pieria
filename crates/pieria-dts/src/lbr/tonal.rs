//! The tonal chunks (9.6.2): the scale factors chunk and the five group chunks, read as
//! `docs/observations/dts-lbr.md` records, into tones on the two channels the decoder outputs.

use pieria_core::Error;

use super::bits::Lsb;
use super::synthesis::{Synthesis, Tone};
use super::tables::{
    AMPLITUDE, AMPLITUDE_DIFF, DIST_0, DIST_1, DIST_2, DIST_3, DIST_4, FIRST_STEP, SCALE_BAND,
    amplitude, phase_difference,
};

/// The spectrum a frame's first tones start at: the tonal part runs 11 subframes, 22 spectra,
/// behind the frame (table 9-13).
const DELAY: usize = 22;
/// The channels decoded: the embedded stereo downmix, the first pair.
pub(super) const OUTPUT: usize = 2;

/// The scale factors chunk's six values (table 9-14), each added to the quantized amplitude of
/// the tones in its band of frequencies; all 0 where a frame has no such chunk.
pub(super) fn scale_factors(data: Option<&[u8]>) -> [i32; 6] {
    let mut out = [0; 6];
    if let Some(data) = data {
        let mut r = Lsb::new(data);
        for s in &mut out {
            // A short chunk leaves the rest at 0.
            *s = r.bits(6).map_or(0, |v| v as i32);
        }
    }
    out
}

/// Reads group `group`'s chunk (0 for the shortest base functions) and adds its tones on the
/// output channels to `synthesis`. A chunk that runs out before its positions are used up keeps
/// the tones before the cut, as ffmpeg's decoder keeps them; so does one that breaks off on a
/// code past its table, which wasn't measured.
pub(super) fn group(
    data: &[u8],
    group: u32,
    channels: u32,
    scale: &[i32; 6],
    synthesis: &mut Synthesis,
) {
    let mut tones = Vec::new();
    // Whatever stopped the reading, the tones read before it stay.
    let _ = read_group(data, group, channels, scale, &mut tones);
    for (channel, tone) in tones {
        synthesis.add(channel, &tone);
    }
}

/// [`group`]'s reading: each tone's position, frequency, main channel, amplitude and phase, then
/// a presence bit for each other channel and, where set, its amplitude and phase below the main
/// channel's (table 9-17, with the corrections measured).
fn read_group(
    data: &[u8],
    group: u32,
    channels: u32,
    scale: &[i32; 6],
    tones: &mut Vec<(usize, Tone)>,
) -> Result<(), Error> {
    let table: &[(u8, u8)] = match group {
        0 => &DIST_4,
        1 => &DIST_3,
        2 => &DIST_2,
        3 => &DIST_1,
        _ => &DIST_0,
    };
    let positions = 16 >> group;
    let mut r = Lsb::new(data);
    let (mut position, mut frequency) = (0u32, 1u32);
    while position < positions {
        let code = r.code(table)?;
        let first = FIRST_STEP.get(code as usize).ok_or(Error::Invalid {
            at: 0,
            what: "a DTS LBR tone frequency code past its table",
        })?;
        let step = first + r.bits(code >> 2)?;
        if step <= 1 {
            position += if step == 0 { 1 } else { 8 };
            frequency = 1;
            continue;
        }
        frequency = frequency.saturating_add(step - 2);
        let main = r.bits(3)?;
        let level = r.code(&AMPLITUDE)? as i32;
        let level = level.saturating_add(band_scale(scale, frequency, group));
        let phase = r.bits(3)?;
        let start = DELAY + (position as usize) * (2 << group);
        let mut push = |channel: u32, level: i32, phase: u32| {
            if let Some(amplitude) = amplitude(level)
                && (channel as usize) < OUTPUT
            {
                tones.push((
                    channel as usize,
                    Tone {
                        group,
                        frequency,
                        phase: phase & 7,
                        amplitude,
                        start,
                    },
                ));
            }
        };
        push(main, level, phase);
        for channel in (0..channels).filter(|&c| c != main) {
            if r.bit()? == 1 {
                let below = r.code(&AMPLITUDE_DIFF)? as i32;
                let turn = phase_difference(&mut r)?;
                push(
                    channel,
                    level.saturating_sub(below),
                    phase.wrapping_sub(turn),
                );
            }
        }
        frequency = frequency.saturating_add(1);
    }
    Ok(())
}

/// The scale factor of the band `frequency` falls in, for group `group`.
fn band_scale(scale: &[i32; 6], frequency: u32, group: u32) -> i32 {
    let band = (frequency >> (3 + group)).min(31) as usize;
    SCALE_BAND
        .get(band)
        .and_then(|&b| scale.get(usize::from(b)))
        .copied()
        .unwrap_or(0)
}
