use super::*;

#[test]
fn transitions_stay_within_the_states() {
    assert!(TRANS_LPS.iter().all(|&s| s < 64));
    // From state 0 an LPS stays at 0 (and flips the MPS); 63 is the terminate state's alone.
    assert_eq!(TRANS_LPS[0], 0);
    assert_eq!(TRANS_LPS[63], 63);
    // Each row of rangeTabLPS shrinks as the state rises, and widens with the range.
    for (p, row) in RANGE_LPS.iter().enumerate().take(63) {
        assert!(row.windows(2).all(|w| w[0] <= w[1]), "row {p}");
        assert!(RANGE_LPS[p + 1][0] <= row[0], "row {p}");
    }
}

#[test]
fn init_tables_cover_every_context_once() {
    for table in [
        &init::INIT_I,
        &init::INIT_P0,
        &init_b::INIT_P1,
        &init_b::INIT_P2,
    ] {
        // The end-of-slice context (276) has no initialisation value; field macroblocks'
        // significance contexts all have one.
        assert_eq!(table[276], (0, 0));
        assert!(table[277..399].iter().all(|&v| v != (0, 0)));
        assert!(table[436..460].iter().all(|&v| v != (0, 0)));
        assert!(table[60..70].iter().all(|&v| v != (0, 0)));
    }
    // The first and last field contexts of each table (tables 9-22 to 9-24).
    assert_eq!((init::INIT_I[277], init::INIT_I[398]), ((-6, 93), (19, 66)));
    assert_eq!(
        (init::INIT_P0[277], init::INIT_P0[459]),
        ((-13, 106), (42, 62))
    );
    assert_eq!(
        (init_b::INIT_P1[338], init_b::INIT_P1[436]),
        ((19, -6), (-3, 81))
    );
    assert_eq!(
        (init_b::INIT_P2[337], init_b::INIT_P2[459]),
        ((25, 42), (20, 64))
    );
    // Contexts 60 to 69 are the same for every slice type.
    assert_eq!(init::INIT_I[60..70], init::INIT_P0[60..70]);
    assert_eq!(init_b::INIT_P1[60..70], init_b::INIT_P2[60..70]);
}

#[test]
fn bypass_and_terminate_read_bits_as_9_3_3_2_says() {
    // An offset of 0: every bypass bin is 0, and the terminate bin is not the end.
    let data = [0u8; 8];
    let bits = crate::bits::Bits::new(&data, 0);
    let mut c: Cabac<'_> = Cabac {
        bits,
        range: 510,
        offset: 0,
        held: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
        layout: std::marker::PhantomData,
    };
    c.start().unwrap();
    assert_eq!(c.bypass(), 0);
    assert!(!c.terminate());
    // An offset of 509 ends a slice at once.
    let data = [0xFE, 0x80, 0, 0];
    let mut c: Cabac<'_> = Cabac {
        bits: crate::bits::Bits::new(&data, 0),
        range: 510,
        offset: 0,
        held: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
        layout: std::marker::PhantomData,
    };
    c.start().unwrap();
    assert!(c.terminate());
    // 510 and 511 are not offsets a slice may start with.
    let data = [0xFF, 0x80];
    let mut c: Cabac<'_> = Cabac {
        bits: crate::bits::Bits::new(&data, 0),
        range: 510,
        offset: 0,
        held: 0,
        ctx: [0; CONTEXTS],
        last_qp_delta: false,
        layout: std::marker::PhantomData,
    };
    assert!(c.start().is_err());
}

#[test]
fn state_steps_follow_the_transition_table() {
    for s in 0..128usize {
        let (p, mps) = (s >> 1, s & 1);
        let up = if p < 62 { p + 1 } else { p };
        assert_eq!(usize::from(NEXT_MPS[s]), up << 1 | mps, "state {s}");
        let flipped = if p == 0 { 1 - mps } else { mps };
        let down = usize::from(TRANS_LPS[p.min(63)]);
        assert_eq!(usize::from(NEXT_LPS[s]), down << 1 | flipped, "state {s}");
    }
}

/// Marsaglia's xorshift.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// The engine as 9.3.3.2 writes it, a bit at a time: the model that [`Cabac`]'s registers,
/// which read ahead, must match bin for bin and bit for bit.
struct Model<'a> {
    data: &'a [u8],
    pos: usize,
    range: u32,
    offset: u32,
}

