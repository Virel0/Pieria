//! The header of a frame to write.

use super::{Rng, Writer};
use crate::tables::{COEF_UPDATE_PROBS, MV_UPDATE_PROBS};

/// What a frame changes of the segments' numbers: whether they stand for the frame's own, and the
/// quantizers and filter levels.
pub(crate) type SegmentData = (bool, [Option<i32>; 4], [Option<i32>; 4]);

/// The probabilities of the segments' tree if the frame says which each macroblock is in, and what it
/// changes of their numbers.
pub(crate) type Segments = (Option<[Option<i32>; 3]>, Option<SegmentData>);

/// A frame's header: all at rest as [`Plan::key`] and [`Plan::inter`] give it, for the tests to
/// change fields of.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    pub(crate) key: bool,
    pub(crate) version: u8,
    pub(crate) shown: bool,
    pub(crate) size: [u32; 2],
    /// None where macroblocks are in no segments.
    pub(crate) segments: Option<Segments>,
    pub(crate) simple: bool,
    pub(crate) level: u32,
    pub(crate) sharpness: u32,
    /// Whether the filter's level changes by reference frame and mode, and what the frame changes of
    /// those changes.
    pub(crate) by_mode: Option<Option<[Option<i32>; 8]>>,
    pub(crate) partitions: u32,
    pub(crate) quantizer: u32,
    pub(crate) deltas: [Option<i32>; 5],
    /// What the golden and altref frames become: none for this frame, or the two bits that say.
    pub(crate) golden: Option<u32>,
    pub(crate) altref: Option<u32>,
    pub(crate) bias: [bool; 2],
    pub(crate) keep_probs: bool,
    pub(crate) refresh_last: bool,
    pub(crate) coded_prob: Option<u32>,
    /// The probabilities of the reference frames.
    pub(crate) reference: [u32; 3],
    pub(crate) y_probs: Option<[u32; 4]>,
    pub(crate) uv_probs: Option<[u32; 3]>,
    /// Which of the tokens' and of the vectors' probabilities change, in a thousand.
    pub(crate) coef_changes: u32,
    pub(crate) mv_changes: u32,
    /// What the changed ones follow from.
    pub(crate) rng: Rng,
}

impl Plan {
    /// A key frame of `size`.
    pub(crate) fn key(size: [u32; 2]) -> Self {
        Self {
            key: true,
            version: 0,
            shown: true,
            size,
            segments: None,
            simple: false,
            level: 10,
            sharpness: 0,
            by_mode: None,
            partitions: 0,
            quantizer: 20,
            deltas: [None; 5],
            golden: Some(0),
            altref: Some(0),
            bias: [false; 2],
            keep_probs: true,
            refresh_last: true,
            coded_prob: Some(128),
            reference: [40, 128, 128],
            y_probs: None,
            uv_probs: None,
            coef_changes: 0,
            mv_changes: 0,
            rng: Rng::new(1),
        }
    }

    /// A frame predicted from others.
    pub(crate) fn inter() -> Self {
        Self {
            key: false,
            ..Self::key([0; 2])
        }
    }

    /// A frame with everything a header may say chosen at random.
    pub(crate) fn random(rng: &mut Rng, key: bool, size: [u32; 2]) -> Self {
        fn maybe<T>(rng: &mut Rng, percent: u32, f: impl FnOnce(&mut Rng) -> T) -> Option<T> {
            rng.percent(percent).then(|| f(rng))
        }
        let signed = |rng: &mut Rng, most: u32| {
            let v = rng.below(most + 1) as i32;
            if rng.percent(50) { -v } else { v }
        };
        let segments = maybe(rng, 60, |rng| {
            let map = maybe(rng, 50, |rng| {
                [0; 3].map(|_| maybe(rng, 80, |rng| rng.below(255) as i32 + 1))
            });
            let data = maybe(rng, 50, |rng| {
                let quantizers = [0; 4].map(|_| maybe(rng, 70, |rng| signed(rng, 40)));
                let levels = [0; 4].map(|_| maybe(rng, 70, |rng| signed(rng, 40)));
                (rng.percent(50), quantizers, levels)
            });
            (map, data)
        });
        Self {
            segments,
            simple: rng.percent(30),
            level: if rng.percent(20) { 0 } else { rng.below(64) },
            sharpness: rng.below(8),
            by_mode: maybe(rng, 60, |rng| {
                maybe(rng, 60, |rng| {
                    [0; 8].map(|_| maybe(rng, 60, |rng| signed(rng, 30)))
                })
            }),
            partitions: rng.below(4),
            quantizer: rng.below(128),
            deltas: [0; 5].map(|_| maybe(rng, 40, |rng| signed(rng, 15))),
            golden: maybe(rng, 80, |rng| rng.below(4)),
            altref: maybe(rng, 80, |rng| rng.below(4)),
            bias: [rng.percent(40), rng.percent(40)],
            keep_probs: rng.percent(60),
            refresh_last: rng.percent(80),
            coded_prob: maybe(rng, 80, |rng| rng.below(255) + 1),
            reference: [rng.below(120) + 1, rng.below(255) + 1, rng.below(255) + 1],
            y_probs: maybe(rng, 20, |rng| [0; 4].map(|_| rng.below(255) + 1)),
            uv_probs: maybe(rng, 20, |rng| [0; 3].map(|_| rng.below(255) + 1)),
            coef_changes: rng.below(60),
            mv_changes: rng.below(200),
            rng: rng.fork(),
            key,
            ..Self::key(size)
        }
    }

