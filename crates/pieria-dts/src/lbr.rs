//! DTS-HD low bit rate coding (LBR, DTS Express; ETSI TS 102 114, clause 9), decoded as far as
//! measured: the tonal part of the embedded stereo downmix, which is the stereo ffmpeg's decoder
//! gives for such a stream, and in its residual part the time samples of subbands 0 to 5, with
//! the LPC synthesis of subbands 0 to 2, those of the second time samples chunk, and the noise
//! grid 1 scales in subbands 2 to 31, with grid 1's stereo gains.
//! A frame is complete where its samples are taken as within an audibility bound of ffmpeg's
//! output, one step of 16-bit PCM; `Decoder` decodes DTS
//! Express frames through this decoder (`docs/decisions/dts-lbr.md`,
//! `docs/observations/dts-lbr.md`).

mod bits;
mod residual;
mod synthesis;
mod tables;
mod tonal;

use pieria_core::Error;
use pieria_core::audio::FloatBlock;
use pieria_headers::dts::{describe, speaker};

use residual::Residual;
use residual::low::LowBands;
use residual::samples::TimeSamples;
use synthesis::{LINES, SPECTRA, Synthesis};
use tonal::OUTPUT;

/// The LBR sync word (table 9-1).
const SYNC: u32 = 0x0a80_1921;
/// Samples per channel in a frame at 48 kHz (table 9-11).
const FRAME: usize = LINES * SPECTRA;
/// `nLBRCompressedFlags`: a stereo downmix is embedded, a multichannel one, and the band limit
/// bits (table 9-5), whose value 0b101 means no band limit (table 9-7).
const STEREO_DOWNMIX: u8 = 0x20;
const MULTICHANNEL_DOWNMIX: u8 = 0x40;
const BAND_LIMIT: u8 = 0x1c;
const NO_BAND_LIMIT: u8 = 0x14;

/// Whether the residual part is decoded whole, as every stage now matches ffmpeg's decoder
/// (`docs/decisions/dts-lbr.md`): frames are complete but those whose LPC synthesis may put
/// them past [`AUDIBLE`] from ffmpeg's or whose stereo gains weren't measured.
const RESIDUAL_WHOLE: bool = true;

/// The most a complete frame's samples may differ from ffmpeg's decoder's: one step of 16-bit
/// PCM, at a full scale of 1 (`docs/decisions/dts-lbr.md`).
const AUDIBLE: f64 = 1.0 / 32_768.0;
/// The share of a frame's peak by which its samples differ from ffmpeg's decoder's through the
/// transforms' rounding alone, and the most where the frame is quiet, as the crafted streams and
/// a real track measure it: 1e-6 of a sample plus its block's RMS, plus 3e-8.
const ROUNDING: f64 = 2e-6;
const QUIET: f64 = 3e-8;
/// How many times as far as the LPC syntheses' subband samples may be from ffmpeg's decoder's
/// ([`Residual::frame`]) the output is taken to be: 4 times the smallest factor that took no
/// measured frame past the bound as within it (`docs/observations/dts-lbr.md`).
const CARRY: f64 = 64.0;

/// What the decoder initialization header gives (table 9-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Init {
    /// The coded channels: the speaker mask's full-band channels and the embedded downmix's two.
    channels: u32,
    /// The scaled bit rate (table 9-1's `nScaledBitRate`) over the full-band channels.
    channel_rate: u32,
    /// The first subband past those whose grid 3 values the second time samples chunk can
    /// hold (table 9-20's `G3AvgOnlyStartSB`), which the original bit rate sets.
    grid_3_end: usize,
}

/// One decoded LBR frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LbrFrame<'a> {
    /// 4,096 samples for each of the two channels of the embedded stereo downmix, left then
    /// right, at 48 kHz.
    pub audio: FloatBlock<'a>,
    /// Whether the frame's audio is all here, each sample taken as within one step of 16-bit
    /// PCM of ffmpeg's decoder's (`docs/decisions/dts-lbr.md`).
    pub complete: bool,
}

