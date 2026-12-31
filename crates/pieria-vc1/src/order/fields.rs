//! Frames coded as two field pictures (clause 10.3 and 10.4): each field is decoded into its
//! lines of the frame, the second predicting from the first; an anchor's fields may remap the
//! fields they predict from (intensity compensation, 10.3.8) as they go.

use std::sync::Arc;

use pieria_core::Error;
use pieria_headers::vc1::Profile;
use pieria_headers::vc1::{self, Coding, FieldFrame, FrameCoding, PictureHeader, PictureType};

use super::{Anchor, Done, Part, Scratch, Work};
use crate::block::Escape;
use crate::decoder::{Decoder, Sink};
use crate::drive::Slice;
use crate::field::{FieldPic, Motion};
use crate::frame::{Frame, Lines};
use crate::output::Meta;
use crate::pic::Pic;
use crate::range::Remap;
use crate::state::of_mut;
use crate::tables::TABLES;

/// What decoding a frame coded as two fields needs besides a frame's work.
#[derive(Debug)]
pub(crate) struct Pair {
    /// The second field's header and slices; None where it is missing or doesn't read.
    pub(crate) second: Option<(PictureHeader, Vec<Part>)>,
    /// The later anchor's vectors by field, and its `REFDIST`.
    pub(crate) motion: Arc<[Motion; 2]>,
    pub(crate) distance: u8,
}

/// The macroblocks across and down the frames of a stream of `coding`: where pictures may be
/// coded as fields, two fields' whole macroblocks, which can be a row more than a frame's.
pub(crate) fn buffer_macroblocks(coding: &Coding) -> (usize, usize) {
    let (w, h) = coding.macroblocks();
    let rows = if coding.interlace {
        h.max(coding.field_macroblocks().1 * 2)
    } else {
        h
    };
    (w as usize, rows as usize)
}

/// One field to decode.
struct Job<'a> {
    coding: &'a Coding,
    header: &'a PictureHeader,
    data: &'a [Vec<u8>],
    parts: &'a [Part],
    fwd: Option<&'a Frame>,
    bwd: Option<&'a Frame>,
    motion: &'a [Motion; 2],
    distance: u8,
    luma_only: bool,
}

/// Decodes one field into its lines of `cur`; `second` says whether `scratch` holds the
/// frame's first field. Returns the macroblocks concealed, the slices cut short and the
/// field's vectors.
fn decode(
    job: &Job<'_>,
    cur: &mut Frame,
    scratch: &mut Scratch,
    second: bool,
) -> (u32, u32, Motion) {
    let Some(field) = job.header.field else {
        return (0, 0, Motion::default());
    };
    let (mb_w, mb_h) = job.coding.field_macroblocks();
    let (mb_w, mb_h) = (mb_w as usize, mb_h as usize);
    let Scratch { state, rows, first } = scratch;
    cur.interlaced = true;
    state.reset(mb_w, mb_h);
    rows.reset(mb_w);
    let h = job.header;
    let overlap = job.coding.overlap
        && h.kind != PictureType::B
        && (h.pquant >= 9
            || (job.coding.profile == Profile::Advanced
                && h.kind != PictureType::P
                && h.condover != 0));
    let slices: Vec<Slice<'_>> = job
        .parts
        .iter()
        .filter_map(|p| {
            Some(Slice {
                data: job.data.get(p.unit)?,
                bit: p.bit,
                rows: p.rows,
            })
        })
        .collect();
    let colocated = if field.bottom {
        &job.motion[1]
    } else {
        &job.motion[0]
    };
    let mut pic = Pic {
        bits: crate::bits::Bits::new(&[], 0),
        t: &TABLES,
        c: job.coding,
        h,
        st: state,
        cur,
        lines: Lines::field(field.bottom),
        luma_only: job.luma_only,
        fwd: job.fwd,
        bwd: job.bwd,
        rows,
        esc: Escape::default(),
        slice_top: 0,
        overlap,
        rnd: i32::from(h.rounding),
        mb_w,
        mb_h,
        colocated: &[],
        field: Some(FieldPic {
            h: field,
            first: second.then_some(&*first),
            colocated,
            anchor_distance: job.distance,
        }),
    };
    let (concealed, damaged) = pic.decode(&slices);
    let motion = if h.kind == PictureType::P {
        pic.kept_motion()
    } else {
        Motion::default()
    };
    (concealed, damaged, motion)
}

