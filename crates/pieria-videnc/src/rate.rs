//! Which quantiser each picture gets: a constant one, or what keeps a stream near a bit rate and
//! within a decoder's buffer (ITU-T H.264, annex C).
//!
//! A picture's bits are modelled as its look ahead's cost, times a factor learnt for each
//! role from the pictures before, falling with the quantiser as [`model::FALLS`] has it. That
//! starts from the power law in Kamaci, Altunbasak and Mersereau, "Frame bit allocation for the
//! H.264/AVC video coder via Cauchy-density-based entropy and distortion models" (IEEE
//! Transactions on Circuits and Systems for Video Technology, 2005), a straight line for the
//! logarithm as the quantiser's step doubles every six, with other slopes where coarse quantisers
//! leave little.
//!
//! Only the sizes of pictures [`LAG`] or more before are looked at, those in between being taken
//! at their modelled sizes, whatever is known of them by then: so the stream doesn't depend on
//! how many threads code it. For the same reason the numbers are made with nothing but
//! additions, multiplications and divisions, which every machine rounds alike.

mod ahead;
mod model;
mod picture;
mod scenes;
mod stream;

use std::collections::VecDeque;

use model::{FACTORS, OFFSETS, of, place, power, times};
use scenes::Scenes;
use stream::Stream;

pub use picture::{MAX_QP, Role, Size};

/// How many pictures before one the last size is that its quantiser depends on. It is no fewer
/// than are ever in work at once, so that no thread waits for a size; but the first ones of
/// something new, which nothing is known of yet, go by the pictures [`SOON`] before.
pub const LAG: usize = 8;
const SOON: usize = 4;

/// How much a picture's factor counts for less in the next one's of its role, and what the ones
/// to begin with count for, in pictures.
const KEPT: f64 = 0.7;
const BEGIN: f64 = 0.4;

/// The seconds the rate is to come right in, the pictures seen going on for as long.
const AHEAD: f64 = 6.0;

/// How many times what is in the buffer past [`FULL`], as far as less than the rate was spent, goes
/// on top over [`AHEAD`]: what comes in while it is full is lost.
const LOST: f64 = 4.0;

/// The seconds over which a picture before still counts half for what the next ones may cost.
const MEMORY: f64 = 3.0;

/// The most the bits spent past what the rate allows count for, in seconds of it: what was past
/// saving isn't taken from all the pictures after it.
const OWED: f64 = 1.5;

/// How many times what its look left at the coarsest quantiser a picture is taken to take there
/// while nothing is learnt of its scene: the middle of what P and key pictures took on the
/// benchmark's clips and on made ones. And how many times what the model says once something is,
/// to be sure.
const COARSEST: f64 = 12.0;
const UNSURE: f64 = 2.0;

/// The share of the buffer full when the first picture is taken out, what the pictures seen are to
/// leave in it, and what is to be in it all along, by the model.
const FULL: f64 = 0.9;
const LEFT: f64 = 0.4;
const LEAST: f64 = 0.2;

/// The share of the buffer no picture may take whatever the model says.
const SPARE: f64 = 0.15;

/// How many times its modelled bits a picture may take, and with them how many times those that
/// come in while it is shown: what holds the pictures whose sizes aren't known yet when the
/// model is far out.
const OVER: f64 = 5.0;
const BESIDE: f64 = 1.0;

/// How much of what pictures took more than their estimates counts on in each that follows, and the
/// most times an estimate that is.
const SHORT: f64 = 0.9;
const MOST_SHORT: f64 = 2.0;

/// The finest quantiser: past it a coarser one looks the same.
const FINEST: f64 = 10.0;

/// The most the quantiser changes from a picture to the next, unless the buffer runs low, and
/// the most while something new is on for less than [`LAG`] pictures and [`SOON`].
const CHANGE: f64 = 1.5;
const CHANGE_SOON: f64 = 4.0;

