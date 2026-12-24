//! The random streams' pictures: the order they are coded in, which earlier ones each keeps
//! and predicts from, and their slice segments.

use pieria_core::Limits;
use pieria_headers::nal::emulation_prevented;

use super::super::picker::Picker;
use super::{Mix, offset, stored};
use crate::cabac::{CONTEXTS, ctx};
use crate::craft::headers::nal;
use crate::craft::{Random, Writer};
use crate::{Decoder, Frame, Sink};

/// NAL unit types (table 7-1).
const TRAIL_R: u8 = 1;
const IDR_N_LP: u8 = 20;

/// `slice_type` (table 7-7).
const B: u64 = 0;
const P: u64 = 1;
const I: u64 = 2;

/// The orders pictures are coded in, by order count, over and over after the first.
const ORDERS: [&[i64]; 4] = [&[1], &[2, 1], &[4, 2, 1, 3], &[8, 4, 2, 1, 3, 6, 5, 7]];

/// An earlier picture this one keeps: its order count, and whether this one predicts from it.
type Kept = (i64, bool);

/// What the slices of a picture share.
struct Picture {
    first: bool,
    poc: i64,
    /// Its short-term reference pictures before and after it in output order, nearest first,
    /// and its long-term ones.
    sets: [Vec<Kept>; 3],
    temporal: bool,
    /// The order count of the collocated picture, once a slice has chosen one.
    collocated: Option<i64>,
    /// Whether it is one slice, and whether its slices end with tiles.
    one_slice: bool,
    whole_tiles: bool,
    across_slices: bool,
    /// Whether its slices send deblocking offsets of their own.
    deblocking_override: bool,
    /// The type of the slice being written, the block it starts at in tile scan, and whether
    /// the next segment must start another.
    kind: u64,
    slice_from: usize,
    slice_ended: bool,
}

/// A reference picture list: its pictures' order counts, and `list_entry_lX` if it is changed.
type List = (Vec<i64>, Option<Vec<u64>>);

/// Writes pictures after the parameter sets `units` holds; gives the frames they decode to, in
/// output order, as the decoder that wrote them made them.
pub(super) fn write(mix: &Mix, r: &mut Random, units: &mut Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut decoder = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        frames.push(f.data.to_vec());
        Ok(())
    };
    for unit in &*units {
        decoder.push(unit, &mut sink).expect("the parameter sets");
    }
    let order = ORDERS[r.below(4) as usize];
    let count = 7 + r.below(4) as usize;
    let mut pocs = vec![0];
    while pocs.len() < count {
        let from = pocs.iter().max().copied().unwrap_or(0);
        pocs.extend(order.iter().map(|o| from + o));
    }
    // The pictures kept, by order count, and whether each is a long-term reference picture.
    let mut kept: Vec<(i64, bool)> = Vec::new();
    for poc in pocs {
        while kept.len() > 5 || (kept.len() > 1 && r.one_in(5)) {
            kept.remove(r.below(kept.len() as u64) as usize);
        }
        for k in &mut kept {
            k.1 |= mix.long_term && r.one_in(4);
        }
        let mut picture = Picture::new(mix, r, poc, &kept);
        let mut at = 0;
        let end = mix.ctbs().iter().product();
        while at < end {
            let (unit, next) = Segment::write(mix, r, &mut picture, at, (&mut decoder, &mut sink));
            units.push(unit);
            at = next;
        }
        kept.push((poc, false));
    }
    decoder.finish(&mut sink).expect("the last picture");
    let stats = decoder.stats();
    let lost = stats.concealed_blocks + stats.missing_references + stats.dropped_pictures;
    assert_eq!(lost, 0, "{stats:?} {mix:?}");
    frames
}

impl Picture {
    fn new(mix: &Mix, r: &mut Random, poc: i64, kept: &[(i64, bool)]) -> Self {
        let mut sets = [const { Vec::new() }; 3];
        if poc != 0 {
            // One at least is predicted from.
            let sure = r.below(kept.len() as u64) as usize;
            for (i, &(k, long)) in kept.iter().enumerate() {
                let set = if long { 2 } else { usize::from(k > poc) };
                sets[set].push((k, i == sure || !r.one_in(4)));
            }
            sets[0].sort_by_key(|k| -k.0);
            sets[1].sort_by_key(|k| k.0);
        }
        Self {
            first: poc == 0,
            poc,
            sets,
            temporal: mix.temporal_vectors && poc != 0 && !r.one_in(5),
            collocated: None,
            one_slice: r.one_in(3),
            whole_tiles: r.one_in(2),
            across_slices: r.one_in(2),
            deblocking_override: r.one_in(6),
            kind: I,
            slice_from: 0,
            slice_ended: true,
        }
    }

