//! Draws any bytes as an ASS script with any bytes as its font. The first byte picks the font:
//! when even, the bytes after the next 0xFF are the font file and those before are the
//! script; when odd, the font is the committed Lato with bytes of the data written over it at
//! places the data picks, which reaches far deeper into the font crates than random bytes do.
//! Text that isn't a script is drawn as one event's text. Every event is drawn at a few times
//! and laid over a frame: nothing panics, and every picture lies inside the frame.
//!
//! Attached fonts are untrusted, and the font crates and `tiny-skia` can still panic on some
//! malformed fonts or paths, so the renderer catches panics around every call into them.
//! libFuzzer's panic hook aborts on any panic, caught or not, so this target puts its own hook
//! in front: a panic raised in Pieria's own code (its crates or this target) aborts at once,
//! and any other is left to unwind. That covers panics std raises on a font crate's behalf,
//! such as a capacity overflow, whose location is in std, not in the crate. A panic nothing
//! catches still ends the run: libFuzzer's wrapper aborts when the input's call unwinds.

#![no_main]

use std::sync::Once;

use libfuzzer_sys::fuzz_target;
use pieria_ass::{Renderer, blend};
use pieria_core::Limits;

const LATO: &[u8] = include_bytes!("../../crates/pieria-ass/tests/files/fonts/Lato-Regular.ttf");

const LIMITS: Limits = Limits {
    max_allocation: 4 << 20,
    max_elements: 1 << 16,
    max_depth: 32,
};

const HEADER: &str = "[Script Info]\nPlayResX: 640\nPlayResY: 360\nWrapStyle: 0\n\n[V4+ Styles]\n\
    Format: Name, Fontname, Fontsize, Outline, Shadow, Alignment\nStyle: Default,Lato,40,2,2,2\n\n\
    [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
    Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,";

/// Where Pieria's own code lives, by path.
const OWN_CODE: [&str; 2] = ["crates/pieria-", "fuzz_targets/"];

static HOOK: Once = Once::new();

fn install_hook() {
    HOOK.call_once(|| {
        let abort = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let own = info
                .location()
                .is_none_or(|l| OWN_CODE.iter().any(|c| l.file().contains(c)));
            if own {
                abort(info);
            }
        }));
    });
}

/// The font and the script text `data` gives.
fn split(data: &[u8]) -> (Vec<u8>, &[u8]) {
    let Some((&choice, rest)) = data.split_first() else {
        return (Vec::new(), data);
    };
    if choice % 2 == 0 {
        let at = rest.iter().position(|&b| b == 0xFF).unwrap_or(rest.len());
        let font = rest.get(at + 1..).unwrap_or_default().to_vec();
        return (font, &rest[..at]);
    }
    // Pairs of (place, byte) after the script, which ends at the first 0xFF.
    let at = rest.iter().position(|&b| b == 0xFF).unwrap_or(rest.len());
    let mut font = LATO.to_vec();
    for patch in rest.get(at + 1..).unwrap_or_default().as_chunks::<4>().0 {
        let place = u32::from_le_bytes([patch[0], patch[1], patch[2], 0]) as usize % font.len();
        font[place] = patch[3];
    }
    (font, &rest[..at])
}

fuzz_target!(|data: &[u8]| {
    install_hook();
    let (font, text) = split(data);
    let subtitles = match pieria_subs::read_file(text, &LIMITS) {
        Ok(subtitles) => subtitles,
        Err(_) => {
            let mut script = HEADER.to_owned();
            script.push_str(&String::from_utf8_lossy(text).replace(['\n', '\r'], " "));
            match pieria_subs::read_file(script.as_bytes(), &LIMITS) {
                Ok(subtitles) => subtitles,
                Err(_) => return,
            }
        }
    };
    let (width, height) = (160, 90);
    let Ok(mut renderer) = Renderer::new(&subtitles, vec![font], Some(LATO.to_vec()), width, height, &LIMITS)
    else {
        return;
    };
    let mut frame = vec![0u8; (width * height * 4) as usize];
    for time in [0, 250_000_000, 1_000_000_000, 4_000_000_000] {
        let Ok(images) = renderer.render(time) else {
            continue;
        };
        for image in &images {
            assert!(image.x >= 0 && image.y >= 0);
            assert!(image.x as u32 + image.width <= width && image.y as u32 + image.height <= height);
            assert_eq!(image.pixels.len(), (image.width * image.height * 4) as usize);
        }
        blend(&mut frame, width, height, &images);
    }
});
