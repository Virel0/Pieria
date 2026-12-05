//! Writes the chunks Melete's copy job would get for an MP4 file with H.264 video and one
//! audio stream: `hls_chunks INPUT.mp4 OUTPUT_DIR` makes `c0.ts`, `c1.ts`… there, one per
//! video keyframe, for comparing with ffmpeg's HLS output.

#[path = "../tests/common/mod.rs"]
mod common;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let (Some(input), Some(dir)) = (args.next(), args.next()) else {
        return Err("usage: hls_chunks INPUT.mp4 OUTPUT_DIR".into());
    };
    let bytes = std::fs::read(input)?;
    let (setups, frames) = common::read_mp4(&bytes);
    let dir = std::path::PathBuf::from(dir);
    for (i, chunk) in common::write_chunks(&setups, &frames).iter().enumerate() {
        std::fs::write(dir.join(format!("c{i}.ts")), chunk)?;
    }
    Ok(())
}
