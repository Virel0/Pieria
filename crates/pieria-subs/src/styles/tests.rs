use super::*;

fn script(lines: &[&str]) -> Script {
    Script {
        header: lines.iter().map(|l| (*l).to_owned()).collect(),
        trailer: Vec::new(),
    }
}

#[test]
fn reads_flags_through_the_format_line() {
    let script = script(&[
        "[V4+ Styles]",
        "Format: Name, Fontname, Bold, Italic, Underline",
        "Style: Default,Arial,0,-1,0",
        "Style: All,Arial,1,1,1",
        "[Events]",
        "Style: Not,Arial,1,1,1",
    ]);
    let styles = read(&script);
    let italic = Flags {
        italic: true,
        ..Flags::default()
    };
    assert_eq!(find(&styles, "Default"), italic);
    assert!(find(&styles, "*All").bold && find(&styles, "All").underline);
    assert_eq!(
        find(&styles, "Not"),
        italic,
        "unknown styles fall back to Default"
    );
    let ssa = script_ssa();
    assert!(find(&read(&ssa), "Default").bold);
    assert_eq!(find(&[], "Default"), Flags::default());
}

fn script_ssa() -> Script {
    script(&[
        "[V4 Styles]",
        "Format: Name, Fontname, Fontsize, PrimaryColour, TertiaryColour, Bold, Alignment",
        "Style: Default,Lato,24,16777215,&H80000000,-1,6",
    ])
}

#[test]
fn reads_every_column_of_a_style() {
    let script = script(&[
        "[V4+ Styles]",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
        "Style: Sign,Lato,52.5,&H0000FFFF,&H000000FF,&H00102030,&H80000000,-1,0,0,1,95,105,\
         1.5,0,1,2.5,1,8,10,20,30,0",
        "Style: Odd,Lato,big,&Hxyz,,0,0,0,0,0,0,100,100,0,0,1,-2,0,12,0,0,0,1",
    ]);
    let styles = styles(&script);
    let sign = &styles[0];
    assert_eq!(sign.name, "Sign");
    assert_eq!(sign.font_name, "Lato");
    assert_eq!(sign.font_size, 52.5);
    assert_eq!(
        (sign.primary, sign.secondary, sign.outline_colour, sign.back),
        (0xFFFF, 0xFF, 0x10_2030, 0x8000_0000)
    );
    assert!(sign.bold && !sign.italic && !sign.underline && sign.strike_out);
    assert_eq!(
        (sign.scale_x, sign.scale_y, sign.spacing),
        (95.0, 105.0, 1.5)
    );
    assert_eq!((sign.outline, sign.shadow, sign.alignment), (2.5, 1.0, 8));
    assert_eq!((sign.margin_l, sign.margin_r, sign.margin_v), (10, 20, 30));
    let odd = &styles[1];
    assert_eq!(odd.font_size, 18.0, "a size that isn't a number");
    assert_eq!(odd.primary, 0, "a colour without digits");
    assert_eq!(odd.outline, 0.0, "a negative outline");
    assert_eq!(odd.alignment, 2, "an alignment past 9");
    let ssa = &styles_of_ssa()[0];
    assert_eq!((ssa.font_size, ssa.primary), (24.0, 0xFF_FFFF));
    assert_eq!(ssa.outline_colour, 0x8000_0000, "SSA's TertiaryColour");
    assert_eq!(ssa.alignment, 8, "SSA's 6 is top centre");
}

fn styles_of_ssa() -> Vec<Style> {
    styles(&script_ssa())
}

#[test]
fn turns_ssa_alignments_into_keypad_numbers() {
    let keypad: Vec<Option<u8>> = [1, 2, 3, 5, 6, 7, 9, 10, 11, 0, 4]
        .into_iter()
        .map(from_ssa_alignment)
        .collect();
    let want = [1, 2, 3, 7, 8, 9, 4, 5, 6].map(Some);
    assert_eq!(keypad[..9], want);
    assert_eq!(keypad[9..], [None, None]);
}

