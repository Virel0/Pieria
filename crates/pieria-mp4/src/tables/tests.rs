use super::*;
use crate::testing::{be, full};

fn counted(kind: &[u8; 4], entries: &[&[u8]]) -> Vec<u8> {
    let count = (entries.len() as u32).to_be_bytes();
    full(kind, 0, 0, &[&count[..], &entries.concat()].concat())
}

#[test]
fn reads_every_table() {
    let body = [
        counted(
            b"stts",
            &[&be(&[&6u32.to_be_bytes(), &512u32.to_be_bytes()])],
        ),
        counted(
            b"ctts",
            &[&be(&[&1u32.to_be_bytes(), &(-512i32).to_be_bytes()])],
        ),
        counted(b"stss", &[&1u32.to_be_bytes(), &4u32.to_be_bytes()]),
        counted(
            b"stsc",
            &[&be(&[
                &1u32.to_be_bytes(),
                &2u32.to_be_bytes(),
                &1u32.to_be_bytes(),
            ])],
        ),
        full(
            b"stsz",
            0,
            0,
            &be(&[
                &0u32.to_be_bytes(),
                &2u32.to_be_bytes(),
                &10u32.to_be_bytes(),
                &20u32.to_be_bytes(),
            ]),
        ),
        counted(b"co64", &[&(1u64 << 33).to_be_bytes()]),
    ]
    .concat();
    let t = parse(&body, 0, &Limits::default()).unwrap();
    assert_eq!(
        t.times,
        [TimeRun {
            count: 6,
            duration: 512
        }]
    );
    assert_eq!(
        t.composition_offsets,
        [OffsetRun {
            count: 1,
            offset: -512
        }]
    );
    assert_eq!(t.sync_samples, Some(vec![1, 4]));
    assert_eq!(
        t.chunks,
        [ChunkRun {
            first_chunk: 1,
            samples_per_chunk: 2,
            description: 1
        }]
    );
    assert_eq!(t.sizes, SampleSizes::Each(vec![10, 20]));
    assert_eq!(t.chunk_offsets, [1 << 33]);
}

#[test]
fn reads_one_size_for_every_sample_and_32_bit_offsets() {
    let body = [
        full(
            b"stsz",
            0,
            0,
            &be(&[&4096u32.to_be_bytes(), &1000u32.to_be_bytes()]),
        ),
        counted(b"stco", &[&7u32.to_be_bytes()]),
    ]
    .concat();
    let t = parse(&body, 0, &Limits::default()).unwrap();
    assert_eq!(
        t.sizes,
        SampleSizes::Constant {
            size: 4096,
            count: 1000
        }
    );
    assert_eq!(t.sizes.count(), 1000);
    assert_eq!(t.chunk_offsets, [7]);
    assert_eq!(t.sync_samples, None, "no sync table: every sample is one");
}

#[test]
fn a_count_beyond_the_data_or_the_limits_is_refused_before_allocating() {
    let lying = full(b"stco", 0, 0, &be(&[&1_000_000u32.to_be_bytes(), &[0; 8]]));
    assert!(matches!(
        parse(&lying, 0, &Limits::default()),
        Err(Error::Truncated { .. })
    ));
    let many = full(
        b"stsz",
        0,
        0,
        &be(&[&0u32.to_be_bytes(), &u32::MAX.to_be_bytes()]),
    );
    assert!(matches!(
        parse(&many, 0, &Limits::default()),
        Err(Error::TooLarge { .. })
    ));
    // One size for every sample allocates nothing per sample, so any count reads.
    let constant_many = full(
        b"stsz",
        0,
        0,
        &be(&[&1u32.to_be_bytes(), &u32::MAX.to_be_bytes()]),
    );
    assert_eq!(
        parse(&constant_many, 0, &Limits::default())
            .unwrap()
            .sizes
            .count(),
        u64::from(u32::MAX)
    );
}