/// Fills the lines of a field that has no data from the same lines of `from`, or mid-grey.
/// Returns how many macroblocks that conceals.
fn conceal(coding: &Coding, cur: &mut Frame, from: Option<&Frame>, bottom: bool) -> u32 {
    for plane in 0..3 {
        let (data, stride) = cur.plane_mut(plane);
        let source = from.map(|f| f.plane(plane).0);
        for (y, line) in data.chunks_mut(stride.max(1)).enumerate() {
            if (y & 1 == 1) != bottom {
                continue;
            }
            match source.and_then(|s| s.get(y * stride..y * stride + line.len())) {
                Some(s) => line.copy_from_slice(s),
                None => line.fill(128),
            }
        }
    }
    let (w, h) = coding.field_macroblocks();
    w * h
}

/// Decodes a B frame coded as two fields.
pub(crate) fn run_pair(work: Work, scratch: &mut Scratch) -> Done {
    let Work {
        coding,
        header,
        data,
        parts,
        fwd,
        bwd,
        colocated: _,
        mut cur,
        pair,
        luma_only,
    } = work;
    let Some(pair) = pair else {
        return (cur, 0, 0);
    };
    let mut job = Job {
        coding: &coding,
        header: &header,
        data: &data,
        parts: &parts,
        fwd: fwd.as_deref(),
        bwd: bwd.as_deref(),
        motion: &pair.motion,
        distance: pair.distance,
        luma_only,
    };
    let first_bottom = header.field.is_some_and(|f| f.bottom);
    let (mut concealed, mut damaged, _) = decode(&job, &mut cur, scratch, false);
    match &pair.second {
        Some((header, parts)) => {
            keep_first(&mut scratch.first, &cur, first_bottom);
            job.header = header;
            job.parts = parts;
            let (c, d, _) = decode(&job, &mut cur, scratch, true);
            concealed += c;
            damaged += d;
        }
        None => {
            let bottom = header.field.is_some_and(|f| !f.bottom);
            concealed += conceal(&coding, &mut cur, job.fwd, bottom);
            damaged += 1;
        }
    }
    (cur, concealed, damaged)
}

/// Remaps the lines of one field of `frame` for intensity compensation (figure 67).
fn compensate(frame: &mut Frame, bottom: bool, (scale, shift): (u8, u8)) {
    let [luma, chroma] = Remap::pair(scale, shift);
    for plane in 0..3 {
        let remap = if plane == 0 { luma } else { chroma };
        let (data, stride) = frame.plane_mut(plane);
        for line in data
            .chunks_mut(stride.max(1))
            .skip(usize::from(bottom))
            .step_by(2)
        {
            remap.apply(line);
        }
    }
}

/// Keeps a frame's first field, the `bottom` one or the top, in `first`, for the second to predict
/// from.
fn keep_first(first: &mut Frame, cur: &Frame, bottom: bool) {
    if first.stride != cur.stride || first.lines != cur.lines {
        first.clone_from(cur);
        return;
    }
    copy_field(first, cur, bottom);
    first.interlaced = cur.interlaced;
}

/// Copies the lines of one field of `from` into `to`.
fn copy_field(to: &mut Frame, from: &Frame, bottom: bool) {
    for plane in 0..3 {
        let (data, stride) = to.plane_mut(plane);
        let lines = data
            .chunks_mut(stride.max(1))
            .zip(from.plane(plane).0.chunks(stride.max(1)));
        for (line, source) in lines.skip(usize::from(bottom)).step_by(2) {
            if line.len() == source.len() {
                line.copy_from_slice(source);
            }
        }
    }
}

/// A frame's units sorted into its two fields: each one's header and slices.
struct Sorted {
    frame: FieldFrame,
    first: (PictureHeader, Vec<Part>),
    second: Option<(PictureHeader, Vec<Part>)>,
}

