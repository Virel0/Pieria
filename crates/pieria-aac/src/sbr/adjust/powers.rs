//! The levels' powers of two, tabled.

use std::sync::OnceLock;

use super::{envelope_energy, noise_ratio};

/// [`envelope_energy`] and [`noise_ratio`] of every value, worked out once: a frame's levels
/// take them from these tables rather than calling `exp2` for each.
pub(in crate::sbr) struct Powers {
    /// In 1.5 dB steps, then in 3 dB steps.
    energies: [[f32; 256]; 2],
    ratios: [f32; 256],
}

impl Powers {
    /// The tables, made the first time they're asked for.
    pub(in crate::sbr) fn get() -> &'static Self {
        static POWERS: OnceLock<Powers> = OnceLock::new();
        POWERS.get_or_init(|| Self {
            energies: [false, true]
                .map(|three_db| std::array::from_fn(|v| envelope_energy(v as u8, three_db))),
            ratios: std::array::from_fn(|v| noise_ratio(v as u8)),
        })
    }

    /// [`envelope_energy`] of `value`.
    pub(in crate::sbr) fn energy(&self, value: u8, three_db: bool) -> f32 {
        let table = self.energies.get(usize::from(three_db));
        table
            .and_then(|t| t.get(usize::from(value)))
            .copied()
            .unwrap_or_default()
    }

    /// [`noise_ratio`] of `value`.
    pub(in crate::sbr) fn ratio(&self, value: u8) -> f32 {
        self.ratios
            .get(usize::from(value))
            .copied()
            .unwrap_or_default()
    }
}
