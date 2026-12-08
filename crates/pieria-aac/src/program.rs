//! Program configurations: the element that lists a stream's channels when its channel
//! configuration is 0, in its AudioSpecificConfig or in a frame. Its layout and what ffmpeg makes
//! of it were observed with crafted streams (`docs/observations/aac-program-config.md`): the
//! channels in the order the program lists them, and the speaker ffmpeg gives each, for the
//! programs whose speakers ffmpeg lays out by their positions. ffmpeg gives the others its
//! default layout for the channel count, an unknown order, or drops channels, so they are
//! refused (`docs/decisions/aac-program-config.md`).

use pieria_core::Error;

use crate::bits::Bits;
use crate::decoder::{skip_data, skip_fill};

/// The kinds of element a frame's channels come in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Element {
    /// A single channel (SCE).
    Single,
    /// A channel pair (CPE).
    Pair,
    /// A low-frequency channel (LFE).
    Low,
}

impl Element {
    /// How many channels the element carries.
    pub(crate) fn channels(self) -> usize {
        if self == Element::Pair { 2 } else { 1 }
    }
}

/// The speaker of a channel, as ffmpeg names it for a program configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    /// Front centre.
    FrontCentre,
    /// Front left.
    FrontLeft,
    /// Front right.
    FrontRight,
    /// Front left of centre: the inner front pair when there are two.
    FrontLeftCentre,
    /// Front right of centre.
    FrontRightCentre,
    /// Side left.
    SideLeft,
    /// Side right.
    SideRight,
    /// Back left.
    BackLeft,
    /// Back right.
    BackRight,
    /// Back centre.
    BackCentre,
    /// The first low-frequency channel.
    LowFrequency,
    /// The second low-frequency channel.
    LowFrequency2,
}

/// The most elements a program ffmpeg lays out by position can list: a centre and two pairs of
/// singles in front, a pair of singles at the side, two pairs of singles and a centre at the
/// back, and two low-frequency channels.
const MOST: usize = 14;

/// A program configuration: its channel elements in the order it lists them (front, side,
/// back, low-frequency), each with its tag, and the speaker of each of their channels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub(crate) elements: Vec<(Element, u8)>,
    speakers: Vec<Speaker>,
    /// The tags of its coupling channel elements, which frames must carry and which give no
    /// channels of their own (`docs/observations/aac-coupling.md`).
    pub(crate) coupling: Vec<u8>,
}

impl Program {
    /// The program's channels.
    pub fn channels(&self) -> usize {
        self.speakers.len()
    }

    /// Each channel's speaker, in the order the decoder gives the channels.
    pub fn speakers(&self) -> &[Speaker] {
        &self.speakers
    }

    /// Reads the program configuration of an AudioSpecificConfig whose channel configuration
    /// is 0: None for another configuration or object type. It follows the config's first 16
    /// bits, or 25 in HE-AAC's explicit forms (object types 5 and 29), as
    /// `docs/observations/aac-setup-data.md` observed.
    pub fn from_audio_specific_config(config: &[u8]) -> Result<Option<Self>, Error> {
        let mut bits = Bits::new(config);
        let object_type = bits.read(5)?;
        bits.skip(4)?;
        if bits.read(4)? != 0 {
            return Ok(None);
        }
        if matches!(object_type, 5 | 29) {
            bits.skip(4)?;
            if bits.read(5)? != 2 {
                return Ok(None);
            }
        } else if !matches!(object_type, 2 | 3) {
            // AAC LC's, and AAC SSR's, read alike (`docs/observations/aac-latm.md`).
            return Ok(None);
        }
        bits.skip(3)?;
        Self::read(&mut bits).map(Some)
    }

    /// The program configuration a raw frame gives before its channels, if it gives one: as
    /// ffmpeg's ADTS writer puts it in a stream's first frame. Data elements and fill elements
    /// without SBR data before it are stepped over, as the decoder steps over them.
    pub fn from_frame(frame: &[u8]) -> Option<Result<Self, Error>> {
        let mut bits = Bits::new(frame);
        loop {
            match bits.read(3).ok()? {
                4 => {
                    bits.skip(4).ok()?;
                    skip_data(&mut bits).ok()?;
                }
                6 => {
                    if !skip_fill(&mut bits).ok()? {
                        return None;
                    }
                }
                5 => return Some(Self::read(&mut bits)),
                _ => return None,
            }
        }
    }

