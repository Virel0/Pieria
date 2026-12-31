//! The layers above the macroblocks: annex L's sequence layer or the Advanced profile's
//! sequence and entry-point headers, and each picture's header (clauses 6, 7.1.1 and 9.1.1).

use pieria_headers::vc1::{FrameCoding, PictureType, Profile};

use super::macroblocks;
use super::start::unit;
use super::{Config, Rng, Writer};

/// Table 36's `PQUANT` by `PQINDEX` where the quantizer is implicit.
const IMPLICIT: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    24, 25, 27, 29, 31,
];

/// A motion vector mode of a P or B picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MvMode {
    OneMv,
    HalfPel,
    HalfPelBilinear,
    Mixed,
}

/// What a picture's header settles for its macroblocks.
#[derive(Debug, Clone)]
pub(crate) struct Pic<'a> {
    pub(crate) c: &'a Config,
    pub(crate) kind: PictureType,
    pub(crate) fcm: FrameCoding,
    pub(crate) pqindex: u8,
    pub(crate) pquant: u8,
    pub(crate) mv_mode: MvMode,
    pub(crate) mvrange: u8,
    /// `DQUANTFRM` with `DQPROFILE` all macroblocks, and `DQBILEVEL`.
    pub(crate) mquant: Option<bool>,
    /// Whether `VOPDQUANT` lets the quantizer vary at all.
    pub(crate) varies: bool,
    pub(crate) ttmbf: bool,
    pub(crate) ttfrm: u8,
    pub(crate) transacfrm: u8,
    pub(crate) transacfrm2: u8,
    pub(crate) transdctab: bool,
    pub(crate) condover: u8,
    pub(crate) four_mv_switch: bool,
    pub(crate) mbmodetab: u8,
    pub(crate) mvtab: u8,
    pub(crate) cbptab: u8,
    pub(crate) two_mv_bp_tab: u8,
    pub(crate) four_mv_bp_tab: u8,
    pub(crate) bfraction: u8,
    /// Field pictures: `NUMREF` (always so in a B field) and `DMVRANGE`.
    pub(crate) two_references: bool,
    pub(crate) dmvrange: u8,
    /// Field P pictures: whether vectors stay small, so that `HYBRIDPRED` is never coded;
    /// otherwise every other macroblock is intra, which rules it out too.
    pub(crate) calm: bool,
}

/// What a picture of `kind` chooses at random before its header is written.
pub(super) fn new_pic<'a>(c: &'a Config, kind: PictureType, rng: &mut Rng) -> Pic<'a> {
    // Where the quantizer may vary, none below 3: the DC's extra bits then never depend on
    // which macroblocks take the other quantizer.
    let pqindex = match (c.pqindex, c.dquant) {
        (0, 0) => 1 + rng.below(31) as u8,
        (0, _) => 3 + rng.below(29) as u8,
        (index, _) => index,
    };
    let pquant = if c.quantizer == 0 {
        IMPLICIT[usize::from(pqindex)]
    } else {
        pqindex
    };
    Pic {
        c,
        kind,
        fcm: if c.advanced() {
            c.fcm
        } else {
            FrameCoding::Progressive
        },
        pqindex,
        pquant,
        mv_mode: MvMode::OneMv,
        mvrange: 0,
        mquant: None,
        varies: false,
        ttmbf: false,
        ttfrm: rng.below(4) as u8,
        transacfrm: rng.below(3) as u8,
        transacfrm2: rng.below(3) as u8,
        transdctab: rng.one_in(2),
        condover: 0,
        four_mv_switch: false,
        mbmodetab: rng.below(4) as u8,
        mvtab: rng.below(4) as u8,
        cbptab: rng.below(4) as u8,
        two_mv_bp_tab: rng.below(4) as u8,
        four_mv_bp_tab: rng.below(4) as u8,
        bfraction: rng.below(7) as u8,
        two_references: false,
        dmvrange: 0,
        calm: false,
    }
}