impl Model<'_> {
    fn bit(&mut self) -> u32 {
        let byte = self.data.get(self.pos / 8).copied().unwrap_or(0);
        let bit = byte >> (7 - self.pos % 8) & 1;
        self.pos += 1;
        u32::from(bit)
    }

    fn decision(&mut self, state: &mut u8) -> u8 {
        let (p, mps) = (usize::from(*state >> 1), *state & 1);
        let lps = u32::from(RANGE_LPS[p][((self.range >> 6) & 3) as usize]);
        self.range -= lps;
        let bin;
        if self.offset < self.range {
            bin = mps;
            *state = ((if p < 62 { p + 1 } else { p }) as u8) << 1 | mps;
        } else {
            self.offset -= self.range;
            self.range = lps;
            bin = 1 - mps;
            *state = TRANS_LPS[p] << 1 | if p == 0 { 1 - mps } else { mps };
        }
        while self.range < 256 {
            self.range <<= 1;
            self.offset = (self.offset << 1) | self.bit();
        }
        bin
    }

    fn bypass(&mut self) -> u8 {
        self.offset = (self.offset << 1) | self.bit();
        if self.offset >= self.range {
            self.offset -= self.range;
            1
        } else {
            0
        }
    }
}

#[test]
fn the_engine_reads_ahead_and_decodes_as_the_model() {
    let mut noise = Noise(0xDEAD_BEEF);
    let mut rounds = 0;
    while rounds < 300 {
        let data: Vec<u8> = (0..40 + rounds % 50).map(|_| noise.next() as u8).collect();
        let mut model = Model {
            data: &data,
            pos: 0,
            range: 510,
            offset: 0,
        };
        for _ in 0..9 {
            model.offset = model.offset << 1 | model.bit();
        }
        if model.offset >= 510 {
            continue;
        }
        rounds += 1;
        let mut c: Cabac<'_> = Cabac {
            bits: crate::bits::Bits::new(&data, 0),
            range: 510,
            offset: 0,
            held: 0,
            ctx: [0; CONTEXTS],
            last_qp_delta: false,
            layout: std::marker::PhantomData,
        };
        c.start().unwrap();
        let mut states: Vec<u8> = (0..8).map(|_| (noise.next() % 126) as u8).collect();
        c.ctx[..8].copy_from_slice(&states);
        // Past the data's end both read zeros: a few hundred bins go well past it.
        for step in 0..600 {
            let pick = noise.next();
            if pick.is_multiple_of(5) {
                assert_eq!(
                    c.bypass(),
                    model.bypass(),
                    "round {rounds} step {step}: bypass"
                );
            } else {
                let i = (pick >> 8) as usize % 8;
                let want = model.decision(&mut states[i]);
                assert_eq!(c.decision(i), want, "round {rounds} step {step}: decision");
                assert_eq!(c.ctx[i], states[i], "round {rounds} step {step}: state");
            }
            assert_eq!(c.range, model.range, "round {rounds} step {step}: range");
            let taken = c.bits.position() - c.held as usize;
            assert_eq!(taken, model.pos, "round {rounds} step {step}: bits taken");
        }
    }
}

/// `cabac_init_idc` 1's values for ctxIdx 417 to 435 (table 9-24) and 2's for 227 to 275 (table
/// 9-21), as ITU-T H.264 (08/2024) prints them, extracted from its text by a script.
const SPEC_P1_417: [(i8, i8); 19] = [
    (17, -10),
    (32, -13),
    (42, -9),
    (49, -5),
    (53, 0),
    (64, 3),
    (68, 10),
    (66, 27),
    (47, 57),
    (-5, 71),
    (0, 24),
    (-1, 36),
    (-2, 42),
    (-2, 52),
    (-9, 57),
    (-6, 63),
    (-4, 65),
    (-4, 67),
    (-7, 82),
];
const SPEC_P2_227: [(i8, i8); 49] = [
    (-24, 115),
    (-22, 82),
    (-9, 62),
    (0, 53),
    (0, 59),
    (-14, 85),
    (-13, 89),
    (-13, 94),
    (-11, 92),
    (-29, 127),
    (-21, 100),
    (-14, 57),
    (-12, 67),
    (-11, 71),
    (-10, 77),
    (-21, 85),
    (-16, 88),
    (-23, 104),
    (-15, 98),
    (-37, 127),
    (-10, 82),
    (-8, 48),
    (-8, 61),
    (-8, 66),
    (-7, 70),
    (-14, 75),
    (-10, 79),
    (-9, 83),
    (-12, 92),
    (-18, 108),
    (-4, 79),
    (-22, 69),
    (-16, 75),
    (-2, 58),
    (1, 58),
    (-13, 78),
    (-9, 83),
    (-4, 81),
    (-13, 99),
    (-13, 81),
    (-6, 38),
    (-13, 62),
    (-6, 58),
    (-2, 59),
    (-16, 73),
    (-10, 76),
    (-13, 86),
    (-9, 83),
    (-10, 87),
];

#[test]
fn context_values_match_the_specification_entry_by_entry() {
    for (k, &want) in SPEC_P1_417.iter().enumerate() {
        assert_eq!(
            init_b::INIT_P1[417 + k],
            want,
            "cabac_init_idc 1, ctxIdx {}",
            417 + k
        );
    }
    for (k, &want) in SPEC_P2_227.iter().enumerate() {
        assert_eq!(
            init_b::INIT_P2[227 + k],
            want,
            "cabac_init_idc 2, ctxIdx {}",
            227 + k
        );
    }
}
