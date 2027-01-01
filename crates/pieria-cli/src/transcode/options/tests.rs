use super::*;

fn args(text: &str) -> Vec<OsString> {
    text.split_whitespace().map(OsString::from).collect()
}

const BASE: &str = "in.mkv out --video 0 --starts 0,6000000000,12000000000 --codec h264";

#[test]
fn reads_what_melete_asks_for() {
    let o = options(&args(&format!(
        "{BASE} --from 1 --bitrate 4M --height 720 --tonemap sdr --audio 1 --channels 2 \
         --levels 1,0.707,0.316 --offset-ms 10000 --format fmp4"
    )))
    .unwrap();
    assert_eq!(o.video, 0);
    assert_eq!(o.starts, [0, 6_000_000_000, 12_000_000_000]);
    assert_eq!(o.from, 1);
    assert_eq!(o.encoder.codec, VideoCodec::H264);
    assert_eq!(o.encoder.rate_control, Some(RateControl::Vbr(4_000_000)));
    assert_eq!(o.encoder.choice, Choice::Auto);
    assert_eq!(o.encoder.preset, 4);
    assert_eq!(o.height, Some(720));
    assert_eq!(o.processing.tonemap, Some(203));
    assert_eq!(o.offset_ms, 10_000);
    assert_eq!(o.format(), Format::Fmp4);
    let audio = o.audio.unwrap();
    assert_eq!((audio.stream, audio.channels, audio.bit_rate), (1, 2, None));
    assert!(audio.levels.is_some() && audio.compress.is_none());
}

#[test]
fn defaults_follow_the_codec() {
    let o = options(&args(BASE)).unwrap();
    assert_eq!(o.format(), Format::Ts);
    assert_eq!(o.encoder.rate_control, Some(RateControl::ConstantQp(23)));
    assert!(o.audio.is_none() && !o.processing.burn);
    let o = options(&args(&BASE.replace("h264", "h265"))).unwrap();
    assert_eq!(o.format(), Format::Fmp4);
}

#[test]
fn takes_av1_in_fmp4_mp4_and_matroska_but_not_mpeg_ts() {
    let o = options(&args(&format!("{BASE} --codec av1 --encoder vulkan"))).unwrap();
    assert_eq!(o.encoder.codec, VideoCodec::Av1);
    assert_eq!(o.encoder.choice, Choice::Vulkan);
    assert_eq!(o.format(), Format::Fmp4);
    assert_eq!(o.encoder.rate_control, None, "VBR at its level's bitrate");
    let o = options(&args(&format!(
        "{BASE} --codec av1 --encoder vulkan --qp 120"
    )))
    .unwrap();
    assert_eq!(o.encoder.rate_control, Some(RateControl::ConstantQp(120)));
    let ts = format!("{BASE} --codec av1 --encoder vulkan --format ts");
    assert!(options(&args(&ts)).is_none());
    for encoder in ["auto", "vaapi", "nvenc"] {
        let other = format!("{BASE} --codec av1 --encoder {encoder}");
        assert!(options(&args(&other)).is_none(), "{encoder}");
    }
    let whole = "in.mkv out.mkv --video 0 --codec av1 --encoder vulkan --format mkv";
    assert!(options(&args(whole)).is_some());
}

#[test]
fn takes_av1_on_the_processor_named() {
    for flags in ["--api cpu --encoder cpu", "--encoder cpu"] {
        for to in ["--bitrate 2M", "--qp 120", "--format fmp4"] {
            let o = options(&args(&format!("{BASE} --codec av1 {flags} {to}"))).unwrap();
            assert_eq!(
                (o.encoder.codec, o.encoder.choice),
                (VideoCodec::Av1, Choice::Cpu)
            );
            assert_eq!(o.format(), Format::Fmp4);
        }
        for refused in ["--format ts", "--quality 24", "--speed live --bitrate 2M"] {
            let flags = format!("{BASE} --codec av1 {flags} {refused}");
            assert!(options(&args(&flags)).is_none(), "{flags}");
        }
    }
}

#[test]
fn takes_the_encoders_and_rate_controls() {
    let o = options(&args(&format!(
        "{BASE} --encoder nvenc --preset p6 --bitrate 3000k --rate-control cbr --device 1"
    )))
    .unwrap();
    assert_eq!(o.encoder.choice, Choice::Nvenc);
    assert_eq!(o.encoder.preset, 6);
    assert_eq!(o.encoder.rate_control, Some(RateControl::Cbr(3_000_000)));
    assert_eq!(o.encoder.device, Some(1));
    let o = options(&args(&format!("{BASE} --qp 30 --encoder vaapi"))).unwrap();
    assert_eq!(o.encoder.rate_control, Some(RateControl::ConstantQp(30)));
}