/// What a caller asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    /// Every picture's quantiser follows from this one, P pictures' own, 0, the finest, to 51: key
    /// pictures' is 4 finer, and B pictures' 3 or 5 coarser. Nothing is promised of the bits.
    /// Pictures are held to the stream's level by a coarser one if need be, but one more than twice
    /// as wide as high, easy on one side alone, may pass it, by a fifth at most as measured.
    Quantiser(u8),
    /// A bit rate.
    Bits {
        /// Bits a second to come to on average.
        target: u64,
        /// The rate a decoder's buffer fills at, no less than `target`.
        most: u64,
        /// The bits it holds. Pictures are held to sizes at which a decoder that waits until it
        /// is nine tenths full has each in time: where even the coarsest quantiser spends more
        /// than the rate has, blocks go without what mends the least.
        ///
        /// That is measured, not proven. Of thousands of random clips of 128 × 96 samples and
        /// more, at rates with two dozen bits or more for each macroblock, key pictures at least
        /// two seconds apart and room in the buffer for three pictures of the mean size, all came
        /// in time. Short of any of these some may come late: in smaller pictures, of which a
        /// single macroblock is a large part, even at 256 bits for each, and in streams of key
        /// pictures alone at any rate.
        buffer: u64,
    },
}

/// A picture as the model takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Load {
    /// What it is in its stream.
    pub role: Role,
    /// Its look's cost: intra for a key picture, else inter.
    pub cost: f64,
    /// The same as far as it is left at the coarsest quantiser.
    pub coarse: f64,
    /// Whether it shows something new, so that the pictures before say nothing of what follows.
    pub new: bool,
    /// How many steps coarser it is to be than its role is.
    pub shift: f64,
}

impl Load {
    /// How many steps coarser it is than a P picture is.
    fn offset(&self) -> f64 {
        of(&OFFSETS, self.role) + self.shift
    }
}

/// A picture's quantiser, and what the row coding it is held to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantiser {
    /// The quantiser.
    pub qp: u8,
    /// The bits the picture may take at most, whatever the model says.
    pub most: u64,
    /// What the model says it takes, 0 at a constant quantiser.
    pub expected: u64,
}

/// What the model has learnt of a role: weighted sums of bits, and of costs at the quantisers
/// they were coded at.
#[derive(Debug, Clone, Copy)]
struct Learnt {
    bits: f64,
    cost: f64,
}

/// A picture given its quantiser whose size isn't known yet.
#[derive(Debug, Clone, Copy)]
struct Flying {
    load: Load,
    qp: f64,
    /// The bits it was allowed.
    most: f64,
    /// Its modelled bits as of when a picture that shows something new came after it.
    past: Option<f64>,
}

/// The state of the rate control.
#[derive(Debug)]
pub struct Control {
    rate: Rate,
    /// Seconds a picture is shown.
    time: f64,
    learnt: [Option<Learnt>; 4],
    flying: VecDeque<Flying>,
    /// Bits in the buffer once the last picture whose size is known is out of it.
    held: f64,
    /// Bits spent up to it past what the rate allows.
    debt: f64,
    /// Weighted sums by role of the bits pictures would have taken with P pictures' quantiser at
    /// 30, and of their costs; and of the weights of the key ones and of the others.
    usual: [[f64; 2]; 4],
    keys: f64,
    weights: f64,
    /// How many times its estimate a picture lately took, 1 or more.
    short: f64,
    /// How many times the bits the model starts from a codec's pictures take.
    codec: f64,
    /// Pictures given a quantiser since something new came.
    since: usize,
    scenes: Scenes,
    stream: Option<Stream>,
    /// The quantiser P pictures have now, if any picture has been given one.
    base: Option<f64>,
}

impl Control {
    /// Control to `rate` of pictures shown `time` seconds each.
    pub fn new(rate: Rate, time: f64) -> Self {
        let held = match rate {
            Rate::Quantiser(_) => 0.0,
            Rate::Bits { buffer, .. } => FULL * buffer as f64,
        };
        Self {
            rate,
            time,
            learnt: [None; 4],
            flying: VecDeque::new(),
            held,
            debt: 0.0,
            usual: [[0.0; 2]; 4],
            keys: 0.0,
            weights: 0.0,
            short: 1.0,
            codec: 1.0,
            since: 0,
            scenes: Scenes::default(),
            stream: None,
            base: None,
        }
    }

