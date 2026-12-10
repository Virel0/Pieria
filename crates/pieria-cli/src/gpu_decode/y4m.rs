//! Decoded pictures written as a YUV4MPEG2 stream: a header naming the size and sample format,
//! then each picture after `FRAME`, its Y, Cb and Cr planes one after another, one byte a sample
//! at 8 bits and two (little endian) at 10.

use std::io::{self, Write};

use pieria_core::Limits;
use pieria_gpu::decode::Frame;
use pieria_quality::{Format, Frame as Planes, Layout};

/// A YUV4MPEG2 stream being written: its header goes out with the first picture, whose size
/// and depth every later one must have.
pub(crate) struct Writer {
    layout: Option<(Layout, [u32; 2])>,
    planes: Planes,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self {
            layout: None,
            planes: Planes::default(),
        }
    }

    /// Writes `frame`, NV12 or P010 as the decoder hands it on, as planes.
    pub(crate) fn write(&mut self, out: &mut impl Write, frame: &Frame<'_>) -> io::Result<()> {
        let invalid = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_owned());
        let [width, height] = frame.size;
        let chroma = u64::from(width.div_ceil(2)) * u64::from(height.div_ceil(2));
        let samples = u64::from(width) * u64::from(height) + 2 * chroma;
        let deep = frame.data.len() as u64 == samples * 2;
        let layout = match &self.layout {
            Some((layout, size)) if *size == frame.size => *layout,
            Some(_) => return Err(invalid("a picture size YUV4MPEG2 can't change to")),
            None => {
                let format = if deep { Format::P010 } else { Format::Nv12 };
                let layout = Layout::new(format, width, height, &Limits::default())
                    .map_err(|_| invalid("a picture too large to write"))?;
                let colour = if deep {
                    "C420p10 XYSCSS=420P10"
                } else {
                    "C420mpeg2 XYSCSS=420MPEG2"
                };
                writeln!(out, "YUV4MPEG2 W{width} H{height} Ip A0:0 {colour}")?;
                self.layout = Some((layout, frame.size));
                layout
            }
        };
        self.planes
            .unpack(&layout, frame.data, 0, "a decoded picture")
            .map_err(|_| invalid("a decoded picture of another layout"))?;
        out.write_all(b"FRAME\n")?;
        for plane in &self.planes.planes {
            if layout.format() == Format::P010 {
                let bytes: Vec<u8> = plane.iter().flat_map(|s| s.to_le_bytes()).collect();
                out.write_all(&bytes)?;
            } else {
                let bytes: Vec<u8> = plane.iter().map(|&s| s as u8).collect();
                out.write_all(&bytes)?;
            }
        }
        Ok(())
    }
}
