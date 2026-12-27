//! One continuous, delay-compensated filter per cut. Decoder positions are
//! at the source rate, while the AAC window counts samples at 48 kHz.
use super::*;
use pieria_resample::Resampler;

pub(super) fn rate(selected: &pieria_probe::Stream) -> Result<u32, Error> {
    let Details::Audio(description) = &selected.details else {
        return Err(unsupported_audio());
    };
    let Some(input @ (RATE | 96_000 | 192_000)) = description.sample_rate else {
        return Err(unsupported_audio());
    };
    Ok(input)
}

// Keep the high-rate route to the fixed beds we can identify on
// both sides of the decoder. The output clock stays at 48 kHz.
pub(super) fn accepts(a: &pieria_probe::Audio, codec: &Codec, bed: Bed) -> bool {
    a.sample_rate == Some(RATE)
        || ((a.sample_rate == Some(96_000)
            || (*codec == Codec::TrueHd && a.sample_rate == Some(192_000)))
            && matches!(bed, Bed::Matching(HostAac::Stereo | HostAac::Surround51))
            && matches!(a.bit_depth, Some(16 | 24))
            && bed.accepts(a)
            && (*codec != Codec::TrueHd || a.atmos == Some(false)))
}

// The decoder still needs its pre-roll for prediction history. Keep
// a full output chunk of it for the filter, skipping earlier mixing.
pub(super) fn preroll(window: &Window, at: i64, len: usize, factor: i64) -> bool {
    at.saturating_add(len as i64) <= (window.begin - FRAME) * factor
}

#[derive(Default)]
pub(super) struct Convert {
    filter: Option<Resampler>,
    next_in: Option<i64>,
    next_out: i64,
    order: Vec<usize>,
}

impl Convert {
    pub(super) fn push(
        &mut self,
        window: &mut Window,
        audio: &Audio<'_>,
        at: i64,
        order: &[usize],
        limits: &Limits,
    ) -> Result<ControlFlow<()>, Error> {
        let Audio::Int(block) = audio else {
            return Err(unsupported_audio());
        };
        if block.sample_rate == RATE {
            return window.add(audio, at, order);
        }
        let factor = match block.sample_rate {
            96_000 | 192_000 => i64::from(block.sample_rate / RATE),
            _ => return Err(unsupported_audio()),
        };
        if preroll(window, at, block.len, factor) {
            return Ok(ControlFlow::Continue(()));
        }
        if !matches!(block.channels, 2 | 6) {
            return Err(unsupported_audio());
        }
        if let Some(next) = self.next_in {
            // Do not close holes in the original timeline or move a cut by
            // inserting the filter delay again at every packet boundary.
            if next != at || order != self.order {
                return Err(unsupported_audio());
            }
        } else {
            if at % factor != 0 {
                return Err(unsupported_audio());
            }
            self.filter = Some(Resampler::new(
                block.sample_rate,
                RATE,
                block.channels,
                limits,
            )?);
            self.next_out = at / factor;
            self.order.extend_from_slice(order);
        }
        self.next_in = Some(at.checked_add(block.len as i64).ok_or_else(large)?);
        let mut flow = ControlFlow::Continue(());
        self.filter
            .as_mut()
            .ok_or_else(invalid)?
            .push_int(block, &mut |out| {
                flow = window.add(&Audio::Float(out), self.next_out, order)?;
                self.next_out += out.len as i64;
                Ok(())
            })?;
        Ok(flow)
    }