    /// The same for a codec whose pictures take `times` the bits of H.264's at the same cost
    /// and quantiser, before the model has learnt what they take.
    pub fn of_codec(self, times: f64) -> Self {
        Self {
            codec: times,
            ..self
        }
    }

    /// The same for pictures of `blocks` macroblocks, which are taken to be a film's.
    pub fn of_film(self, blocks: usize) -> Self {
        Self {
            stream: Some(Stream::new(blocks, self.time)),
            ..self
        }
    }

    /// About the mean square of what the P pictures coded now lose: a twelfth of the square of the
    /// quantiser's step, which is 0.625 at 0 and doubles every six.
    pub fn distortion(&self) -> f32 {
        let qp = match self.rate {
            Rate::Quantiser(qp) => f64::from(qp),
            // Before the first picture there is no better to go by.
            Rate::Bits { .. } => self.base.unwrap_or(26.0),
        };
        (0.625 * 0.625 / 12.0 * power(qp / 3.0)) as f32
    }

    /// How many sizes may be missing when the next picture is given its quantiser.
    pub fn lag(&self) -> usize {
        let soon = (SOON..LAG + SOON).contains(&self.since);
        if soon && matches!(self.rate, Rate::Bits { .. }) {
            SOON - 1
        } else {
            LAG - 1
        }
    }

    /// Takes the size of the oldest picture not known yet.
    pub fn done(&mut self, size: Size) {
        let Some(Flying { load, qp, past, .. }) = self.flying.pop_front() else {
            return;
        };
        let Rate::Bits {
            target,
            most,
            buffer,
        } = self.rate
        else {
            return;
        };
        let bits = size.bits as f64;
        let short = bits / size.estimate.max(1) as f64;
        self.short = short.clamp(1.0 + SHORT * (self.short - 1.0), MOST_SHORT);
        if let Some(stream) = &mut self.stream {
            stream.learn(load.role, qp, bits, self.time);
        }
        if past.is_none() {
            self.learn(&load, qp, bits);
        }
        // What came in while it was shown, less it. A picture too many bits long leaves none: a
        // decoder waits for the rest of it, and goes on from there.
        let filled = (self.held - bits).max(0.0) + most as f64 * self.time;
        self.held = filled.min(buffer as f64);
        let debt = self.debt + bits - target as f64 * self.time;
        self.debt = debt.max(-(buffer as f64)).min(OWED * target as f64);
    }

    /// Goes by a picture `load` having taken `bits` at the quantiser `qp`.
    fn learn(&mut self, load: &Load, qp: f64, bits: f64) {
        let cost = load.cost * times(load.role, qp);
        if let Some(learnt) = self.learnt.get_mut(place(load.role)) {
            let before = learnt.unwrap_or(Learnt {
                bits: BEGIN * cost * of(&FACTORS, load.role) * self.codec,
                cost: BEGIN * cost,
            });
            *learnt = Some(Learnt {
                bits: KEPT * before.bits + bits,
                cost: KEPT * before.cost + cost,
            });
        }
        let kept = power(-self.time / MEMORY);
        self.usual = self.usual.map(|sums| sums.map(|sum| kept * sum));
        self.keys *= kept;
        self.weights *= kept;
        match load.role {
            Role::Key => self.keys += 1.0,
            _ => self.weights += 1.0,
        }
        if let Some([sum, costs]) = self.usual.get_mut(place(load.role)) {
            let middle = 30.0 + load.offset();
            *sum += bits * times(load.role, middle) / times(load.role, qp);
            *costs += load.cost * times(load.role, middle) / times(load.role, middle - load.shift);
        }
    }

    /// The bits the model gives a picture at the quantiser `qp`, or at the coarsest past it.
    fn bits(&self, load: &Load, qp: f64) -> f64 {
        let factor = match self.learnt.get(place(load.role)).copied().flatten() {
            Some(learnt) if learnt.cost > 0.0 => learnt.bits / learnt.cost,
            _ => self.unlearnt(load.role),
        };
        factor * load.cost * times(load.role, qp.min(f64::from(MAX_QP)))
    }

