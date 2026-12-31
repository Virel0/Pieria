//! Dolby Vision profile 7 copied as profile 8.1, for players that decode only one layer: each
//! frame's RPU rewritten (`pieria_headers::dolby_vision::rpu`), the enhancement layer's NAL
//! units dropped, and the track's record made profile 8, compatibility ID 1. Other profiles, and
//! video without Dolby Vision, are copied unchanged.

use pieria_core::Error;
use pieria_fmp4::DolbyVision;
use pieria_headers::dolby_vision::{self, DolbyVisionConfig, rpu};
use pieria_probe::{Codec, Details};

use crate::{File, Packet, Role, Streams, Tracks};

/// Rewrites a profile 7 track's frames as profile 8.1.
#[derive(Debug, Clone)]
pub struct To81 {
    length_size: u8,
    rpus: rpu::To81,
    /// The buffer the next frame is rewritten into: the frame before's, so frames don't each
    /// cost a fresh allocation.
    spare: Vec<u8>,
}

impl To81 {
    /// The rewrite of `tracks.video`, when `streams` asks for it and the track is Dolby Vision
    /// profile 7; `None` for any other video. A profile 7 track that can't become 8.1 alone is
    /// refused: one without RPUs, or one whose enhancement layer is a track of its own.
    pub fn new(
        file: &File<'_>,
        tracks: &Tracks,
        streams: &Streams<'_>,
    ) -> Result<Option<Self>, Error> {
        if !streams.dolby_vision_to_81 || streams.video.codec != Codec::Hevc {
            return Ok(None);
        }
        let described =
            matches!(&streams.video.details, Details::Video(v) if v.dolby_vision.is_some());
        if matches!(file, File::Ts(_)) && described {
            return Err(unsupported(
                "converting Dolby Vision from a transport stream",
            ));
        }
        if other_layer_track(file, tracks.video) {
            return Err(unsupported(
                "Dolby Vision whose enhancement layer and RPUs are in a track of their own",
            ));
        }
        let Some((record, config)) = source_record(file, tracks.video)? else {
            return Ok(None);
        };
        let Some(c) = profile_7(&record) else {
            return Ok(None);
        };
        if !c.bl_present {
            return Err(unsupported(
                "converting a Dolby Vision enhancement layer track: copy its base layer's track",
            ));
        }
        if !c.rpu_present {
            return Err(unsupported(
                "Dolby Vision profile 7 without RPUs in its track",
            ));
        }
        let length_size = pieria_headers::config::parse_hevc_config(&config)?.nal_length_size;
        Ok(Some(Self {
            length_size,
            rpus: rpu::To81::new(),
            spare: Vec::new(),
        }))
    }

    /// Rewrites `packet` if it's a video frame: its RPU for profile 8.1, its enhancement layer's
    /// NAL units left out. A frame without exactly one RPU is refused.
    pub fn packet(&mut self, packet: &mut Packet) -> Result<(), Error> {
        if packet.role != Role::Video {
            return Ok(());
        }
        self.rewrite(&mut packet.data)
    }

    pub(crate) fn rewrite(&mut self, data: &mut Vec<u8>) -> Result<(), Error> {
        let size = usize::from(self.length_size);
        let mut out = std::mem::take(&mut self.spare);
        out.clear();
        out.reserve(data.len());
        let mut rpus = 0;
        for unit in pieria_headers::nal::length_prefixed(data, self.length_size)? {
            let kind = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
            let rewritten;
            let unit = match kind {
                rpu::EL_NAL_TYPE => continue,
                rpu::NAL_TYPE => {
                    rpus += 1;
                    rewritten = self.rpus.nal(unit)?;
                    &rewritten[..]
                }
                _ => unit,
            };
            let length = u64::try_from(unit.len()).unwrap_or(u64::MAX);
            if length >> (8 * size) != 0 {
                return Err(unsupported(
                    "an RPU too long for the track's NAL unit lengths",
                ));
            }
            out.extend_from_slice(length.to_be_bytes().get(8 - size..).unwrap_or(&[]));
            out.extend_from_slice(unit);
        }
        if rpus != 1 {
            return Err(Error::Invalid {
                at: 0,
                what: "a Dolby Vision profile 7 frame without exactly one RPU",
            });
        }
        self.spare = std::mem::replace(data, out);
        Ok(())
    }
}

