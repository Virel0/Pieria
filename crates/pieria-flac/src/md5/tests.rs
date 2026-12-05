use super::*;

fn hex(digest: [u8; 16]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn md5(data: &[u8]) -> String {
    let mut m = Md5::new();
    m.update(data);
    hex(m.finish())
}

#[test]
fn rfc_1321s_test_suite() {
    // RFC 1321, appendix A.5.
    let suite = [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        (
            "abcdefghijklmnopqrstuvwxyz",
            "c3fcd3d76192e4007dfb496cca67e13b",
        ),
        (
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            "d174ab98d277d9f5a5611c2c9f419d9f",
        ),
        (
            "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            "57edf4a22be3c955ac49da2e2107b67a",
        ),
    ];
    for (message, digest) in suite {
        assert_eq!(md5(message.as_bytes()), digest, "{message:?}");
    }
}

#[test]
fn messages_ending_near_a_blocks_padding_boundary() {
    // From Python's hashlib, for messages of that many "a"s: at 56 bytes and more past a block
    // boundary the length no longer fits and the padding takes another block.
    let digests = [
        (55, "ef1772b6dff9a122358552954ad0df65"),
        (56, "3b0c8ac703f828b04c6c197006d17218"),
        (63, "b06521f39153d618550606be297466d5"),
        (64, "014842d480b571495a4a0363793f7367"),
        (119, "8a7bd0732ed6a28ce75f6dabc90e1613"),
        (120, "5f61c0ccad4cac44c75ff505e1f1e537"),
    ];
    for (len, digest) in digests {
        assert_eq!(md5(&vec![b'a'; len]), digest, "{len} bytes");
    }
}

#[test]
fn the_sine_table_is_what_rfc_1321_defines() {
    for (i, &t) in T.iter().enumerate() {
        let want = (4_294_967_296.0 * ((i + 1) as f64).sin().abs()).floor() as u32;
        assert_eq!(t, want, "T[{}]", i + 1);
    }
}

#[test]
fn the_digest_does_not_depend_on_how_the_message_is_split() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + i / 3) as u8).collect();
    let whole = md5(&data);
    for split in [1, 3, 55, 56, 63, 64, 65, 127, 128, 200] {
        let mut m = Md5::new();
        for chunk in data.chunks(split) {
            m.update(chunk);
        }
        assert_eq!(hex(m.finish()), whole, "chunks of {split}");
    }
    // Lengths around the padding's boundaries, where the length needs a block of its own.
    for len in 54..=66 {
        let mut a = Md5::new();
        a.update(&data[..len]);
        let mut b = Md5::new();
        b.update(&data[..len / 2]);
        b.update(&data[len / 2..len]);
        assert_eq!(a.finish(), b.finish(), "{len} bytes");
    }
}
