//! The speaker each decoded channel feeds, as one bit of a `pieria_probe::speakers` mask, or 0
//! where the stream doesn't say.

use pieria_probe::speakers::{
    C, CH, CS, L, LC, LFE1, LFE2, LH, LHS, LS, LSR, LSS, LW, OH, R, RC, RH, RHS, RS, RSR, RSS, RW,
    from_ac3,
};
use pieria_truehd::Speaker;

/// The speakers of the channels of an AC-3 or DTS frame whose channels are `locations`, a
/// `pieria_headers::ac3::location` mask, in the order both decoders give them: by location bit,
/// highest first, a pair's left channel first (the lower speaker bit, in every pair).
pub(crate) fn from_locations(locations: u16) -> Vec<u32> {
    let mut order = Vec::with_capacity(16);
    for bit in (0..16).rev().map(|b| 1u16 << b) {
        if locations & bit == 0 {
            continue;
        }
        let speakers = from_ac3(bit);
        let left = speakers.isolate_lowest_one();
        order.push(left);
        if speakers != left {
            order.push(speakers & !left);
        }
    }
    order
}

/// The speakers of a TrueHD decoder's channels, into `order`. Dolby's names map as AC-3's do (`from_ac3`): the surround pair to the surrounds, the
/// back pair to the rear surrounds, surround direct to the side surrounds, the top front pair
/// to the front heights and the top side pair to the side heights.
pub(crate) fn truehd(speakers: &[Speaker], order: &mut Vec<u32>) {
    order.clear();
    order.extend(speakers.iter().map(|s| match s {
        Speaker::L => L,
        Speaker::R => R,
        Speaker::C => C,
        Speaker::Lfe => LFE1,
        Speaker::Ls => LS,
        Speaker::Rs => RS,
        Speaker::Lb => LSR,
        Speaker::Rb => RSR,
        Speaker::Tfl => LH,
        Speaker::Tfr => RH,
        Speaker::Tsl => LHS,
        Speaker::Tsr => RHS,
        Speaker::Lsc => LC,
        Speaker::Rsc => RC,
        Speaker::Cb => CS,
        Speaker::Tc => OH,
        Speaker::Lsd => LSS,
        Speaker::Rsd => RSS,
        Speaker::Lw => LW,
        Speaker::Rw => RW,
        Speaker::Tfc => CH,
        Speaker::Lfe2 => LFE2,
    }));
}

/// The speakers of FLAC's default channel assignment for `channels` channels (RFC 9639,
/// section 9.1.3), in order, as `pieria_probe::speakers::from_xiph` names them; unknown past
/// eight.
pub(crate) fn xiph(channels: u8) -> Vec<u32> {
    let order: &[u32] = match channels {
        1 => &[C],
        2 => &[L, R],
        3 => &[L, R, C],
        4 => &[L, R, LS, RS],
        5 => &[L, R, C, LS, RS],
        6 => &[L, R, C, LFE1, LS, RS],
        7 => &[L, R, C, LFE1, CS, LSS, RSS],
        8 => &[L, R, C, LFE1, LSR, RSR, LSS, RSS],
        _ => return unknown(channels),
    };
    order.to_vec()
}

/// The speakers of Vorbis's channel order for `channels` channels (Vorbis I, 4.3.9), named as
/// [`xiph`] names FLAC's; unknown past eight.
pub(crate) fn vorbis(channels: u8) -> Vec<u32> {
    let order: &[u32] = match channels {
        1 => &[C],
        2 => &[L, R],
        3 => &[L, C, R],
        4 => &[L, R, LS, RS],
        5 => &[L, C, R, LS, RS],
        6 => &[L, C, R, LS, RS, LFE1],
        7 => &[L, C, R, LSS, RSS, CS, LFE1],
        8 => &[L, C, R, LSS, RSS, LSR, RSR, LFE1],
        _ => return unknown(channels),
    };
    order.to_vec()
}

/// The speakers of an Opus track's `channels` channels in its mapping `family`'s order: for 0
/// and 1, Vorbis's (RFC 7845, 5.1.1); unknown for 255, which names none.
pub(crate) fn opus(family: u8, channels: u8) -> Vec<u32> {
    match family {
        0 | 1 => vorbis(channels),
        _ => unknown(channels),
    }
}

/// The speakers of an AAC stream's channels, in the order its frames code them, by channel
/// configuration (`docs/observations/aac-decoding.md`): the single channel is the centre and the
/// first pair the front; the pair of 5 and 6, which ffmpeg calls the back pair and AudioToolbox
/// the side pair, the surrounds; 7's and 12's second pair the side surrounds and their third the
/// rear ones, as ffmpeg names them; 11's second pair, which ffmpeg calls the back pair, the
/// surrounds; and the last single channel of configurations 4 and 11 the back centre.
pub(crate) fn aac(configuration: u8) -> &'static [u32] {
    match configuration {
        1 => &[C],
        2 => &[L, R],
        3 => &[C, L, R],
        4 => &[C, L, R, CS],
        5 => &[C, L, R, LS, RS],
        6 => &[C, L, R, LS, RS, LFE1],
        7 | 12 => &[C, L, R, LSS, RSS, LSR, RSR, LFE1],
        11 => &[C, L, R, LS, RS, CS, LFE1],
        _ => &[],
    }
}

