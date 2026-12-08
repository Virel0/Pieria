//! Reading parametric stereo's data, as `docs/observations/aac-ps-syntax.md` records its
//! layout and ffmpeg's handling of it: a header now and then, each frame's envelopes, their IID
//! and ICC values, and the extension that holds IPD and OPD. Values come out in steps as coded,
//! each band's after its deltas across frequency or time; what they do to the audio is for the
//! stages after.
//!
//! ffmpeg keeps one row of values per envelope and carries the rows from frame to frame: a
//! frame's first envelope steps across time from the row of the last frame's last envelope,
//! each later one from the row before it, and a row keeps, past the bands a frame writes, what
//! an earlier frame left there. [`Reader`] keeps the same rows.

use crate::bits::Bits;
use pieria_core::Error;

mod steps;

use steps::{Levels, read_levels, read_phases};

/// The most envelopes a frame codes.
pub const MAX_CODED: usize = 4;
/// The most envelopes a frame holds: the coded ones and one appended after coded borders that
/// end before the frame's last slot.
pub const MAX_ENVELOPES: usize = MAX_CODED + 1;
/// The most IID and ICC bands: 34, in modes 2 and 5.
pub const MAX_BANDS: usize = 34;
/// The most IPD and OPD bands: 17, under IID modes 2 and 5.
pub const MAX_PHASE_BANDS: usize = 17;

/// IID and ICC bands by mode modulo 3.
const BANDS: [usize; 3] = [10, 20, 34];
/// IPD and OPD bands by IID mode modulo 3.
const PHASE_BANDS: [usize; 3] = [5, 11, 17];
/// Envelopes by the 2-bit field when the frame doesn't code its borders.
const FIXED_ENVELOPES: [usize; 4] = [0, 1, 2, 4];
/// The highest mode; 6 and 7 are refused.
const TOP_MODE: u8 = 5;
/// The first IID mode in fine steps.
const FINE_MODES: u8 = 3;
/// The bits of a coded border.
const BORDER_BITS: u32 = 5;
/// The last coded border that appends no envelope.
const LAST_BORDER: u8 = 31;

/// What the last header said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// The IID mode, 0 to 5, when IID is coded.
    pub iid: Option<u8>,
    /// The ICC mode, 0 to 5, when ICC is coded.
    pub icc: Option<u8>,
    /// Whether frames carry the extension that holds IPD and OPD.
    pub extension: bool,
}

/// Where a frame's IPD and OPD came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phases {
    /// The frame didn't code them: the rows hold what they held.
    Kept,
    /// The frame turned them off: every row zero.
    Off,
    /// Read with the frame.
    Read,
}

/// One envelope's row of values, in steps: IID from -7 to 7 in coarse modes and -15 to 15 in
/// fine ones, ICC from 0 to 7, IPD and OPD from 0 to 7. Bands past the count a frame wrote hold
/// what an earlier frame left in this row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope {
    /// Inter-channel intensity differences.
    pub iid: [i8; MAX_BANDS],
    /// Inter-channel coherence.
    pub icc: [i8; MAX_BANDS],
    /// Inter-channel phase differences, in eighths of a turn.
    pub ipd: [i8; MAX_PHASE_BANDS],
    /// Overall phase differences, in eighths of a turn.
    pub opd: [i8; MAX_PHASE_BANDS],
}

impl Default for Envelope {
    fn default() -> Self {
        Self {
            iid: [0; MAX_BANDS],
            icc: [0; MAX_BANDS],
            ipd: [0; MAX_PHASE_BANDS],
            opd: [0; MAX_PHASE_BANDS],
        }
    }
}