/// Decodes DTS-HD frames whose substream carries LBR alone (DTS Express) into the embedded
/// stereo downmix, as far as measured: the tonal part, the time samples of subbands 0 to 5 and
/// of the second time samples chunk, and grid 1's noise in subbands 2 to 31.
#[derive(Debug, Clone)]
pub struct LbrDecoder {
    init: Option<Init>,
    synthesis: Synthesis,
    residual: Residual,
    samples: Vec<f32>,
    /// Whether the last frame's samples are taken as within [`AUDIBLE`] of ffmpeg's decoder's.
    matching: bool,
    /// How far ffmpeg's decoder's subband samples may be from those sounding in the last frame
    /// ([`Residual::frame`]), for the tests that measure it.
    #[cfg(test)]
    spread: f64,
}

impl Default for LbrDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl LbrDecoder {
    /// A decoder at the start of a stream.
    pub fn new() -> Self {
        Self {
            init: None,
            synthesis: Synthesis::new(OUTPUT),
            residual: Residual::new(),
            samples: vec![0.0; OUTPUT * FRAME],
            matching: true,
            #[cfg(test)]
            spread: 0.0,
        }
    }

    /// Forgets the stream: its header, the tones still sounding and the noise generator's state.
    pub fn reset(&mut self) {
        self.init = None;
        self.synthesis.reset();
        self.residual.reset();
    }

    /// Decodes the frame `data` starts with: a DTS-HD extension substream whose first asset is
    /// coded with LBR alone. Returns the frame and the bytes it took. A frame with a core, or
    /// whose asset holds anything else, is [`Error::Unsupported`], and so is an LBR stream other
    /// than those measured: 48 kHz without band limit, with an embedded stereo downmix over 3 to
    /// 5 full-band channels.
    pub fn decode(&mut self, data: &[u8]) -> Result<(LbrFrame<'_>, usize), Error> {
        let whole = describe(data)?;
        let unsupported = Error::Unsupported {
            at: 0,
            what: "a DTS frame that isn't a DTS-HD substream coded with LBR alone",
        };
        let (Some(substream), None) = (&whole.substream, whole.core) else {
            return Err(unsupported);
        };
        let asset = substream.assets.first().ok_or(unsupported.clone())?;
        if asset.coding_mode != 2 {
            return Err(unsupported);
        }
        if whole.size() > data.len() {
            return Err(Error::Truncated {
                at: data.len() as u64,
            });
        }
        let from = substream.header_size;
        let payload = data
            .get(from..from.saturating_add(asset.size))
            .ok_or(Error::Invalid {
                at: from as u64,
                what: "a DTS-HD LBR asset past its substream",
            })?;
        let size = whole.size();
        let frame = self.decode_asset(payload)?;
        Ok((frame, size))
    }