/// One picture's units: a frame, or a frame BDU and its slices.
pub(super) fn picture(
    c: &Config,
    kind: PictureType,
    n: usize,
    (reduced, anchor): &mut (bool, FrameCoding),
    rng: &mut Rng,
) -> Vec<Vec<u8>> {
    let b = matches!(kind, PictureType::B | PictureType::Bi);
    let mut other = None;
    if c.advanced() && c.fcm == FrameCoding::FieldInterlace {
        // A B frame is coded as its later anchor is: one of two fields has to be (clause
        // 10.4.1), and the direct mode of the others is defined for an anchor of their kind.
        if !b && c.mix {
            *anchor = [
                FrameCoding::FieldInterlace,
                FrameCoding::FieldInterlace,
                FrameCoding::Progressive,
                FrameCoding::FrameInterlace,
            ][rng.below(4) as usize];
        }
        if *anchor == FrameCoding::FieldInterlace {
            return super::field::frame(c, kind, n == 0, rng);
        }
        other = Some(*anchor);
    }
    let mut p = new_pic(c, kind, rng);
    p.fcm = other.unwrap_or(p.fcm);
    let mut w = Writer::default();
    if c.advanced() {
        advanced_header(&mut w, &mut p, rng);
    } else {
        // An anchor chooses whether it is range reduced; the B pictures after it in the
        // stream, which lie before it in time, take its choice (clause 8.4.4.14).
        if !b {
            *reduced = rng.one_in(2);
        }
        simple_main_header(&mut w, &mut p, (n, *reduced), rng);
    }
    let (_, rows) = c.macroblocks();
    let mut state = macroblocks::State::new(c);
    if !c.advanced() {
        macroblocks::rows(&mut w, &p, &mut state, 0..rows, rng);
        // A frame's last byte is padded with zeros (annex L.3).
        w.align();
        return vec![w.bytes];
    }
    // Slices, where asked for: a cut after a few rows, each slice a BDU of its own.
    let cut = if c.slices && rows > 2 {
        1 + rng.below(rows as u32 - 1) as usize
    } else {
        rows
    };
    macroblocks::rows(&mut w, &p, &mut state, 0..cut, rng);
    w.stop();
    let mut units = vec![unit(0x0D, &w.bytes)];
    if cut < rows {
        let mut s = Writer::default();
        s.put(cut as u32, 9); // SLICE_ADDR
        s.bit(false); // PIC_HEADER_FLAG
        state.new_slice(cut);
        macroblocks::rows(&mut s, &p, &mut state, cut..rows, rng);
        s.stop();
        units.push(unit(0x0B, &s.bytes));
    }
    units
}

/// `PQINDEX`, `HALFQP` and `PQUANTIZER`.
pub(super) fn quantizer(w: &mut Writer, p: &Pic<'_>, rng: &mut Rng) {
    w.put(u32::from(p.pqindex), 5);
    if p.pqindex <= 8 {
        w.bit(rng.one_in(2)); // HALFQP
    }
    if p.c.quantizer == 1 {
        w.bit(rng.one_in(2)); // PQUANTIZER
    }
}

/// `MVRANGE`, where the stream has it.
pub(super) fn mvrange(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    if p.c.extended_mv {
        p.mvrange = rng.below(4) as u8;
        w.ones(u32::from(p.mvrange), 3);
    }
}

/// `BFRACTION` of a B picture.
fn bfraction(w: &mut Writer, p: &Pic<'_>) {
    w.put(u32::from(p.bfraction), 3);
}

/// A bitplane left to the macroblock layer: `INVERT`, then `IMODE` raw.
pub(super) fn raw_plane(w: &mut Writer) {
    w.bit(false);
    w.code("0000");
}

