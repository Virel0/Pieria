//! The configuration boxes an MP4 sample description needs, built from what other containers
//! carry instead: Matroska's codec private data, or for AC-3 and E-AC-3, which carry their setup
//! in every frame, the frames themselves. Each returns the box's body, as [`SampleEntry`]
//! takes it.
//!
//! - [`dac3`] and [`dec3`]: ETSI TS 102 366, annex F.4 and F.6, with Dolby Atmos's extension
//!   from ETSI TS 103 420, C.3.
//! - [`dops`]: the Opus in ISO Base Media File Format encapsulation, from an `OpusHead`
//!   (RFC 7845, 5.1).
//! - [`dfla`]: the FLAC in ISO Base Media File Format encapsulation, from FLAC's metadata
//!   blocks (RFC 9639).
//! - [`alac`]: Apple's ALAC magic cookie, in the box as ffmpeg writes it.
//! - [`esds`]: AAC's and MP3's `esds`, whose layout was learned by observation
//!   (`docs/observations/aac-setup-data.md`), with the values ffmpeg writes in HLS fMP4
//!   (`docs/observations/fmp4-writing.md`).
//!
//! [`SampleEntry`]: crate::SampleEntry

use pieria_core::Error;
use pieria_headers::ac3::{self, SyncFrame, location};
use pieria_headers::{flac, opus};

/// The `dac3` body for the AC-3 stream whose sync frame `frame` starts with (F.4): its sample
/// rate code, bit stream ID and mode, audio coding mode, LFE flag and bit rate code.
pub fn dac3(frame: &[u8]) -> Result<Vec<u8>, Error> {
    let SyncFrame::Ac3(f) = ac3::parse_syncframe(frame)? else {
        return Err(invalid("an E-AC-3 frame where AC-3 was expected"));
    };
    let bit_rate_code = ac3::BIT_RATES
        .iter()
        .position(|&r| r == f.bit_rate)
        .ok_or(invalid("an AC-3 bit rate without a code"))?;
    let mut b = Bits::default();
    b.put(rate_code(f.sample_rate)?, 2);
    b.put(u32::from(f.bsid), 5);
    b.put(u32::from(f.bsmod), 3);
    b.put(u32::from(f.acmod), 3);
    b.put(u32::from(f.lfe), 1);
    b.put(u32::try_from(bit_rate_code).unwrap_or(0), 5);
    b.put(0, 5); // reserved
    Ok(b.finish())
}

/// An independent substream, with the dependent substreams after it.
struct Substream {
    id: u8,
    sample_rate: u32,
    bsid: u8,
    bsmod: u8,
    acmod: u8,
    lfe: bool,
    dependents: u8,
    chan_loc: u16,
}

/// The `dec3` body for the E-AC-3 stream whose first access unit `frames` starts with (F.6):
/// each independent substream and the dependent ones after it, up to the next frame of a
/// substream already seen or the end of `frames`. An AC-3 frame counts as independent
/// substream 0, as Blu-ray discs carry E-AC-3. The data rate is the sum of the frames' bit
/// rates. If any frame signals Dolby Atmos's joint object coding, the box ends with ETSI TS
/// 103 420's extension and its complexity index.
pub fn dec3(frames: &[u8]) -> Result<Vec<u8>, Error> {
    let mut substreams: Vec<Substream> = Vec::new();
    let (mut bit_rate, mut joc, mut at) = (0u64, None, 0usize);
    while let Some(rest) = frames.get(at..).filter(|r| !r.is_empty()) {
        let frame = ac3::parse_syncframe(rest)?;
        let independent = match frame {
            SyncFrame::Ac3(f) => Some(Substream {
                id: 0,
                sample_rate: f.sample_rate,
                bsid: f.bsid,
                bsmod: f.bsmod,
                acmod: f.acmod,
                lfe: f.lfe,
                dependents: 0,
                chan_loc: 0,
            }),
            SyncFrame::Eac3(f) => {
                joc = joc.or(f.joc);
                (f.stream_type != 1).then_some(Substream {
                    id: f.substream_id,
                    sample_rate: f.sample_rate,
                    bsid: f.bsid,
                    bsmod: f.bsmod,
                    acmod: f.acmod,
                    lfe: f.lfe,
                    dependents: 0,
                    chan_loc: 0,
                })
            }
        };
        match (independent, &frame) {
            (Some(s), _) if substreams.iter().any(|t| t.id == s.id) => break,
            (Some(s), _) => substreams.push(s),
            (None, SyncFrame::Eac3(f)) => {
                let owner = substreams.last_mut().ok_or(invalid(
                    "an E-AC-3 stream starting with a dependent substream",
                ))?;
                owner.dependents = owner.dependents.saturating_add(1);
                owner.chan_loc |= chan_loc(f.locations());
            }
            (None, SyncFrame::Ac3(_)) => {}
        }
        bit_rate = bit_rate.saturating_add(match frame {
            SyncFrame::Ac3(f) => u64::from(f.bit_rate) * 1000,
            SyncFrame::Eac3(f) => f.bit_rate(),
        });
        at = at.saturating_add(frame.size());
    }
    write_dec3(&substreams, bit_rate / 1000, joc)
}

