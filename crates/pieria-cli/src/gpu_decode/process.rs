//! `pieria gpu-decode`'s processing on the GPU: `--scale WxH`, `--filter bilinear|bicubic`,
//! `--depth 8|10`, `--matrix bt709|bt601` and `--tonemap sdr` (or `--tonemap N`, an SDR white of
//! N cd/m2), and what the stream says of itself that they need: its transfer, matrix, range and
//! chroma siting from its sequence parameter set, AV1 sequence header or VP9 frame headers (with
//! the container's colour for what VP9's leave out, [`Vp9Colour`]), and its HDR light from SEI
//! messages or AV1 metadata OBUs, read as the units go by; with `--subtitles`, also its frame
//! duration ([`super::burn`]).

use pieria_core::Limits;
use pieria_gpu::decode::Codec;
use pieria_gpu::picture::burn::Coding;
use pieria_gpu::picture::{Colour, Filter, Light, Matrix, Process, SDR_WHITE, Siting, Transfer};
use pieria_headers::{Colour as Described, av1, h264, hdr, hevc, mpeg2, mpeg4, nal, vc1, vp8};

use crate::Failure;

mod vp9;

pub(crate) use vp9::{Container, Vp9Colour};

/// What processing the command was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Wanted {
    pub(crate) scale: Option<[u32; 2]>,
    pub(crate) depth: Option<u8>,
    pub(crate) filter: Option<Filter>,
    pub(crate) matrix: Option<Matrix>,
    /// The SDR white to tone-map to, in cd/m2.
    pub(crate) tonemap: Option<u32>,
    /// Whether pictures the stream marks as interlaced are made whole first
    /// (`--deinterlace marked`).
    pub(crate) deinterlace: bool,
    /// Whether subtitles are burned in (`--subtitles`).
    pub(crate) burn: bool,
    /// Whether the stream is Dolby Vision profile 5, to turn into HDR10 first
    /// (`--dolby-vision 5`).
    #[cfg(feature = "dolby-vision-5")]
    pub(crate) dolby_vision: bool,
}

impl Wanted {
    /// Whether anything was asked for.
    pub(crate) fn any(&self) -> bool {
        *self != Self::default()
    }

    /// The same of a stream of `codec` the probe says `details` of: nothing is to be made whole where
    /// no picture is marked as interlaced. H.265 has fields too, but each is a picture of its own, and
    /// the others have none. What the probe says of VC-1 is its whole sequence's; of H.264 it is the
    /// first picture's, which later ones needn't be like, so H.264 may always have some but where its
    /// parameter sets leave room for none.
    pub(crate) fn of(self, codec: Codec, details: &pieria_probe::Video) -> Self {
        let interlaces = match codec {
            Codec::H264 => !details.frames_only,
            Codec::Mpeg2 | Codec::Mpeg4 => true,
            Codec::Vc1 => details.interlaced != Some(false),
            _ => false,
        };
        Self {
            deinterlace: self.deinterlace && interlaces,
            ..self
        }
    }

    /// Whether the processor does all that was asked for too (`super::hosted`): another size, bit
    /// depth or matrix, tone mapping, and subtitles; but no other colours at 10 bits, and of Dolby
    /// Vision profile 5 only what is tone-mapped.
    pub(crate) fn on_processor(&self) -> bool {
        if self.depth == Some(10) && (self.tonemap.is_some() || self.matrix.is_some()) {
            return false;
        }
        #[cfg(feature = "dolby-vision-5")]
        if self.dolby_vision {
            return self.tonemap.is_some();
        }
        true
    }

    /// Whether pictures decoded on the processor are processed there though a GPU could too:
    /// without tone mapping, as the rest takes it less than handing them to a GPU and back, and for
    /// Dolby Vision profile 5, whose pass takes a GPU's own decoder.
    pub(crate) fn stays(&self) -> bool {
        #[cfg(feature = "dolby-vision-5")]
        if self.dolby_vision {
            return self.on_processor();
        }
        self.tonemap.is_none() && self.on_processor()
    }