/// Reads the headers of a frame coded as two fields from its `units`: the frame's own, its
/// slices', the second field's and its slices'.
fn sort(
    units: &[(u8, Vec<u8>)],
    coding: &Coding,
    limits: &pieria_core::Limits,
) -> Result<Sorted, Error> {
    let data = units.first().map(|(_, d)| d.as_slice()).unwrap_or_default();
    let frame = vc1::parse_field_frame(data, coding)?;
    let header = vc1::parse_field(data, frame.header_bits, coding, &frame, false, limits)?;
    let rows = coding.field_macroblocks().1 as usize;
    let part = |unit: usize, bits: u64, row: usize| Part {
        unit,
        bit: bits as usize,
        rows: (row, rows),
    };
    let mut first = (header, Vec::new());
    first.1.push(part(0, first.0.header_bits, 0));
    let mut second: Option<(PictureHeader, Vec<Part>)> = None;
    let mut seen_second = false;
    let mut after = 0usize;
    for (unit, (suffix, data)) in units.iter().enumerate().skip(1) {
        if *suffix == vc1::FIELD {
            if !seen_second {
                seen_second = true;
                after = rows;
                // A second field that doesn't read is concealed whole.
                second = vc1::parse_field(data, 0, coding, &frame, true, limits)
                    .ok()
                    .map(|h| {
                        let start = part(unit, h.header_bits, 0);
                        (h, vec![start])
                    });
            }
            continue;
        }
        if *suffix != vc1::SLICE {
            continue;
        }
        let Ok(slice) = vc1::parse_field_slice(data, coding, after as u16, limits) else {
            continue;
        };
        let address = usize::from(slice.address);
        if (address > rows) != seen_second {
            continue;
        }
        after = address;
        let parts = if seen_second {
            second.as_mut().map(|s| &mut s.1)
        } else {
            Some(&mut first.1)
        };
        let Some(parts) = parts else {
            continue;
        };
        let start = address % rows.max(1);
        if let Some(last) = parts.last_mut() {
            last.rows.1 = start;
        }
        parts.push(part(unit, slice.header_bits, start));
    }
    Ok(Sorted {
        frame,
        first,
        second,
    })
}

impl Decoder {
    /// Decodes a frame coded as two fields, in its place among the anchors; `units` are its
    /// BDUs, each its start code suffix and its payload, the frame's own first.
    pub(crate) fn field_frame(
        &mut self,
        coding: &Coding,
        units: Vec<(u8, Vec<u8>)>,
        meta: Meta,
        out: &mut Sink<'_>,
    ) -> Result<(), Error> {
        let sorted = match sort(&units, coding, &self.limits) {
            Ok(s) => s,
            Err(e @ Error::TooLarge { .. }) => return Err(e),
            Err(_) => {
                self.stats.dropped += 1;
                return Ok(());
            }
        };
        let [kind, other] = sorted.frame.kinds;
        let meta = Meta {
            kind,
            coding: FrameCoding::FieldInterlace,
            top_field_first: sorted.frame.tff,
            ..meta
        };
        let b = matches!(kind, PictureType::B | PictureType::Bi);
        let (mb_w, mb_h) = buffer_macroblocks(coding);
        let usable = |a: &Option<Anchor>| a.clone().filter(|a| a.frame.fits(mb_w, mb_h));
        let order = &mut self.order;
        let (mut fwd, bwd) = if b {
            let linked = order.previous.clone().filter(|a| a.linked);
            (usable(&linked), usable(&order.last))
        } else {
            (usable(&order.last), None)
        };
        let missing = if b {
            let predicted = kind == PictureType::B || other == PictureType::B;
            bwd.is_none() || (predicted && fwd.is_none())
        } else {
            kind == PictureType::P && fwd.is_none()
        };
        if missing {
            self.stats.skipped += 1;
            return Ok(());
        }
        if !b {
            self.put_out_anchor();
            // Held no longer, an anchor may be remapped in place.
            drop(fwd.take());
            self.drain(out, false)?;
        }
        let cur = self.order.frame(mb_w, mb_h, &self.limits)?;
        let data: Vec<Vec<u8>> = units.into_iter().map(|(_, data)| data).collect();
        self.stats.pictures += 2;
        if b {
            let (header, parts) = sorted.first;
            let work = Work {
                coding: *coding,
                header,
                data,
                parts,
                fwd: fwd.map(|a| a.frame),
                colocated: Arc::default(),
                cur,
                pair: Some(Pair {
                    second: sorted.second,
                    motion: Arc::clone(&self.order.motion),
                    distance: bwd.as_ref().map_or(0, |a| a.distance),
                }),
                bwd: bwd.map(|a| a.frame),
                luma_only: self.luma_only,
            };
            self.send_b(work, meta)?;
        } else {
            self.anchor_pair(coding, sorted, data, cur, meta);
        }
        self.drain(out, false)
    }