    /// Reads a program configuration after its element type, aligning to bytes counted from the
    /// reader's start. Its profile and rate fields are read past, as ffmpeg decodes whatever
    /// they say.
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let ([front, side, back, lows], mut coupling) = Self::read_elements(bits)?;
        let mut program = Self::lay_out(&front, &side, &back, lows)?;
        // A tag listed twice is one element, as ffmpeg takes it.
        let mut seen = 0u16;
        coupling.retain(|&t| {
            let new = seen >> t & 1 == 0;
            seen |= 1 << t;
            new
        });
        program.coupling = coupling;
        Ok(program)
    }

    /// Reads a program configuration past, after its element type, without laying it out: as
    /// a frame's later programs are read.
    pub(crate) fn skip(bits: &mut Bits<'_>) -> Result<(), Error> {
        Self::read_elements(bits).map(drop)
    }

    /// A program configuration's front, side, back and low-frequency elements, and its coupling
    /// channels' tags, read to its end. A coupling channel's switching bit is read past: the
    /// element's own bit decides, as ffmpeg decodes it.
    #[allow(clippy::type_complexity)]
    fn read_elements(bits: &mut Bits<'_>) -> Result<([Vec<(Element, u8)>; 4], Vec<u8>), Error> {
        bits.skip(4 + 2 + 4)?; // tag, profile, rate
        let counts = [bits.read(4)?, bits.read(4)?, bits.read(4)?];
        let low = bits.read(2)?;
        let associated = bits.read(3)?;
        let coupling = bits.read(4)?;
        for width in [4, 4, 3] {
            if bits.bit()? {
                bits.skip(width)?; // mono, stereo and matrix mixdowns
            }
        }
        let mut groups: [Vec<(Element, u8)>; 4] = Default::default();
        for (group, count) in groups.iter_mut().zip(counts) {
            for _ in 0..count {
                let element = if bits.bit()? {
                    Element::Pair
                } else {
                    Element::Single
                };
                group.push((element, bits.read(4)? as u8));
            }
        }
        let [_, _, _, lows] = &mut groups;
        for _ in 0..low {
            lows.push((Element::Low, bits.read(4)? as u8));
        }
        bits.skip(4 * associated as usize)?;
        let mut tags = Vec::with_capacity(coupling as usize);
        for _ in 0..coupling {
            bits.skip(1)?;
            tags.push(bits.read(4)? as u8);
        }
        bits.align()?;
        let comment = bits.read(8)? as usize;
        bits.skip(8 * comment)?;
        Ok((groups, tags))
    }

    /// The speakers ffmpeg gives a program's channels (`docs/observations/aac-program-config.md`),
    /// front, side, back and low-frequency in turn ([`front`], [`side`], [`back`], [`low`]).
    /// Anything else, and an element named twice, is refused. A program without channels is
    /// invalid: ffmpeg decodes nothing by one in a config, and makes a frame with one an error.
    fn lay_out(
        front: &[(Element, u8)],
        side: &[(Element, u8)],
        back: &[(Element, u8)],
        lows: Vec<(Element, u8)>,
    ) -> Result<Self, Error> {
        if front.is_empty() && side.is_empty() && back.is_empty() && lows.is_empty() {
            return Err(Error::Invalid {
                at: 0,
                what: "an AAC program configuration without channels",
            });
        }
        let refused = Error::Unsupported {
            at: 0,
            what: "an AAC program configuration whose channels ffmpeg doesn't lay out by position",
        };
        let speakers = [
            self::front(front),
            self::side(side),
            self::back(back, side.is_empty()),
            low(lows.len()),
        ]
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(refused.clone())?
        .concat();
        let elements: Vec<(Element, u8)> = [front, side, back, &lows].concat();
        let named_twice = elements
            .iter()
            .enumerate()
            .any(|(i, e)| elements.get(..i).is_some_and(|before| before.contains(e)));
        if named_twice || elements.len() > MOST {
            return Err(refused);
        }
        Ok(Self {
            elements,
            speakers,
            coupling: Vec::new(),
        })
    }
}

/// The front's speakers: an odd count's first channel, which must be a single, is the centre;
/// the rest split into pairs (a channel pair, or two singles in a row), one pair the left and
/// right, two the inner pair then the outer.
fn front(group: &[(Element, u8)]) -> Option<Vec<Speaker>> {
    use Speaker::*;
    let (centre, rest) = odd_single(group, true)?;
    let mut out = if centre {
        vec![FrontCentre]
    } else {
        Vec::new()
    };
    match pairs(rest)? {
        0 => {}
        1 => out.extend([FrontLeft, FrontRight]),
        2 => out.extend([FrontLeftCentre, FrontRightCentre, FrontLeft, FrontRight]),
        _ => return None,
    }
    Some(out)
}

/// The side's speakers: at most one pair, the side left and right.
fn side(group: &[(Element, u8)]) -> Option<Vec<Speaker>> {
    match pairs(group)? {
        0 => Some(Vec::new()),
        1 => Some(vec![Speaker::SideLeft, Speaker::SideRight]),
        _ => None,
    }
}

/// The back's speakers: an odd count's last channel, which must be a single, is the back
/// centre, after the pairs; one pair is the back left and right, and two are the side pair then
/// the back pair, where the side has none.
fn back(group: &[(Element, u8)], side_empty: bool) -> Option<Vec<Speaker>> {
    use Speaker::*;
    let (centre, rest) = odd_single(group, false)?;
    let mut out = match pairs(rest)? {
        0 => Vec::new(),
        1 => vec![BackLeft, BackRight],
        2 if side_empty => vec![SideLeft, SideRight, BackLeft, BackRight],
        _ => return None,
    };
    if centre {
        out.push(BackCentre);
    }
    Some(out)
}

/// The speakers of `count` low-frequency channels: at most two.
fn low(count: usize) -> Option<Vec<Speaker>> {
    use Speaker::*;
    [LowFrequency, LowFrequency2]
        .get(..count)
        .map(<[Speaker]>::to_vec)
}

/// For a group with an odd channel count, whether its centre single comes first (`first`) or
/// last, and the elements left; None when that element isn't a single.
fn odd_single(group: &[(Element, u8)], first: bool) -> Option<(bool, &[(Element, u8)])> {
    let count: usize = group.iter().map(|(e, _)| e.channels()).sum();
    if count.is_multiple_of(2) {
        return Some((false, group));
    }
    let (single, rest) = if first {
        group.split_first()?
    } else {
        group.split_last()?
    };
    (single.0 == Element::Single).then_some((true, rest))
}

/// How many pairs a group's elements make, each a channel pair or two singles in a row; None if
/// they don't split so.
fn pairs(group: &[(Element, u8)]) -> Option<usize> {
    let mut rest = group;
    let mut count = 0;
    while let Some((first, after)) = rest.split_first() {
        rest = match first.0 {
            Element::Pair => after,
            _ => match after.split_first() {
                Some(((Element::Single, _), after)) => after,
                _ => return None,
            },
        };
        count += 1;
    }
    Some(count)
}

#[cfg(test)]
mod tests;