    /// Refuses (exit status 4) what doesn't go together, whatever the stream.
    pub(crate) fn check(&self) -> Result<(), Failure> {
        if self.tonemap.is_some() && self.matrix.is_some_and(|m| m != Matrix::Bt709) {
            return Err(Failure::new(
                4,
                "--tonemap puts out BT.709, matrix included: no other --matrix goes with it",
            ));
        }
        Ok(())
    }

    /// Takes `flag` and its `value` if it is one of these: `Some(true)` when taken,
    /// `Some(false)` when it isn't one of these, `None` when the value isn't understood.
    pub(crate) fn take(&mut self, flag: &str, value: &str) -> Option<bool> {
        match flag {
            "--scale" => {
                let (w, h) = value.split_once('x')?;
                let size = [w.parse().ok()?, h.parse().ok()?];
                self.scale = Some(size).filter(|s| s.iter().all(|&v| v > 0));
                self.scale?;
            }
            "--depth" => self.depth = Some(value.parse().ok().filter(|d| matches!(d, 8 | 10))?),
            "--filter" => {
                self.filter = Some(match value {
                    "bilinear" => Filter::Bilinear,
                    "bicubic" => Filter::Bicubic,
                    _ => return None,
                });
            }
            "--matrix" => {
                self.matrix = Some(match value {
                    "bt709" => Matrix::Bt709,
                    "bt601" => Matrix::Bt601,
                    _ => return None,
                });
            }
            "--tonemap" => {
                let white = match value {
                    "sdr" => SDR_WHITE as u32,
                    n => n.parse().ok().filter(|n| (1..=10_000).contains(n))?,
                };
                self.tonemap = Some(white);
            }
            "--deinterlace" if value == "marked" => self.deinterlace = true,
            "--deinterlace" => return None,
            #[cfg(feature = "dolby-vision-5")]
            "--dolby-vision" if value == "5" => self.dolby_vision = true,
            _ => return Some(false),
        }
        Some(true)
    }
}

/// What Dolby Vision profile 5's pass puts out: BT.2020's primaries and non-constant-luminance
/// matrix, PQ, narrow range.
#[cfg(feature = "dolby-vision-5")]
const PROFILE_5_OUT: Described = Described {
    primaries: 9,
    transfer: 16,
    matrix: 9,
    full_range: false,
};

/// What the stream has said of itself so far.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Stream {
    /// Whether a sequence parameter set or sequence header has come.
    pub(crate) sequence: bool,
    pub(crate) colour: Option<Described>,
    /// H.273's chroma sample location type, 0 where not given.
    pub(crate) siting: u8,
    pub(crate) height: u32,
    pub(crate) light: Light,
    /// Seconds per frame, as a fraction, where the stream's timing gives it.
    pub(crate) frame: Option<(u64, u64)>,
    /// H.265's from its video parameter set, for a sequence whose VUI gives none.
    pub(crate) vps_frame: Option<(u64, u64)>,
    /// Whether a VC-1 stream's first unit was annex L's sequence layer: a Simple or Main
    /// profile stream, whose later units are frames without start codes.
    pub(crate) vc1_layer: bool,
}

/// The picture height annex L's sequence layer gives, if `unit` is one: 36 bytes, the frame
/// count's top byte 0xC5, then 4 (the size of `STRUCT_C`), `STRUCT_C`, and `STRUCT_A`'s height.
fn vc1_layer_height(unit: &[u8]) -> Option<u32> {
    let word = |at: usize| {
        unit.get(at..at + 4)?
            .first_chunk::<4>()
            .copied()
            .map(u32::from_le_bytes)
    };
    (unit.len() == 36 && unit.get(3) == Some(&0xC5) && word(4)? == 4).then(|| word(12))?
}