#[test]
fn a_quality_is_the_processors_h265_encoders_alone() {
    let base = "in.mkv out.mkv --video 0 --format mkv --quality";
    let o = options(&args(&format!("{base} 20 --codec h265 --encoder cpu"))).unwrap();
    assert_eq!(o.encoder.quality, Some(20));
    assert_eq!(options(&args(BASE)).unwrap().encoder.quality, None);
    for wrong in [
        "20 --codec h265",
        "20 --codec h265 --encoder nvenc",
        "20 --codec h264 --encoder cpu",
        "52 --codec h265 --encoder cpu",
        "20 --codec h265 --encoder cpu --qp 20",
        "20 --codec h265 --encoder cpu --bitrate 2M",
        "20 --codec h265 --encoder cpu --rate-control cbr",
    ] {
        assert!(
            options(&args(&format!("{base} {wrong}"))).is_none(),
            "{wrong}"
        );
    }
}

#[test]
fn a_speed_is_the_processors_h265_encoders_at_a_bit_rate() {
    let base = "in.mkv out.mkv --video 0 --format mkv --speed";
    let live = |rest: &str| {
        let o = options(&args(&format!("{base} {rest}")));
        o.map(|o| o.encoder.quality_level == LIVE)
    };
    assert_eq!(
        live("live --codec h265 --encoder cpu --bitrate 4M"),
        Some(true)
    );
    assert_eq!(live("usual --codec h265 --encoder cpu"), Some(false));
    // A driver's level isn't taken for it.
    assert_eq!(
        live("usual --codec h265 --encoder cpu --bitrate 4M --quality-level 1"),
        Some(false)
    );
    for wrong in [
        "live --codec h265 --bitrate 4M",
        "live --codec h265 --encoder nvenc --bitrate 4M",
        "live --codec h264 --encoder cpu --bitrate 4M",
        "live --codec h265 --encoder cpu",
        "live --codec h265 --encoder cpu --qp 20",
        "live --codec h265 --encoder cpu --quality 20",
        "fast --codec h265 --encoder cpu --bitrate 4M",
    ] {
        assert_eq!(live(wrong), None, "{wrong}");
    }
}

#[test]
fn burns_subtitles_in_with_their_stream_and_fonts() {
    let o = options(&args(&format!(
        "{BASE} --subtitles in.mkv --subtitle-stream 3 --fonts /path/to/fonts"
    )))
    .unwrap();
    assert!(o.processing.burn);
    assert_eq!(o.subtitle_stream, Some(3));
    assert_eq!(o.fonts, Some(OsString::from("/path/to/fonts")));
}

#[test]
fn refuses_what_doesnt_fit() {
    for refused in [
        // No codec, no video, no starts, starts not rising, --from past them.
        "in.mkv out --video 0 --starts 0",
        "in.mkv out --codec h264 --starts 0",
        "in.mkv out --video 0 --codec h264",
        "in.mkv out --video 0 --codec h264 --starts 6,6",
        "in.mkv out --video 0 --codec h264 --starts 0,6 --from 2",
    ] {
        assert_eq!(options(&args(refused)), None, "{refused}");
    }
    for extra in [
        "--qp 20 --bitrate 1M",
        "--rate-control cbr",
        "--qp 20 --rate-control vbr",
        "--scale 1280x720 --height 720",
        "--depth 10",
        "--depth 12",
        "--fonts /path/to/fonts",
        "--subtitle-stream 2",
        "--channels 2",
        "--audio 1 --channels 3",
        "--audio-bitrate 0 --audio 1",
        "--codec av1",
        "--preset p8",
        "--encoder qsv",
        "--format mkv",
        "--bitrate 0",
        "--unknown 1",
        "--video",
    ] {
        let line = format!("{BASE} {extra}");
        assert_eq!(options(&args(&line)), None, "{extra}");
    }
}