    /// The frame's tag, before a first partition of `len` bytes.
    pub(super) fn tag(&self, len: usize) -> Vec<u8> {
        let tag = u32::from(!self.key)
            | u32::from(self.version) << 1
            | u32::from(self.shown) << 4
            | (len as u32) << 5;
        let mut out = tag.to_le_bytes()[..3].to_vec();
        if self.key {
            out.extend([0x9D, 0x01, 0x2A]);
            for side in self.size {
                out.extend((side as u16).to_le_bytes());
            }
        }
        out
    }

    fn write_segments(&self, w: &mut Writer) {
        w.put(128, self.segments.is_some());
        let Some((map, data)) = &self.segments else {
            return;
        };
        w.put(128, map.is_some());
        w.put(128, data.is_some());
        if let Some((absolute, quantizers, levels)) = data {
            w.put(128, *absolute);
            // A quantizer or level of a segment's own is never less than 0.
            let held = |v: &Option<i32>| v.map(|v| if *absolute { v.abs() } else { v });
            quantizers.iter().for_each(|v| w.put_optional(7, held(v)));
            levels.iter().for_each(|v| w.put_optional(6, held(v)));
        }
        for prob in map.iter().flatten() {
            w.put(128, prob.is_some());
            if let Some(prob) = prob {
                w.put_literal(8, *prob as u32);
            }
        }
    }

    /// Writes the header.
    pub(crate) fn write(&self, w: &mut Writer) {
        let mut rng = self.rng.clone();
        if self.key {
            w.put_literal(2, 0);
        }
        self.write_segments(w);
        w.put(128, self.simple);
        w.put_literal(6, self.level);
        w.put_literal(3, self.sharpness);
        w.put(128, self.by_mode.is_some());
        if let Some(changes) = &self.by_mode {
            w.put(128, changes.is_some());
            let changes = changes.iter().flatten();
            changes.for_each(|v| w.put_optional(6, *v));
        }
        w.put_literal(2, self.partitions);
        w.put_literal(7, self.quantizer);
        self.deltas.iter().for_each(|v| w.put_optional(4, *v));
        if !self.key {
            w.put(128, self.golden.is_none());
            w.put(128, self.altref.is_none());
            for copy in [self.golden, self.altref].into_iter().flatten() {
                w.put_literal(2, copy);
            }
            self.bias.iter().for_each(|&bias| w.put(128, bias));
        }
        w.put(128, self.keep_probs);
        if !self.key {
            w.put(128, self.refresh_last);
        }
        for &p in COEF_UPDATE_PROBS
            .as_flattened()
            .as_flattened()
            .as_flattened()
        {
            let change = rng.below(1000) < self.coef_changes;
            w.put(p, change);
            if change {
                w.put_literal(8, rng.below(255) + 1);
            }
        }
        w.put(128, self.coded_prob.is_some());
        if let Some(p) = self.coded_prob {
            w.put_literal(8, p);
        }
        if self.key {
            return;
        }
        self.reference.iter().for_each(|&p| w.put_literal(8, p));
        w.put(128, self.y_probs.is_some());
        let y = self.y_probs.iter().flatten();
        y.for_each(|&p| w.put_literal(8, p));
        w.put(128, self.uv_probs.is_some());
        let uv = self.uv_probs.iter().flatten();
        uv.for_each(|&p| w.put_literal(8, p));
        for &p in MV_UPDATE_PROBS.as_flattened() {
            let change = rng.below(1000) < self.mv_changes;
            w.put(p, change);
            if change {
                w.put_literal(7, rng.below(128));
            }
        }
    }
}