impl Stream {
    /// A stream of `codec` at its start, in a container that describes its colour as
    /// `container`: VC-1's, MPEG-2's and MPEG-4 Part 2's colour is the description, which the probe
    /// reads from the stream's own headers; the other codecs' is read as their units go by.
    pub(crate) fn starting(codec: Codec, container: Option<&pieria_probe::Colour>) -> Self {
        let described = |c: &pieria_probe::Colour| Described {
            primaries: c.primaries,
            transfer: c.transfer,
            matrix: c.matrix,
            full_range: c.full_range.unwrap_or(false),
        };
        Self {
            colour: container
                .filter(|_| matches!(codec, Codec::Vc1 | Codec::Mpeg2 | Codec::Mpeg4 | Codec::Vp8))
                .map(described),
            ..Self::default()
        }
    }

    /// Takes in what `unit` says, if it is a sequence parameter set or header, an SEI message
    /// or metadata OBU; units that don't read are passed over, as the decoder says what's
    /// wrong with them.
    pub(crate) fn see(&mut self, codec: Codec, unit: &[u8], limits: &Limits) {
        match codec {
            Codec::H264 => match unit.first().map(|h| h & 0x1F) {
                Some(7) => {
                    if let Ok(sps) = h264::parse_sequence(unit, limits) {
                        let vui = sps.vui.clone().unwrap_or_default();
                        let siting = vui.chroma_sample_loc.map_or(0, |(top, _)| top);
                        let (_, height) = sps.cropped_size();
                        let siting = u8::try_from(siting).unwrap_or(0);
                        self.sequence_with_light(vui.colour, siting, height);
                        // A frame is two ticks of H.264's clock (E.2.1), one for each field.
                        self.frame = vui
                            .timing
                            .map(|t| (2 * u64::from(t.num_units_in_tick), u64::from(t.time_scale)));
                    }
                }
                Some(6) => self.light(hdr::sei_light(unit.get(1..).unwrap_or(&[]))),
                _ => {}
            },
            Codec::H265 => match unit.first().map(|h| (h >> 1) & 0x3F) {
                Some(32) => {
                    if let Ok(vps) = hevc::parse_video(unit, limits) {
                        self.vps_frame = vps
                            .timing
                            .map(|t| (u64::from(t.num_units_in_tick), u64::from(t.time_scale)));
                        self.frame = self.frame.or(self.vps_frame);
                    }
                }
                Some(33) => {
                    if let Ok(sps) = hevc::parse_sequence(unit, limits) {
                        let vui = sps.vui.clone().unwrap_or_default();
                        let siting = vui.chroma_sample_loc.map_or(0, |(top, _)| top);
                        let (_, height) = sps.cropped_size();
                        self.sequence_with_light(vui.colour(), siting, height);
                        self.frame = vui
                            .timing
                            .as_ref()
                            .map(|t| (u64::from(t.num_units_in_tick), u64::from(t.time_scale)))
                            .or(self.vps_frame);
                    }
                }
                Some(39) => self.light(hdr::sei_light(unit.get(2..).unwrap_or(&[]))),
                _ => {}
            },
            Codec::Av1 => self.see_av1(unit),
            Codec::Vc1 => self.see_vc1(unit),
            Codec::Mpeg2 => self.see_mpeg2(unit),
            // Its samples are narrow range unless described, and its chroma sits as MPEG-2's.
            Codec::Mpeg4 => {
                if let Some(s) = mpeg4::find_layer(unit) {
                    self.sequence(self.colour, 0, s.height);
                }
            }
            // Its key frames' one bit on colour has one meaning (RFC 6386, 9.2), which encoders give
            // whatever the pictures hold, so the colour is what the container says.
            Codec::Vp8 => {
                if let Some(size) = vp8::FrameTag::read(unit).ok().and_then(|tag| tag.size) {
                    self.sequence(self.colour, 0, size.height);
                }
            }
            // VP9's colour is read by `Vp9Colour`, which keeps the stream's state from frame
            // to frame.
            Codec::Vp9 => {}
        }
    }