    /// The factor of a role no picture has had: P pictures' in proportion, if they are known.
    fn unlearnt(&self, role: Role) -> f64 {
        let own = of(&FACTORS, role) * self.codec;
        let [_, p, ..] = &self.learnt;
        match p {
            Some(p) if p.cost > 0.0 && role != Role::Key => {
                own * p.bits / (p.cost * of(&FACTORS, Role::P) * self.codec)
            }
            _ => own,
        }
    }

    /// The quantiser of the next picture coded, `load`, the ones `after` it being what is known
    /// to follow.
    pub fn next(&mut self, load: Load, after: &[Load]) -> Quantiser {
        let (target, most, buffer) = match self.rate {
            Rate::Quantiser(qp) => {
                let qp = (f64::from(qp) + of(&OFFSETS, load.role)).clamp(0.0, f64::from(MAX_QP));
                return Quantiser {
                    qp: qp as u8,
                    most: u64::MAX,
                    expected: 0,
                };
            }
            Rate::Bits {
                target,
                most,
                buffer,
            } => (target as f64, most as f64, buffer as f64),
        };
        let guess = |f: &Flying| f.past.unwrap_or_else(|| self.bits(&f.load, f.qp));
        let guesses: Vec<f64> = self.flying.iter().map(guess).collect();
        let flying: f64 = guesses.iter().sum();
        let gone = self.flying.len() as f64 * self.time;
        let debt = self.debt + flying - target * gone;
        // As the model has it, and if each takes all it may.
        let (mut held, mut worst) = (self.held, self.held);
        for (guess, f) in guesses.iter().zip(&self.flying) {
            held = ((held - guess).max(0.0) + most * self.time).min(buffer);
            worst = ((worst - f.most).max(0.0) + most * self.time).min(buffer);
        }
        if load.new {
            (self.learnt, self.since) = ([None; 4], 0);
            (self.usual, self.keys, self.weights) = ([[0.0; 2]; 4], 0.0, 0.0);
            let guesses = self.flying.iter_mut().zip(guesses);
            guesses.for_each(|(f, guess)| f.past = Some(guess));
        }
        let full = (held - FULL * buffer).min(-debt).max(0.0);
        let mut base = self.wanted(&load, after, target * AHEAD - debt + LOST * full);
        base = self.scenes.towards(base, load.new, self.time);
        let owed = (OWED * target - debt).max(0.0);
        base = base.max(self.sustained(&load, after, owed, target * self.time));
        if let Some(before) = self.base.filter(|_| load.role != Role::Key) {
            let soon = self.since < LAG + SOON;
            let change = if soon { CHANGE_SOON } else { CHANGE };
            base = base.clamp(before - change, before + change);
        }
        base = base.clamp(FINEST, f64::from(MAX_QP));
        let need = self.need(&load, after, most * self.time);
        if held - LEFT * buffer < need.0 {
            base = f64::from(MAX_QP);
        }
        while base < f64::from(MAX_QP) && !self.lasts(&load, after, base, [held, most, buffer]) {
            base += 0.5;
        }
        self.base = Some(base);
        self.since += 1;
        // At the coarsest quantiser all are held to their bits, and a coarser key picture would
        // only leave more for the next ones to mend.
        let offset = if base < f64::from(MAX_QP) {
            load.offset()
        } else {
            of(&OFFSETS, load.role)
        };
        let qp = (base + offset + 0.5).clamp(0.0, f64::from(MAX_QP)) as u8;
        let own = self.bits(&load, f64::from(qp));
        // With no room if all goes wrong, it is held near the model. A key picture may have more of
        // what is left, as others are predicted from it and the next one is far.
        let part = if load.role == Role::Key { 2.0 } else { 5.0 };
        let tight = (1.5 * own).min(held / part).max(0.0);
        let spare = (worst - SPARE * buffer - need.1).max(tight);
        let allowed = (OVER * own + BESIDE * most * self.time).min(spare);
        self.flying.push_back(Flying {
            load,
            qp: f64::from(qp),
            most: allowed,
            past: None,
        });
        Quantiser {
            qp,
            most: (allowed / self.short) as u64,
            expected: own as u64,
        }
    }