/// One frame's parametric stereo data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    /// The header in force: this frame's, or the last one's.
    pub header: Header,
    /// The last IID mode a header coded IID with; None before any, when there are no IPD and
    /// OPD bands.
    pub iid_mode: Option<u8>,
    /// The last ICC mode a header coded ICC with.
    pub icc_mode: Option<u8>,
    /// Whether the frame codes its envelopes' borders.
    pub coded_borders: bool,
    /// How many envelopes the frame codes, 0 to 4.
    pub envelopes: usize,
    /// Whether an envelope was appended after the coded ones: coded borders whose last is
    /// below 31 append one, a copy of the last.
    pub appended: bool,
    /// The coded borders, in the frame's QMF slots, when `coded_borders`.
    pub borders: [u8; MAX_CODED],
    /// The rows of values after the frame: one per envelope the frame holds, the appended one
    /// included, and a frame of no envelopes holds one, a copy of the last frame's last row.
    /// The rows past those hold what earlier frames left.
    pub values: [Envelope; MAX_ENVELOPES],
    /// Where IPD and OPD came from.
    pub phases: Phases,
    /// The bits the frame's data took, its extension's whole count included.
    pub bits: usize,
}

impl Frame {
    /// The IID bands: 10, 20 or 34; 0 before IID was ever coded.
    pub fn iid_bands(&self) -> usize {
        self.iid_mode.map_or(0, bands)
    }

    /// The ICC bands: 10, 20 or 34; 0 before ICC was ever coded.
    pub fn icc_bands(&self) -> usize {
        self.icc_mode.map_or(0, bands)
    }

    /// The IPD and OPD bands: 5, 11 or 17 by the IID mode; 0 before IID was ever coded.
    pub fn phase_bands(&self) -> usize {
        phase_bands(self.iid_mode)
    }

    /// Whether IID is in fine steps.
    pub fn fine(&self) -> bool {
        self.iid_mode.is_some_and(|m| m >= FINE_MODES)
    }

    /// The envelopes the frame holds: the coded ones and the appended one, or one for a
    /// frame of none.
    pub fn held(&self) -> usize {
        (self.envelopes + usize::from(self.appended)).max(1)
    }
}

fn bands(mode: u8) -> usize {
    BANDS
        .get(usize::from(mode % 3))
        .copied()
        .unwrap_or(MAX_BANDS)
}

fn phase_bands(mode: Option<u8>) -> usize {
    mode.and_then(|m| PHASE_BANDS.get(usize::from(m % 3)).copied())
        .unwrap_or(0)
}

/// Reads parametric stereo data frame after frame, carrying from frame to frame what ffmpeg
/// carries: the header in force, the modes, each envelope's row of values, and how many
/// envelopes the last frame held. A header takes effect field by field as it reads, even in a
/// frame refused later. Frames mix only after a frame with a header read whole: data before
/// any header is read with IID, ICC and the extension off and refused, as ffmpeg decodes such
/// frames as without parametric stereo. A refused frame zeroes the rows, and the frames after
/// it are read and refused until the next header, which steps from zero, as in ffmpeg.
#[derive(Debug, Clone)]
pub struct Reader {
    header: Option<Header>,
    /// Whether frames mix: set by a header read whole, cleared by a refusal.
    started: bool,
    iid_mode: Option<u8>,
    icc_mode: Option<u8>,
    rows: [Envelope; MAX_ENVELOPES],
    /// The envelopes the last frame held.
    previous: usize,
    /// What the last frame refused leaves for the frames after it.
    refusal: Refusal,
}

/// What a frame the reader refused leaves for the mixing of the frames after it, as ffmpeg
/// keeps it (`docs/observations/aac-ps-decode.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// The envelopes it counts for where the next frame's mixes start: those it holds when it
    /// was read whole (data past `len` included), those it coded when refused after saying,
    /// None when refused before.
    pub envelopes: Option<usize>,
    /// Where its IPD and OPD came from: on or off once its extension's flag was read.
    pub phases: Phases,
    /// The header it was read whole by: its grid counts as read.
    pub header: Option<Header>,
}

impl Default for Refusal {
    fn default() -> Self {
        Self {
            envelopes: None,
            phases: Phases::Kept,
            header: None,
        }
    }
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            header: None,
            started: false,
            iid_mode: None,
            icc_mode: None,
            rows: [Envelope::default(); MAX_ENVELOPES],
            previous: 1,
            refusal: Refusal::default(),
        }
    }
}

