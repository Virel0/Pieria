//! Meeting a bitrate with a QP Pieria picks for each picture, where the driver codes every picture
//! at the QP it is given: H.265, whose slice headers Pieria writes ahead of time
//! (`docs/decisions/gpu-vaapi-encode.md`).
//!
//! Nothing is known of a picture before it is coded, so the pictures before stand for it. A
//! picture's bits are taken to halve with every six steps of QP, as the quantiser's step doubles
//! (ITU-T H.265 8.6.3). What the last pictures of its kind took says how hard they are, and the
//! QP is the one at which a key picture and the inter pictures up to the next spend what the rate
//! brings in over that time, less what is owed. A decoder's buffer that fills at the peak
//! rate is kept from running dry.

use std::collections::VecDeque;

use pieria_gpu::encode::RateControl;

use super::plan::Plan;

/// The finest QP picked: past it a coarser one looks the same.
const FINEST: f64 = 10.0;
const COARSEST: f64 = 51.0;
/// How much finer key pictures are than the ones that refer to them.
const KEY_FINER: f64 = 2.0;
/// The QP changes that double or halve a picture's bits.
const HALVES: f64 = 6.0;
/// The most the QP rises and falls from one inter picture to the next.
const RISE: f64 = 3.0;
const FALL: f64 = 1.0;
/// How much of what an inter picture shows replaces what was known, and the most times as hard as
/// that it counts for: one picture of a new scene says little of the ones after it.
const LEARN: f64 = 0.3;
const SURPRISE: f64 = 2.0;
/// The same from the second picture in a row that is [`HARDER`] times as hard on: the scene is.
const HARDER: f64 = 1.5;
const LEARN_FAST: f64 = 0.6;
const SURPRISE_FAST: f64 = 8.0;
/// How many times the bits of an inter picture a key picture is taken to need until one was seen.
const KEY_BITS: f64 = 6.0;
/// The bits of each sample at which the first pictures are tried at QP [`TRIED`].
const TRIED: f64 = 27.0;
const TRIED_AT: f64 = 0.1;
/// Seconds between key pictures until two were seen.
const INTERVAL: f64 = 4.0;
/// Seconds over which bits owed are paid back at a constant and at a variable rate, and the most
/// owed or saved, in the same seconds: what is further past isn't taken from the pictures to come.
const PAID_CONSTANT: f64 = 1.0;
const PAID_VARIABLE: f64 = 4.0;
/// The share of the decoder's buffer full when its first picture is taken out, and the share of
/// what it holds that a key picture may take by its estimate, and an inter picture past what the
/// peak rate brings in, so that a hard scene empties the buffer over a second and not at once.
const FULL: f64 = 0.5;
const KEY_TAKES: f64 = 0.6;
const INTER_TAKES: f64 = 0.04;
/// How many times its estimate, or that part of it, the first key picture may take without being
/// coded again; and the fewest steps of QP that is worth.
const FAR: f64 = 1.4;
const WORTH: u8 = 2;

/// A picture's place in the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Key,
    Inter,
}

/// A picture in flight.
#[derive(Debug, Clone, Copy)]
struct Sent {
    kind: Kind,
    qp: u8,
    /// The bits it is expected to take.
    bits: f64,
}

/// How hard pictures of a kind are: the bits they would take at QP 0.
#[derive(Debug, Clone, Copy)]
struct Hard {
    bits: f64,
    /// Whether any was seen, or this is a guess.
    seen: bool,
}

/// Picks the QPs of a stream.
#[derive(Debug)]
pub(crate) struct Controller {
    /// The bits the rate and the peak rate bring in while a picture is shown.
    share: f64,
    peak: f64,
    /// The bits a decoder's buffer holds, and how many are in it.
    capacity: f64,
    held: f64,
    /// The bits spent past the rate, and the pictures over which they're paid back.
    owed: f64,
    paid: f64,
    key: Hard,
    inter: Hard,
    /// Inter pictures in a row that were [`HARDER`].
    harder: u32,
    /// Pictures from one key picture to the next, and since the last.
    interval: f64,
    since: f64,
    /// The QP of the last inter picture, before rounding.
    last: Option<f64>,
    sent: VecDeque<Sent>,
}

/// How many times fewer bits a picture takes at `qp` than at QP 0.
fn saved(qp: f64) -> f64 {
    (qp / HALVES).exp2()
}

impl Controller {
    /// One for `plan`, unless its QP is constant.
    pub(crate) fn new(plan: &Plan) -> Option<Self> {
        let (bitrate, paid) = match plan.settings.rate_control {
            RateControl::ConstantQp(_) => return None,
            RateControl::Cbr(bitrate) => (bitrate, PAID_CONSTANT),
            RateControl::Vbr(bitrate) => (bitrate, PAID_VARIABLE),
        };
        let [num, den] = plan.settings.frame_rate.map(f64::from);
        let per_second = num / den;
        let share = bitrate as f64 / per_second;
        // A second at the rate, at a variable one too.
        let capacity = bitrate as f64;
        let [width, height] = plan.coded_extent.map(f64::from);
        // Bits fall slower with QP over a whole film's range than from picture to picture, so
        // the first guess is only near; the first key picture says how near.
        let tried = TRIED - HALVES * (share / (width * height) / TRIED_AT).log2();
        let inter = share * saved(tried.clamp(FINEST, COARSEST));
        Some(Self {
            share,
            peak: plan.max_bitrate as f64 / per_second,
            capacity,
            held: capacity * FULL,
            owed: 0.0,
            paid: (paid * per_second).max(1.0),
            key: Hard {
                bits: inter * KEY_BITS,
                seen: false,
            },
            inter: Hard {
                bits: inter,
                seen: false,
            },
            harder: 0,
            interval: (INTERVAL * per_second).clamp(1.0, f64::from(plan.settings.gop)),
            since: 0.0,
            last: None,
            sent: VecDeque::new(),
        })
    }

