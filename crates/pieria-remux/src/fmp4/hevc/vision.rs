//! Check Dolby Vision metadata in a single HEVC track.
//! The record belongs to the initialization map and every RPU to its picture.
//! A fragment must be self-contained with respect to prior RPU predictions.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_fmp4::DolbyVision;
use pieria_headers::{
    config,
    dolby_vision::{self, rpu},
    hevc, nal,
};

use super::unsupported;

pub(super) fn check_entry(entry: &pieria_mp4::Entry, vision: bool) -> Result<(), Error> {
    let format = &entry.format.0;
    let dv_records = entry
        .extra
        .iter()
        .filter(|a| matches!(&a.kind.0, b"dvcC" | b"dvvC" | b"dvwC"))
        .count();
    if entry.extra.iter().filter(|a| a.kind.0 == *b"hvcC").count() != 1
        || dv_records != usize::from(vision)
        || !(matches!(format, b"hvc1" | b"hev1") || (vision && matches!(format, b"dvh1" | b"dvhe")))
    {
        return Err(unsupported("ambiguous HEVC or Dolby Vision description"));
    }
    Ok(())
}

pub(super) fn record(dv: &DolbyVision, video: &pieria_probe::Video) -> Result<(), Error> {
    let invalid = || unsupported("unsupported Dolby Vision profile, layers or configuration");
    let report = video.dolby_vision.ok_or_else(invalid)?;
    let c = dolby_vision::parse_config(&dv.record)?;
    if dv.record.len() != 24
        || c.version_major != 1
        || c.version_minor != 0
        || !c.bl_present
        || !c.rpu_present
        || c.el_present != (c.profile == 7)
        || c.md_compression != 0
        || video.bit_depth != Some(10)
        || matches!(
            (c.bl_signal_compatibility_id, video.hdr),
            (1 | 6, Some(pieria_probe::Hdr::Hlg)) | (4, Some(pieria_probe::Hdr::Pq))
        )
        || (c.profile, c.level, c.bl_signal_compatibility_id)
            != (report.profile, report.level, report.compatibility)
        || !matches!(
            (&dv.kind, c.profile, c.bl_signal_compatibility_id),
            (b"dvcC", 5, 0) | (b"dvcC", 7, 6) | (b"dvvC", 8, 1 | 4)
        )
    {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn first_matroska<S: Source + ?Sized>(
    source: &S,
    mkv: &pieria_mkv::Matroska,
    track: u64,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let capped = Limits {
        max_allocation: limits.max_allocation.min(4 * 1024 * 1024),
        ..*limits
    };
    pieria_mkv::first_frames(source, mkv, &[track], 1, &capped)?
        .into_iter()
        .next()
        .filter(|frame| frame.keyframe && frame.lace.count == 1 && frame.additions.is_empty())
        .map(|frame| frame.data)
        .ok_or_else(|| unsupported("missing Dolby Vision first Matroska sync sample"))
}

// MP4 permits an empty hvcC array list in a dvhe entry. Reading only a bounded
// first sync sample makes the map deterministic even on a late first seek.
pub(super) fn first<S: Source + ?Sized>(
    source: &S,
    t: &pieria_mp4::Track,
    limits: &Limits,
) -> Result<Vec<u8>, Error> {
    let sample = pieria_mp4::samples(&t.sample_tables)?
        .next()
        .transpose()?
        .filter(|s| s.sync && (1..=4 * 1024 * 1024).contains(&s.size))
        .ok_or_else(|| unsupported("a missing or oversized Dolby Vision first sync sample"))?;
    let mut data = vec![0; limits.allocation(u64::from(sample.size), sample.offset)?];
    read_exact_at(source, sample.offset, &mut data)?;
    Ok(data)
}

pub(super) fn recover(bytes: &[u8], first: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let invalid = || unsupported("incomplete or ambiguous in-band Dolby Vision parameter sets");
    let config = config::parse_hevc_config(bytes)?;
    if !config.arrays.is_empty() || config.nal_length_size != 4 || bytes.len() != 23 {
        return Err(invalid());
    }
    let mut sets = [None; 3];
    for unit in nal::length_prefixed(first, 4)? {
        let h = hevc::nal_header(unit)?;
        if h.is_slice() {
            break;
        }
        if (32..=34).contains(&h.nal_unit_type)
            && sets
                .get_mut(usize::from(h.nal_unit_type - 32))
                .ok_or_else(invalid)?
                .replace(unit)
                .is_some()
        {
            return Err(invalid());
        }
    }
    let [Some(vps), Some(sps), Some(pps)] = sets else {
        return Err(invalid());
    };
    config::write_hevc_config(vps, sps, pps, limits)
}

/// Validate both the source and any rewritten output. Even when dropping
/// the enhancement layer we refuse malformed or incomplete dual-layer input.
/// Prediction history is local to one fragment, including after a seek.
pub(super) struct Pictures {
    source: Option<State>,
    conversion: Option<Box<(crate::To81, State)>>,
}

impl Pictures {
    pub(super) fn new(profile: Option<u8>, convert: Option<crate::To81>) -> Self {
        Self {
            source: profile.map(State::new),
            conversion: convert.map(|writer| Box::new((writer, State::new(8)))),
        }
    }

    pub(super) fn check(
        &mut self,
        data: &mut Vec<u8>,
        config: &config::HevcConfig,
        key: bool,
    ) -> Result<(), Error> {
        super::sample(data, config, key, self.source.as_mut())?;
        if self.source.as_ref().is_some_and(|s| s.base) {
            return super::sample(data, config, key, None);
        }
        if let Some((writer, output)) = self.conversion.as_deref_mut() {
            writer.rewrite(data)?;
            super::sample(data, config, key, Some(output))?;
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) dual: bool,
    pub(super) base: bool,
    sequence: Option<rpu::Sequence>,
    predictions: u16,
    enhancement_pps: Option<u8>,
}

impl State {
    pub(super) fn new(profile: u8) -> Self {
        Self {
            dual: profile == 7,
            ..Self::default()
        }
    }

    pub(super) fn rpu(&mut self, unit: &[u8]) -> Result<(), Error> {
        let invalid = || unsupported("invalid or dependent Dolby Vision RPU");
        let [0x7c, 1, payload @ ..] = unit else {
            return Err(invalid());
        };
        if payload.len() > 64 * 1024 {
            return Err(invalid());
        }
        let metadata = rpu::Rpu::parse(&nal::rbsp(payload), self.sequence.as_ref())?;
        self.sequence = metadata.sequence.or(self.sequence);
        if self
            .sequence
            .is_none_or(|s| s.disable_residual == self.dual)
        {
            return Err(invalid());
        }
        let bit = |id: u64| 1u16.checked_shl(u32::try_from(id).ok()?);
        match metadata.prediction {
            rpu::Prediction::Previous(id) => {
                if self.predictions & bit(id).ok_or_else(invalid)? == 0 {
                    return Err(invalid());
                }
            }
            rpu::Prediction::Sent(frame) => {
                self.predictions |= bit(frame.vdr_rpu_id).ok_or_else(invalid)?
            }
        }
        Ok(())
    }
}

// In a single-track Profile 7 picture each type 63 NAL wraps one HEVC NAL.
// The inner stream keeps its own parameter sets in-band, independent of hvcC.
#[derive(Default)]
pub(super) struct Enhancement {
    vps: Option<u8>,
    sps: Option<u32>,
    pps: Option<u8>,
    pub(super) picture: bool,
}

impl Enhancement {
    pub(super) fn push(&mut self, unit: &[u8], key: bool, state: &mut State) -> Result<(), Error> {
        let invalid = || unsupported("invalid Dolby Vision enhancement layer");
        let [0x7e, 1, inner @ ..] = unit else {
            return Err(invalid());
        };
        let h = super::check(hevc::nal_header(inner)?)?;
        let payload = inner.get(2).ok_or_else(invalid)?;
        if h.is_slice() {
            let first = payload & 0x80 != 0;
            if first == self.picture || (key && !h.is_irap()) {
                return Err(invalid());
            }
            // A new random access point cannot rely on a previous fragment.
            // The PPS id needs at most 13 bits after the two slice flags.
            let selected = hevc::slice_pps_id(inner.get(..8).unwrap_or(inner))?;
            let expected = if key { self.pps } else { state.enhancement_pps };
            if Some(selected) != expected {
                return Err(invalid());
            }
            state.enhancement_pps = expected;
            self.picture = true;
        } else if (32..=34).contains(&h.nal_unit_type) {
            if self.picture || !key {
                return Err(invalid());
            }
            match h.nal_unit_type {
                32 if self.vps.is_none() => self.vps = Some(hevc::video_id(inner)?),
                33 if self.sps.is_none() && self.vps == Some(payload >> 4) => {
                    self.sps = Some(hevc::parse_sps(inner)?.id);
                }
                34 if self.pps.is_none() => {
                    let (pps, sps) = hevc::picture_ids(inner)?;
                    if self.sps != Some(u32::from(sps)) {
                        return Err(invalid());
                    }
                    self.pps = Some(pps);
                }
                _ => return Err(invalid()),
            }
        } else if !(35..=40).contains(&h.nal_unit_type) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl super::HevcFragment {
    /// Return a plain hvc1 stream only when the Dolby Vision record, the
    /// sequence header and the output colour box agree on PQ or HLG.
    /// This keeps the original HEVC base pixels and does no tone mapping.
    /// Call before initialization and independently on every media request.
    pub fn base_layer(mut self, limits: &Limits) -> Result<Self, Error> {
        use pieria_fmp4::{SampleEntry, VideoCodec};
        let invalid =
            || unsupported("Dolby Vision without an independently signalled HDR base layer");
        let video = self.mux.tracks.first_mut().ok_or_else(invalid)?;
        let SampleEntry::Video {
            codec: VideoCodec::Hevc { dolby_vision, .. },
            ..
        } = &mut video.entry
        else {
            return Err(invalid());
        };
        let record = dolby_vision.take().ok_or_else(invalid)?;
        let c = dolby_vision::parse_config(&record.record)?;
        let transfer = match (c.profile, c.bl_signal_compatibility_id) {
            (7, 6) | (8, 1) => 16,
            (8, 4) => 18,
            _ => return Err(invalid()),
        };
        let sps = hevc::parse_sequence(self.config.units(33).next().ok_or_else(invalid)?, limits)?;
        let colour = sps
            .vui
            .as_ref()
            .and_then(hevc::Vui::colour)
            .ok_or_else(invalid)?;
        if (
            sps.bit_depth_luma_minus8,
            sps.bit_depth_chroma_minus8,
            sps.chroma_format_idc,
        ) != (2, 2, 1)
            || (
                colour.primaries,
                colour.transfer,
                colour.matrix,
                colour.full_range,
            ) != (9, transfer, 9, false)
            || self.vision.conversion.is_some()
        {
            return Err(invalid());
        }
        let mut boxes = video.extra.iter().filter(|extra| extra.kind == *b"colr");
        let body = &boxes.next().ok_or_else(invalid)?.body;
        if boxes.next().is_some()
            || !matches!(body.as_slice(),
                [b'n',b'c',b'l',b'x',0,9,0,t,0,9,0] | [b'n',b'c',b'l',b'c',0,9,0,t,0,9] if *t==transfer
            )
        {
            return Err(invalid());
        }
        self.vision.source.as_mut().ok_or_else(invalid)?.base = true;
        Ok(self)
    }
}