    /// What pictures at the coarsest quantiser may take from the buffer while `each` bits come in
    /// for one: this one, the known ones and as many more like them as there are in [`AHEAD`]
    /// seconds; and the most the known ones after this may have taken at any time.
    fn need(&self, load: &Load, after: &[Load], each: f64) -> (f64, f64) {
        let learnt = self.learnt.iter().any(Option::is_some);
        let bits = |load: &Load| match learnt {
            true => UNSURE * self.bits(load, f64::from(MAX_QP)),
            false => COARSEST * load.coarse,
        };
        let (mut sum, mut most) = (0.0, 0.0);
        for load in after {
            sum += bits(load) - each;
            most = f64::max(most, sum);
        }
        let known = 1.0 + after.len() as f64;
        let all = sum + bits(load) - each;
        (all * (AHEAD / self.time / known).max(1.0), most)
    }

    /// The bits a picture before takes on average with P pictures' quantiser at `base`: the less of
    /// what those they took say, which is too much for ones coded far from it, and what their
    /// costs do, which is where the bits a cost stands for have changed since. One key
    /// picture alone counts as if they came every [`AHEAD`].
    fn usually(&self, base: f64) -> f64 {
        let alone = if self.keys > 1.0 {
            1.0
        } else {
            AHEAD / self.time
        };
        let roles = [
            (Role::Key, self.weights.max(alone)),
            (Role::P, self.weights.max(1.0)),
            (Role::B { reference: true }, self.weights.max(1.0)),
            (Role::B { reference: false }, self.weights.max(1.0)),
        ];
        let sums = self.usual.iter().zip(roles);
        let bits = sums.map(|([sum, costs], (role, count))| {
            let offset = of(&OFFSETS, role);
            let load = Load {
                role,
                cost: costs / count,
                coarse: 0.0,
                new: false,
                shift: 0.0,
            };
            let then = sum / count * times(role, base + offset) / times(role, 30.0 + offset);
            then.min(self.bits(&load, base + offset))
        });
        bits.sum()
    }