/// The speakers of the channels of an AAC program configuration, from the speakers ffmpeg
/// names (`pieria_aac::Speaker`): its back or side pair is the surrounds when it comes alone,
/// as configurations 5 and 6 give them, and the side and rear surrounds when both come, as
/// configuration 7 gives them; its back centre is the centre surround, and its inner front pair
/// the pair between the centre and the front left and right.
pub(crate) fn aac_program(
    program: &[pieria_aac::Speaker],
) -> impl Iterator<Item = u32> + Clone + '_ {
    use pieria_aac::Speaker as S;
    let both = program.contains(&S::SideLeft) && program.contains(&S::BackLeft);
    program.iter().map(move |s| match s {
        S::FrontCentre => C,
        S::FrontLeft => L,
        S::FrontRight => R,
        S::FrontLeftCentre => LC,
        S::FrontRightCentre => RC,
        S::SideLeft if both => LSS,
        S::SideRight if both => RSS,
        S::BackLeft if both => LSR,
        S::BackRight if both => RSR,
        S::SideLeft | S::BackLeft => LS,
        S::SideRight | S::BackRight => RS,
        S::BackCentre => CS,
        S::LowFrequency => LFE1,
        S::LowFrequency2 => LFE2,
    })
}

/// The speakers of an ALAC stream's channels, in the order its frames code them: the order
/// Apple's cookie description gives for the channel count, where the cookie carries no
/// channel layout or the one the description lists for the count; unknown otherwise.
pub(crate) fn alac(config: &pieria_alac::Config) -> Vec<u32> {
    match alac_order(config.channels) {
        Some(order) if config.default_order() => order.to_vec(),
        _ => unknown(config.channels),
    }
}

/// The speakers ALAC's frames code for `channels` channels, 1 to 8, in order, as Apple's
/// cookie description gives them; none for other counts. The description's surrounds (Ls,
/// Rs) are taken as the surround pair, its Cs as the back centre, and its Lc and Rc as the pair
/// between the front centre and the front left and right.
pub fn alac_order(channels: u8) -> Option<&'static [u32]> {
    Some(match channels {
        1 => &[C],
        2 => &[L, R],
        3 => &[C, L, R],
        4 => &[C, L, R, CS],
        5 => &[C, L, R, LS, RS],
        6 => &[C, L, R, LS, RS, LFE1],
        7 => &[C, L, R, LS, RS, CS, LFE1],
        8 => &[C, LC, RC, L, R, LS, RS, LFE1],
        _ => return None,
    })
}

/// The speakers of a Blu-ray LPCM stream's channels, as stored, by its channel code: the
/// orders `docs/observations/pcm-in-containers.md` records. `None` for codes not observed.
pub(crate) fn blu_ray(code: u8) -> Option<Vec<u32>> {
    let order: &[u32] = match code {
        1 => &[C],
        3 => &[L, R],
        4 => &[L, R, C],
        6 => &[L, R, C, CS],
        7 => &[L, R, LS, RS],
        8 => &[L, R, C, LS, RS],
        9 => &[L, R, C, LS, RS, LFE1],
        10 => &[L, R, C, LSS, LSR, RSR, RSS],
        11 => &[L, R, C, LSS, LSR, RSR, RSS, LFE1],
        _ => return None,
    };
    Some(order.to_vec())
}

/// The speakers of a WavPack stream's channels: its WAV channel mask's, in the order the mask
/// lists them, as WAV's own are; without a mask, mono's centre and stereo's pair, as the
/// encoder's files give them; unknown otherwise.
pub(crate) fn wavpack(mask: u32, channels: u8) -> Vec<u32> {
    if let Some(order) = pieria_pcm::wave_order(mask, channels) {
        return order;
    }
    match channels {
        1 => vec![C],
        2 => vec![L, R],
        _ => unknown(channels),
    }
}

/// `channels` channels whose speakers aren't known.
pub(crate) fn unknown(channels: u8) -> Vec<u32> {
    vec![0; usize::from(channels)]
}

/// Sets `speakers` to those of the `channels` channels the AAC decoder's last frame gave, when
/// they changed: a program configuration's, or the channel configuration's, where HE-AAC
/// decodes a mono core to two channels, the same: they're the front pair, under a program of
/// one single channel too, as ffmpeg names them.
pub(crate) fn aac_decoded(decoder: &pieria_aac::Decoder, channels: u8, out: &mut Vec<u32>) {
    if let Some(program) = decoder
        .program()
        .filter(|p| p.channels() == usize::from(channels))
    {
        let wanted = aac_program(program.speakers());
        if !out.iter().copied().eq(wanted.clone()) {
            out.clear();
            out.extend(wanted);
        }
        return;
    }
    let mono = decoder.program().is_some_and(|p| p.channels() == 1);
    let order = match (decoder.configuration(), channels) {
        (1, 2) => aac(2),
        (0, 2) if mono => aac(2),
        (c, n) => Some(aac(c))
            .filter(|o| o.len() == usize::from(n))
            .unwrap_or(&[]),
    };
    if order.is_empty() {
        if out.len() != usize::from(channels) || out.iter().any(|&s| s != 0) {
            *out = unknown(channels);
        }
    } else if out.as_slice() != order {
        *out = order.to_vec();
    }
}

#[cfg(test)]
mod tests;