fn write_dec3(substreams: &[Substream], kbits: u64, joc: Option<u8>) -> Result<Vec<u8>, Error> {
    let count = u32::try_from(substreams.len()).unwrap_or(u32::MAX);
    if !(1..=8).contains(&count) {
        return Err(invalid(
            "an E-AC-3 stream with no independent substream, or over 8",
        ));
    }
    let data_rate = u32::try_from(kbits)
        .ok()
        .filter(|&r| r < 1 << 13)
        .ok_or(invalid("an E-AC-3 data rate past dec3's 13 bits"))?;
    let mut b = Bits::default();
    b.put(data_rate, 13);
    b.put(count - 1, 3);
    for s in substreams {
        if s.dependents > 15 {
            return Err(invalid(
                "an E-AC-3 substream with over 15 dependent substreams",
            ));
        }
        b.put(rate_code(s.sample_rate)?, 2);
        b.put(u32::from(s.bsid), 5);
        b.put(0, 1); // reserved
        b.put(0, 1); // asvc: a main service, as an access unit's frames don't say
        b.put(u32::from(s.bsmod), 3);
        b.put(u32::from(s.acmod), 3);
        b.put(u32::from(s.lfe), 1);
        b.put(0, 3); // reserved
        b.put(u32::from(s.dependents), 4);
        if s.dependents > 0 {
            b.put(u32::from(s.chan_loc), 9);
        } else {
            b.put(0, 1); // reserved
        }
    }
    if let Some(complexity) = joc {
        b.put(0, 7); // reserved
        b.put(1, 1); // flag_ec3_extension_type_a
        b.put(u32::from(complexity), 8);
    }
    Ok(b.finish())
}

/// The `chan_loc` bits (table F.6.1) for a dependent substream's channel locations: bits 0 to
/// 7 for the pairs and centres from Lc/Rc down to Lts/Rts, bit 8 for LFE2. The locations 5.1
/// already has are left out.
fn chan_loc(locations: u16) -> u16 {
    let pairs = (0..8)
        .filter(|i| locations & (location::LC_RC >> i) != 0)
        .fold(0, |m, i| m | 1 << i);
    let lfe2 = if locations & location::LFE2 != 0 {
        0x100
    } else {
        0
    };
    pairs | lfe2
}

/// The sample rate code AC-3 and E-AC-3 share (table 4.1).
fn rate_code(sample_rate: u32) -> Result<u32, Error> {
    ac3::SAMPLE_RATES
        .iter()
        .position(|&r| r == sample_rate)
        .and_then(|i| u32::try_from(i).ok())
        .ok_or(invalid("an AC-3 sample rate without a code"))
}

/// The `dOps` body for an `OpusHead` (Opus in ISO Base Media File Format, 4.3.2): the same
/// fields big-endian, after a version of 0, without the magic signature.
pub fn dops(opus_head: &[u8]) -> Result<Vec<u8>, Error> {
    let c = opus::parse_opus_head(opus_head)?;
    let mut out = vec![0, c.channels];
    out.extend_from_slice(&c.pre_skip.to_be_bytes());
    out.extend_from_slice(&c.input_sample_rate.to_be_bytes());
    out.extend_from_slice(&c.output_gain.to_be_bytes());
    out.push(c.mapping_family);
    if let Some(m) = c.mapping {
        out.push(m.streams);
        out.push(m.coupled);
        out.extend_from_slice(&m.map);
    }
    Ok(out)
}

