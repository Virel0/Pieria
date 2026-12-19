use super::*;

/// Bytes holding `bits`, a string of 0s and 1s, then a stop bit.
fn bytes(bits: &str) -> Vec<u8> {
    let mut s: String = bits.chars().filter(|c| !c.is_whitespace()).collect();
    s.push('1');
    while !s.len().is_multiple_of(8) {
        s.push('0');
    }
    s.as_bytes()
        .chunks(8)
        .map(|c| c.iter().fold(0u8, |v, &b| v << 1 | (b - b'0')))
        .collect()
}

#[test]
fn decodes_a_block_with_trailing_ones_and_runs() {
    // Coefficients 0, 3, −1, 0, 0, −1, 1, 0, 1 in scan order at nC 0: coeff_token (3 ones,
    // 5 coefficients), the ones' signs, −1 and 3 as levels, total_zeros 4, then the runs.
    let data = bytes("0000100 001 01 0010 110 10 11 01 1");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert_eq!(residual_block(&mut b, 0, 16, &mut coeffs), Ok(5));
    assert_eq!(&coeffs[..10], &[0, 3, -1, 0, 0, -1, 1, 0, 1, 0]);
    assert!(!b.more_data());
}

#[test]
fn decodes_chroma_dc_and_an_empty_block() {
    // nC −1: coeff_token (1 one, 1 coefficient) is "1", its sign, total_zeros 2 ("001").
    let data = bytes("1 1 001");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 4];
    assert_eq!(residual_block(&mut b, -1, 4, &mut coeffs), Ok(1));
    assert_eq!(coeffs, [0, 0, -1, 0]);
    let data = bytes("11");
    let mut b = crate::bits::Bits::new(&data, 0);
    assert_eq!(residual_block(&mut b, 2, 16, &mut coeffs), Ok(0));
}

#[test]
fn refuses_more_coefficients_than_room() {
    // At nC 8 and above, a fixed 6-bit token: TotalCoeff 15 with no ones, more than a block of
    // four holds.
    let data = bytes("111000");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert!(residual_block(&mut b, 8, 4, &mut coeffs).is_err());
}

#[test]
fn escapes_large_levels() {
    // One coefficient, no trailing one (nC 0: "000101"), level_prefix 15 with a 12-bit suffix
    // at suffixLength 0: levelCode is 15 + 15 + 2 + the suffix, and a level of 1000 is
    // levelCode 1998.
    let code: u32 = 1998 - 32;
    let level = format!("{}1{:012b}", "0".repeat(15), code);
    let data = bytes(&format!("000101 {level} 1"));
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert_eq!(residual_block(&mut b, 0, 16, &mut coeffs), Ok(1));
    assert_eq!(coeffs[0], 1000);
}

#[test]
fn refuses_negative_nc_other_than_chroma_dc() {
    let data = bytes("1");
    let mut b = crate::bits::Bits::new(&data, 0);
    let mut coeffs = [0; 16];
    assert!(residual_block(&mut b, -2, 16, &mut coeffs).is_err());
}

/// The levels of a block (9.2.2.1) step by step as the clause words them, from the plain
/// reader: what [`levels`] is compared with.
fn levels_by_the_clause(bits: &mut Bits<'_>, ones: u8, total: u8) -> Result<Vec<i32>, Corrupt> {
    let mut out = Vec::new();
    let mut suffix_length: u32 = if total > 10 && ones < 3 { 1 } else { 0 };
    for i in 0..total {
        if i < ones {
            out.push(if bits.bit() { -1 } else { 1 });
            continue;
        }
        let prefix = bits.peek32().leading_zeros();
        if prefix > 28 {
            return Err(Corrupt);
        }
        bits.skip(prefix + 1);
        let suffix_size = match prefix {
            14 if suffix_length == 0 => 4,
            15.. => prefix - 3,
            _ => suffix_length,
        };
        let suffix = i64::from(bits.read(suffix_size));
        let mut code = (i64::from(prefix.min(15)) << suffix_length) + suffix;
        if prefix >= 15 && suffix_length == 0 {
            code += 15;
        }
        if prefix >= 16 {
            code += (1 << (prefix - 3)) - 4096;
        }
        if i == ones && ones < 3 {
            code += 2;
        }
        let value = if code % 2 == 0 {
            (code + 2) >> 1
        } else {
            (-code - 1) >> 1
        };
        out.push(value.clamp(-32768, 32767) as i32);
        if suffix_length == 0 {
            suffix_length = 1;
        }
        if value.abs() > (3 << (suffix_length - 1)) && suffix_length < 6 {
            suffix_length += 1;
        }
    }
    Ok(out)
}

#[test]
fn levels_are_the_clauses_for_short_and_long_codes() {
    let mut seed = 0x85EB_CA6Bu32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let (mut long, mut refused, mut grown) = (0, 0, 0);
    for round in 0..20_000 {
        // Bits with few ones in one round of three, so that prefixes of 14 and more, the long
        // codes and those too long, come up; any bits in the others.
        let data: Vec<u8> = (0..48)
            .map(|_| match round % 3 {
                0 => (next() & next() & next() & next()) as u8,
                1 => (next() & next()) as u8,
                _ => next() as u8,
            })
            .collect();
        let total = 1 + (next() % 16) as u8;
        let ones = (next() % 4).min(u32::from(total)) as u8;
        let mut plain = Bits::new(&data, 0);
        let want = levels_by_the_clause(&mut plain, ones, total);
        let mut reader = Bits::new(&data, 0);
        let mut ahead = Ahead::new(&reader);
        let mut got = [0; 16];
        let result = levels(&mut ahead, ones, total, &mut got);
        ahead.end(&mut reader);
        match want {
            Ok(want) => {
                assert_eq!(result, Ok(()), "round {round}");
                assert_eq!(&got[..want.len()], &want[..], "round {round}");
                assert!(got[want.len()..].iter().all(|&l| l == 0));
                assert_eq!(reader.position(), plain.position(), "round {round}");
                long += usize::from(want.iter().any(|l| l.abs() > 100));
                grown += usize::from(want.iter().any(|l| l.abs() > 32));
            }
            Err(_) => {
                assert!(result.is_err(), "round {round}");
                refused += 1;
            }
        }
    }
    assert!(
        long > 500 && refused > 500 && grown > 2_000,
        "{long} {refused} {grown}"
    );
}
