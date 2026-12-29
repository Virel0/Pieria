//! `pieria subtitles FILE [STREAM] --pictures DIR`: a picture subtitle stream (PGS, DVB or
//! VobSub) of a Matroska, MP4 or transport stream file, decoded, each picture's rectangles
//! saved in `DIR` as PNG files and the pictures listed as JSON on standard output.
//!
//! The list is `{"pictures": [...], "skipped": N, "skipped_pictures": M}`. Each picture has
//! `start_ns`, `end_ns`, `width` and `height` (the frame it's placed on) and `rects`, each with
//! `x`, `y`, `width`, `height`, `forced` and `file`, the name it was saved under
//! (`{picture}-{rect}.png`, numbered from 0). A picture without rectangles clears the screen.
//! Times count from the file's start, as text subtitles' do. A picture ends when the next one
//! starts, if its own end (a DVB time-out, a container's duration) would run past that, as
//! `pieria_subs::picture::end_at_next` gives it; `end_ns` is null only for a last picture
//! lasting until the next. `skipped` counts packets the decoder refused as damaged, and
//! `skipped_pictures` pictures too large to save as PNG within the limits; the rest are still
//! decoded and saved.

use std::ffi::OsString;
use std::io::Write;
use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits, Source};
use pieria_probe::{Codec, Container, Details, Subtitle};
use pieria_subs::picture::end_at_next;
use pieria_subs::{Dvb, Packet, Pgs, Picture, Rect, VobSub};

use crate::{Failure, failure, open, print_json};

/// A decoder for one of the picture formats.
pub(crate) enum Decoder {
    Pgs(Pgs),
    Dvb(Dvb),
    VobSub(VobSub),
}

impl Decoder {
    /// A decoder for a Matroska track of `codec_id` whose CodecPrivate is `private`, if it's
    /// one of the picture formats.
    pub(crate) fn for_matroska(codec_id: &str, private: &[u8], limits: Limits) -> Option<Self> {
        Some(match codec_id {
            "S_HDMV/PGS" => Self::Pgs(Pgs::new(limits)),
            "S_DVBSUB" => Self::Dvb(Dvb::new(Dvb::pages(private), limits)),
            "S_VOBSUB" => Self::VobSub(VobSub::from_idx(private, limits)),
            _ => return None,
        })
    }

    pub(crate) fn decode(&mut self, packet: &Packet<'_>) -> Result<Vec<Picture>, Error> {
        match self {
            Self::Pgs(d) => d.decode(packet),
            Self::Dvb(d) => d.decode(packet),
            Self::VobSub(d) => d.decode(packet),
        }
    }
}

/// Where the pictures go: the folder, the list so far, the last picture waiting for the next
/// to end it, and what was skipped.
struct Output<'a> {
    dir: &'a Path,
    listed: Vec<serde_json::Value>,
    /// The last picture saved, without its pixels, and its rectangles as listed.
    last: Option<(Picture, Vec<serde_json::Value>)>,
    skipped: u64,
    skipped_pictures: u64,
    limits: Limits,
}

impl Output<'_> {
    /// Decodes one packet, saving and listing its pictures. A packet the decoder refuses, and a
    /// picture too large to save as PNG, are counted and passed over; a picture that can't be
    /// written stops the job.
    fn packet(&mut self, decoder: &mut Decoder, packet: &Packet<'_>) -> Result<(), Failure> {
        let pictures = match decoder.decode(packet) {
            Ok(pictures) => pictures,
            Err(_) => {
                self.skipped = self.skipped.saturating_add(1);
                return Ok(());
            }
        };
        for picture in pictures {
            let index = self.listed.len() + usize::from(self.last.is_some());
            let pngs: Result<Vec<Vec<u8>>, Error> =
                picture.rects.iter().map(|rect| self.png(rect)).collect();
            let Ok(pngs) = pngs else {
                // A picture left out still ends the one before.
                self.skipped_pictures = self.skipped_pictures.saturating_add(1);
                self.follow(
                    Picture {
                        rects: Vec::new(),
                        ..picture
                    },
                    Vec::new(),
                );
                self.last = None;
                continue;
            };
            let mut rects = Vec::with_capacity(pngs.len());
            for ((r, rect), png) in picture.rects.iter().enumerate().zip(pngs) {
                let name = format!("{index}-{r}.png");
                std::fs::File::create(self.dir.join(&name))
                    .and_then(|mut f| f.write_all(&png))
                    .map_err(|e| Failure::new(1, format!("can't save a picture: {}", e.kind())))?;
                rects.push(serde_json::json!({
                    "x": rect.x,
                    "y": rect.y,
                    "width": rect.width,
                    "height": rect.height,
                    "forced": rect.forced,
                    "file": name,
                }));
            }
            self.follow(
                Picture {
                    rects: Vec::new(),
                    ..picture
                },
                rects,
            );
        }
        Ok(())
    }

    /// A rectangle as PNG, its RGBA size checked against the limits before it's made.
    fn png(&self, rect: &Rect) -> Result<Vec<u8>, Error> {
        let bytes = u64::from(rect.width)
            .saturating_mul(u64::from(rect.height))
            .saturating_mul(4);
        self.limits.allocation(bytes, 0)?;
        pieria_subs::png(rect.width, rect.height, &rect.rgba(), &self.limits)
    }

    /// Makes `picture` (without its pixels) and its listed `rects` the last, ending and
    /// listing the one before when the new one starts, as `end_at_next` does.
    fn follow(&mut self, picture: Picture, rects: Vec<serde_json::Value>) {
        if let Some((previous, previous_rects)) = self.last.take() {
            let mut pair = [previous, picture];
            end_at_next(&mut pair);
            let [previous, picture] = pair;
            self.listed.push(listing(&previous, previous_rects));
            self.last = Some((picture, rects));
        } else {
            self.last = Some((picture, rects));
        }
    }

    /// The whole list, the last picture with its own end.
    fn finish(mut self) -> serde_json::Value {
        if let Some((last, rects)) = self.last.take() {
            self.listed.push(listing(&last, rects));
        }
        serde_json::json!({
            "pictures": self.listed,
            "skipped": self.skipped,
            "skipped_pictures": self.skipped_pictures,
        })
    }
}

