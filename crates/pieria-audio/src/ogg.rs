//! An Ogg file's first Vorbis, Opus or FLAC stream, through the decoders' own Ogg readers,
//! which trim the audio by its granule positions as ffmpeg does, and libvorbis for Vorbis.

use pieria_core::{Error, Limits, Source, Threads};
use pieria_pcm::Audio;
use pieria_probe::{Codec, Report};

use crate::sink::{Each, Sink, Trim};
use crate::window::Seek;
use crate::{speakers, unsupported};

/// Decodes stream `index` of `report`, an Ogg file's, on `threads` threads, and says how many
/// samples per channel it handed out. Only the first stream of its codec is decoded, as the
/// decoders' readers take the first; a second beside it is refused. Blocks are placed by
/// counting from the stream's start, whatever `seek` asks.
pub(crate) fn decode<S: Source + Sync + ?Sized>(
    source: &S,
    report: &Report,
    index: usize,
    limits: &Limits,
    threads: Threads,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let codec = report
        .streams
        .get(index)
        .map(|s| &s.codec)
        .ok_or(unsupported("a stream the file doesn't have"))?;
    if report.streams.iter().position(|s| &s.codec == codec) != Some(index) {
        return Err(unsupported("an Ogg stream after another of its codec"));
    }
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    match codec {
        Codec::Vorbis => {
            let mut order = Vec::new();
            pieria_vorbis::ogg::each_block(source, limits, threads, |block| {
                if order.len() != usize::from(block.channels) {
                    order = speakers::vorbis(block.channels);
                }
                sink.send(&Audio::Float(*block), &order)
            })?;
        }
        Codec::Opus => {
            // A chained link may map its channels another way.
            let mut layout = (0, Vec::new());
            pieria_opus::ogg::each_block(source, limits, threads, |block, config| {
                let family = config.mapping_family;
                if layout.0 != family || layout.1.len() != usize::from(block.channels) {
                    layout = (family, speakers::opus(family, block.channels));
                }
                sink.send(&Audio::Float(*block), &layout.1)
            })?;
        }
        Codec::Flac => {
            let mut order = Vec::new();
            pieria_flac::each_ogg_block(source, limits, false, threads, |block| {
                if order.len() != usize::from(block.channels) {
                    order = speakers::xiph(block.channels);
                }
                sink.send(&Audio::Int(*block), &order)
            })?;
        }
        _ => return Err(unsupported("a codec Pieria doesn't decode in Ogg")),
    }
    Ok(sink.samples)
}