/// A Simple or Main profile picture header (tables 16, 17, 19 and 21).
fn simple_main_header(w: &mut Writer, p: &mut Pic<'_>, (n, reduced): (usize, bool), rng: &mut Rng) {
    let c = p.c;
    w.put(n as u32 & 3, 2); // FRMCNT
    if c.range_reduction {
        w.bit(reduced); // RANGEREDFRM
    }
    match (c.max_b_frames, p.kind) {
        (0, PictureType::P) => w.bit(true),
        (0, _) => w.bit(false),
        (_, PictureType::P) => w.code("1"),
        (_, PictureType::I) => w.code("01"),
        _ => w.code("00"),
    }
    match p.kind {
        PictureType::B => bfraction(w, p),
        PictureType::Bi => w.put(0x7F, 7),
        _ => {}
    }
    if matches!(p.kind, PictureType::I | PictureType::Bi) {
        w.put(0, 7); // BF
    }
    quantizer(w, p, rng);
    mvrange(w, p, rng);
    match p.kind {
        PictureType::I | PictureType::Bi => {
            w.ones(u32::from(p.transacfrm), 2);
            w.ones(u32::from(p.transacfrm2), 2);
            w.bit(p.transdctab);
        }
        PictureType::P => progressive_p(w, p, rng),
        _ => progressive_b(w, p, rng),
    }
}

/// The rest of a progressive P picture's header from `MVMODE` on.
fn progressive_p(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    let low = [
        MvMode::HalfPelBilinear,
        MvMode::OneMv,
        MvMode::HalfPel,
        MvMode::Mixed,
    ];
    let high = [
        MvMode::OneMv,
        MvMode::Mixed,
        MvMode::HalfPel,
        MvMode::HalfPelBilinear,
    ];
    let table = if p.pquant > 12 { low } else { high };
    let place = rng.below(4) as usize;
    p.mv_mode = table[place];
    // Intensity compensation in one picture of four, where the profile has it.
    if p.c.profile != Profile::Simple && rng.one_in(4) {
        w.code("0001");
        w.code(["1", "01", "001", "000"][place]);
        w.put(rng.below(64), 6); // LUMSCALE
        w.put(rng.below(64), 6); // LUMSHIFT
    } else {
        w.code(["1", "01", "001", "0000"][place]);
    }
    if p.mv_mode == MvMode::Mixed {
        raw_plane(w); // MVTYPEMB
    }
    raw_plane(w); // SKIPMB
    w.put(u32::from(p.mvtab), 2);
    w.put(u32::from(p.cbptab), 2);
    transform(w, p, rng);
}

/// The rest of a progressive B picture's header from `MVMODE` on.
fn progressive_b(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    let quarter = rng.one_in(2);
    p.mv_mode = if quarter {
        MvMode::OneMv
    } else {
        MvMode::HalfPelBilinear
    };
    w.bit(quarter);
    raw_plane(w); // DIRECTMB
    raw_plane(w); // SKIPMB
    w.put(u32::from(p.mvtab), 2);
    w.put(u32::from(p.cbptab), 2);
    transform(w, p, rng);
}

/// `VOPDQUANT`, `TTMBF`, `TTFRM`, `TRANSACFRM` and `TRANSDCTAB`, which end every P and B
/// picture's header.
pub(super) fn transform(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    if p.c.dquant != 0 {
        vopdquant(w, p, rng);
    }
    if p.c.vstransform {
        p.ttmbf = rng.one_in(3);
        w.bit(p.ttmbf);
        if p.ttmbf {
            w.put(u32::from(p.ttfrm), 2);
        }
    }
    w.ones(u32::from(p.transacfrm), 2);
    w.bit(p.transdctab);
}