/// A picture as listed.
fn listing(picture: &Picture, rects: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "start_ns": picture.start_ns,
        "end_ns": picture.end_ns,
        "width": picture.width,
        "height": picture.height,
        "rects": rects,
    })
}

/// Decodes the picture subtitle stream at `stream` in the report's streams, or the first, into
/// `dir`, which must exist.
pub(crate) fn run(path: &OsString, stream: Option<usize>, dir: &OsString) -> Result<(), Failure> {
    let file = open(path)?;
    let limits = Limits::default();
    let report = pieria_probe::probe(&file, &limits).map_err(failure)?;
    let chosen = match stream {
        Some(index) => report.streams.get(index),
        None => report
            .streams
            .iter()
            .find(|s| matches!(s.details, Details::Subtitle(Subtitle { text: false }))),
    }
    .ok_or(Failure::new(4, "the file has no such subtitle stream"))?;
    if !matches!(chosen.details, Details::Subtitle(Subtitle { text: false })) {
        return Err(Failure::new(4, "the stream isn't picture subtitles"));
    }
    if !Path::new(dir).is_dir() {
        return Err(Failure::new(1, "the output folder doesn't exist"));
    }
    let mut output = Output {
        dir: Path::new(dir),
        listed: Vec::new(),
        last: None,
        skipped: 0,
        skipped_pictures: 0,
        limits,
    };
    // Times count from the file's start, as ffmpeg gives them and as Melete plays the file.
    let start = report.start_ns.unwrap_or(0);
    match report.container {
        Container::Matroska | Container::WebM => {
            matroska(&file, chosen.id, start, &mut output, &limits)
        }
        Container::Mp4 | Container::QuickTime => mp4(&file, chosen.id, start, &mut output, &limits),
        Container::MpegTs => transport_stream(&file, chosen, start, &mut output, &limits),
        Container::MpegPs => Err(failure(Error::Unsupported {
            at: 0,
            what: "picture subtitles in a program stream",
        })),
        Container::Ogg => Err(failure(Error::Unsupported {
            at: 0,
            what: "picture subtitles in an Ogg file",
        })),
        Container::Avi => Err(failure(Error::Unsupported {
            at: 0,
            what: "picture subtitles in an AVI file",
        })),
        Container::Asf => Err(failure(Error::Unsupported {
            at: 0,
            what: "picture subtitles in an ASF file",
        })),
        Container::Flac
        | Container::Wave
        | Container::Aiff
        | Container::WavPack
        | Container::Ape
        | Container::Musepack
        | Container::Mp3
        | Container::Adts
        | Container::Ac3
        | Container::Eac3
        | Container::Dts
        | Container::TrueHd => Err(failure(Error::Unsupported {
            at: 0,
            what: "picture subtitles in a file of one audio stream",
        })),
    }?;
    print_json(&output.finish())
}

fn unsupported(what: &'static str) -> Failure {
    failure(Error::Unsupported { at: 0, what })
}

