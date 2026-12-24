//! Read exactly the stream declared by a DTS-HD file,
//! including neither metadata chunks nor any following audio programs.
use super::*;
use pieria_core::read_exact_at;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Carrier {
    pub(super) trim: Trim,
    /// The rate the header counts frames and the trim's samples at.
    rate: u32,
    start: u64,
    len: u64,
}

impl Carrier {
    pub(super) fn dtshd<S: Source + ?Sized>(
        source: &S,
        limits: &Limits,
    ) -> Result<Option<Self>, Error> {
        let mut head = [0; 8];
        if read_at(source, 0, &mut head)? != 8 || &head != b"DTSHDHDR" {
            return Ok(None);
        }
        let stream = pieria_probe::dts_hd_stream(source, limits)?;
        let (skip, header) = (u64::from(stream.skip), stream.header);
        let coded = u64::from(header.frames) * u64::from(header.samples_per_frame);
        if skip >= coded || stream.keep.is_some_and(|n| n + skip > coded) {
            return Err(Error::Invalid {
                at: 0,
                what: "a DTS-HD file whose trim is longer than its stream",
            });
        }
        let range = stream.payload;
        Ok(Some(Self {
            trim: Trim {
                skip,
                keep: stream.keep,
            },
            rate: header.sample_rate,
            start: range.start,
            len: range.end - range.start,
        }))
    }

    pub(super) fn decode<S: Source + ?Sized>(
        self,
        source: &S,
        limits: &Limits,
        sink: &mut Sink<'_, '_>,
    ) -> Result<(), Error> {
        sink.counted_at(self.rate);
        let mut frames = Frames::dts_carrier();
        let mut stream = ByteStream::default();
        let mut tally = Tally::default();
        let size = limits.allocation(self.len.min(AHEAD as u64), self.start)?;
        let mut bytes = vec![0; size];
        let mut done = 0u64;
        while done < self.len {
            let at = self.start + done;
            let count = (self.len - done).min(size as u64) as usize;
            let input = bytes.get_mut(..count).ok_or(Error::Truncated { at })?;
            read_exact_at(source, at, input)?;
            done += count as u64;
            stream.push(input, limits)?;
            if stream
                .drain(&mut frames, sink, &mut tally, done == self.len)?
                .is_break()
            {
                break;
            }
        }
        // The sink stops where the trim's end is reached, or the caller says so.
        if tally.decoded == 0 || (!sink.stopped && self.trim.keep.is_some()) {
            return Err(Error::Truncated {
                at: self.start + self.len,
            });
        }
        tally.verdict()
    }
}