    /// Decodes an LBR asset's data: its header (table 9-1), then its chunks.
    pub fn decode_asset(&mut self, data: &[u8]) -> Result<LbrFrame<'_>, Error> {
        let sync = data.first_chunk::<4>().ok_or(Error::Truncated { at: 0 })?;
        if u32::from_be_bytes(*sync) != SYNC {
            return Err(Error::Invalid {
                at: 0,
                what: "a DTS-HD LBR asset without its sync word",
            });
        }
        let chunks = match data.get(4).copied() {
            Some(1) => data.get(5..).unwrap_or_default(),
            Some(2) => {
                let header = data.get(5..16).ok_or(Error::Truncated { at: 5 })?;
                let init = read_init(header)?;
                if self.init != Some(init) {
                    self.init = Some(init);
                    self.synthesis.reset();
                    self.residual.clear();
                }
                data.get(16..).unwrap_or_default()
            }
            _ => {
                return Err(Error::Invalid {
                    at: 4,
                    what: "a DTS-HD LBR header of an unknown type",
                });
            }
        };
        let init = self.init.ok_or(Error::Invalid {
            at: 4,
            what: "a DTS-HD LBR frame before the header that sets its decoder up",
        })?;
        let body = frame_chunk(chunks)?;
        self.matching = self.decode_chunks(body, init);
        Ok(LbrFrame {
            audio: FloatBlock {
                sample_rate: 48_000,
                channels: OUTPUT as u8,
                len: FRAME,
                samples: &self.samples,
            },
            complete: RESIDUAL_WHOLE && self.matching,
        })
    }

    /// Decodes the frame chunk's children into `self.samples`. Whether every sample is within
    /// [`AUDIBLE`] of ffmpeg's decoder's, by the measure of [`within`].
    fn decode_chunks(&mut self, body: &[u8], init: Init) -> bool {
        let mut scale = None;
        let mut grid = None;
        let (mut profile, mut time, mut second, mut high) = (None, None, None, None);
        let mut groups: [Option<&[u8]>; 5] = [None; 5];
        let mut children = Children(body);
        while let Some((id, data)) = children.next() {
            match id & 0x7f {
                0x0e => scale = Some(data),
                // The grid 1 chunk and the bytes after it, which ffmpeg's decoder reads on into.
                0x30 => {
                    let from = body.len() - children.0.len() - data.len();
                    grid = body.get(from..).map(|d| (d, data.len()));
                }
                // The first pair's high resolution grid, whose first byte is its quantizer
                // profile, and its first time samples.
                0x40 => {
                    profile = data.first().copied();
                    high = Some(data);
                }
                0x50 => time = Some(data),
                0x60 => second = Some(data),
                id @ 0x17..=0x1b => {
                    if let Some(g) = groups.get_mut(usize::from(id - 0x17)) {
                        *g = Some(data);
                    }
                }
                _ => {}
            }
        }
        let scale = tonal::scale_factors(scale);
        for (g, data) in (0u32..).zip(groups) {
            if let Some(data) = data {
                tonal::group(data, g, init.channels, &scale, &mut self.synthesis);
            }
        }
        // ffmpeg's decoder reads time samples only with a grid 1 chunk and under a quantizer
        // profile, and the second chunk only after a first.
        let time = match (grid, profile, time) {
            (Some(_), Some(profile), Some(data)) => {
                let mut time = TimeSamples::read(profile, data);
                if let Some(second) = second {
                    time.read_second(profile, second, init.grid_3_end);
                }
                time
            }
            _ => TimeSamples::none(),
        };
        let low = high.map_or_else(LowBands::none, LowBands::read);
        let spread = self
            .residual
            .frame(grid, &time, &low, init.channel_rate, &mut self.synthesis);
        for (channel, out) in self
            .samples
            .as_chunks_mut::<FRAME>()
            .0
            .iter_mut()
            .enumerate()
        {
            self.synthesis.render(channel, out);
        }
        #[cfg(test)]
        {
            self.spread = spread;
        }
        within(spread, &self.samples)
    }
}

/// Whether a frame's `samples` are all within [`AUDIBLE`] of ffmpeg's decoder's: the transforms'
/// rounding, [`ROUNDING`] of the frame's peak plus [`QUIET`], and [`CARRY`] times `spread`, how
/// far ffmpeg's subband samples may be from those sounding in the frame, together stay under it.
fn within(spread: f64, samples: &[f32]) -> bool {
    // The largest magnitude, NaN left out, in lanes, which the compiler vectorizes: a
    // comparison of numbers, neither NaN, picks the larger as `f32::max` does.
    let magnitude = |s: &f32| if s.is_nan() { 0.0 } else { s.abs() };
    let larger = |p: f32, s: f32| if s > p { s } else { p };
    let mut lanes = [0.0f32; 8];
    let (chunks, rest) = samples.as_chunks::<8>();
    for chunk in chunks {
        for (p, s) in lanes.iter_mut().zip(chunk) {
            *p = larger(*p, magnitude(s));
        }
    }
    let peak = rest.iter().map(magnitude).chain(lanes).fold(0.0, larger);
    CARRY * spread + ROUNDING * f64::from(peak) + QUIET <= AUDIBLE
}