    /// Remaps the fields of the anchor before as `header`'s intensity compensation says,
    /// but for the field of parity `own`, which is the frame's own first field: `first` is
    /// remapped there. The pictures still being decoded keep the anchor as it was. Returns
    /// whether `first` was remapped.
    fn compensate_references(&mut self, header: &PictureHeader, own: Option<bool>) -> bool {
        let Some(field) = header.field.filter(|_| header.kind == PictureType::P) else {
            return false;
        };
        let mut changed = false;
        for (bottom, values) in [false, true].into_iter().zip(field.intensity) {
            let Some(values) = values else {
                continue;
            };
            if own == Some(bottom) {
                compensate(&mut self.order.scratch.first, bottom, values);
                changed = true;
            } else if let Some(anchor) = self.order.last.as_mut() {
                compensate(Arc::make_mut(&mut anchor.frame), bottom, values);
            }
        }
        changed
    }

    /// Decodes an anchor frame's two fields and keeps the frame to predict from.
    fn anchor_pair(
        &mut self,
        coding: &Coding,
        sorted: Sorted,
        data: Vec<Vec<u8>>,
        mut cur: Frame,
        mut meta: Meta,
    ) {
        let (mb_w, mb_h) = buffer_macroblocks(coding);
        let (header, parts) = sorted.first;
        let first_bottom = !sorted.frame.tff;
        let none = <[Motion; 2]>::default();
        let mut kept = <[Motion; 2]>::default();
        self.compensate_references(&header, None);
        let anchor = |d: &Self| {
            d.order
                .last
                .as_ref()
                .filter(|a| a.frame.fits(mb_w, mb_h))
                .map(|a| Arc::clone(&a.frame))
        };
        // The anchor is held only while a field is decoded: the second may remap it, in place where
        // nothing else holds it.
        let field = |d: &mut Self, cur: &mut Frame, header, parts, second| {
            let fwd = anchor(d);
            let job = Job {
                coding,
                header,
                data: &data,
                parts,
                fwd: fwd.as_deref(),
                bwd: None,
                motion: &none,
                distance: 0,
                luma_only: d.luma_only,
            };
            decode(&job, cur, &mut d.order.scratch, second)
        };
        let (mut concealed, mut damaged, motion) = field(self, &mut cur, &header, &parts, false);
        *of_mut(&mut kept, first_bottom) = motion;
        let mut remapped = false;
        match &sorted.second {
            Some((header, parts)) => {
                keep_first(&mut self.order.scratch.first, &cur, first_bottom);
                remapped = self.compensate_references(header, Some(first_bottom));
                let (c, d, motion) = field(self, &mut cur, header, parts, true);
                concealed += c;
                damaged += d;
                *of_mut(&mut kept, !first_bottom) = motion;
            }
            None => {
                concealed += conceal(coding, &mut cur, anchor(self).as_deref(), !first_bottom);
                damaged += 1;
            }
        }
        self.count(concealed, damaged);
        meta.concealed = concealed;
        // What later pictures predict from has the first field as the second remapped it.
        let (frame, shown) = if remapped {
            let mut reference = self.order.spare.pop().unwrap_or_default();
            reference.clone_from(&cur);
            copy_field(&mut reference, &self.order.scratch.first, first_bottom);
            (Arc::new(reference), Some(Arc::new(cur)))
        } else {
            (Arc::new(cur), None)
        };
        self.order.colocated = Arc::default();
        self.order.motion = Arc::new(kept);
        self.keep_anchor(Anchor {
            frame,
            meta,
            linked: true,
            reduced: false,
            shown,
            distance: sorted.frame.refdist,
        });
    }
}
