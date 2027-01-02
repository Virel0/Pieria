//! What each command may open, from its arguments, as the command itself reads them: its inputs, what
//! it writes, whether it loads a graphics driver, and what else it reads. Arguments that aren't
//! understood give nothing, and a command this doesn't know is refused every file.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::gpu_decode::{Api, Options as DecodeOptions};
use crate::transcode::encoders::{Choice, VideoCodec};
use crate::transcode::options::{Format, Options as TranscodeOptions};
use crate::transcode::{matroska, mp4};
use crate::{
    aac, audio_check, black_frames, check, convert, decode, encode, gpu_encode, input, level,
    loudness, mp3, nmr, nvenc, opus, pcm, remux, silence, ssim, subtitles, transcode, trickplay,
};

/// What a command may open.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Access {
    /// Files opened before the lock and handed on.
    pub(super) inputs: Vec<OsString>,
    /// Whether each of them is opened once: it needs nothing more allowed, not even itself.
    pub(super) once: bool,
    /// Files and folders read by name.
    pub(super) read: Vec<PathBuf>,
    pub(super) output: Output,
    /// Whether a graphics driver is loaded, which needs files and devices of its own.
    pub(super) gpu: bool,
}

/// What a command writes, beside standard output.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Output {
    #[default]
    None,
    /// The file at a path, written there.
    File(PathBuf),
    /// The file at a path, written under other names beside it and renamed once whole.
    Renamed(PathBuf, Vec<PathBuf>),
    /// The same for a copy into Matroska, under the first free one of its temporary names.
    Copy(PathBuf),
    /// Files in a folder that's there already.
    Folder(PathBuf),
    /// Files in a folder made if it isn't there.
    MadeFolder(PathBuf),
    /// Files in a folder made for this job alone.
    PrivateFolder(PathBuf),
}

/// What tells how many threads a job may use: the processors free and their cores
/// (`Threads::free`), and the share a container has (`std::thread::available_parallelism`).
const PROCESSORS: [&str; 6] = [
    "/proc/stat",
    "/proc/loadavg",
    "/sys/devices/system/cpu",
    "/proc/self/cgroup",
    "/proc/self/mountinfo",
    "/sys/fs/cgroup",
];

/// What the command `args` ask for may open.
pub(super) fn of(args: &[OsString]) -> Access {
    let Some((command, rest)) = args.split_first() else {
        return Access::default();
    };
    let command = command.to_str().unwrap_or_default();
    // These read one file on one thread, and an app may start many: nothing is allowed for threads.
    let single = match command {
        "probe" | "keyframes" | "packets" => rest.first(),
        "check" => check::file(rest).map(|(_, path)| path),
        "identify" => rest.iter().find(|a| *a != "--full"),
        _ => None,
    };
    if let Some(file) = single {
        return Access {
            once: true,
            ..Access::reading([file])
        };
    }
    let Some(mut access) = asked(command, rest) else {
        return Access::default();
    };
    if command != "fonts" && command != "subtitles" {
        access.read.extend(PROCESSORS.map(PathBuf::from));
    }
    access
}