    pub(super) fn finish(mut self, window: &mut Window) -> Result<(), Error> {
        if let Some(filter) = &mut self.filter {
            filter.finish(&mut |out| {
                let _ = window.add(&Audio::Float(out), self.next_out, &self.order)?;
                self.next_out += out.len as i64;
                Ok(())
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pieria_core::audio::Block;

    #[test]
    fn high_rate_stays_on_the_output_clock_and_flushes_the_short_tail() {
        let limits = Limits::default();
        let mut window = Window::new(0, SECOND, HostAac::Stereo, &limits).unwrap();
        let mut convert = Convert::default();
        let mut samples = [0; 2 * 2305];
        samples[1200] = 20_000;
        let audio = Audio::Int(Block {
            sample_rate: 96_000,
            bits_per_sample: 16,
            channels: 2,
            len: 2305,
            samples: &samples,
        });
        assert!(
            convert
                .push(&mut window, &audio, 0, &[0, 1], &limits)
                .unwrap()
                .is_continue()
        );
        convert.finish(&mut window).unwrap();
        assert_eq!(window.next, 1153);
        let peak = window
            .samples
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
            .unwrap();
        assert_eq!(peak.0, 600);
        assert!(peak.1.abs() > 0.2);
        assert!(window.samples[window.len..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn truehd_at_four_times_the_output_rate_keeps_the_first_tick_and_short_tail() {
        let limits = Limits::default();
        let mut window = Window::new(0, SECOND, HostAac::Surround51, &limits).unwrap();
        let mut convert = Convert::default();
        let len = 4609;
        let mut samples = vec![0; 6 * len];
        samples[2 * len + 2400] = 32_000;
        let audio = Audio::Int(Block {
            sample_rate: 192_000,
            bits_per_sample: 16,
            channels: 6,
            len,
            samples: &samples,
        });
        let order = [2, 0, 1, 4, 5, 3];
        assert!(
            convert
                .push(&mut window, &audio, 2, &order, &limits)
                .is_err()
        );
        assert!(
            convert
                .push(&mut window, &audio, 0, &order, &limits)
                .unwrap()
                .is_continue()
        );
        convert.finish(&mut window).unwrap();
        assert_eq!(window.next, 1153);
        let peak = window
            .samples
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
            .unwrap();
        assert_eq!(peak.0, 600);
        assert!(peak.1.abs() > 0.18);
        assert!(window.samples[window.len..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_gap_overlap_or_new_layout_never_slides_the_soundtrack() {
        let limits = Limits::default();
        let mut window = Window::new(0, SECOND, HostAac::Stereo, &limits).unwrap();
        let audio = Audio::Int(Block {
            sample_rate: 96_000,
            bits_per_sample: 16,
            channels: 2,
            len: 80,
            samples: &[0; 160],
        });
        let mut convert = Convert::default();
        assert!(
            convert
                .push(&mut window, &audio, 1, &[0, 1], &limits)
                .is_err()
        );
        assert!(
            convert
                .push(&mut window, &audio, 0, &[0, 1], &limits)
                .is_ok()
        );
        for at in [79, 81, 1920] {
            assert!(
                convert
                    .push(&mut window, &audio, at, &[0, 1], &limits)
                    .is_err()
            );
        }
        assert!(
            convert
                .push(&mut window, &audio, 80, &[1, 0], &limits)
                .is_err()
        );
    }

    #[test]
    fn lossless_decoder_rate_must_agree_with_the_asset() {
        // The outer asset in this fixture says 48 kHz. Its XLL says 96 kHz.
        let data = include_bytes!("../../../../../pieria-dts/tests/files/xll-96k.dtshd").to_vec();
        let limits = Limits::default();
        let mut report = pieria_probe::probe(&data, &limits).unwrap();
        let request = parse(
            "segment-source".as_ref(),
            &["1".into(), "aac:0".into(), "first".into(), "end".into()],
        )
        .unwrap();
        let run = |stream: &pieria_probe::Stream| {
            render(
                &data,
                0,
                stream,
                &limits,
                &request,
                Some(20_000_000),
                |_| Ok(Sound::default()),
            )
        };
        assert!(run(&report.streams[0]).is_err());
        let Details::Audio(a) = &mut report.streams[0].details else {
            unreachable!()
        };
        a.sample_rate = Some(96_000);
        assert!(selection(&request, &report).is_ok());
        assert_eq!(run(&report.streams[0]).unwrap().len(), 1);
        let Details::Audio(a) = &mut report.streams[0].details else {
            unreachable!()
        };
        a.sample_rate = Some(192_000);
        assert!(selection(&request, &report).is_err());
        let Details::Audio(a) = &mut report.streams[0].details else {
            unreachable!()
        };
        a.sample_rate = Some(96_000);
        a.speakers = None;
        assert!(selection(&request, &report).is_err());
    }
}