#[test]
fn whole_files_take_no_starts() {
    let o = options(&args(
        "in.mkv out.mp4 --video 0 --codec h264 --format mp4 --audio 1",
    ))
    .unwrap();
    assert_eq!(o.format(), Format::Mp4);
    assert!(o.format().whole() && o.starts.is_empty());
    let o = options(&args(
        "in.mkv out.mkv --video 0 --codec h265 --qp 22 --format mkv",
    ))
    .unwrap();
    assert_eq!(o.format(), Format::Mkv);
    for refused in [
        "in.mkv out.mp4 --video 0 --codec h264 --format mp4 --starts 0",
        "in.mkv out.mp4 --video 0 --codec h264 --format mp4 --offset-ms 10000",
        "in.mkv out.mkv --video 0 --codec h265 --format mkv --audio 1",
        "in.mkv out --video 0 --codec h264 --format ts",
    ] {
        assert_eq!(options(&args(refused)), None, "{refused}");
    }
}

#[test]
fn fmp4_with_audio_needs_its_times_moved_on() {
    for refused in [
        "in.mkv out --video 0 --starts 0 --codec h265 --audio 1",
        "in.mkv out --video 0 --starts 0 --codec h264 --format fmp4 --audio 1 --offset-ms 999",
    ] {
        assert_eq!(options(&args(refused)), None, "{refused}");
    }
    for taken in [
        "in.mkv out --video 0 --starts 0 --codec h265 --audio 1 --offset-ms 10000",
        "in.mkv out --video 0 --starts 0 --codec h265",
        "in.mkv out --video 0 --starts 0 --codec h264 --audio 1",
    ] {
        assert!(options(&args(taken)).is_some(), "{taken}");
    }
}

#[test]
fn the_decoding_interface_can_be_named() {
    assert_eq!(options(&args(BASE)).unwrap().api, Api::Auto);
    let o = options(&args(&format!("{BASE} --api vulkan --encoder vulkan"))).unwrap();
    assert_eq!((o.api, o.encoder.choice), (Api::Vulkan, Choice::Vulkan));
    assert_eq!(
        options(&args(&format!("{BASE} --api vaapi"))).unwrap().api,
        Api::Vaapi
    );
    assert_eq!(
        options(&args(&format!("{BASE} --api nvdec"))).unwrap().api,
        Api::Nvdec
    );
    assert!(options(&args(&format!("{BASE} --api nvdec --height 720"))).is_some());
    for refused in [
        "--api vaapi --height 720",
        "--api vaapi --tonemap sdr",
        "--api cuda",
    ] {
        assert_eq!(
            options(&args(&format!("{BASE} {refused}"))),
            None,
            "{refused}"
        );
    }
}

#[test]
fn decodes_on_the_processor_only_without_processing() {
    let o = options(&args(&format!("{BASE} --api cpu"))).unwrap();
    assert_eq!(o.api, Api::Cpu);
    for processing in [
        "--height 720",
        "--scale 1280x720",
        "--tonemap sdr",
        "--matrix bt709",
        "--subtitles in.ass",
    ] {
        let line = format!("{BASE} --api cpu {processing}");
        assert!(options(&args(&line)).is_none(), "{processing}");
    }
    // A depth the source doesn't have is processing too, known once the source's depth is.
    let mut depth = Processing::default();
    assert!(check_api(&o, &depth).is_ok());
    depth.depth = Some(10);
    let refused = check_api(&o, &depth).unwrap_err();
    assert_eq!(refused.code, 2);
    assert!(refused.message.contains("--api cpu"), "{}", refused.message);
}

#[test]
fn starts_further_than_104_days_from_zero_are_refused() {
    let line = |starts: &str| {
        args(&format!(
            "in.mkv out --video 0 --starts {starts} --codec h264"
        ))
    };
    let o = options(&line(&format!("0,{}", 1i64 << 53))).unwrap();
    assert!(check_starts(&o).is_ok());
    // Refused before the file is opened.
    for starts in [
        format!("0,{}", (1i64 << 53) + 1),
        format!("0,{}", i64::MAX),
        format!("{},0", -(1i64 << 53) - 1),
    ] {
        let refused = super::super::run(&line(&starts)).unwrap_err();
        assert_eq!(refused.code, 2, "{starts}");
        assert!(refused.message.contains("2^53 ns"), "{}", refused.message);
    }
}

