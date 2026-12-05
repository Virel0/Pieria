//! SILK, Opus's linear prediction layer (RFC 6716, 4.2): each 10 or 20 ms frame's side
//! information and excitation, the synthesis filters, stereo unmixing and the resampler to
//! 48 kHz, with the state kept between frames, as the reference decoder's `silk_Decode` does.

mod core;
mod fixed;
mod indices;
mod nlsf;
mod nlsf_tables;
mod params;
mod resampler;
mod stereo;
mod tables;

use crate::range::RangeDecoder;
use indices::{Indices, decode_pulses};
use nlsf::{Codebook, MAX_ORDER, NB_MB, WB};
use resampler::Resampler;
use stereo::{Stereo, decode_pred};
use tables::{
    LBRR_FLAGS_2_ICDF, LBRR_FLAGS_3_ICDF, PITCH_CONTOUR_10_MS_ICDF, PITCH_CONTOUR_10_MS_NB_ICDF,
    PITCH_CONTOUR_ICDF, PITCH_CONTOUR_NB_ICDF, STEREO_ONLY_CODE_MID_ICDF, UNIFORM4_ICDF,
    UNIFORM6_ICDF, UNIFORM8_ICDF,
};

/// The most samples a frame holds: 20 ms at 16 kHz.
pub(crate) const MAX_FRAME: usize = 320;
/// A voiced frame's signal type.
const VOICED: i32 = 2;
/// The output buffer kept for long-term prediction.
const OUT_BUF: usize = MAX_FRAME + 160;

/// How a frame's parameters are coded against the frame before (`condCoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Coding {
    Independently,
    IndependentlyNoLtpScaling,
    Conditionally,
}

/// One channel's state (`silk_decoder_state`).
#[derive(Debug, Clone)]
struct Channel {
    fs_khz: i32,
    nb_subfr: usize,
    frame_length: usize,
    subfr_length: usize,
    ltp_mem_length: usize,
    lpc_order: usize,
    codebook: Codebook,
    contour_icdf: &'static [u8],
    lag_low_bits_icdf: &'static [u8],
    first_frame_after_reset: bool,
    prev_gain_q16: i32,
    last_gain_index: i32,
    prev_signal_type: i32,
    lag_prev: i32,
    ec_prev_signal_type: i32,
    ec_prev_lag_index: i32,
    prev_nlsf_q15: [i16; MAX_ORDER],
    s_lpc_q14: [i32; MAX_ORDER],
    out_buf: [i16; OUT_BUF],
    vad_flags: [bool; 3],
    lbrr_flag: bool,
    lbrr_flags: [bool; 3],
    frames_decoded: usize,
    frames_per_packet: usize,
    indices: Indices,
    loss_count: u32,
    resampler: Resampler,
}

impl Channel {
    /// A channel as `silk_init_decoder` leaves it.
    fn new() -> Self {
        Self {
            fs_khz: 0,
            nb_subfr: 4,
            frame_length: 0,
            subfr_length: 0,
            ltp_mem_length: 0,
            lpc_order: 10,
            codebook: NB_MB,
            contour_icdf: &PITCH_CONTOUR_NB_ICDF,
            lag_low_bits_icdf: &UNIFORM4_ICDF,
            first_frame_after_reset: true,
            prev_gain_q16: 65536,
            last_gain_index: 0,
            prev_signal_type: 0,
            lag_prev: 0,
            ec_prev_signal_type: 0,
            ec_prev_lag_index: 0,
            prev_nlsf_q15: [0; MAX_ORDER],
            s_lpc_q14: [0; MAX_ORDER],
            out_buf: [0; OUT_BUF],
            vad_flags: [false; 3],
            lbrr_flag: false,
            lbrr_flags: [false; 3],
            frames_decoded: 0,
            frames_per_packet: 1,
            indices: Indices::default(),
            loss_count: 0,
            resampler: Resampler::new(8),
        }
    }

