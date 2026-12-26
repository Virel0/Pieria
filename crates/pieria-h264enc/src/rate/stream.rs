//! What a picture of the stream usually takes, whichever scene it is of. A scene lasts seconds, and
//! a stream spends its bits best at about one quantiser (Shoham and Gersho 1988, as in
//! [`super::scenes`]), so what follows the scene on now is taken to be like the whole stream: a
//! hard scene may then take more than its time's share, and an easy one leaves some.

use super::model::{OFFSETS, of, place, power, times};
use crate::params::Role;

/// The seconds over which a picture before comes to count half.
const HALF: f64 = 60.0;

/// What a stream is taken for before anything is known of it: by role, the bits for each macroblock
/// of a picture, on average over the pictures of every role, with P pictures' quantiser at 30. And
/// how many seconds of pictures that counts for. Films take half to one and a half times as much.
const FIRST: [f64; 4] = [2.25, 9.0, 2.1, 1.65];
const SURE: f64 = 60.0;

/// Weighted sums of bits with P pictures' quantiser at 30, by role, and of pictures.
#[derive(Debug)]
pub(super) struct Stream {
    sums: [f64; 4],
    count: f64,
    first: [f64; 4],
    /// The pictures `first` counts for.
    sure: f64,
}

impl Stream {
    /// A stream of pictures of `blocks` macroblocks, shown for `time` seconds each.
    pub(super) fn new(blocks: usize, time: f64) -> Self {
        Self {
            sums: [0.0; 4],
            count: 0.0,
            first: FIRST.map(|bits| bits * blocks as f64),
            sure: SURE / time,
        }
    }

    /// Goes by a picture of `role` shown for `time` seconds having taken `bits` at the quantiser
    /// `qp`.
    pub(super) fn learn(&mut self, role: Role, qp: f64, bits: f64, time: f64) {
        let kept = power(-time / HALF);
        self.sums = self.sums.map(|sum| kept * sum);
        self.count = kept * self.count + 1.0;
        self.sure *= kept;
        if let Some(sum) = self.sums.get_mut(place(role)) {
            *sum += bits * times(role, 30.0 + of(&OFFSETS, role)) / times(role, qp);
        }
    }

    /// The bits a picture takes on average with P pictures' quantiser at `base`, a key picture
    /// counting as if there were one in `apart` pictures at least.
    pub(super) fn usually(&self, base: f64, apart: f64) -> f64 {
        const ROLES: [Role; 4] = [
            Role::Key,
            Role::P,
            Role::B { reference: true },
            Role::B { reference: false },
        ];
        let sums = self.sums.iter().zip(self.first).zip(ROLES);
        let all = sums.map(|((sum, first), role)| {
            let count = match role {
                Role::Key => self.count.max(apart),
                _ => self.count.max(1.0),
            };
            let mean = (sum / count * self.count + first * self.sure) / (self.count + self.sure);
            let offset = of(&OFFSETS, role);
            mean * times(role, base + offset) / times(role, 30.0 + offset)
        });
        all.sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_is_the_usual_one_first_and_then_what_its_pictures_took() {
        let first: f64 = FIRST.iter().sum();
        let mut stream = Stream::new(100, 0.04);
        assert!((stream.usually(30.0, 150.0) - 100.0 * first).abs() < 1e-6);
        assert!(stream.usually(24.0, 150.0) > 1.5 * stream.usually(30.0, 150.0));
        // As many seconds of others count as much, whatever quantiser they had.
        for n in 0..3000 {
            let qp = f64::from(20 + n % 20);
            stream.learn(Role::P, qp, 5000.0 * times(Role::P, qp), 0.04);
        }
        let mean = stream.usually(30.0, 150.0);
        let kept = power(-2.0);
        let count = (1.0 - kept) / (1.0 - power(-0.04 / HALF));
        let sure = kept * SURE / 0.04;
        let exact = (5000.0 * count + 100.0 * first * sure) / (count + sure);
        assert!((mean / exact - 1.0).abs() < 1e-3, "{mean} {exact}");
        assert!((4000.0..5000.0).contains(&mean), "{mean}");
    }

    #[test]
    fn a_key_picture_alone_counts_as_one_of_many() {
        let mut stream = Stream::new(0, 0.04);
        stream.learn(Role::Key, 26.0, 150_000.0, 0.04);
        let usual = stream.usually(30.0, 150.0);
        assert!(
            (usual * (1.0 + SURE / 0.04) - 1000.0).abs() < 2.0,
            "{usual}"
        );
    }
}
