use super::*;

#[test]
fn structure_versions_are_the_headers() {
    // NVENCAPI_STRUCT_VERSION(ver) for API 12.1, with bit 31 where the header sets it.
    assert_eq!(API_VERSION, 0x0100_000c);
    assert_eq!(FUNCTION_LIST_VER, 0x7102_000c);
    assert_eq!(OPEN_SESSION_EX_VER, 0x7101_000c);
    assert_eq!(PRESET_CONFIG_VER, 0xf104_000c);
    assert_eq!(CONFIG_VER, 0xf108_000c);
    assert_eq!(RC_PARAMS_VER, 0x7101_000c);
    assert_eq!(INITIALIZE_PARAMS_VER, 0xf106_000c);
    assert_eq!(PIC_PARAMS_VER, 0xf106_000c);
    assert_eq!(LOCK_BITSTREAM_VER, 0xf101_000c);
    assert_eq!(REGISTER_RESOURCE_VER, 0x7104_000c);
    assert_eq!(MAP_INPUT_RESOURCE_VER, 0x7104_000c);
    assert_eq!(CREATE_BITSTREAM_BUFFER_VER, 0x7101_000c);
    assert_eq!(SEQUENCE_PARAM_PAYLOAD_VER, 0x7101_000c);
}

#[test]
fn statuses_are_numbered_in_the_headers_order() {
    assert_eq!(STATUS_NAMES[SUCCESS as usize], "NV_ENC_SUCCESS");
    assert_eq!(
        STATUS_NAMES[ERR_NEED_MORE_INPUT as usize],
        "NV_ENC_ERR_NEED_MORE_INPUT"
    );
    assert_eq!(STATUS_NAMES[20], "NV_ENC_ERR_GENERIC");
    assert_eq!(STATUS_NAMES[26], "NV_ENC_ERR_NEED_MORE_OUTPUT");
}

#[test]
fn presets_are_distinct_and_in_order() {
    // P1's and P7's first fields, as the header writes them.
    assert_eq!(PRESETS[0].data1, 0xfc0a_8d3e);
    assert_eq!(PRESETS[6].data1, 0x8484_8c12);
    for (i, a) in PRESETS.iter().enumerate() {
        assert!(PRESETS[i + 1..].iter().all(|b| a != b));
    }
}
