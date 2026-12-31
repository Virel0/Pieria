//! The configuration record a copied video's sample entry holds, and its Dolby Vision's.

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Codec, Video};

use super::{Streams, unsupported};
use crate::File;

/// The video stream `id`'s configuration record, empty where the file has none, and its Dolby
/// Vision record.
pub(super) fn read<S: Source + ?Sized>(
    source: &S,
    file: &File<'_>,
    id: u64,
    (streams, v): (&Streams<'_>, &Video),
    limits: &Limits,
) -> Result<(Vec<u8>, Option<pieria_fmp4::DolbyVision>), Error> {
    Ok(match file {
        File::Matroska(mkv) => {
            let track = mkv
                .tracks
                .iter()
                .find(|t| t.number == id)
                .ok_or(unsupported("a track the file doesn't have"))?;
            (
                track.codec_private.clone(),
                crate::dolby_vision::matroska_record(track),
            )
        }
        File::Mp4(movie) => {
            let entry = movie
                .tracks
                .iter()
                .find(|t| u64::from(t.id) == id)
                .and_then(|t| t.entries.first())
                .ok_or(unsupported("a track without a sample description"))?;
            let name = if streams.video.codec == Codec::Hevc {
                b"hvcC"
            } else {
                b"avcC"
            };
            let config = entry.atom(name).map(<[u8]>::to_vec).unwrap_or_default();
            (config, crate::dolby_vision::mp4_record(entry))
        }
        File::Avi(avi, index) if streams.video.codec == Codec::H264 => (
            crate::input::avi::avc_config(source, avi, index, id, limits)?,
            None,
        ),
        File::Avi(avi, index) if streams.video.codec == Codec::Hevc => (
            crate::input::avi::hevc_config(source, avi, index, id, limits)?,
            None,
        ),
        File::Avi(..) => {
            return Err(unsupported(
                "copying video other than H.264 or HEVC from AVI",
            ));
        }
        File::Asf(asf) if streams.video.codec == Codec::H264 => (
            crate::input::asf::avc_config(source, asf, id, limits)?,
            None,
        ),
        File::Asf(asf) if streams.video.codec == Codec::Hevc => (
            crate::input::asf::hevc_config(source, asf, id, limits)?,
            None,
        ),
        File::Asf(_) => {
            return Err(unsupported(
                "copying video other than H.264 or HEVC from ASF",
            ));
        }
        File::Ts(_) if v.dolby_vision.is_some() && streams.dolby_vision => {
            return Err(unsupported("keeping Dolby Vision from a transport stream"));
        }
        File::Ts(ts) => (
            crate::input::transport::copy::record(source, ts, id, limits)?,
            None,
        ),
        File::Ps(_) => return Err(unsupported("copying video from a program stream")),
    })
}