impl Reader {
    /// A reader before any header.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads one frame's data: `data` the bytes holding it, from bit `start` (after its
    /// extension ID), `len` the bits its SBR extension gives it, `data` running on past them
    /// as ffmpeg reads on. Refused: data before a header, IID or ICC modes 6 and 7, coded
    /// borders that fall, IID or ICC values out of their range (the IID a frame of no
    /// envelopes holds included, against the header's mode), an extension that runs past its
    /// own count, and data that runs past `len`. After a refusal, frames without a header are
    /// read by the header in force, the refused frame's as far as it read, and refused: what
    /// they leave is in [`Reader::refusal`].
    pub fn read(&mut self, data: &[u8], start: usize, len: usize) -> Result<Frame, Error> {
        let mut bits = Bits::new(data);
        let mut next = self.clone();
        next.refusal = Refusal::default();
        let read = bits.skip(start).and_then(|()| {
            let headed = bits.peek(1) == 1;
            let total = bits.left();
            let mut frame = next.frame(&mut bits)?;
            frame.bits = total - bits.left();
            if frame.bits > len {
                // Read whole, then refused: its envelopes, phases and grid count.
                next.refusal = Refusal {
                    envelopes: Some(frame.held()),
                    phases: frame.phases,
                    header: Some(frame.header),
                };
                return Err(bits.invalid("parametric stereo data past its extension"));
            }
            Ok((frame, headed || self.started))
        });
        match read {
            Ok((frame, true)) => {
                *self = next;
                self.started = true;
                Ok(frame)
            }
            Ok((frame, false)) => {
                *self = next;
                self.refusal = Refusal {
                    envelopes: Some(frame.held()),
                    phases: frame.phases,
                    header: Some(frame.header),
                };
                Err(bits.invalid("parametric stereo data after a refusal, before a header"))
            }
            Err(e) => {
                // What a header read is kept even when its frame is refused.
                self.header = next.header;
                self.iid_mode = next.iid_mode;
                self.icc_mode = next.icc_mode;
                self.refusal = next.refusal;
                self.started = false;
                self.rows = [Envelope::default(); MAX_ENVELOPES];
                self.previous = 1;
                Err(e)
            }
        }
    }

    /// What the last frame refused leaves for the mixing of the frames after it.
    pub fn refusal(&self) -> Refusal {
        self.refusal
    }

    /// Reads a frame after the extension ID.
    fn frame(&mut self, bits: &mut Bits<'_>) -> Result<Frame, Error> {
        if bits.bit()? {
            self.read_header(bits)?;
        }
        let coded_borders = bits.bit()?;
        let field = bits.read(2)? as usize;
        let envelopes = if coded_borders {
            field + 1
        } else {
            FIXED_ENVELOPES.get(field).copied().unwrap_or(0)
        };
        self.refusal.envelopes = Some(envelopes);
        let header = self.header.unwrap_or(Header {
            iid: None,
            icc: None,
            extension: false,
        });
        let mut borders = [0; MAX_CODED];
        if coded_borders {
            read_borders(bits, &mut borders, envelopes)?;
        }
        let (n, previous) = (envelopes, self.previous);
        let iid = header.iid.map(|m| (Levels::iid(m >= FINE_MODES), bands(m)));
        read_levels(bits, iid, &mut self.rows, n, previous, |e| &mut e.iid)?;
        let icc = header.icc.map(|m| (Levels::ICC, bands(m)));
        read_levels(bits, icc, &mut self.rows, n, previous, |e| &mut e.icc)?;
        let mut phases = Phases::Kept;
        if header.extension {
            phases = self.read_extension(bits, n)?;
        }
        self.hold(n, coded_borders.then_some(&borders));
        let held = self.rows.first().map_or([0; MAX_BANDS], |r| r.iid);
        if n == 0
            && let Some(m) = header.iid
            && !Levels::iid(m >= FINE_MODES).holds(&held, bands(m))
        {
            return Err(bits.invalid("a held parametric stereo value out of its range"));
        }
        let appended = n > 0 && self.previous > n;
        Ok(Frame {
            header,
            iid_mode: self.iid_mode,
            icc_mode: self.icc_mode,
            coded_borders,
            envelopes,
            appended,
            borders,
            values: self.rows,
            phases,
            bits: 0,
        })
    }