#[test]
fn takes_an_audio_codec_and_refuses_flags_that_dont_go_with_it() {
    use crate::transcode::audio::Become;
    let base = "in.mkv out --video 0 --starts 0 --codec h264 --audio 1";
    for (flags, codec) in [
        ("", Become::Aac),
        ("--audio-codec aac --audio-bitrate 128", Become::Aac),
        ("--audio-codec copy", Become::Copy),
        ("--audio-codec flac --channels 2", Become::Flac),
        ("--audio-codec alac --channels 6", Become::Alac),
    ] {
        let o = options(&args(&format!("{base} {flags}"))).unwrap();
        assert_eq!(o.audio.unwrap().codec, codec, "{flags}");
    }
    for flags in [
        // A copy is the stream as it is.
        "--audio-codec copy --channels 2",
        "--audio-codec copy --audio-bitrate 128",
        "--audio-codec copy --levels 1,1,0",
        // Without loss, the samples set the bit rate.
        "--audio-codec flac --audio-bitrate 128",
        "--audio-codec alac --audio-bitrate 128",
        "--audio-codec opus",
    ] {
        assert!(
            options(&args(&format!("{base} {flags}"))).is_none(),
            "{flags}"
        );
    }
    let without = "in.mkv out --video 0 --starts 0 --codec h264 --audio-codec copy";
    assert!(options(&args(without)).is_none());
}

#[test]
fn the_processors_pictures_are_processed_for_its_own_encoder() {
    let line = format!("{BASE} --api cpu --encoder cpu --height 720");
    let o = options(&args(&line)).unwrap();
    assert_eq!((o.api, o.encoder.choice), (Api::Cpu, Choice::Cpu));
    let scaled = Processing {
        scale: Some([1280, 720]),
        ..Processing::default()
    };
    assert!(check_api(&o, &scaled).is_ok());
    // Not for another's, nor VA-API's for it.
    for other in ["--api cpu --encoder vaapi", "--api vaapi --encoder cpu"] {
        let line = format!("{BASE} {other} --height 720");
        assert!(options(&args(&line)).is_none(), "{other}");
    }
}

/// Dolby Vision profile 5's pictures go through a Vulkan device or the processor whatever decodes
/// them, so every interface takes it with every encoder; a host's command takes it too.
#[cfg(feature = "dolby-vision-5")]
#[test]
fn profile_5_goes_with_every_decoder_and_encoder() {
    for api in ["auto", "vulkan", "vaapi", "nvdec", "cpu"] {
        for encoder in ["auto", "vulkan", "vaapi", "nvenc", "cpu"] {
            let asked = format!("--api {api} --encoder {encoder} --dolby-vision 5 --height 720");
            let o = options(&args(&format!("{BASE} --tonemap sdr {asked}"))).unwrap();
            assert!(check_api(&o, &o.processing).is_ok(), "{asked}");
            let source = format!("--video 0 --codec h264 --starts 0 --tonemap sdr {asked}");
            let (_, hosted) = crate::transcode::host_options(&args(&source)).unwrap();
            assert_eq!(hosted.processing, o.processing);
        }
    }
    // HDR10 has 10 bits.
    let o = options(&args(&format!("{BASE} --dolby-vision 5"))).unwrap();
    for (depth, code) in [(8, Some(4)), (10, None)] {
        let processing = Processing {
            depth: Some(depth),
            ..o.processing
        };
        assert_eq!(check_api(&o, &processing).err().map(|f| f.code), code);
    }
}

#[test]
fn an_explicit_vaapi_pair_can_resize_and_change_depth_only() {
    let line = format!("{BASE} --api vaapi --encoder vaapi");
    for resize in [
        "--height 720",
        "--scale 1280x720",
        "--device 0 --height 720",
    ] {
        let o = options(&args(&format!("{line} {resize}"))).unwrap();
        assert_eq!((o.api, o.encoder.choice), (Api::Vaapi, Choice::Vaapi));
        let mut resolved = o.processing;
        resolved.scale = Some([1280, 720]);
        resolved.depth = Some(8);
        assert!(check_api(&o, &resolved).is_ok());
        resolved.scale = Some([1279, 720]);
        assert!(check_api(&o, &resolved).is_err());
    }
    for bad in [
        "--height 721",
        "--scale 1279x720",
        "--matrix bt709",
        "--tonemap sdr",
        "--subtitles in.ass",
        "--height 720 --filter bicubic",
    ] {
        assert!(options(&args(&format!("{line} {bad}"))).is_none(), "{bad}");
    }
    let depth = Processing {
        depth: Some(8),
        ..Processing::default()
    };
    assert!(check_api(&options(&args(&line)).unwrap(), &depth).is_ok());
    for encoder in ["auto", "cpu", "vulkan"] {
        let o = options(&args(&format!("{BASE} --api vaapi --encoder {encoder}"))).unwrap();
        assert!(check_api(&o, &depth).is_err());
    }
}