/// The `dfLa` body for a FLAC stream's start: the `fLaC` marker and metadata blocks, as a FLAC
/// file and Matroska's codec private data begin. Like ffmpeg, it keeps the STREAMINFO block
/// alone, marked as the last (FLAC in ISO Base Media File Format, 3.3.2).
pub fn dfla(flac_header: &[u8]) -> Result<Vec<u8>, Error> {
    let blocks = flac_header
        .strip_prefix(&flac::MARKER)
        .ok_or(invalid("a FLAC stream without its marker"))?;
    let first = flac::blocks(blocks)
        .next()
        .ok_or(Error::Truncated { at: 4 })??;
    if first.kind != flac::STREAMINFO {
        return Err(invalid("FLAC metadata not starting with STREAMINFO"));
    }
    flac::parse_stream_info(first.data)?;
    let size = u32::try_from(first.data.len())
        .ok()
        .filter(|&s| s < 1 << 24)
        .ok_or(invalid(
            "a FLAC metadata block too long for its 24-bit size",
        ))?;
    let mut out = vec![0; 4]; // version and flags
    out.extend_from_slice(&(0x8000_0000 | size).to_be_bytes()); // last, type 0, size
    out.extend_from_slice(first.data);
    Ok(out)
}

/// The size of Apple's ALAC magic cookie (`ALACSpecificConfig`), which a channel layout may
/// follow.
const ALAC_COOKIE: usize = 24;

/// The inner `alac` box's body for an ALAC magic cookie, as Matroska's codec private data holds
/// it: a version and flags of 0, then the cookie, as ffmpeg writes it.
pub fn alac(cookie: &[u8]) -> Result<Vec<u8>, Error> {
    if cookie.len() < ALAC_COOKIE {
        return Err(Error::Truncated {
            at: u64::try_from(cookie.len()).unwrap_or(u64::MAX),
        });
    }
    let mut out = vec![0; 4];
    out.extend_from_slice(cookie);
    Ok(out)
}

/// The MPEG-4 object types `esds` takes here.
pub mod object_type {
    /// AAC, with its AudioSpecificConfig.
    pub const AAC: u8 = 0x40;
    /// MP3, with no decoder-specific information.
    pub const MP3: u8 = 0x6B;
}

/// The `esds` body for an audio stream of `object_type` (see [`object_type`]), as ffmpeg writes
/// it: an ES descriptor with ID `es_id` (ffmpeg gives the track's ID), holding a decoder
/// configuration with the audio stream type, a buffer size of 0, the peak and average bit
/// rates (0 where unknown), and `decoder_specific_info` (AAC's AudioSpecificConfig), then an SL
/// configuration of 2. Every descriptor size takes four bytes, as in every file observed.
pub fn esds(
    es_id: u16,
    object_type: u8,
    max_bit_rate: u32,
    avg_bit_rate: u32,
    decoder_specific_info: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    let mut config = vec![object_type, 0x15, 0, 0, 0]; // audio, flag 1, buffer size
    config.extend_from_slice(&max_bit_rate.to_be_bytes());
    config.extend_from_slice(&avg_bit_rate.to_be_bytes());
    if let Some(info) = decoder_specific_info {
        descriptor(&mut config, 0x05, info)?;
    }
    let mut es = es_id.to_be_bytes().to_vec();
    es.push(0); // no stream dependence, URL or OCR stream
    descriptor(&mut es, 0x04, &config)?;
    descriptor(&mut es, 0x06, &[0x02])?;
    let mut out = vec![0; 4]; // version and flags
    descriptor(&mut out, 0x03, &es)?;
    Ok(out)
}

/// Appends a descriptor: its tag, its size in four 7-bit groups with the top bit set on all but
/// the last, then `body`.
fn descriptor(out: &mut Vec<u8>, tag: u8, body: &[u8]) -> Result<(), Error> {
    let size = u32::try_from(body.len())
        .ok()
        .filter(|&s| s < 1 << 28)
        .ok_or(invalid("an esds descriptor too long for its size field"))?;
    out.push(tag);
    for shift in [21, 14, 7] {
        out.push(0x80 | u8::try_from(size >> shift & 0x7F).unwrap_or(0));
    }
    out.push(u8::try_from(size & 0x7F).unwrap_or(0));
    out.extend_from_slice(body);
    Ok(())
}

/// Bits written most significant first, then padded with zeros to a byte.
#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    pending: u64,
    count: u32,
}

impl Bits {
    /// Appends the low `n` bits of `value`, `n` at most 32.
    fn put(&mut self, value: u32, n: u32) {
        self.pending = self.pending << n | u64::from(value) & ((1 << n) - 1);
        self.count += n;
        while self.count >= 8 {
            self.count -= 8;
            self.out
                .push(u8::try_from(self.pending >> self.count & 0xFF).unwrap_or(0));
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.put(0, 8 - self.count);
        }
        self.out
    }
}

fn invalid(what: &'static str) -> Error {
    Error::Invalid { at: 0, what }
}

#[cfg(test)]
mod tests;