    /// Takes in a VC-1 unit as `pieria_remux::Elementary` hands them on: an Advanced profile
    /// sequence header (a BDU after its start code), or the Simple and Main profiles' sequence
    /// layer (SMPTE ST 421:2013, annex L, table 265), which comes first and once. Either gives
    /// the pictures' height; their colour stays what the caller set from the container's
    /// description, which is read from the same sequence header. VC-1's samples are narrow
    /// range, and its chroma is taken as sited at H.273's type 0, as ffmpeg reports it
    /// (`left`).
    fn see_vc1(&mut self, unit: &[u8]) {
        if self.vc1_layer {
            return;
        }
        if !self.sequence
            && let Some(height) = vc1_layer_height(unit)
        {
            self.vc1_layer = true;
            self.sequence(self.colour, 0, height);
        } else if let [vc1::SEQUENCE_HEADER, rest @ ..] = unit
            && let Ok(s) = vc1::parse_sequence_header(&nal::rbsp(rest))
        {
            self.sequence(self.colour, 0, s.max_coded_height);
        }
    }

    /// Takes in a frame of MPEG-2 that starts with a sequence header, which gives the pictures'
    /// height and rate. Their colour stays the container's description, as VC-1's does; the
    /// samples are narrow range, and 4:2:0 chroma sits at H.273's type 0 (H.262, figure 6-1).
    fn see_mpeg2(&mut self, unit: &[u8]) {
        if unit.starts_with(&[0, 0, 1, 0xB3])
            && let Ok(Some(s)) = mpeg2::find_sequence(unit)
        {
            self.sequence(self.colour, 0, s.height);
            self.frame = s.frame_rate.map(|(n, d)| (u64::from(d), u64::from(n)));
        }
    }

    fn see_av1(&mut self, unit: &[u8]) {
        let Ok(obus) = av1::obus(unit) else { return };
        for obu in obus {
            if obu.obu_type == 1 {
                if let Ok(s) = av1::parse_sequence_header(obu.payload) {
                    // AV1's chroma sample position: 1 vertical is type 0, 2 colocated type 2.
                    let siting = if s.chroma_sample_position == 2 { 2 } else { 0 };
                    self.sequence_with_light(Some(s.colour), siting, s.height);
                    // Only an equal interval between pictures gives each its time.
                    let timing = av1::parse_sequence(obu.payload)
                        .ok()
                        .and_then(|f| f.timing_info);
                    self.frame = timing.filter(|t| t.equal_picture_interval).map(|t| {
                        let ticks = u64::from(t.num_ticks_per_picture_minus_1) + 1;
                        (
                            ticks * u64::from(t.num_units_in_display_tick),
                            u64::from(t.time_scale),
                        )
                    });
                }
            } else {
                self.light(hdr::av1_light(obu.obu_type, obu.payload));
            }
        }
    }

    /// Takes in a sequence whose HDR light comes in units of its own: where it differs from the
    /// one before, that one's light isn't its.
    fn sequence_with_light(&mut self, colour: Option<Described>, siting: u8, height: u32) {
        if (self.colour, self.siting, self.height) != (colour, siting, height) {
            self.light = Light::default();
        }
        self.sequence(colour, siting, height);
    }

    fn sequence(&mut self, colour: Option<Described>, siting: u8, height: u32) {
        self.sequence = true;
        self.colour = colour;
        self.siting = siting;
        self.height = height;
    }

    fn light(&mut self, light: hdr::HdrLight) {
        let cd = |v: u64| v as f64 / 10_000.0;
        if let Some(m) = light.mastering {
            self.light.mastering_peak = Some(cd(m.max_luminance));
            self.light.mastering_black = Some(cd(m.min_luminance));
        }
        if let Some(c) = light.content.filter(|c| c.max_cll > 0) {
            self.light.max_cll = Some(f64::from(c.max_cll));
        }
    }