fn matroska<S: Source + ?Sized>(
    file: &S,
    number: u64,
    start: i64,
    output: &mut Output<'_>,
    limits: &Limits,
) -> Result<(), Failure> {
    let mkv = pieria_mkv::read(file, limits).map_err(failure)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == number)
        .ok_or(Failure::new(5, "a track the file doesn't have"))?;
    let mut decoder = Decoder::for_matroska(&track.codec_id, &track.codec_private, *limits)
        .ok_or_else(|| unsupported("a picture subtitle codec Pieria doesn't decode"))?;
    let scale = i64::try_from(mkv.info.timestamp_scale).unwrap_or(i64::MAX);
    let ns = |ticks: i64| ticks.saturating_mul(scale);
    // A block without a BlockDuration lasts the track's DefaultDuration, as RFC 9559 says;
    // failing both, its picture lasts until the next.
    let default = track
        .default_duration_ns
        .map(|d| i64::try_from(d).unwrap_or(i64::MAX));
    let mut stopped = None;
    pieria_mkv::each_frame(file, &mkv, &[number], None, limits, |frame| {
        let packet = Packet {
            pts_ns: ns(frame.timestamp).saturating_sub(start),
            duration_ns: frame
                .duration
                .map(|d| ns(i64::try_from(d).unwrap_or(i64::MAX)))
                .or(default),
            data: &frame.data,
        };
        Ok(match output.packet(&mut decoder, &packet) {
            Ok(()) => ControlFlow::Continue(()),
            Err(f) => {
                stopped = Some(f);
                ControlFlow::Break(())
            }
        })
    })
    .map_err(failure)?;
    stopped.map_or(Ok(()), Err)
}

fn mp4<S: Source + ?Sized>(
    file: &S,
    id: u64,
    start: i64,
    output: &mut Output<'_>,
    limits: &Limits,
) -> Result<(), Failure> {
    let movie = pieria_mp4::read(file, limits).map_err(failure)?;
    let track = movie
        .tracks
        .iter()
        .find(|t| u64::from(t.id) == id)
        .ok_or(Failure::new(5, "a track the movie doesn't have"))?;
    let config = track
        .entries
        .first()
        .filter(|e| &e.format.0 == b"mp4s")
        .and_then(|e| e.atom(b"esds"))
        .and_then(|esds| pieria_headers::esds::parse_esds(esds).ok())
        .filter(|esds| esds.object_type == 0xE0)
        .and_then(|esds| esds.decoder_specific_info)
        .ok_or_else(|| unsupported("MP4 picture subtitles other than VobSub"))?;
    let mut decoder = Decoder::VobSub(VobSub::from_mp4(
        &config,
        track.width,
        track.height,
        *limits,
    ));
    let timescale = i128::from(track.timescale.max(1));
    let ns = |ticks: i128| i64::try_from(ticks * 1_000_000_000 / timescale).unwrap_or(i64::MAX);
    let mut stopped = None;
    pieria_mp4::each_sample(file, &movie, &[track.id], None, limits, |s| {
        let packet = Packet {
            pts_ns: ns(i128::from(s.sample.presentation_time)).saturating_sub(start),
            duration_ns: Some(ns(i128::from(s.duration))),
            data: &s.data,
        };
        Ok(match output.packet(&mut decoder, &packet) {
            Ok(()) => ControlFlow::Continue(()),
            Err(f) => {
                stopped = Some(f);
                ControlFlow::Break(())
            }
        })
    })
    .map_err(failure)?;
    stopped.map_or(Ok(()), Err)
}

fn transport_stream<S: Source + ?Sized>(
    file: &S,
    chosen: &pieria_probe::Stream,
    start: i64,
    output: &mut Output<'_>,
    limits: &Limits,
) -> Result<(), Failure> {
    let ts = pieria_ts::read(file, limits).map_err(failure)?;
    let pid = u16::try_from(chosen.id).map_err(|_| Failure::new(5, "a stream ID too large"))?;
    let stream = ts
        .programs
        .iter()
        .flat_map(|p| p.streams.iter())
        .find(|s| s.pid == pid)
        .ok_or(Failure::new(5, "a stream the file doesn't have"))?;
    let mut decoder = match chosen.codec {
        Codec::Pgs => Decoder::Pgs(Pgs::new(*limits)),
        // The subtitling descriptor's first entry: a language, a type, then the composition
        // and ancillary pages (ETSI EN 300 468, 6.2.41), as Matroska's CodecPrivate has them.
        Codec::DvbSub => {
            let pages = stream
                .descriptors
                .iter()
                .find(|d| d.tag == 0x59)
                .and_then(|d| d.data.get(4..))
                .and_then(Dvb::pages);
            Decoder::Dvb(Dvb::new(pages, *limits))
        }
        _ => {
            return Err(unsupported(
                "a picture subtitle codec Pieria doesn't decode",
            ));
        }
    };
    let mut stopped = None;
    pieria_ts::each_payload(file, &ts, pid, limits, |payload| {
        let Some(pts) = payload.pts else {
            return Ok(ControlFlow::Continue(()));
        };
        let ns = i64::try_from(u128::from(pts) * 100_000 / 9).unwrap_or(i64::MAX);
        let packet = Packet {
            pts_ns: ns.saturating_sub(start),
            duration_ns: None,
            data: &payload.data,
        };
        Ok(match output.packet(&mut decoder, &packet) {
            Ok(()) => ControlFlow::Continue(()),
            Err(f) => {
                stopped = Some(f);
                ControlFlow::Break(())
            }
        })
    })
    .map_err(failure)?;
    stopped.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests;