    /// The QP of the next picture, a key picture if `key`.
    pub(crate) fn next(&mut self, key: bool) -> u8 {
        let kind = if key { Kind::Key } else { Kind::Inter };
        if key && self.since > 0.0 {
            self.interval = self.since;
        }
        self.since = if key { 1.0 } else { self.since + 1.0 };
        self.pick(kind)
    }

    /// Whether the key picture just sent, which took `bits`, is to be coded again, and at which
    /// QP: where it took far from what the first was taken to need, or more than the decoder's
    /// buffer has. Only while no other picture is in flight.
    pub(crate) fn again(&mut self, bits: u64) -> Option<u8> {
        let sent = *self.sent.back()?;
        let bits = bits as f64;
        let far = !self.key.seen && !(sent.bits / FAR..=sent.bits * FAR).contains(&bits);
        let past = bits > self.held && f64::from(sent.qp) < COARSEST;
        if sent.kind != Kind::Key || !(far || past) {
            return None;
        }
        self.learn(sent, bits);
        self.sent.pop_back();
        let qp = self.pick(Kind::Key);
        if qp.abs_diff(sent.qp) >= WORTH {
            return Some(qp);
        }
        if let Some(back) = self.sent.back_mut() {
            back.qp = sent.qp;
        }
        None
    }

    /// Learns that the oldest picture in flight took `bits`.
    pub(crate) fn took(&mut self, bits: u64) {
        let Some(sent) = self.sent.pop_front() else {
            return;
        };
        let bits = bits as f64;
        self.learn(sent, bits);
        let most = self.paid * self.share;
        self.owed = (self.owed + bits - self.share).clamp(-most, most);
        self.held = (self.held - bits).max(0.0);
        self.held = (self.held + self.peak).min(self.capacity);
    }

    fn learn(&mut self, sent: Sent, bits: f64) {
        let hard = bits.max(1.0) * saved(f64::from(sent.qp));
        match sent.kind {
            Kind::Key => {
                self.key = Hard {
                    bits: hard,
                    seen: true,
                };
                if !self.inter.seen {
                    self.inter.bits = hard / KEY_BITS;
                }
            }
            Kind::Inter if self.inter.seen => {
                self.harder = if hard > self.inter.bits * HARDER {
                    self.harder.saturating_add(1)
                } else {
                    0
                };
                let (learn, surprise) = if self.harder > 1 {
                    (LEARN_FAST, SURPRISE_FAST)
                } else {
                    (LEARN, SURPRISE)
                };
                let hard = hard.min(self.inter.bits * surprise);
                self.inter.bits += (hard - self.inter.bits) * learn;
            }
            Kind::Inter => {
                self.inter = Hard {
                    bits: hard,
                    seen: true,
                };
            }
        }
    }

    /// Picks the QP of a picture of `kind` and counts it as sent.
    fn pick(&mut self, kind: Kind) -> u8 {
        let flying: f64 = self.sent.iter().map(|s| s.bits).sum();
        let count = self.sent.iter().fold(0.0, |n, _| n + 1.0);
        let owed = self.owed + flying - count * self.share;
        let held = (self.held + count * self.peak).min(self.capacity) - flying;
        // What a key picture and the inter pictures up to the next would take at QP 0, and what
        // they may.
        let needed = self.key.bits * saved(KEY_FINER) + (self.interval - 1.0) * self.inter.bits;
        let brought = self.interval * self.share;
        let paid = owed * (self.interval / self.paid).min(1.0);
        let budget = (brought - paid).clamp(brought / 4.0, brought * 2.0);
        let mut qp = HALVES * (needed / budget).max(1.0).log2();
        if kind == Kind::Inter {
            if let Some(last) = self.last {
                qp = qp.clamp(last - FALL, last + RISE);
            }
            self.last = Some(qp.clamp(FINEST, COARSEST));
        }
        let (hard, mut qp, room) = match kind {
            Kind::Key => (self.key.bits, qp - KEY_FINER, held * KEY_TAKES),
            Kind::Inter => {
                let room = self.peak + held.max(0.0) * INTER_TAKES;
                (self.inter.bits, qp, room)
            }
        };
        qp = qp.max(HALVES * (hard / room.max(1.0)).max(1.0).log2());
        let rounded = qp.clamp(FINEST, COARSEST).round();
        // Between 10 and 51.
        let qp = rounded as u8;
        self.sent.push_back(Sent {
            kind,
            qp,
            bits: hard / saved(rounded),
        });
        qp
    }
}

#[cfg(test)]
mod tests;
