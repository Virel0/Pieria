//! One call of SILK's decoder: one 10 or 20 ms frame of every channel, after the packet's
//! flags and redundant frames when it is the packet's first (RFC 6716, 4.2.3 to 4.2.5), then
//! stereo unmixing and resampling (`silk_Decode`).

use super::indices::decode_pulses;
use super::stereo::Stereo;
use super::{
    Channel, Coding, LBRR_FLAGS_2_ICDF, LBRR_FLAGS_3_ICDF, MAX_FRAME, Request,
    STEREO_ONLY_CODE_MID_ICDF, SilkDecoder, decode_pred,
};
use crate::range::RangeDecoder;

impl SilkDecoder {
    /// Decodes the next frame into `out`, each channel's 48 kHz samples, and gives how many
    /// there are per channel. `first` is true for a packet's first call; `lost` conceals.
    pub(crate) fn decode(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        req: &Request,
        first: bool,
        lost: bool,
        out: [&mut [i16]; 2],
    ) -> usize {
        let internal = req.stream_channels.clamp(1, 2);
        let api = req.api_channels.clamp(1, 2);
        if first {
            self.channels
                .iter_mut()
                .take(internal)
                .for_each(|c| c.frames_decoded = 0);
        }
        if internal > self.internal_channels {
            self.channels[1] = Channel::new();
        }
        let stereo_to_mono =
            internal == 1 && self.internal_channels == 2 && req.fs_khz == self.channels[0].fs_khz;
        if self.channels[0].frames_decoded == 0 {
            let (frames, subfr) = match req.payload_ms {
                40 => (2, 4),
                60 => (3, 4),
                20 => (1, 4),
                _ => (1, 2),
            };
            for c in self.channels.iter_mut().take(internal) {
                c.frames_per_packet = frames;
                c.nb_subfr = subfr;
                c.set_fs(req.fs_khz);
            }
        }
        if api == 2 && internal == 2 && (self.api_channels == 1 || self.internal_channels == 1) {
            self.stereo.pred_prev_q13 = [0; 2];
            self.stereo.s_side = [0; 2];
            self.channels[1].resampler = self.channels[0].resampler;
        }
        self.api_channels = api;
        self.internal_channels = internal;
        if !lost && self.channels[0].frames_decoded == 0 {
            self.packet_flags(rd, internal);
        }
        let mut decode_only_middle = false;
        let mut pred = [0i32; 2];
        if internal == 2 {
            if lost {
                pred = self.stereo.pred_prev_q13;
            } else {
                pred = decode_pred(rd);
                let at = self.channels[0].frames_decoded;
                if !self.channels[1].vad_flags.get(at).copied().unwrap_or(false) {
                    decode_only_middle = rd.icdf(&STEREO_ONLY_CODE_MID_ICDF, 8) == 1;
                }
            }
        }
        if internal == 2 && !decode_only_middle && self.prev_decode_only_middle {
            let side = &mut self.channels[1];
            side.out_buf.fill(0);
            side.s_lpc_q14 = [0; 16];
            side.lag_prev = 100;
            side.last_gain_index = 10;
            side.prev_signal_type = 0;
            side.first_frame_after_reset = true;
        }
        let has_side = if lost {
            !self.prev_decode_only_middle
        } else {
            !decode_only_middle
        };
        let mut tmp = [[0i16; MAX_FRAME + 2]; 2];
        let len = self.decode_channels(rd, &mut tmp, internal, has_side, lost);
        let fs = self.channels[0].fs_khz;
        let [t0, t1] = &mut tmp;
        if api == 2 && internal == 2 {
            self.stereo.unmix(t0, t1, pred, fs, len);
        } else {
            mid_delay(&mut self.stereo, t0, len);
        }
        let n_out = len * 48 / (fs.max(1) as usize);
        let [out0, out1] = out;
        let input = |t: &[i16; MAX_FRAME + 2]| t.get(1..1 + len).unwrap_or_default().to_vec();
        self.channels[0]
            .resampler
            .run(out0.get_mut(..n_out).unwrap_or_default(), &input(t0));
        if api == 2 {
            if internal == 2 {
                self.channels[1]
                    .resampler
                    .run(out1.get_mut(..n_out).unwrap_or_default(), &input(t1));
            } else if stereo_to_mono {
                self.channels[1]
                    .resampler
                    .run(out1.get_mut(..n_out).unwrap_or_default(), &input(t0));
            } else if let (Some(dst), Some(src)) = (out1.get_mut(..n_out), out0.get(..n_out)) {
                dst.copy_from_slice(src);
            }
        }
        if lost {
            self.channels
                .iter_mut()
                .take(internal)
                .for_each(|c| c.last_gain_index = 10);
        } else {
            self.prev_decode_only_middle = decode_only_middle;
        }
        n_out
    }