/// The profile 8.1 record that replaces `source`'s, if `source` is profile 7: version 1.0, the
/// same level, an RPU and a base layer, compatibility ID 1 (HDR10). Dolby's specification for
/// ISO media files puts profiles 8 to 10 in a `dvvC` box.
pub(crate) fn record_81(source: &DolbyVision) -> Option<DolbyVision> {
    let c = profile_7(source)?;
    let record = dolby_vision::write_config(&DolbyVisionConfig {
        version_major: 1,
        version_minor: 0,
        profile: 8,
        level: c.level,
        rpu_present: true,
        el_present: false,
        bl_present: true,
        bl_signal_compatibility_id: 1,
        md_compression: 0,
    });
    Some(DolbyVision {
        kind: *b"dvvC",
        record: record.to_vec(),
    })
}

fn profile_7(record: &DolbyVision) -> Option<DolbyVisionConfig> {
    dolby_vision::parse_config(&record.record)
        .ok()
        .filter(|c| c.profile == 7)
}

/// The video track's Dolby Vision record and its HEVC configuration record.
pub(crate) fn source_record(
    file: &File<'_>,
    id: u64,
) -> Result<Option<(DolbyVision, Vec<u8>)>, Error> {
    let missing = unsupported("a track the file doesn't have");
    Ok(match file {
        File::Matroska(mkv) => {
            let track = mkv.tracks.iter().find(|t| t.number == id).ok_or(missing)?;
            matroska_record(track).map(|dv| (dv, track.codec_private.clone()))
        }
        File::Mp4(movie) => {
            let entry = movie
                .tracks
                .iter()
                .find(|t| u64::from(t.id) == id)
                .and_then(|t| t.entries.first())
                .ok_or(missing)?;
            let config = entry.atom(b"hvcC").map(<[u8]>::to_vec).unwrap_or_default();
            mp4_record(entry).map(|dv| (dv, config))
        }
        // AVI and ASF have no place for Dolby Vision's record, keeping it from a transport stream is
        // refused, and nothing is copied from a program stream.
        File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => None,
    })
}

pub(crate) fn matroska_record(track: &pieria_mkv::Track) -> Option<DolbyVision> {
    track.block_additions.iter().find_map(|a| {
        let kind = u32::try_from(a.id_type).ok()?.to_be_bytes();
        matches!(&kind, b"dvcC" | b"dvvC" | b"dvwC").then(|| DolbyVision {
            kind,
            record: a.extra_data.clone(),
        })
    })
}

pub(crate) fn mp4_record(entry: &pieria_mp4::Entry) -> Option<DolbyVision> {
    [b"dvcC", b"dvvC", b"dvwC"].into_iter().find_map(|k| {
        entry.atom(k).map(|r| DolbyVision {
            kind: *k,
            record: r.to_vec(),
        })
    })
}

/// Whether another track of the file carries a Dolby Vision record without a base layer: an
/// enhancement layer in a track of its own.
pub(crate) fn other_layer_track(file: &File<'_>, video: u64) -> bool {
    let el_only = |dv: Option<DolbyVision>| {
        dv.and_then(|d| dolby_vision::parse_config(&d.record).ok())
            .is_some_and(|c| !c.bl_present)
    };
    match file {
        File::Matroska(mkv) => mkv
            .tracks
            .iter()
            .filter(|t| t.number != video)
            .any(|t| el_only(matroska_record(t))),
        File::Mp4(movie) => movie
            .tracks
            .iter()
            .filter(|t| u64::from(t.id) != video)
            .any(|t| el_only(t.entries.first().and_then(mp4_record))),
        File::Avi(..) | File::Asf(_) | File::Ts(_) | File::Ps(_) => false,
    }
}

fn unsupported(what: &'static str) -> Error {
    Error::Unsupported { at: 0, what }
}

#[cfg(test)]
mod tests;