    /// Whether the buffer, holding `held`, lasts through these pictures at the quantiser `base`:
    /// it ends with [`LEFT`] or no less than it has, and [`LEAST`] or half of what it has stays
    /// in it all along.
    fn lasts(&self, load: &Load, after: &[Load], base: f64, buffer: [f64; 3]) -> bool {
        let [before, most, size] = buffer;
        let least = f64::min(LEAST * size, before / 2.0);
        let mut held = before;
        let all = std::iter::once(load).chain(after).all(|load| {
            let left = held - self.bits(load, base + load.offset());
            held = (left + most * self.time).min(size);
            left >= least
        });
        all && held >= f64::min(LEFT * size, before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powers_and_falls_are_near_enough() {
        for x in [-40.0, -7.3, -1.0, -0.2, 0.0, 0.5, 1.0, 9.9] {
            let exact = 2f64.powf(x);
            assert!((power(x) - exact).abs() < 1e-5 * exact, "{x}");
        }
        // The slowest rate of pictures there is asks for the first of these.
        assert_eq!(power(-1.5e9), 2f64.powi(-1000));
        assert_eq!(power(1.5e9), 2f64.powi(1000));
        assert_eq!(times(Role::P, 30.0), 1.0);
        for role in [Role::Key, Role::P, Role::B { reference: false }] {
            let all: Vec<f64> = (0..=51).map(|qp| times(role, f64::from(qp))).collect();
            assert!(all.windows(2).all(|w| w[0] > w[1]));
        }
        assert!((times(Role::P, 42.0) - 2f64.powf(-2.9)).abs() < 1e-5);
    }

    /// The quantisers and bits a control to `rate` gives at 25 pictures a second when a picture
    /// of `load(n)` takes `scale(n)` times what the model begins with.
    fn run(
        rate: Rate,
        count: usize,
        load: impl Fn(usize) -> Load,
        scale: impl Fn(usize) -> f64,
    ) -> Vec<(u8, f64)> {
        drive(&mut Control::new(rate, 0.04), count, load, scale)
    }

    /// The same of a control as it is.
    fn drive(
        control: &mut Control,
        count: usize,
        load: impl Fn(usize) -> Load,
        scale: impl Fn(usize) -> f64,
    ) -> Vec<(u8, f64)> {
        let mut waiting = VecDeque::new();
        let mut out = Vec::new();
        for n in 0..count {
            while waiting.len() > control.lag() {
                let bits = waiting.pop_front().unwrap();
                control.done(Size {
                    bits,
                    estimate: bits,
                });
            }
            let load = load(n);
            let quantiser = control.next(load, &[]);
            let qp = f64::from(quantiser.qp);
            let bits = scale(n) * load.cost * of(&FACTORS, load.role) * times(load.role, qp);
            let bits = bits.min(quantiser.most as f64);
            waiting.push_back(bits as u64);
            out.push((quantiser.qp, bits));
        }
        out
    }

    pub(super) const RATE: Rate = Rate::Bits {
        target: 1_000_000,
        most: 1_000_000,
        buffer: 2_000_000,
    };

    pub(super) fn p(n: usize) -> Load {
        let role = if n == 0 { Role::Key } else { Role::P };
        Load {
            role,
            cost: 13_000.0,
            coarse: 0.0,
            new: false,
            shift: 0.0,
        }
    }

    #[test]
    fn the_rate_is_met_when_pictures_cost_other_than_modelled() {
        for scale in [0.3, 1.0, 5.0] {
            let all = run(RATE, 500, p, |_| scale);
            let bits: f64 = all[250..].iter().map(|(_, bits)| bits).sum();
            assert!((bits / 10_000_000.0 - 1.0).abs() < 0.1, "{scale}: {bits}");
            let settled: Vec<u8> = all[250..].iter().map(|&(qp, _)| qp).collect();
            let spread = settled.iter().max().unwrap() - settled.iter().min().unwrap();
            assert!(spread <= 2, "{scale}: {settled:?}");
        }
    }

    #[test]
    fn a_hard_scene_has_what_the_stream_can_spare_and_no_more() {
        // The stream is taken to be so easy that the scene might have all of it.
        let easy = |rate| Control::new(rate, 0.04).of_film(1);
        let first = |all: &[(u8, f64)]| all[..100].iter().map(|(_, bits)| bits).sum::<f64>();
        let alone = run(RATE, 500, p, |_| 1.0);
        let film = drive(&mut easy(RATE), 500, p, |_| 1.0);
        let more = first(&film) / first(&alone);
        assert!((1.05..1.3).contains(&more), "{more}");
        // Where the buffer fills faster, no more is owed than is paid back.
        let rate = Rate::Bits {
            target: 1_000_000,
            most: 4_000_000,
            buffer: 2_000_000,
        };
        let film = drive(&mut easy(rate), 500, p, |_| 1.0);
        let bits: f64 = film.iter().map(|(_, bits)| bits).sum();
        assert!((21e6..21.7e6).contains(&bits), "{bits}");
    }

    #[test]
    fn a_hard_scene_after_easy_ones_owes_no_more_either() {
        // Coded about as finely as they were, it would take twice the rate, which the buffer has.
        let rate = Rate::Bits {
            target: 1_000_000,
            most: 4_000_000,
            buffer: 2_000_000,
        };
        let load = |n| Load {
            cost: if n < 500 { 13_000.0 } else { 26_000.0 },
            new: n == 500,
            ..p(n)
        };
        let mut film = Control::new(rate, 0.04).of_film(1_000);
        let all = drive(&mut film, 600, load, |_| 1.0);
        let bits: f64 = all[500..].iter().map(|(_, bits)| bits).sum();
        assert!((3.8e6..4.6e6).contains(&bits), "{bits}");
    }

    #[test]
    fn what_a_full_buffer_would_lose_is_spent() {
        // The stream is taken to be so hard that the scene is to save for it.
        let mut hard = Control::new(RATE, 0.04).of_film(12_000);
        let all = drive(&mut hard, 200, p, |_| 1.0);
        let bits: f64 = all[100..].iter().map(|(_, bits)| bits).sum();
        assert!((3.45e6..4e6).contains(&bits), "{bits}");
        // Not where the rate has been spent and more comes in than that.
        let rate = Rate::Bits {
            target: 1_000_000,
            most: 4_000_000,
            buffer: 2_000_000,
        };
        let all = run(rate, 500, p, |_| 1.0);
        let bits: f64 = all.iter().map(|(_, bits)| bits).sum();
        assert!((19.5e6..20.3e6).contains(&bits), "{bits}");
    }

    #[test]
    fn something_new_is_met_within_a_few_pictures() {
        // From pictures ten times as costly as modelled to ones a tenth.
        let load = |n| match n {
            100 => Load {
                role: Role::Key,
                new: true,
                ..p(n)
            },
            _ => p(n),
        };
        let all = run(RATE, 140, load, |n| if n < 100 { 10.0 } else { 0.1 });
        assert!(all[99].0 > 40, "{all:?}");
        assert!(all[112].0 < 30, "{all:?}");
    }

    #[test]
    fn a_picture_is_as_much_finer_as_it_is_to_be_and_the_rate_is_met() {
        let load = |n| Load {
            shift: if n % 5 == 0 { -3.0 } else { 0.0 },
            ..p(n)
        };
        let mut control = Control::new(RATE, 0.04);
        let mut all = Vec::new();
        for n in 0..500usize {
            if let Some(&(_, bits)) = n.checked_sub(control.lag() + 1).and_then(|n| all.get(n)) {
                control.done(Size {
                    bits,
                    estimate: bits,
                });
            }
            let after: Vec<Load> = (n + 1..n + 11).map(load).collect();
            let quantiser = control.next(load(n), &after);
            all.push((quantiser.qp, quantiser.expected));
        }
        let bits: u64 = all[250..].iter().map(|(_, bits)| bits).sum();
        assert!((bits as f64 / 10_000_000.0 - 1.0).abs() < 0.1, "{bits}");
        for five in all[250..].chunks(5) {
            assert!((2..=4).contains(&(five[1].0 - five[0].0)), "{five:?}");
        }
        // Where even the coarsest quantiser takes too much, a key picture isn't coarser as well.
        let load = |n| Load {
            role: if n % 50 == 0 { Role::Key } else { Role::P },
            shift: 3.0,
            ..p(n)
        };
        let all = run(RATE, 101, load, |_| 100.0);
        assert_eq!([99, 100].map(|n| all[n].0), [51, 47]);
    }

    #[test]
    fn past_the_coarsest_quantiser_a_picture_takes_no_fewer_bits() {
        let control = Control::new(RATE, 0.04);
        let bits = [50.0, 51.0, 54.0].map(|qp| control.bits(&p(1), qp));
        assert!(bits[0] > bits[1] && bits[1] == bits[2], "{bits:?}");
    }

    #[test]
    fn a_constant_quantiser_differs_by_role_alone() {
        let role = |n| Load {
            role: match n {
                0 => Role::Key,
                1 => Role::P,
                2 => Role::B { reference: true },
                _ => Role::B { reference: false },
            },
            ..p(n)
        };
        let all = |qp| run(Rate::Quantiser(qp), 4, role, |_| 1.0);
        assert_eq!(
            all(26).iter().map(|q| q.0).collect::<Vec<_>>(),
            [22, 26, 29, 31]
        );
        assert_eq!(all(2).iter().map(|q| q.0).collect::<Vec<_>>(), [0, 2, 5, 7]);
        assert_eq!(
            all(51).iter().map(|q| q.0).collect::<Vec<_>>(),
            [47, 51, 51, 51]
        );
    }
}