    /// Decodes the next frame of each coded channel into `tmp`, after its two samples of the
    /// frame before; the side is silent when the packet leaves it out. Gives the frame length.
    fn decode_channels(
        &mut self,
        rd: &mut RangeDecoder<'_>,
        tmp: &mut [[i16; MAX_FRAME + 2]; 2],
        internal: usize,
        has_side: bool,
        lost: bool,
    ) -> usize {
        let first = self.channels[0].frames_decoded;
        let mut len = self.channels[0].frame_length;
        let prev_only_middle = self.prev_decode_only_middle;
        let pairs = self.channels.iter_mut().zip(tmp.iter_mut());
        for (n, (c, buf)) in pairs.enumerate().take(internal) {
            let buf = buf.get_mut(2..).unwrap_or_default();
            // The reference counts channel 0's frames before decoding it and after, for the
            // side: both see the same frame of the packet.
            let coding = if first == 0 {
                Coding::Independently
            } else if n > 0 && prev_only_middle {
                Coding::IndependentlyNoLtpScaling
            } else {
                Coding::Conditionally
            };
            if n == 0 || has_side {
                c.decode_frame(rd, buf, lost, coding);
                len = c.frame_length;
            } else {
                buf.iter_mut().take(len).for_each(|x| *x = 0);
            }
            c.frames_decoded += 1;
        }
        len
    }

    /// Reads a packet's voice activity and redundancy flags, and steps over its redundant
    /// frames (4.2.3 to 4.2.5).
    fn packet_flags(&mut self, rd: &mut RangeDecoder<'_>, internal: usize) {
        for c in self.channels.iter_mut().take(internal) {
            for f in c.vad_flags.iter_mut().take(c.frames_per_packet) {
                *f = rd.bit_logp(1);
            }
            c.lbrr_flag = rd.bit_logp(1);
        }
        for c in self.channels.iter_mut().take(internal) {
            c.lbrr_flags = [false; 3];
            if c.lbrr_flag {
                if c.frames_per_packet == 1 {
                    c.lbrr_flags[0] = true;
                } else {
                    let icdf: &[u8] = if c.frames_per_packet == 2 {
                        &LBRR_FLAGS_2_ICDF
                    } else {
                        &LBRR_FLAGS_3_ICDF
                    };
                    let symbol = rd.icdf(icdf, 8) + 1;
                    for (i, f) in c.lbrr_flags.iter_mut().enumerate() {
                        *f = (symbol >> i) & 1 == 1;
                    }
                }
            }
        }
        let frames = self.channels[0].frames_per_packet;
        for i in 0..frames {
            let side_lbrr = self.channels[1].lbrr_flags.get(i).copied().unwrap_or(false);
            for (n, c) in self.channels.iter_mut().enumerate().take(internal) {
                let flag = |c: &Channel, i: usize| c.lbrr_flags.get(i).copied().unwrap_or(false);
                if !flag(c, i) {
                    continue;
                }
                if internal == 2 && n == 0 {
                    decode_pred(rd);
                    if !side_lbrr {
                        rd.icdf(&STEREO_ONLY_CODE_MID_ICDF, 8);
                    }
                }
                let coding = if i > 0 && flag(c, i - 1) {
                    Coding::Conditionally
                } else {
                    Coding::Independently
                };
                c.decode_indices(rd, i, true, coding);
                let mut pulses = [0i32; MAX_FRAME];
                let ix = c.indices;
                decode_pulses(
                    rd,
                    &mut pulses,
                    ix.signal_type,
                    ix.quant_offset_type,
                    c.frame_length,
                );
            }
        }
    }
}

/// Without stereo unmixing, the mid channel is still delayed by the two samples the unmixing
/// would keep, so switching between mono and stereo stays aligned.
fn mid_delay(stereo: &mut Stereo, t0: &mut [i16; MAX_FRAME + 2], len: usize) {
    let [a, b, ..] = t0;
    (*a, *b) = (stereo.s_mid[0], stereo.s_mid[1]);
    if let Some(&[x, y]) = t0
        .get(len..len + 2)
        .and_then(|s| <&[i16; 2]>::try_from(s).ok())
    {
        stereo.s_mid = [x, y];
    }
}
