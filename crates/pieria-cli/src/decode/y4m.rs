//! Where decoded frames go: raw planes, or a YUV4MPEG2 stream whose header describes them.

use std::fs::File;
use std::io::{self, BufWriter, Write};

use pieria_mpeg2::{ChromaFormat, Picture};

use super::{copies, write_failed};
use crate::Failure;

/// The output being written, and the first error writing it met.
pub(crate) struct Output {
    out: BufWriter<File>,
    y4m: bool,
    /// The size and chroma format of the first frame: a YUV4MPEG2 stream can't change them.
    shape: Option<(u32, u32, ChromaFormat)>,
    /// Field periods the frames written so far take.
    fields: u64,
    written: u64,
    error: Option<Failure>,
}

impl Output {
    pub(crate) fn new(out: BufWriter<File>, y4m: bool) -> Self {
        Self {
            out,
            y4m,
            shape: None,
            fields: 0,
            written: 0,
            error: None,
        }
    }

    /// Frames written, repeats included.
    pub(crate) fn written(&self) -> u64 {
        self.written
    }

    /// Fails with the first error the frames met.
    pub(crate) fn check(&mut self) -> Result<(), Failure> {
        self.error.take().map_or(Ok(()), Err)
    }

    /// Writes what is left and checks it all went out.
    pub(crate) fn finish(&mut self) -> Result<(), Failure> {
        self.check()?;
        self.out.flush().map_err(|e| write_failed(&e))
    }

    /// Writes frame `p` as many times as its display takes; after an error, nothing.
    pub(crate) fn frame(&mut self, p: &Picture<'_>) {
        if self.error.is_some() {
            return;
        }
        if let Err(f) = self.write(p) {
            self.error = Some(f);
        }
    }

    fn write(&mut self, p: &Picture<'_>) -> Result<(), Failure> {
        let s = p.sequence;
        let shape = (s.width, s.height, s.chroma);
        match self.shape {
            None => {
                self.shape = Some(shape);
                if self.y4m {
                    let header = header(p);
                    self.out
                        .write_all(header.as_bytes())
                        .map_err(|e| write_failed(&e))?;
                }
            }
            Some(first) if first != shape && self.y4m => {
                return Err(Failure::new(
                    4,
                    "a picture size or format YUV4MPEG2 can't change to",
                ));
            }
            Some(_) => {}
        }
        let (count, fields) = copies(p, self.fields);
        self.fields += fields;
        for _ in 0..count {
            self.planes(p).map_err(|e| write_failed(&e))?;
            self.written += 1;
        }
        Ok(())
    }

    fn planes(&mut self, p: &Picture<'_>) -> io::Result<()> {
        if self.y4m {
            self.out.write_all(b"FRAME\n")?;
        }
        for plane in 0..3 {
            for line in p.lines(plane) {
                self.out.write_all(line)?;
            }
        }
        Ok(())
    }
}

/// The YUV4MPEG2 header for frames like `p`.
fn header(p: &Picture<'_>) -> String {
    let s = p.sequence;
    let (num, den) = s.frame_rate().unwrap_or((25, 1));
    let field_order = if s.progressive {
        'p'
    } else if p.top_field_first {
        't'
    } else {
        'b'
    };
    let (sar_num, sar_den) = s.sample_aspect_ratio().unwrap_or((0, 0));
    let chroma = match s.chroma {
        ChromaFormat::Yuv420 => "C420mpeg2 XYSCSS=420MPEG2",
        ChromaFormat::Yuv422 => "C422 XYSCSS=422",
    };
    let mut h = format!(
        "YUV4MPEG2 W{} H{} F{num}:{den} I{field_order} A{sar_num}:{sar_den} {chroma} XCOLORRANGE=LIMITED",
        s.width, s.height
    );
    if let Some(c) = s.colour {
        h.push_str(&format!(
            " XCOLORPRIMARIES={} XCOLORTRC={} XCOLORMATRIX={}",
            c.primaries, c.transfer, c.matrix
        ));
    }
    h.push('\n');
    h
}
