//! Read exactly the stream declared by a DTS-HD file,
//! including neither metadata chunks nor any following audio programs.
use super::*;
use pieria_core::read_exact_at;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Carrier {
    pub(super) trim: Trim,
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
        let range = stream.payload;
        Ok(Some(Self {
            trim: Trim {
                skip: u64::from(stream.skip),
                keep: stream.keep,
            },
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
        if tally.decoded == 0 || (!sink.stopped && self.trim.keep.is_some_and(|n| sink.samples < n))
        {
            return Err(Error::Truncated {
                at: self.start + self.len,
            });
        }
        tally.verdict()
    }
}