    /// The pictures of each set that this one predicts from.
    fn used(&self) -> [Vec<i64>; 3] {
        self.sets
            .each_ref()
            .map(|s| s.iter().filter(|k| k.1).map(|k| k.0).collect())
    }
}

/// How many bits hold a number below `n` (`Ceil( Log2( n ) )`).
fn bits_for(n: usize) -> u32 {
    usize::BITS - (n - 1).leading_zeros()
}

/// The coding tree blocks in tile scan, by raster address, and for each the last of its tile.
fn tile_scan(mix: &Mix) -> (Vec<usize>, Vec<usize>) {
    let [wide, _] = mix.ctbs();
    let [columns, rows] = &mix.tiles;
    let (mut scan, mut ends) = (Vec::new(), Vec::new());
    let mut top = 0;
    for high in rows {
        let mut left = 0;
        for across in columns {
            for y in top..top + high {
                scan.extend((left..left + across).map(|x| y * wide + x));
            }
            ends.resize(scan.len(), scan.len() - 1);
            left += across;
        }
        top += high;
    }
    (scan, ends)
}

/// The odds of each context's bins being 1, in a thousand, drawn for a segment.
fn odds(r: &mut Random) -> [u64; CONTEXTS] {
    let mut out = [500; CONTEXTS];
    let mut set = |at: usize, count: usize, least: u64, most: u64| {
        out[at..at + count].fill(least + r.below(most - least));
    };
    set(ctx::SAO_MERGE, 1, 50, 500);
    set(ctx::SPLIT_CU, 3, 300, 850);
    set(ctx::BYPASS, 1, 50, 400);
    set(ctx::SKIP, 3, 50, 600);
    set(ctx::PRED_MODE, 1, 50, 600);
    for bin in 0..4 {
        set(ctx::PART_MODE + bin, 1, 150, 700);
    }
    set(ctx::RQT_ROOT_CBF, 1, 100, 700);
    set(ctx::MERGE_FLAG, 1, 200, 800);
    set(ctx::SPLIT_TRANSFORM, 3, 100, 800);
    set(ctx::CBF_LUMA, 2, 50, 500);
    set(ctx::CBF_CHROMA, 4, 50, 500);
    set(ctx::LAST_X, 36, 200, 800); // and LAST_Y
    set(ctx::CODED_SUB_BLOCK, 4, 50, 600);
    set(ctx::SIG, 42, 50, 500);
    set(ctx::GREATER1, 24, 50, 500);
    set(ctx::GREATER2, 6, 100, 500);
    out
}

/// A slice segment being written.
struct Segment<'a> {
    mix: &'a Mix,
    r: &'a mut Random,
    header: Writer,
}