    /// Sets the internal rate for a packet (`silk_decoder_set_fs`).
    fn set_fs(&mut self, fs_khz: i32) {
        self.subfr_length = 5 * fs_khz as usize;
        let frame_length = self.nb_subfr * self.subfr_length;
        if self.fs_khz != fs_khz {
            self.resampler = Resampler::new(fs_khz as usize);
        }
        if self.fs_khz != fs_khz || frame_length != self.frame_length {
            self.contour_icdf = match (fs_khz, self.nb_subfr) {
                (8, 4) => &PITCH_CONTOUR_NB_ICDF,
                (8, _) => &PITCH_CONTOUR_10_MS_NB_ICDF,
                (_, 4) => &PITCH_CONTOUR_ICDF,
                _ => &PITCH_CONTOUR_10_MS_ICDF,
            };
            if self.fs_khz != fs_khz {
                self.ltp_mem_length = 20 * fs_khz as usize;
                (self.lpc_order, self.codebook) = if fs_khz == 16 { (16, WB) } else { (10, NB_MB) };
                self.lag_low_bits_icdf = match fs_khz {
                    16 => &UNIFORM8_ICDF,
                    12 => &UNIFORM6_ICDF,
                    _ => &UNIFORM4_ICDF,
                };
                self.first_frame_after_reset = true;
                self.lag_prev = 100;
                self.last_gain_index = 10;
                self.prev_signal_type = 0;
                self.out_buf = [0; OUT_BUF];
                self.s_lpc_q14 = [0; MAX_ORDER];
            }
            self.fs_khz = fs_khz;
            self.frame_length = frame_length;
        }
    }

    /// Decodes one frame into `xq` (`silk_decode_frame`). A lost frame is silence: basic
    /// concealment, which counts the loss so the next frame eases back in.
    fn decode_frame(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        xq: &mut [i16],
        lost: bool,
        coding: Coding,
    ) {
        let len = self.frame_length;
        let mut lag = self.lag_prev;
        if lost {
            xq.iter_mut().take(len).for_each(|x| *x = 0);
            self.loss_count += 1;
        } else {
            self.decode_indices(rd, self.frames_decoded, false, coding);
            let mut pulses = [0i32; MAX_FRAME];
            let ix = self.indices;
            decode_pulses(rd, &mut pulses, ix.signal_type, ix.quant_offset_type, len);
            let mut ctrl = self.decode_parameters(coding);
            self.decode_core(&mut ctrl, xq, &pulses);
            self.loss_count = 0;
            self.prev_signal_type = self.indices.signal_type;
            self.first_frame_after_reset = false;
            lag = ctrl.pitch.get(self.nb_subfr - 1).copied().unwrap_or(lag);
        }
        let keep = self.ltp_mem_length.saturating_sub(len);
        self.out_buf.copy_within(len..len + keep, 0);
        if let (Some(dst), Some(src)) = (self.out_buf.get_mut(keep..keep + len), xq.get(..len)) {
            dst.copy_from_slice(src);
        }
        self.lag_prev = lag;
    }
}

/// What the Opus layer asks of one call (`silk_DecControlStruct`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Request {
    /// The internal rate: 8, 12 or 16 kHz.
    pub fs_khz: i32,
    /// The packet's audio: 10, 20, 40 or 60 ms.
    pub payload_ms: usize,
    /// Channels the packet codes.
    pub stream_channels: usize,
    /// Channels wanted out.
    pub api_channels: usize,
}

/// The SILK decoder's state between frames (`silk_decoder`).
#[derive(Debug, Clone)]
pub(crate) struct SilkDecoder {
    channels: [Channel; 2],
    stereo: Stereo,
    api_channels: usize,
    internal_channels: usize,
    prev_decode_only_middle: bool,
}

impl SilkDecoder {
    /// Resets every channel and the stereo state, keeping the channel counts last asked for
    /// (`silk_InitDecoder`, with RFC 8251's reset of the stereo state).
    pub(crate) fn reset(&mut self) {
        self.channels = [Channel::new(), Channel::new()];
        self.stereo = Stereo::default();
        self.prev_decode_only_middle = false;
    }
}

impl Default for SilkDecoder {
    fn default() -> Self {
        Self {
            channels: [Channel::new(), Channel::new()],
            stereo: Stereo::default(),
            api_channels: 0,
            internal_channels: 0,
            prev_decode_only_middle: false,
        }
    }
}

mod decode;
#[cfg(test)]
mod tests;