/// Reads the decoder initialization fields after the header type (table 9-1), refusing what
/// wasn't measured.
fn read_init(h: &[u8]) -> Result<Init, Error> {
    let unsupported = |what| Err(Error::Unsupported { at: 5, what });
    let byte = |i: usize| h.get(i).copied().unwrap_or(0);
    let (rate, mask, major, flags) = (
        byte(0),
        u16::from_le_bytes([byte(1), byte(2)]),
        byte(4),
        byte(5),
    );
    if rate != 12 {
        return unsupported("a DTS-HD LBR stream at another rate than 48 kHz");
    }
    if major != 8 {
        return unsupported("a DTS-HD LBR stream of another major version than 8");
    }
    if flags & BAND_LIMIT != NO_BAND_LIMIT {
        return unsupported("a band-limited DTS-HD LBR stream");
    }
    if flags & STEREO_DOWNMIX == 0 || flags & MULTICHANNEL_DOWNMIX != 0 {
        return unsupported("a DTS-HD LBR stream without an embedded stereo downmix alone");
    }
    let full_band = pieria_headers::dts::speaker_count(mask & !LFE_SPEAKERS);
    if !(3..=5).contains(&full_band) {
        return unsupported("a DTS-HD LBR stream of another channel count than measured");
    }
    let scaled =
        u32::from(u16::from_le_bytes([byte(9), byte(10)])) | (u32::from(byte(6) & 0xf0) << 12);
    let original =
        u32::from(u16::from_le_bytes([byte(7), byte(8)])) | (u32::from(byte(6) & 0x0f) << 16);
    Ok(Init {
        channels: full_band + 2,
        channel_rate: scaled / full_band,
        grid_3_end: grid_3_end(original, full_band),
    })
}

/// Table 9-20's `G3AvgOnlyStartSB` at 48 kHz: 32 subbands times its residual profile's
/// `nAvgGrid3Frequency` (16, 18 or 24 kHz) over 24 kHz, truncated, the profile chosen by the
/// original bit rate against 100 and 176 times 500 + 250 for each full-band channel. Measured
/// with 3, 4 and 5 full-band channels: the scaled bit rate and the LFE don't count.
fn grid_3_end(original: u32, full_band: u32) -> usize {
    let base = 500 + 250 * full_band;
    if original >= 176 * base {
        32
    } else if original >= 100 * base {
        24
    } else {
        21
    }
}

/// The speaker mask's LFE bits (table 7-10).
const LFE_SPEAKERS: u16 = speaker::LFE1 | speaker::LFE2;

/// The data of the first LBR frame chunk among `chunks` (table 9-8: with a checksum, which isn't
/// checked, as ffmpeg's decoder doesn't, or without).
fn frame_chunk(chunks: &[u8]) -> Result<&[u8], Error> {
    for (id, data) in Children(chunks) {
        match id & 0x7f {
            0x04 => return Ok(data.get(2..).unwrap_or_default()),
            0x06 => return Ok(data),
            _ => {}
        }
    }
    Err(Error::Invalid {
        at: 0,
        what: "a DTS-HD LBR asset without a frame chunk",
    })
}

/// The chunks in a run of data (table 9-9): an ID, a length of 8 bits for short chunks or 16 for
/// standard ones, then the data; a chunk running past the end ends the run.
struct Children<'a>(&'a [u8]);

impl<'a> Iterator for Children<'a> {
    type Item = (u8, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let (&id, rest) = self.0.split_first()?;
        let (len, rest) = if id & 0x80 == 0 {
            let (&n, rest) = rest.split_first()?;
            (usize::from(n), rest)
        } else {
            let (n, rest) = rest.split_first_chunk::<2>()?;
            (usize::from(u16::from_be_bytes(*n)), rest)
        };
        let Some(data) = rest.get(..len) else {
            self.0 = &[];
            return None;
        };
        self.0 = rest.get(len..).unwrap_or_default();
        Some((id, data))
    }
}

#[cfg(test)]
mod tests;
