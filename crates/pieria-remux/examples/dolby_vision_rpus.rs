//! Reports what a file's Dolby Vision RPUs hold, read with Pieria's own MP4, Matroska, HEVC and
//! RPU readers: `dolby_vision_rpus FILE` prints, for the first HEVC track, its Dolby Vision
//! record, how many frames carry an RPU, the byte each RPU starts with, whether each CRC-32
//! matches over the RPU's data with and without that byte, how many RPUs read and write back
//! byte for byte, and the distinct values of the fields `docs/observations/dolby-vision-rpu.md`
//! records. It names no file in its output.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::ops::ControlFlow;

use pieria_core::Limits;
use pieria_headers::dolby_vision::rpu::{Prediction, Rpu, Sequence};
use pieria_headers::{config, dolby_vision, nal};

type Tally = BTreeMap<String, u64>;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: dolby_vision_rpus FILE")?;
    let source = std::fs::File::open(path)?;
    let limits = Limits::default();
    let mut t = Tally::new();
    let mut seq: Option<Sequence> = None;
    let report = pieria_probe::probe(&source, &limits)?;
    match report.container {
        pieria_probe::Container::Mp4 | pieria_probe::Container::QuickTime => {
            let movie = pieria_mp4::read(&source, &limits)?;
            let (track, entry) = movie
                .tracks
                .iter()
                .find_map(|t| {
                    t.entries
                        .first()
                        .filter(|e| e.atom(b"hvcC").is_some())
                        .map(|e| (t, e))
                })
                .ok_or("no HEVC track")?;
            let size =
                config::parse_hevc_config(entry.atom(b"hvcC").unwrap_or(&[]))?.nal_length_size;
            add(
                &mut t,
                &format!("sample entry {}", String::from_utf8_lossy(&entry.format.0)),
            );
            for kind in [b"dvcC", b"dvvC", b"dvwC"] {
                if let Some(r) = entry.atom(kind) {
                    record(&mut t, kind, r);
                }
            }
            pieria_mp4::each_sample(&source, &movie, &[track.id], None, &limits, |s| {
                frame(&s.data, size, &mut seq, &mut t)?;
                Ok(ControlFlow::Continue(()))
            })?;
        }
        _ => {
            let mkv = pieria_mkv::read(&source, &limits)?;
            let track = mkv
                .tracks
                .iter()
                .find(|t| t.codec_id == "V_MPEGH/ISO/HEVC")
                .ok_or("no HEVC track")?;
            let size = config::parse_hevc_config(&track.codec_private)?.nal_length_size;
            for a in &track.block_additions {
                let kind = u32::try_from(a.id_type).unwrap_or(0).to_be_bytes();
                record(&mut t, &kind, &a.extra_data);
            }
            pieria_mkv::each_frame(&source, &mkv, &[track.number], None, &limits, |f| {
                frame(&f.data, size, &mut seq, &mut t)?;
                Ok(ControlFlow::Continue(()))
            })?;
        }
    }
    let mut out = std::io::stdout().lock();
    for (key, count) in &t {
        writeln!(out, "{count:>7}  {key}")?;
    }
    Ok(())
}

fn add(t: &mut Tally, key: &str) {
    *t.entry(key.to_owned()).or_default() += 1;
}

fn record(t: &mut Tally, kind: &[u8; 4], data: &[u8]) {
    let c = dolby_vision::parse_config(data);
    add(
        t,
        &format!("record {}: {c:?}", String::from_utf8_lossy(kind)),
    );
}

fn frame(
    data: &[u8],
    length_size: u8,
    seq: &mut Option<Sequence>,
    t: &mut Tally,
) -> Result<(), pieria_core::Error> {
    add(t, "frames");
    let mut rpus = 0;
    for unit in nal::length_prefixed(data, length_size)? {
        let kind = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
        if kind >= 48 {
            add(t, &format!("NAL type {kind}"));
        }
        if kind == 62 {
            rpus += 1;
            rpu(unit.get(2..).unwrap_or(&[]), seq, t);
        }
    }
    add(t, &format!("frames with {rpus} RPU(s)"));
    Ok(())
}

fn rpu(payload: &[u8], seq: &mut Option<Sequence>, t: &mut Tally) {
    let rbsp = nal::rbsp(payload);
    let end = rbsp.len() - rbsp.iter().rev().take_while(|&&b| b == 0).count();
    let body = rbsp.get(..end).unwrap_or(&[]);
    add(
        t,
        &format!("first byte {:#04x}", body.first().copied().unwrap_or(0)),
    );
    add(
        t,
        &format!("last byte {:#04x}", body.last().copied().unwrap_or(0)),
    );
    if let (Some(crc), Some(all)) = (
        body.len().checked_sub(5),
        body.get(..body.len().saturating_sub(1)),
    ) {
        let stored = all
            .get(crc..)
            .map(|b| b.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x)));
        let with = pieria_bits::crc32_mpeg2(body.get(..crc).unwrap_or(&[]));
        let without = pieria_bits::crc32_mpeg2(body.get(1..crc).unwrap_or(&[]));
        add(
            t,
            &format!("CRC matches with first byte: {}", stored == Some(with)),
        );
        add(
            t,
            &format!(
                "CRC matches without first byte: {}",
                stored == Some(without)
            ),
        );
    }
    match Rpu::parse(&rbsp, seq.as_ref()) {
        Err(e) => add(t, &format!("read fails: {e:?}")),
        Ok(r) => {
            let written = r.write(seq.as_ref());
            add(
                t,
                &format!(
                    "writes back identical: {}",
                    written.as_deref().ok() == Some(body)
                ),
            );
            fields(&r, seq.as_ref(), t);
            if let Some(s) = r.sequence {
                *seq = Some(s);
            }
        }
    }
}

fn fields(r: &Rpu, seq: Option<&Sequence>, t: &mut Tally) {
    add(
        t,
        &format!(
            "rpu_format {} profile {} level {}",
            r.rpu_format, r.vdr_rpu_profile, r.vdr_rpu_level
        ),
    );
    add(t, &format!("sequence sent: {}", r.sequence.is_some()));
    if let Some(s) = r.sequence_or(seq) {
        add(t, &format!("sequence {s:?}"));
    }
    match &r.prediction {
        Prediction::Previous(_) => add(t, "prediction from an earlier RPU"),
        Prediction::Sent(f) => {
            add(t, &format!("nlq header {:?}", f.nlq_header));
            add(
                t,
                &format!(
                    "pivots per component {:?}",
                    f.pivots.iter().map(Vec::len).collect::<Vec<_>>()
                ),
            );
        }
    }
    if let Some(dm) = &r.dm {
        add(t, &format!("ycc_to_rgb {:?}", dm.ycc_to_rgb));
        add(t, &format!("ycc_to_rgb_offset {:?}", dm.ycc_to_rgb_offset));
        add(t, &format!("rgb_to_lms {:?}", dm.rgb_to_lms));
        add(t, &format!("signal_color_space {}", dm.signal_color_space));
        let levels: Vec<u8> = dm.ext_blocks.iter().map(|b| b.level).collect();
        add(t, &format!("extension block levels {levels:?}"));
    }
    add(
        t,
        &format!("tail bits {} at phase {}", r.tail.bits.len(), r.tail.phase),
    );
}