/// `VOPDQUANT` (table 24).
fn vopdquant(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    let mut alt = true;
    if p.c.dquant == 1 {
        p.varies = rng.one_in(2);
        w.bit(p.varies);
        if !p.varies {
            return;
        }
        let profile = rng.below(4);
        w.put(profile, 2);
        match profile {
            1 | 2 => w.put(rng.below(4), 2),
            3 => {
                let bilevel = rng.one_in(2);
                w.bit(bilevel);
                p.mquant = Some(bilevel);
                alt = bilevel;
            }
            _ => {}
        }
    } else {
        p.varies = true;
    }
    if alt {
        // PQDIFF: `ALTPQUANT` stays within 31.
        let most = 30u32.saturating_sub(u32::from(p.pquant)).min(6);
        if p.pquant >= 31 {
            w.put(7, 3);
            w.put(31, 5);
        } else {
            w.put(rng.below(most + 1), 3);
        }
    }
}

/// The rest of an Advanced profile I or BI picture's header from `ACPRED` on.
pub(super) fn intra_header(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    raw_plane(w); // ACPRED
    if p.c.overlap && p.pquant <= 8 {
        p.condover = [0, 2, 3][rng.below(3) as usize];
        w.code(["0", "", "10", "11"][usize::from(p.condover)]);
        if p.condover == 3 {
            raw_plane(w); // OVERFLAGS
        }
    }
    w.ones(u32::from(p.transacfrm), 2);
    w.ones(u32::from(p.transacfrm2), 2);
    w.bit(p.transdctab);
    if p.c.dquant != 0 {
        vopdquant(w, p, rng);
    }
}

/// An Advanced profile frame header (tables 18, 20, 22 and 82 to 84).
fn advanced_header(w: &mut Writer, p: &mut Pic<'_>, rng: &mut Rng) {
    let c = p.c;
    let progressive = p.fcm == FrameCoding::Progressive;
    if c.interlace {
        w.code(if progressive { "0" } else { "10" });
    }
    w.code(match p.kind {
        PictureType::P => "0",
        PictureType::B => "10",
        PictureType::I => "110",
        PictureType::Bi => "1110",
        PictureType::Skipped => "1111",
    });
    if c.pulldown {
        w.bit(c.seed & 1 == 0); // TFF
        w.bit(rng.one_in(2)); // RFF
    }
    if p.kind == PictureType::Skipped {
        return;
    }
    w.bit(rng.one_in(2)); // RNDCTRL
    if c.interlace {
        w.bit(false); // UVSAMP
    }
    if p.kind == PictureType::B && progressive {
        bfraction(w, p);
    }
    quantizer(w, p, rng);
    if p.kind == PictureType::B && !progressive {
        bfraction(w, p);
    }
    match (p.kind, progressive) {
        (PictureType::I | PictureType::Bi | PictureType::Skipped, _) => {
            if !progressive {
                raw_plane(w); // FIELDTX
            }
            intra_header(w, p, rng);
        }
        (PictureType::P, true) => {
            mvrange(w, p, rng);
            progressive_p(w, p, rng);
        }
        (PictureType::B, true) => {
            mvrange(w, p, rng);
            progressive_b(w, p, rng);
        }
        (PictureType::P | PictureType::B, false) => {
            mvrange(w, p, rng);
            let is_p = p.kind == PictureType::P;
            if is_p {
                p.four_mv_switch = rng.one_in(2);
                w.bit(p.four_mv_switch);
            }
            // INTCOMP, which a B picture never has.
            let intensity = is_p && rng.one_in(4);
            w.bit(intensity);
            if intensity {
                w.put(rng.below(64), 6);
                w.put(rng.below(64), 6);
            }
            if !is_p {
                raw_plane(w); // DIRECTMB
            }
            raw_plane(w); // SKIPMB
            p.cbptab = rng.below(8) as u8;
            w.put(u32::from(p.mbmodetab), 2);
            w.put(u32::from(p.mvtab), 2);
            w.put(u32::from(p.cbptab), 3);
            w.put(u32::from(p.two_mv_bp_tab), 2);
            if !is_p || p.four_mv_switch {
                w.put(u32::from(p.four_mv_bp_tab), 2);
            }
            transform(w, p, rng);
        }
    }
}
