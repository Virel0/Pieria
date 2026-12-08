//! Residues (Vorbis I, 8): the fine spectral detail, coded in partitions, each partition's class
//! choosing the books its values come from over up to eight passes. Type 0 interleaves a
//! partition's vectors, type 1 lays them one after another, and type 2 codes every channel as one
//! vector, interleaved, in type 1's way.

use pieria_core::Error;

use crate::bits::Bits;
use crate::codebook::Codebook;
use crate::setup::{invalid, short};

/// A residue's description (Vorbis I, 8.6.1).
#[derive(Debug, Clone)]
pub(crate) struct Residue {
    kind: u8,
    begin: usize,
    end: usize,
    partition_size: usize,
    classifications: usize,
    classbook: usize,
    /// For each classification, the book of each pass, if it codes one.
    books: Vec<[Option<usize>; 8]>,
}

/// What a residue decode needs to keep between packets: each channel's partition classes.
#[derive(Debug, Default, Clone)]
pub(crate) struct Scratch {
    classes: Vec<u8>,
}

impl Residue {
    pub(crate) fn read(b: &mut Bits<'_>, books: &[Codebook]) -> Result<Self, Error> {
        let kind = b.read(16).ok_or(short())?;
        if kind > 2 {
            return Err(invalid("a Vorbis residue type other than 0 to 2"));
        }
        let begin = b.read(24).ok_or(short())? as usize;
        let end = b.read(24).ok_or(short())? as usize;
        let partition_size = b.read(24).ok_or(short())? as usize + 1;
        let classifications = b.read(6).ok_or(short())? as usize + 1;
        let classbook = b.read(8).ok_or(short())? as usize;
        if books.get(classbook).is_none() {
            return Err(invalid(
                "a Vorbis residue naming a codebook that isn't there",
            ));
        }
        let mut cascades = Vec::with_capacity(classifications);
        for _ in 0..classifications {
            let low = b.read(3).ok_or(short())?;
            let high = if b.flag().ok_or(short())? {
                b.read(5).ok_or(short())?
            } else {
                0
            };
            cascades.push(high << 3 | low);
        }
        let mut list = Vec::with_capacity(classifications);
        for cascade in cascades {
            let mut passes = [None; 8];
            for (pass, slot) in passes.iter_mut().enumerate() {
                if cascade & (1 << pass) == 0 {
                    continue;
                }
                let n = b.read(8).ok_or(short())? as usize;
                let book = books.get(n).ok_or(invalid(
                    "a Vorbis residue naming a codebook that isn't there",
                ))?;
                if !book.has_values() {
                    return Err(invalid("a Vorbis residue book without vectors"));
                }
                *slot = Some(n);
            }
            list.push(passes);
        }
        Ok(Self {
            kind: kind as u8,
            begin,
            end,
            partition_size,
            classifications,
            classbook,
            books: list,
        })
    }

    /// Decodes the residue of the channels `vectors` holds, each `n` values long and zeroed
    /// before, skipping those `skip` marks (Vorbis I, 8.6.2). The packet ending stops the decode
    /// with what has been read, as the specification says.
    #[inline(always)]
    pub(crate) fn decode(
        &self,
        b: &mut Bits<'_>,
        books: &[Codebook],
        vectors: &mut [&mut [f32]],
        skip: &[bool],
        scratch: &mut Scratch,
    ) {
        let channels = vectors.len();
        let n = vectors.first().map_or(0, |v| v.len());
        if self.kind == 2 {
            if skip.iter().take(channels).all(|&s| s) {
                return;
            }
            let decoded = [false];
            let mut target = Target::Interleaved(vectors);
            self.decode_vectors(b, books, &mut target, n * channels, 1, &decoded, scratch);
        } else {
            let mut target = Target::Separate(vectors);
            self.decode_vectors(b, books, &mut target, n, channels, skip, scratch);
        }
    }

    /// The partition loop over `channels` vectors of `size` values (8.6.2).
    #[allow(
        clippy::too_many_arguments,
        reason = "the decode's own state, passed down once"
    )]
    #[inline(always)]
    fn decode_vectors(
        &self,
        b: &mut Bits<'_>,
        books: &[Codebook],
        target: &mut Target<'_, '_>,
        size: usize,
        channels: usize,
        skip: &[bool],
        scratch: &mut Scratch,
    ) {
        let begin = self.begin.min(size);
        let end = self.end.min(size);
        let partitions = end.saturating_sub(begin) / self.partition_size;
        if partitions == 0 {
            return;
        }
        let Some(classbook) = books.get(self.classbook) else {
            return;
        };
        let per_word = classbook.dimensions;
        let stride = partitions + per_word;
        scratch.classes.clear();
        scratch.classes.resize(stride * channels, 0);
        let classes = &mut scratch.classes;
        for pass in 0..8 {
            let mut partition = 0;
            while partition < partitions {
                if pass == 0 {
                    for ch in (0..channels).filter(|&c| !skip.get(c).copied().unwrap_or(true)) {
                        let Some(mut word) = classbook.entry(b) else {
                            return;
                        };
                        for i in (0..per_word).rev() {
                            if let Some(slot) = classes.get_mut(ch * stride + partition + i) {
                                *slot = (word as usize % self.classifications) as u8;
                            }
                            word /= self.classifications as u32;
                        }
                    }
                }
                for _ in 0..per_word {
                    if partition >= partitions {
                        break;
                    }
                    for ch in (0..channels).filter(|&c| !skip.get(c).copied().unwrap_or(true)) {
                        let class = classes.get(ch * stride + partition).copied().unwrap_or(0);
                        let book = self
                            .books
                            .get(usize::from(class))
                            .and_then(|p| p.get(pass).copied().flatten());
                        let Some(book) = book.and_then(|n| books.get(n)) else {
                            continue;
                        };
                        let offset = begin + partition * self.partition_size;
                        if !self.partition(b, book, target, ch, offset) {
                            return;
                        }
                    }
                    partition += 1;
                }
            }
        }
    }

    /// Adds one partition's vectors into channel `ch` from `offset`, or says the packet ended.
    #[inline(always)]
    fn partition(
        &self,
        b: &mut Bits<'_>,
        book: &Codebook,
        target: &mut Target<'_, '_>,
        ch: usize,
        offset: usize,
    ) -> bool {
        let dims = book.dimensions;
        if self.kind == 0 {
            let step = self.partition_size / dims;
            for i in 0..step {
                let Some(entry) = book.entry(b) else {
                    return false;
                };
                for (j, &v) in book.vector(entry).iter().enumerate() {
                    target.add(ch, offset + i + j * step, v);
                }
            }
            return true;
        }
        let fast = match book.dimensions {
            2 => self.vectors::<2>(b, book, target, ch, offset),
            4 => self.vectors::<4>(b, book, target, ch, offset),
            8 => self.vectors::<8>(b, book, target, ch, offset),
            _ => None,
        };
        if let Some(read) = fast {
            return read;
        }
        let mut i = 0;
        while i < self.partition_size {
            let Some(entry) = book.entry(b) else {
                return false;
            };
            target.add_run(ch, offset + i, book.vector(entry));
            i += dims;
        }
        true
    }
}