/// What `command` may open for its arguments, `None` where they aren't understood.
fn asked(command: &str, args: &[OsString]) -> Option<Access> {
    let file = |path: OsString| Output::File(path.into());
    Some(match command {
        "fonts" => match args {
            [file, dir] => Access::reading([file]).writing(Output::Folder(dir.into())),
            _ => Access::reading(args.first()),
        },
        "subtitles" => {
            let o = subtitles::options(args)?;
            let folder = o.folder().map(|d| Output::Folder(d.into()));
            Access::reading([o.path]).writing(folder.unwrap_or_default())
        }
        "loudness" => Access::hearing(loudness::files(args)),
        "silence" => Access::hearing([silence::options(args)?.path]),
        "audio-check" => Access {
            // Opened by the command, which doesn't wait for a pipe as opening it here would.
            read: vec![audio_check::parse(args)?.1.into()],
            ..Access::default()
        },
        "pcm" => Access::hearing([&pcm::options(args)?.input]),
        "ssim" => Access::reading(ssim::options(args)?.files),
        "nmr" => Access::reading(nmr::options(args).ok()?.files),
        "level" => {
            let o = level::options(args)?;
            Access::hearing([&o.input]).writing(file(o.output))
        }
        "convert" => {
            let (input, output) = converted(args)?;
            Access::hearing([&input]).writing(file(output))
        }
        "remux" if remux::matroska::wanted(args) => {
            let o = remux::matroska::options(args)?;
            Access::reading([&o.file]).writing(Output::Copy(o.out))
        }
        "remux" => {
            let o = remux::options(args)?;
            Access::reading([&o.file]).writing(Output::MadeFolder(o.dir))
        }
        "decode" => {
            let o = decode::options(args)?;
            Access::reading([&o.input]).writing(file(o.output))
        }
        "gpu" => Access::default().on_a_gpu(true),
        "gpu-encode" => {
            let o = gpu_encode::options(args)?;
            let access = Access::reading([&o.input]).writing(file(o.output));
            access.on_a_gpu(true)
        }
        "nvenc-encode" => {
            let o = nvenc::options(args)?;
            let access = Access::reading([&o.input]).writing(file(o.output));
            access.on_a_gpu(true)
        }
        "gpu-decode" => gpu_decode(crate::gpu_decode::options(args)?),
        "trickplay" => {
            let o = trickplay::options(args)?;
            let access = Access::reading([&o.input]).writing(Output::Folder(o.dir));
            access.on_a_gpu(o.api != Api::Cpu)
        }
        "black-frames" => {
            let o = black_frames::options(args)?;
            Access::reading([&o.input]).on_a_gpu(o.api != Api::Cpu)
        }
        "transcode" => {
            let o = transcode::options::options(args)?;
            let gpu = transcodes_on_a_gpu(&o);
            let access = Access::hearing([&o.file]).burning(o.subtitles, o.fonts);
            access.on_a_gpu(gpu).writing(match o.format {
                Some(Format::Mp4) => Output::Renamed(o.dir.clone(), mp4::parts(&o.dir)),
                Some(Format::Mkv) => Output::Renamed(o.dir.clone(), matroska::parts(&o.dir)),
                _ => Output::MadeFolder(o.dir),
            })
        }
        "transcode-source" => {
            let (_, o) = transcode::host_options(args)?;
            let access = Access::default().on_a_gpu(transcodes_on_a_gpu(&o));
            access.writing(Output::PrivateFolder(o.dir))
        }
        // The rest take no file: a source's bytes come through pipes already open.
        _ => return None,
    })
}

/// `convert`'s input and output, as the format asked for reads its arguments.
fn converted(args: &[OsString]) -> Option<(OsString, OsString)> {
    if encode::wanted(args) {
        encode::options(args).map(|o| (o.input, o.output))
    } else if mp3::wanted(args) {
        mp3::options(args).map(|o| (o.input, o.output))
    } else if aac::wanted(args) {
        aac::options(args).map(|o| (o.input, o.output))
    } else if opus::wanted(args) {
        opus::options(args).map(|o| (o.input, o.output))
    } else if convert::flac::wanted(args) {
        convert::flac::options(args).map(|o| (o.input, o.output))
    } else {
        convert::parse(args).ok().map(|o| (o.input, o.output))
    }
}

fn gpu_decode(o: DecodeOptions) -> Access {
    Access::reading([&o.input])
        .burning(o.subtitles, o.fonts)
        .writing(Output::File(o.output.into()))
        .on_a_gpu(o.api != Api::Cpu)
}

/// Whether any of a transcode may be a GPU's work: all but one that decodes and encodes on the
/// processor by name, with nothing done to its pictures that a GPU would be looked for to do. The
/// bit depth may be the source's, which isn't known yet.
fn transcodes_on_a_gpu(o: &TranscodeOptions) -> bool {
    let named = (o.api, o.encoder.choice) == (Api::Cpu, Choice::Cpu);
    let eight_bits = o.depth == Some(8) || o.encoder.codec == VideoCodec::H264;
    let stays = o.processing.stays() && (o.processing.matrix.is_none() || eight_bits);
    !(named && stays)
}

impl Access {
    fn reading<'a>(inputs: impl IntoIterator<Item = &'a OsString>) -> Self {
        Self {
            inputs: inputs.into_iter().cloned().collect(),
            ..Self::default()
        }
    }

    /// [`Access::reading`] for a command that decodes sound: with a WavPack file's correction file.
    fn hearing<'a>(inputs: impl IntoIterator<Item = &'a OsString>) -> Self {
        let mut access = Self::reading(inputs);
        let corrections = access.inputs.iter().filter_map(input::correction_path);
        access.read = corrections.map(PathBuf::from).collect();
        access
    }

    fn writing(self, output: Output) -> Self {
        Self { output, ..self }
    }

    fn on_a_gpu(self, gpu: bool) -> Self {
        Self { gpu, ..self }
    }

    /// With the subtitles to burn in, the fonts given for them and the system's.
    fn burning(mut self, subtitles: Option<OsString>, fonts: Option<OsString>) -> Self {
        if let Some(subtitles) = subtitles {
            self.inputs.push(subtitles);
            self.read.extend(fonts.map(PathBuf::from));
            self.read.extend(pieria_ass::system_folders());
        }
        self
    }
}

#[cfg(test)]
mod tests;