#[test]
fn reads_colours_as_ass_writes_them() {
    assert_eq!(colour("&H00FF8000&"), 0x00FF_8000);
    assert_eq!(colour("&HFF&"), 0xFF);
    assert_eq!(colour("H80"), 0x80);
    assert_eq!(
        colour("&h1A2B3C4D5E"),
        0x1A2B_3C4D,
        "digits past eight are ignored"
    );
    assert_eq!(colour("255"), 255);
    assert_eq!(colour("-1"), 0xFFFF_FFFF);
    assert_eq!(colour("&H"), 0);
    assert_eq!(colour("red"), 0);
}

#[test]
fn reads_the_script_info() {
    let read = |lines: &[&str]| info(&script(lines));
    let full = read(&[
        "[Script Info]",
        "PlayResX: 1920",
        "playresy:1080",
        "WrapStyle: 2",
        "ScaledBorderAndShadow: Yes",
        "[V4+ Styles]",
        "PlayResX: 7",
    ]);
    assert_eq!(
        full,
        Info {
            play_res_x: 1920,
            play_res_y: 1080,
            wrap_style: 2,
            scaled_border_and_shadow: true,
        }
    );
    let none = read(&["[Script Info]", "WrapStyle: 9", "ScaledBorderAndShadow: no"]);
    assert_eq!((none.play_res_x, none.play_res_y), (384, 288));
    assert_eq!(none.wrap_style, 0);
    assert!(!none.scaled_border_and_shadow);
    let res = |x: &str, y: &str| {
        let i = read(&["[Script Info]", x, y]);
        (i.play_res_x, i.play_res_y)
    };
    assert_eq!(res("PlayResX: 640", ""), (640, 480));
    assert_eq!(res("PlayResX: 1280", ""), (1280, 1024));
    assert_eq!(res("", "PlayResY: 720"), (960, 720));
    assert_eq!(res("", "PlayResY: 1024"), (1280, 1024));
    assert_eq!(res("PlayResX: 0", "PlayResY: x"), (384, 288));
}

#[test]
fn reads_the_ycbcr_matrix() {
    let read = |value: &str| ycbcr_matrix(&script(&["[Script Info]", value]));
    assert_eq!(
        read(""),
        YcbcrMatrix::Bt601 { full_range: false },
        "missing"
    );
    assert_eq!(read("YCbCr Matrix: None"), YcbcrMatrix::Video);
    assert_eq!(
        read("YCbCr Matrix: TV.601"),
        YcbcrMatrix::Bt601 { full_range: false }
    );
    assert_eq!(
        read("ycbcr matrix:pc.601"),
        YcbcrMatrix::Bt601 { full_range: true }
    );
    assert_eq!(
        read("YCbCr Matrix: TV.709"),
        YcbcrMatrix::Bt709 { full_range: false }
    );
    assert_eq!(
        read("YCbCr Matrix: PC.709"),
        YcbcrMatrix::Bt709 { full_range: true }
    );
    assert_eq!(
        read("YCbCr Matrix: TV.FCC"),
        YcbcrMatrix::Fcc { full_range: false }
    );
    assert_eq!(
        read("YCbCr Matrix: PC.240M"),
        YcbcrMatrix::Smpte240m { full_range: true }
    );
    for unknown in [
        "YCbCr Matrix: Bogus",
        "YCbCr Matrix: TV.2020",
        "YCbCr Matrix: XX.709",
    ] {
        assert_eq!(
            read(unknown),
            YcbcrMatrix::Bt601 { full_range: false },
            "{unknown}"
        );
    }
    let elsewhere = ycbcr_matrix(&script(&["[V4+ Styles]", "YCbCr Matrix: None"]));
    assert_eq!(elsewhere, YcbcrMatrix::Bt601 { full_range: false });
}