    /// Reads a header after its flag: IID's flag and mode, ICC's, and the extension's flag.
    /// Each takes effect as soon as it reads, as ffmpeg keeps it: a frame refused later, even
    /// for the ICC mode after a good IID mode, leaves what it read. A reserved mode turns its
    /// part on with the last mode it was coded with.
    fn read_header(&mut self, bits: &mut Bits<'_>) -> Result<(), Error> {
        let mut header = self.header.unwrap_or(Header {
            iid: None,
            icc: None,
            extension: false,
        });
        let iid = read_mode(bits);
        header.iid = iid.as_ref().map_or(self.iid_mode, |m| *m);
        self.iid_mode = header.iid.or(self.iid_mode);
        self.header = Some(header);
        iid?;
        let icc = read_mode(bits);
        header.icc = icc.as_ref().map_or(self.icc_mode, |m| *m);
        self.icc_mode = header.icc.or(self.icc_mode);
        self.header = Some(header);
        icc?;
        header.extension = bits.bit()?;
        self.header = Some(header);
        Ok(())
    }

    /// Fills the rows a frame of `n` coded envelopes holds beyond them, as ffmpeg does: coded
    /// `borders` whose last is below 31 append an envelope, a copy of the last row; a frame of
    /// no envelopes holds one, a copy of the last frame's last row. Sets how many the frame
    /// holds.
    fn hold(&mut self, n: usize, borders: Option<&[u8; MAX_CODED]>) {
        let last = borders.and_then(|b| n.checked_sub(1).and_then(|i| b.get(i)));
        let (from, to, held) = match last {
            Some(&b) if b < LAST_BORDER => (n - 1, n, n + 1),
            _ if n == 0 => (self.previous.saturating_sub(1), 0, 1),
            _ => (0, 0, n),
        };
        if let Some(&copy) = self.rows.get(from)
            && let Some(row) = self.rows.get_mut(to)
            && from != to
        {
            *row = copy;
        }
        self.previous = held;
    }

    /// Reads the extension: its byte count (4 bits, or 15 and 8 more), then, while more than 7
    /// of its bits are left, a 2-bit ID; ID 0 holds IPD and OPD and a bit after them, the
    /// others nothing more. Returns where the frame's IPD and OPD came from.
    fn read_extension(&mut self, bits: &mut Bits<'_>, n: usize) -> Result<Phases, Error> {
        let mut count = bits.read(4)? as usize;
        if count == 15 {
            count += bits.read(8)? as usize;
        }
        let budget = 8 * count;
        let start = bits.left();
        let mut phases = Phases::Kept;
        while budget.saturating_sub(start - bits.left()) > 7 {
            if bits.read(2)? != 0 {
                continue;
            }
            if bits.bit()? {
                phases = Phases::Read;
                self.refusal.phases = phases;
                let bands = phase_bands(self.iid_mode);
                read_phases(bits, &mut self.rows, n, self.previous, bands)?;
            } else {
                for row in &mut self.rows {
                    row.ipd = [0; MAX_PHASE_BANDS];
                    row.opd = [0; MAX_PHASE_BANDS];
                }
                phases = Phases::Off;
                self.refusal.phases = phases;
            }
            bits.skip(1)?;
            if start - bits.left() > budget {
                return Err(bits.invalid("a parametric stereo extension past its count"));
            }
        }
        bits.skip(budget - (start - bits.left()))?;
        Ok(phases)
    }
}

/// Reads one mode after its flag: None when the flag is clear; modes 6 and 7 are refused.
fn read_mode(bits: &mut Bits<'_>) -> Result<Option<u8>, Error> {
    if !bits.bit()? {
        return Ok(None);
    }
    let m = bits.read(3)? as u8;
    if m > TOP_MODE {
        return Err(bits.invalid("a reserved parametric stereo mode"));
    }
    Ok(Some(m))
}

/// Reads coded borders; ffmpeg refuses one below the one before it, not an equal one.
fn read_borders(bits: &mut Bits<'_>, borders: &mut [u8], envelopes: usize) -> Result<(), Error> {
    let mut previous = 0;
    for b in borders.iter_mut().take(envelopes) {
        *b = bits.read(BORDER_BITS)? as u8;
        if *b < previous {
            return Err(bits.invalid("parametric stereo borders that fall"));
        }
        previous = *b;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