    /// The processing `wanted` comes to for this stream, once its sequence has come; refused
    /// with exit status 4 where tone mapping is asked of a stream that isn't PQ or HLG, or beside a
    /// matrix other than BT.709's.
    pub(crate) fn process(&self, wanted: &Wanted) -> Result<Option<Process>, Failure> {
        if !wanted.any() || !self.sequence {
            return Ok(None);
        }
        // Dolby Vision profile 5's pass puts out narrow-range BT.2020 PQ with chroma at
        // location 0, whatever the base layer's VUI says: every choice below rests on that.
        #[cfg(feature = "dolby-vision-5")]
        if wanted.dolby_vision && (self.colour != Some(PROFILE_5_OUT) || self.siting != 0) {
            let out = Self {
                colour: Some(PROFILE_5_OUT),
                siting: 0,
                ..*self
            };
            return out.process(wanted);
        }
        wanted.check()?;
        let full_range = self.colour.is_some_and(|c| c.full_range);
        let siting = Siting::from_type(self.siting).unwrap_or_default();
        let mut process = Process {
            size: wanted.scale,
            bit_depth: wanted.depth,
            filter: wanted.filter.unwrap_or_default(),
            colour: Colour::Keep,
            input_siting: siting,
            input_full_range: full_range,
            output_siting: siting,
            output_full_range: full_range,
            burn_in: None,
            burn_in_hdr: None,
        };
        if let Some(white) = wanted.tonemap {
            let code = self.colour.map_or(2, |c| c.transfer);
            let transfer = Transfer::from_h273(code).ok_or_else(|| {
                Failure::new(
                    4,
                    format!("--tonemap needs a PQ or HLG stream; its transfer is {code}"),
                )
            })?;
            process.colour = Colour::ToneMap {
                transfer,
                light: self.light,
                target: f64::from(white),
            };
            process.output_siting = Siting::Left;
            process.output_full_range = false;
        } else if let Some(to) = wanted.matrix {
            process.colour = Colour::Matrix {
                from: self.matrix(),
                to,
            };
        }
        if wanted.burn {
            // Subtitles are SDR: on PQ or HLG pictures not tone-mapped, they're placed at
            // BT.2408's HDR reference white, and a script's coding moves colours as its codes
            // would on BT.709 video (`pieria_gpu::picture::burn`'s HDR rules).
            let transfer = self.colour.map_or(2, |c| c.transfer);
            let hdr = Transfer::from_h273(transfer).filter(|_| wanted.tonemap.is_none());
            if hdr.is_some() {
                self.hdr_burn_in(wanted)?;
            }
            // The output's own coding, which a script's `YCbCr Matrix: None` asks for
            // (`super::burn::coding`).
            let matrix = match process.colour {
                _ if hdr.is_some() => Matrix::Bt709,
                Colour::Keep => self.matrix(),
                Colour::Matrix { to, .. } => to,
                Colour::ToneMap { .. } => Matrix::Bt709,
            };
            process.burn_in = Some(Coding {
                matrix,
                full_range: process.output_full_range,
            });
            process.burn_in_hdr = hdr;
        }
        Ok(Some(process))
    }

    /// Refuses (exit status 4) burning subtitles into this stream's pictures untone-mapped
    /// as HDR where they wouldn't be BT.2100's: a transfer other than PQ or HLG, primaries
    /// other than BT.2020's or a matrix other than BT.2020's non-constant luminance (either
    /// unless unsaid), or a matrix `--matrix` asks for.
    fn hdr_burn_in(&self, wanted: &Wanted) -> Result<(), Failure> {
        let (primaries, transfer, matrix) = self
            .colour
            .map_or((2, 2, 2), |c| (c.primaries, c.transfer, c.matrix));
        let bt2100 = matches!(primaries, 2 | 9)
            && matches!(transfer, 16 | 18)
            && matches!(matrix, 2 | 9)
            && wanted.matrix.is_none();
        if !bt2100 {
            return Err(Failure::new(
                4,
                "--subtitles on PQ or HLG pictures needs BT.2020's primaries and matrix \
                 (or --tonemap)",
            ));
        }
        Ok(())
    }

    /// The stream's matrix: as it says, else BT.601 for pictures up to 576 rows and BT.709 for
    /// taller ones, as SD and HD video are made.
    fn matrix(&self) -> Matrix {
        self.colour
            .and_then(|c| Matrix::from_h273(c.matrix))
            .unwrap_or(if self.height <= 576 {
                Matrix::Bt601
            } else {
                Matrix::Bt709
            })
    }
}

#[cfg(test)]
mod tests;