impl<'a> Segment<'a> {
    /// Writes the slice segment of `p` starting at coding tree block `at` in tile scan, its
    /// data by having `decoder` decode it; gives its NAL unit and where the next one starts.
    fn write(
        mix: &'a Mix,
        r: &'a mut Random,
        p: &mut Picture,
        at: usize,
        (decoder, sink): (&mut Decoder, &mut Sink<'_>),
    ) -> (Vec<u8>, usize) {
        let (scan, ends) = tile_scan(mix);
        let mut s = Segment {
            mix,
            r,
            header: Writer::default(),
        };
        let dependent = !p.slice_ended && mix.dependent && s.r.one_in(2);
        if !dependent {
            p.slice_from = at;
            p.kind = if p.first {
                I
            } else {
                [B, B, B, P, P, I][s.r.below(6) as usize]
            };
        }
        let last = s.last_block(p, at, &ends);
        let h = &mut s.header;
        h.flag(at == 0);
        if p.first {
            h.flag(false); // no_output_of_prior_pics_flag
        }
        h.ue(0);
        if at != 0 {
            if mix.dependent {
                h.flag(dependent);
            }
            h.put(scan[at] as u64, bits_for(scan.len()));
        }
        if !dependent {
            s.slice_header(p);
        }
        let substreams = mix.tiled() || mix.wavefront;
        let kind = if p.first { IDR_N_LP } else { TRAIL_R };
        // The decoder that writes the data reads a header with no entry points, unknown yet.
        let mut bare = s.header.clone();
        if substreams {
            bare.ue(0);
        }
        bare.trailing();
        let pcm = 5 + s.r.below(40);
        let odds = odds(s.r);
        let mut picker = Picker::new(Random(s.r.next() | 1), last + 1 - at, odds, pcm);
        if mix.steep && p.first {
            picker.steep();
        }
        let before = decoder.stats();
        let (picker, data) = picker.run(|| {
            let unit = nal(kind, &bare.bytes);
            decoder.push(&unit, sink).expect("the segment");
        });
        let after = decoder.stats();
        assert_eq!(
            (before.damaged_slices, before.skipped_slices),
            (after.damaged_slices, after.skipped_slices),
            "{mix:?}"
        );
        if substreams {
            s.entry_points(&data, &picker.entries);
        }
        s.header.trailing();
        let mut unit = nal(kind, &s.header.bytes);
        unit.extend_from_slice(&emulation_prevented(&data));
        (unit, last + 1)
    }

    /// Picks the segment's last coding tree block, within what tiles and wavefronts allow
    /// (7.4.7.1), and says whether the slice ends with it.
    fn last_block(&mut self, p: &mut Picture, at: usize, ends: &[usize]) -> usize {
        let most = ends.len() - 1;
        let mut last = most;
        if !p.one_slice {
            last = most.min(at + self.r.below(1 + (ends.len() as u64).min(24)) as usize);
        }
        p.slice_ended = false;
        if self.mix.tiled() {
            if p.whole_tiles {
                last = ends[last];
            } else {
                last = last.min(ends[at]);
                p.slice_ended = last == ends[at];
            }
        }
        if self.mix.wavefront {
            let [wide, _] = self.mix.ctbs();
            let inside = !p.slice_from.is_multiple_of(wide);
            if inside || !at.is_multiple_of(wide) {
                last = last.min((at / wide + 1) * wide - 1);
            }
            p.slice_ended = inside && last % wide == wide - 1;
        }
        last
    }

    /// The part of the header a dependent segment leaves out (7.3.6.1).
    fn slice_header(&mut self, p: &mut Picture) {
        let mix = self.mix;
        self.header.ue(p.kind);
        if !p.first {
            self.reference_sets(p);
        }
        let sao = [mix.sao && !self.r.one_in(4), mix.sao && !self.r.one_in(4)];
        if mix.sao {
            self.header.flag(sao[0]);
            self.header.flag(sao[1]);
        }
        if p.kind != I {
            self.prediction(p);
        }
        self.header.se(self.r.below(30) as i64 - 14);
        if mix.slice_chroma_offsets {
            self.header.se(offset(self.r));
            self.header.se(offset(self.r));
        }
        let mut deblocking = mix.deblocking.is_some();
        if mix.deblocking_override {
            self.header.flag(p.deblocking_override);
            if p.deblocking_override {
                self.header.flag(false);
                self.header.se(3);
                self.header.se(-2);
                deblocking = true;
            }
        }
        if mix.across[1] && (sao != [false; 2] || deblocking) {
            self.header.flag(p.across_slices);
        }
    }

    /// The order count and the reference picture sets.
    fn reference_sets(&mut self, p: &Picture) {
        let h = &mut self.header;
        h.put(p.poc as u64 & 255, 8);
        h.flag(false); // the sets sent here
        let [before, after, long] = &p.sets;
        h.ue(before.len() as u64);
        h.ue(after.len() as u64);
        for set in [before, after] {
            let mut from = p.poc;
            for &(poc, used) in set {
                h.ue(poc.abs_diff(from) - 1);
                h.flag(used);
                from = poc;
            }
        }
        if self.mix.long_term {
            h.ue(long.len() as u64);
            for &(poc, used) in long {
                h.put(poc as u64 & 255, 8);
                h.flag(used);
                h.flag(false); // delta_poc_msb_present_flag
            }
        }
        if self.mix.temporal_vectors {
            h.flag(p.temporal);
        }
    }

    /// The reference picture lists of a slice, one of them holding the collocated picture if
    /// another slice has chosen it (8.3.4).
    fn lists(&mut self, p: &Picture) -> Vec<List> {
        let [before, after, long] = p.used();
        let total = before.len() + after.len() + long.len();
        loop {
            let mut lists: Vec<List> = Vec::new();
            for sets in [[&before, &after, &long], [&after, &before, &long]] {
                let count = 1 + self.r.below((total as u64 + 2).min(8)) as usize;
                let all: Vec<i64> = sets.into_iter().flatten().copied().collect();
                let changed = self.mix.list_changes && total > 1 && self.r.one_in(2);
                let entries: Option<Vec<u64>> =
                    changed.then(|| (0..count).map(|_| self.r.below(total as u64)).collect());
                let pictures = match &entries {
                    Some(e) => e.iter().map(|&i| all[i as usize]).collect(),
                    None => all.iter().cycle().take(count).copied().collect(),
                };
                lists.push((pictures, entries));
            }
            if p.kind == P {
                lists.pop();
            }
            let holds = |c: &i64| lists.iter().any(|l| l.0.contains(c));
            if !p.temporal || p.collocated.as_ref().is_none_or(holds) {
                return lists;
            }
        }
    }

    /// What a P or B slice says of its prediction: its lists, the collocated picture, weights
    /// and how many merging candidates there are.
    fn prediction(&mut self, p: &mut Picture) {
        let mix = self.mix;
        let lists = self.lists(p);
        let b = p.kind == B;
        let total: usize = p.used().iter().map(Vec::len).sum();
        self.header.flag(true); // num_ref_idx_active_override_flag
        for (pictures, _) in &lists {
            self.header.ue(pictures.len() as u64 - 1);
        }
        if mix.list_changes && total > 1 {
            for (_, entries) in &lists {
                self.header.flag(entries.is_some());
                for &e in entries.iter().flatten() {
                    self.header.put(e, bits_for(total));
                }
            }
        }
        if b {
            self.header.flag(self.r.one_in(3)); // mvd_l1_zero_flag
        }
        if mix.cabac_init {
            self.header.flag(self.r.one_in(2));
        }
        if p.temporal {
            let places: Vec<(usize, usize, i64)> = lists
                .iter()
                .enumerate()
                .flat_map(|(l, list)| list.0.iter().enumerate().map(move |(i, &c)| (l, i, c)))
                .filter(|&(_, _, c)| p.collocated.is_none_or(|chosen| chosen == c))
                .collect();
            let (list, i, poc) = places[self.r.below(places.len() as u64) as usize];
            p.collocated = Some(poc);
            if b {
                self.header.flag(list == 0);
            }
            if lists[list].0.len() > 1 {
                self.header.ue(i as u64);
            }
        }
        if mix.weighted[usize::from(b)] {
            let counts: Vec<usize> = lists.iter().map(|l| l.0.len()).collect();
            self.weights(&counts);
        }
        self.header.ue(self.r.below(5)); // five_minus_max_num_merge_cand
    }

    /// `pred_weight_table( )` (7.3.6.3) for lists of `counts` entries.
    fn weights(&mut self, counts: &[usize]) {
        let luma = self.r.below(8) as i64;
        self.header.ue(luma as u64);
        self.header.se(self.r.below(8) as i64 - luma);
        for &n in counts {
            let sent = [0; 2].map(|_| -> Vec<bool> { (0..n).map(|_| self.r.one_in(2)).collect() });
            for &flag in sent.iter().flatten() {
                self.header.flag(flag);
            }
            for i in 0..n {
                for (components, reach, sent) in [(1, 20, sent[0][i]), (2, 100, sent[1][i])] {
                    for _ in 0..if sent { components } else { 0 } {
                        let far = if self.r.one_in(6) { 127 } else { 8 };
                        self.header
                            .se(self.r.below(2 * far + 1) as i64 - far as i64);
                        self.header
                            .se(self.r.below(2 * reach + 1) as i64 - reach as i64);
                    }
                }
            }
        }
    }

    /// The entry points of the substreams of `data` starting at `entries`, as the NAL unit
    /// stores it.
    fn entry_points(&mut self, data: &[u8], entries: &[usize]) {
        self.header.ue(entries.len() as u64);
        if entries.is_empty() {
            return;
        }
        self.header.ue(31);
        let mut from = 0;
        for &e in entries {
            let at = stored(&data[..e]);
            self.header.put((at - from) as u64 - 1, 32);
            from = at;
        }
    }
}
