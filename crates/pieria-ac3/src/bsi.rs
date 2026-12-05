//! The sync frame's header: `syncinfo` and `bsi` (ETSI TS 102 366, 4.3.1 and 4.3.2). The fields
//! that size and place the frame come from `pieria_headers::ac3`; this reads on to where the
//! audio blocks start, keeping what decoding uses.

use pieria_core::Error;
use pieria_headers::ac3::Ac3Frame;

use crate::bits::Bits;
use crate::layout::Layout;

/// What decoding a frame needs from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// The frame's size in bytes.
    pub(crate) size: usize,
    pub(crate) sample_rate: u32,
    /// The sample rate code, 0 to 2.
    pub(crate) fscod: u8,
    pub(crate) layout: Layout,
    /// `dialnorm`, and `dialnorm2` for dual mono's second channel.
    pub(crate) dialnorm: [u8; 2],
    /// `compr` and `compr2`, where present.
    pub(crate) compr: [Option<u8>; 2],
}

/// Reads the header of the AC-3 frame `frame` describes, at the start of `r`, leaving `r` at
/// its first audio block.
pub(crate) fn parse(frame: &Ac3Frame, r: &mut Bits<'_>) -> Result<Header, Error> {
    r.skip(16 + 16)?; // syncword, crc1
    let fscod = r.byte(2)?;
    r.skip(6 + 5 + 3 + 3)?; // frmsizecod, bsid, bsmod, acmod
    let acmod = frame.acmod;
    let centre = acmod & 1 != 0 && acmod != 1;
    let surround = acmod & 4 != 0;
    r.skip(2 * (usize::from(centre) + usize::from(surround) + usize::from(acmod == 2)))?;
    r.skip(1)?; // lfeon, as `frame.lfe`
    let mut dialnorm = [0u8; 2];
    let mut compr = [None; 2];
    for (d, c) in dialnorm
        .iter_mut()
        .zip(&mut compr)
        .take(if acmod == 0 { 2 } else { 1 })
    {
        *d = r.byte(5)?;
        if r.flag()? {
            *c = Some(r.byte(8)?);
        }
        if r.flag()? {
            r.skip(8)?; // langcod
        }
        if r.flag()? {
            r.skip(5 + 2)?; // mixlevel, roomtyp
        }
    }
    // copyrightb and origbs; then two 14-bit fields, each behind its flag: time codes, or in
    // annex D's syntax (bsid 6) the extra mixing information, of the same lengths.
    r.skip(2)?;
    for _ in 0..2 {
        if r.flag()? {
            r.skip(14)?;
        }
    }
    if r.flag()? {
        let len = usize::from(r.byte(6)?) + 1;
        r.skip(8 * len)?; // addbsi
    }
    Ok(Header {
        size: frame.size,
        sample_rate: frame.sample_rate,
        fscod,
        layout: Layout {
            acmod,
            lfe: frame.lfe,
        },
        dialnorm,
        compr,
    })
}
