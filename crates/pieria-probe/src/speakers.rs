//! Speakers as one mask for every codec: the bit order of DTS-UHD's `ChannelMask` (ETSI TS 103 491,
//! table B-5), the most complete of the free specifications, with one bit per speaker. Each
//! codec's own layout is mapped onto it where its specification names the positions.

use pieria_headers::{ac3, dts};

pub use pieria_headers::dts_uhd::channel::*;

/// The speakers of an AC-3 or E-AC-3 location mask (ETSI TS 102 366, table E.1.4). Lsd/Rsd
/// (surround direct) are given as the side surrounds, and the top surround pair as the top rear
/// pair.
pub fn from_ac3(locations: u16) -> u32 {
    use ac3::location as l;
    let pairs = [
        (l::L, L),
        (l::C, C),
        (l::R, R),
        (l::LS, LS),
        (l::RS, RS),
        (l::LC_RC, LC | RC),
        (l::LRS_RRS, LSR | RSR),
        (l::CS, CS),
        (l::TS, OH),
        (l::LSD_RSD, LSS | RSS),
        (l::LW_RW, LW | RW),
        (l::VHL_VHR, LH | RH),
        (l::VHC, CH),
        (l::LTS_RTS, LTR | RTR),
        (l::LFE2, LFE2),
        (l::LFE, LFE1),
    ];
    map(u32::from(locations), &pairs.map(|(a, b)| (u32::from(a), b)))
}

/// The speakers of a DTS speaker mask (ETSI TS 102 114, table 7-10), whose names DTS-UHD's
/// table keeps.
pub fn from_dts(mask: u16) -> u32 {
    use dts::speaker as s;
    let pairs = [
        (s::C, C),
        (s::LR, L | R),
        (s::LS_RS, LS | RS),
        (s::LFE1, LFE1),
        (s::CS, CS),
        (s::LH_RH, LH | RH),
        (s::LSR_RSR, LSR | RSR),
        (s::CH, CH),
        (s::OH, OH),
        (s::LC_RC, LC | RC),
        (s::LW_RW, LW | RW),
        (s::LSS_RSS, LSS | RSS),
        (s::LFE2, LFE2),
        (s::LHS_RHS, LHS | RHS),
        (s::CHR, CHR),
        (s::LHR_RHR, LHR | RHR),
    ];
    map(u32::from(mask), &pairs.map(|(a, b)| (u32::from(a), b)))
}

/// The speakers of an AAC channel configuration, as ffprobe names their layouts in the files
/// observed (`docs/observations/channel-layouts.md`), ISO's own table being paid for: 1 mono,
/// 2 stereo, 3 `3.0`, 4 `4.0`, 5 `5.0`, 6 `5.1`, 7 and 12 `7.1`, 11 `6.1(back)`. A back pair is
/// the surrounds where no side pair comes too, as for [`from_xiph`]. `None` for configuration
/// 0, whose program configuration places the channels, and for those not observed.
pub fn from_aac(configuration: u8) -> Option<u32> {
    Some(match configuration {
        1 => C,
        2 => L | R,
        3 => L | R | C,
        4 => L | R | C | CS,
        5 => L | R | C | LS | RS,
        6 => L | R | C | LS | RS | LFE1,
        7 | 12 => L | R | C | LFE1 | LSR | RSR | LSS | RSS,
        11 => L | R | C | LFE1 | LS | RS | CS,
        _ => return None,
    })
}

/// The speakers of FLAC's default channel assignment (RFC 9639, section 9.1.3) and Opus's
/// mapping families 0 and 1 (RFC 7845, 5.1.1), which agree, for 1 to 8 channels. Their "back"
/// or "rear" pair is the rear surrounds where side surrounds come too, else the surrounds.
pub fn from_xiph(channels: u32) -> Option<u32> {
    Some(match channels {
        1 => C,
        2 => L | R,
        3 => L | R | C,
        4 => L | R | LS | RS,
        5 => L | R | C | LS | RS,
        6 => L | R | C | LS | RS | LFE1,
        7 => L | R | C | LFE1 | CS | LSS | RSS,
        8 => L | R | C | LFE1 | LSR | RSR | LSS | RSS,
        _ => return None,
    })
}

/// The speaker of a TrueHD channel. Dolby's names map as AC-3's do ([`from_ac3`]): the surround
/// pair to the surrounds, the back pair to the rear surrounds, surround direct to the side
/// surrounds, the top front pair to the front heights and the top side pair to the side heights.
pub fn from_truehd(speaker: pieria_truehd::Speaker) -> u32 {
    use pieria_truehd::Speaker as S;
    match speaker {
        S::L => L,
        S::R => R,
        S::C => C,
        S::Lfe => LFE1,
        S::Ls => LS,
        S::Rs => RS,
        S::Lb => LSR,
        S::Rb => RSR,
        S::Tfl => LH,
        S::Tfr => RH,
        S::Tsl => LHS,
        S::Tsr => RHS,
        S::Lsc => LC,
        S::Rsc => RC,
        S::Cb => CS,
        S::Tc => OH,
        S::Lsd => LSS,
        S::Rsd => RSS,
        S::Lw => LW,
        S::Rw => RW,
        S::Tfc => CH,
        S::Lfe2 => LFE2,
    }
}

/// Sets each `to` whose `from` bits are all in `mask`.
fn map(mask: u32, pairs: &[(u32, u32)]) -> u32 {
    pairs
        .iter()
        .filter(|(from, _)| mask & from == *from)
        .fold(0, |out, (_, to)| out | to)
}

#[cfg(test)]
mod tests;