impl Residue {
    /// [`Residue::partition`] for types 1 and 2 with a book of `D` values a vector, where the
    /// partition is whole vectors and lies within its channel or, for type 2, its pair of
    /// channels: the vectors added straight into place. `None`, before reading anything,
    /// where it doesn't apply.
    #[inline(always)]
    fn vectors<const D: usize>(
        &self,
        b: &mut Bits<'_>,
        book: &Codebook,
        target: &mut Target<'_, '_>,
        ch: usize,
        offset: usize,
    ) -> Option<bool> {
        let size = self.partition_size;
        if !size.is_multiple_of(D) {
            return None;
        }
        match target {
            Target::Separate(v) => {
                let run = v.get_mut(ch)?.get_mut(offset..offset + size)?;
                for chunk in run.as_chunks_mut::<D>().0 {
                    let Some(entry) = book.entry(b) else {
                        return Some(false);
                    };
                    if let Some(values) = book.vector_of::<D>(entry) {
                        for (slot, &value) in chunk.iter_mut().zip(values) {
                            *slot += value;
                        }
                    }
                }
                Some(true)
            }
            // Stereo: the interleaved vector's even values are the first channel's, its odd
            // ones the second's.
            Target::Interleaved(v) => {
                let [left, right] = &mut v[..] else {
                    return None;
                };
                if !offset.is_multiple_of(2) {
                    return None;
                }
                let (at, half) = (offset / 2, size / 2);
                let left = left.get_mut(at..at + half)?;
                let right = right.get_mut(at..at + half)?;
                let runs = left
                    .chunks_exact_mut(D / 2)
                    .zip(right.chunks_exact_mut(D / 2));
                for (l, r) in runs {
                    let Some(entry) = book.entry(b) else {
                        return Some(false);
                    };
                    if let Some(values) = book.vector_of::<D>(entry) {
                        let pairs = values.as_chunks::<2>().0;
                        for ((l, r), &[a, b]) in l.iter_mut().zip(r.iter_mut()).zip(pairs) {
                            *l += a;
                            *r += b;
                        }
                    }
                }
                Some(true)
            }
        }
    }
}

/// Where decoded residue values go: each channel's own vector, or for type 2 one vector
/// interleaving every channel's.
enum Target<'v, 's> {
    Separate(&'v mut [&'s mut [f32]]),
    Interleaved(&'v mut [&'s mut [f32]]),
}

impl Target<'_, '_> {
    #[inline]
    fn add(&mut self, ch: usize, at: usize, value: f32) {
        let slot = match self {
            Self::Separate(v) => v.get_mut(ch).and_then(|v| v.get_mut(at)),
            Self::Interleaved(v) => {
                let channels = v.len().max(1);
                v.get_mut(at % channels)
                    .and_then(|v| v.get_mut(at / channels))
            }
        };
        if let Some(slot) = slot {
            *slot += value;
        }
    }

    #[inline]
    fn add_run(&mut self, ch: usize, at: usize, values: &[f32]) {
        match self {
            Self::Separate(v) => {
                let run = v
                    .get_mut(ch)
                    .and_then(|v| v.get_mut(at..))
                    .unwrap_or_default();
                for (slot, &value) in run.iter_mut().zip(values) {
                    *slot += value;
                }
            }
            Self::Interleaved(v) => {
                // Stereo, the common case, a pair at a time.
                if let [left, right] = &mut v[..]
                    && at.is_multiple_of(2)
                    && values.len().is_multiple_of(2)
                {
                    let i = at / 2;
                    let pairs = values.as_chunks::<2>().0;
                    let lr = left.get_mut(i..).unwrap_or_default().iter_mut();
                    let rr = right.get_mut(i..).unwrap_or_default().iter_mut();
                    for ((l, r), &[a, b]) in lr.zip(rr).zip(pairs) {
                        *l += a;
                        *r += b;
                    }
                    return;
                }
                // Value `at` of the interleaved vector is channel `at % channels`'s value
                // `at / channels`.
                let channels = v.len().max(1);
                let (mut c, mut i) = (at % channels, at / channels);
                for &value in values {
                    if let Some(slot) = v.get_mut(c).and_then(|v| v.get_mut(i)) {
                        *slot += value;
                    }
                    c += 1;
                    if c == channels {
                        c = 0;
                        i += 1;
                    }
                }
            }
        }
    }
}
