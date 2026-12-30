//! The kinds of file told apart, what each is for, and the names files of each kind go by.

use pieria_probe::Container;

/// What a file's bytes are. Each kind is told by the signature its format's own published
/// description gives, or by one observed in files the format's own tools wrote
/// (`docs/observations/file-signatures.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Kind {
    /// Matroska.
    Matroska,
    /// WebM.
    #[cfg_attr(feature = "serde", serde(rename = "webm"))]
    WebM,
    /// MP4 or another brand of the ISO base media file format.
    Mp4,
    /// A piece of a fragmented MP4 file, without the header the pieces share.
    Mp4Segment,
    /// QuickTime.
    #[cfg_attr(feature = "serde", serde(rename = "quicktime"))]
    QuickTime,
    /// An MPEG transport stream.
    #[cfg_attr(feature = "serde", serde(rename = "mpegts"))]
    MpegTs,
    /// An MPEG program stream.
    #[cfg_attr(feature = "serde", serde(rename = "mpegps"))]
    MpegPs,
    /// Ogg.
    Ogg,
    /// AVI.
    Avi,
    /// Microsoft's Advanced Systems Format, WMV's and WMA's.
    Asf,
    /// Flash Video.
    Flv,
    /// IVF, a plain wrapper for VP8, VP9 and AV1.
    Ivf,
    /// Video without a container: MPEG start codes, or AV1's temporal units.
    VideoStream,
    /// FLAC.
    Flac,
    /// WAV, RF64 or BW64.
    Wave,
    /// AIFF or AIFF-C.
    Aiff,
    /// WavPack.
    #[cfg_attr(feature = "serde", serde(rename = "wavpack"))]
    WavPack,
    /// Monkey's Audio.
    Ape,
    /// Musepack.
    Musepack,
    /// MPEG audio of any layer.
    Mp3,
    /// AAC in ADTS frames.
    Adts,
    /// AC-3.
    Ac3,
    /// E-AC-3.
    Eac3,
    /// DTS.
    Dts,
    /// TrueHD.
    #[cfg_attr(feature = "serde", serde(rename = "truehd"))]
    TrueHd,
    /// SubRip.
    #[cfg_attr(feature = "serde", serde(rename = "subrip"))]
    SubRip,
    /// ASS or SSA.
    Ass,
    /// WebVTT.
    #[cfg_attr(feature = "serde", serde(rename = "webvtt"))]
    WebVtt,
    /// Blu-ray's picture subtitles in a file of their own.
    Pgs,
    /// JPEG.
    Jpeg,
    /// PNG.
    Png,
    /// GIF.
    Gif,
    /// WebP.
    #[cfg_attr(feature = "serde", serde(rename = "webp"))]
    WebP,
    /// Windows bitmap.
    Bmp,
    /// TIFF.
    Tiff,
    /// AVIF.
    Avif,
    /// HEIF or HEIC.
    Heif,
    /// JPEG XL.
    JpegXl,
    /// SVG, which can hold scripts.
    Svg,
    /// TrueType.
    #[cfg_attr(feature = "serde", serde(rename = "truetype"))]
    TrueType,
    /// OpenType with CFF outlines.
    #[cfg_attr(feature = "serde", serde(rename = "opentype"))]
    OpenType,
    /// Several fonts in one file.
    FontCollection,
    /// WOFF.
    Woff,
    /// WOFF2.
    Woff2,
    /// EPUB.
    Epub,
    /// PDF.
    Pdf,
    /// A Mobipocket or Kindle book.
    Mobipocket,
    /// FictionBook.
    FictionBook,
    /// `DjVu`.
    #[cfg_attr(feature = "serde", serde(rename = "djvu"))]
    DjVu,
    /// A ZIP archive of pictures and what describes them.
    ComicArchive,
    /// An Office document in a ZIP archive.
    OfficeDocument,
    /// An HTML page.
    Html,
    /// Text of no kind named here.
    Text,
    /// A Windows program or library.
    WindowsProgram,
    /// A Linux or other Unix program or library.
    Elf,
    /// A program or library for Apple's systems.
    MachO,
    /// A compiled Java class.
    JavaClass,
    /// A Java archive.
    JavaArchive,
    /// A WebAssembly module.
    #[cfg_attr(feature = "serde", serde(rename = "webassembly"))]
    WebAssembly,
    /// A Windows shortcut.
    WindowsShortcut,
    /// A shortcut to a web address, as Windows saves one.
    InternetShortcut,
    /// A shortcut to a web address, as a `.webloc` file holds one.
    WebLocation,
    /// A Linux desktop's launcher.
    DesktopEntry,
    /// A script: text that names its interpreter, starts as a script of its language does, or
    /// has a script's extension.
    Script,
    /// A Debian package.
    DebianPackage,
    /// An RPM package.
    RpmPackage,
    /// An Apple installer package or another XAR archive.
    MacPackage,
    /// An Android package.
    AndroidPackage,
    /// A Windows app package.
    WindowsAppPackage,
    /// Microsoft's compound file, which Windows Installer packages and Office documents before
    /// 2007 both are; which of them isn't told.
    CompoundFile,
    /// An ISO 9660 disc image.
    Iso9660,
    /// A UDF disc image.
    Udf,
    /// An Apple disk image.
    AppleDiskImage,
    /// A virtual hard disk (VHD).
    Vhd,
    /// A virtual hard disk (VHDX).
    Vhdx,
    /// A ZIP archive of none of the kinds above.
    Zip,
    /// A RAR archive, a comic's (`.cbr`) too: its list isn't read.
    Rar,
    /// A 7z archive, a comic's (`.cb7`) too.
    #[cfg_attr(feature = "serde", serde(rename = "7z"))]
    SevenZip,
    /// A tar archive, a comic's (`.cbt`) too.
    Tar,
    /// Data compressed by gzip.
    Gzip,
    /// Data compressed by bzip2.
    Bzip2,
    /// Data compressed by xz.
    Xz,
    /// Data compressed by Zstandard.
    Zstandard,
    /// A Windows cabinet.
    Cabinet,
    /// Nothing: the file has no bytes.
    Empty,
    /// None of these.
    Unknown,
}

/// What a kind of file is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Group {
    /// Film, television and music.
    Media,
    /// Subtitles.
    Subtitle,
    /// Pictures.
    Picture,
    /// Fonts.
    Font,
    /// Books.
    Book,
    /// Comics.
    Comic,
    /// Pages, papers and other documents.
    Document,
    /// Plain text.
    Text,
    /// Programs and libraries of machine or byte code.
    Program,
    /// Files that open something else.
    Shortcut,
    /// Text a system or program runs.
    Script,
    /// Packages that install software.
    Installer,
    /// Images of discs and disks.
    DiskImage,
    /// Archives and compressed files.
    Archive,
    /// None of these, or not told.
    Other,
}

impl Group {
    /// Whether files of this group, found in or after a media file's data, are worth naming
    /// however small they are.
    pub(crate) fn is_foreign(self) -> bool {
        matches!(
            self,
            Self::Program
                | Self::Shortcut
                | Self::Script
                | Self::Installer
                | Self::DiskImage
                | Self::Archive
                | Self::Document
        )
    }
}

/// Every kind with a use or a name: its group and the extensions its files have.
#[rustfmt::skip]
const KINDS: &[(Kind, Group, &[&str])] = &[
    (Kind::Matroska, Group::Media, &["mkv", "mka", "mks", "mk3d"]),
    (Kind::WebM, Group::Media, &["webm", "weba", "mkv", "mka"]),
    (Kind::Mp4, Group::Media, &["mp4", "m4v", "m4a", "m4b", "m4r", "mov", "qt", "3gp", "3g2", "m4s", "cmfv", "cmfa"]),
    (Kind::Mp4Segment, Group::Media, &["m4s", "cmfv", "cmfa"]),
    (Kind::QuickTime, Group::Media, &["mov", "qt", "mp4", "m4v", "m4a"]),
    (Kind::MpegTs, Group::Media, &["ts", "m2ts", "mts", "m2t", "tp", "trp", "mpg", "mpeg"]),
    (Kind::MpegPs, Group::Media, &["mpg", "mpeg", "vob", "evo", "m2p", "ps", "sub"]),
    (Kind::Ogg, Group::Media, &["ogg", "oga", "ogv", "ogx", "opus", "spx"]),
    (Kind::Avi, Group::Media, &["avi", "divx"]),
    (Kind::Asf, Group::Media, &["wmv", "wma", "asf"]),
    (Kind::Flv, Group::Media, &["flv", "f4v"]),
    (Kind::Ivf, Group::Media, &["ivf"]),
    (Kind::VideoStream, Group::Media, &["h264", "264", "avc", "h265", "265", "hevc", "m1v", "m2v", "m4v", "mpv", "mpg", "mpeg", "vc1", "obu", "av1"]),
    (Kind::Flac, Group::Media, &["flac"]),
    (Kind::Wave, Group::Media, &["wav", "wave", "w64", "bw64", "rf64"]),
    (Kind::Aiff, Group::Media, &["aiff", "aif", "aifc"]),
    (Kind::WavPack, Group::Media, &["wv", "wvc"]),
    (Kind::Ape, Group::Media, &["ape"]),
    (Kind::Musepack, Group::Media, &["mpc", "mp+"]),
    (Kind::Mp3, Group::Media, &["mp3", "mp2", "mp1", "mpa"]),
    (Kind::Adts, Group::Media, &["aac", "adts"]),
    (Kind::Ac3, Group::Media, &["ac3", "eac3", "ec3"]),
    (Kind::Eac3, Group::Media, &["eac3", "ec3", "ac3"]),
    (Kind::Dts, Group::Media, &["dts", "dtshd", "dtsma"]),
    (Kind::TrueHd, Group::Media, &["thd", "truehd", "mlp"]),
    (Kind::SubRip, Group::Subtitle, &["srt", "txt"]),
    (Kind::Ass, Group::Subtitle, &["ass", "ssa"]),
    (Kind::WebVtt, Group::Subtitle, &["vtt", "webvtt"]),
    (Kind::Pgs, Group::Subtitle, &["sup"]),
    (Kind::Jpeg, Group::Picture, &["jpg", "jpeg", "jpe", "jfif"]),
    (Kind::Png, Group::Picture, &["png"]),
    (Kind::Gif, Group::Picture, &["gif"]),
    (Kind::WebP, Group::Picture, &["webp"]),
    (Kind::Bmp, Group::Picture, &["bmp", "dib"]),
    (Kind::Tiff, Group::Picture, &["tif", "tiff"]),
    (Kind::Avif, Group::Picture, &["avif"]),
    (Kind::Heif, Group::Picture, &["heic", "heif", "hif"]),
    (Kind::JpegXl, Group::Picture, &["jxl"]),
    (Kind::Svg, Group::Picture, &["svg"]),
    (Kind::TrueType, Group::Font, &["ttf", "otf"]),
    (Kind::OpenType, Group::Font, &["otf", "ttf"]),
    (Kind::FontCollection, Group::Font, &["ttc", "otc", "ttf", "otf"]),
    (Kind::Woff, Group::Font, &["woff"]),
    (Kind::Woff2, Group::Font, &["woff2"]),
    (Kind::Epub, Group::Book, &["epub"]),
    (Kind::Pdf, Group::Book, &["pdf"]),
    (Kind::Mobipocket, Group::Book, &["mobi", "azw", "azw3", "prc"]),
    (Kind::FictionBook, Group::Book, &["fb2"]),
    (Kind::DjVu, Group::Book, &["djvu", "djv"]),
    (Kind::ComicArchive, Group::Comic, &["cbz", "zip"]),
    (Kind::OfficeDocument, Group::Document, &["docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "odt", "ods", "odp"]),
    (Kind::Html, Group::Document, &["html", "htm", "xhtml"]),
    (Kind::Text, Group::Text, &["txt", "nfo", "md", "log", "xml", "json", "csv", "cue", "m3u", "m3u8", "idx", "sub", "smi", "ttml", "sfv", "md5"]),
    (Kind::WindowsProgram, Group::Program, &["exe", "dll", "scr", "sys", "ocx", "cpl", "com", "pif"]),
    (Kind::Elf, Group::Program, &["elf", "so", "bin", "run", "appimage"]),
    (Kind::MachO, Group::Program, &["dylib", "bundle"]),
    (Kind::JavaClass, Group::Program, &["class"]),
    (Kind::JavaArchive, Group::Program, &["jar", "war"]),
    (Kind::WebAssembly, Group::Program, &["wasm"]),
    (Kind::WindowsShortcut, Group::Shortcut, &["lnk"]),
    (Kind::InternetShortcut, Group::Shortcut, &["url"]),
    (Kind::WebLocation, Group::Shortcut, &["webloc"]),
    (Kind::DesktopEntry, Group::Shortcut, &["desktop"]),
    (Kind::Script, Group::Script, &["bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "hta", "reg", "sh", "bash", "zsh", "command", "py", "pl", "rb", "php", "scpt", "applescript"]),
    (Kind::DebianPackage, Group::Installer, &["deb"]),
    (Kind::RpmPackage, Group::Installer, &["rpm"]),
    (Kind::MacPackage, Group::Installer, &["pkg", "xar"]),
    (Kind::AndroidPackage, Group::Installer, &["apk"]),
    (Kind::WindowsAppPackage, Group::Installer, &["appx", "msix", "appxbundle", "msixbundle"]),
    (Kind::CompoundFile, Group::Other, &["msi", "msp", "doc", "xls", "ppt"]),
    (Kind::Iso9660, Group::DiskImage, &["iso", "img"]),
    (Kind::Udf, Group::DiskImage, &["iso", "img", "udf"]),
    (Kind::AppleDiskImage, Group::DiskImage, &["dmg"]),
    (Kind::Vhd, Group::DiskImage, &["vhd"]),
    (Kind::Vhdx, Group::DiskImage, &["vhdx"]),
    (Kind::Zip, Group::Archive, &["zip"]),
    (Kind::Rar, Group::Archive, &["rar", "cbr"]),
    (Kind::SevenZip, Group::Archive, &["7z", "cb7"]),
    (Kind::Tar, Group::Archive, &["tar", "cbt"]),
    (Kind::Gzip, Group::Archive, &["gz", "tgz"]),
    (Kind::Bzip2, Group::Archive, &["bz2", "tbz2"]),
    (Kind::Xz, Group::Archive, &["xz", "txz"]),
    (Kind::Zstandard, Group::Archive, &["zst", "tzst"]),
    (Kind::Cabinet, Group::Archive, &["cab"]),
];

/// Extensions read as another group's than the first kind that has them: a comic's archives.
const COMICS: [&str; 3] = ["cbr", "cb7", "cbt"];

impl Kind {
    /// What files of this kind are for.
    pub fn group(self) -> Group {
        KINDS
            .iter()
            .find(|(k, ..)| *k == self)
            .map_or(Group::Other, |&(_, group, _)| group)
    }

    /// Whether a file of this kind goes by `extension`, in lower case; `None` for an extension
    /// not known here, which says nothing.
    pub fn fits(self, extension: &str) -> Option<bool> {
        let mut known = false;
        for (kind, _, extensions) in KINDS {
            if extensions.contains(&extension) {
                if *kind == self {
                    return Some(true);
                }
                known = true;
            }
        }
        known.then_some(false)
    }

    /// Whether a file of this kind is what `media_type` says; `None` for a type not known here.
    /// The types' names are IANA's and those writers used before there were any.
    pub(crate) fn fits_type(self, media_type: &str) -> Option<bool> {
        let media_type = media_type.trim().to_ascii_lowercase();
        let one = |kind| Some(self == kind);
        match media_type.as_str() {
            "image/jpeg" | "image/jpg" | "image/pjpeg" => one(Self::Jpeg),
            "image/png" | "image/x-png" => one(Self::Png),
            "image/gif" => one(Self::Gif),
            "image/webp" => one(Self::WebP),
            "image/bmp" | "image/x-ms-bmp" | "image/x-bmp" => one(Self::Bmp),
            "image/tiff" => one(Self::Tiff),
            "image/avif" => one(Self::Avif),
            "image/svg+xml" => one(Self::Svg),
            "image/heic" | "image/heif" => one(Self::Heif),
            "application/pdf" => one(Self::Pdf),
            "application/zip" => one(Self::Zip),
            "application/x-truetype-font"
            | "application/x-font-ttf"
            | "application/x-font-truetype"
            | "application/x-font-otf"
            | "application/x-font-opentype"
            | "application/x-font"
            | "application/font-sfnt"
            | "application/font-woff"
            | "application/vnd.ms-opentype" => Some(self.group() == Group::Font),
            t if t.starts_with("font/") => Some(self.group() == Group::Font),
            t if t.starts_with("image/") => Some(self.group() == Group::Picture),
            // Anything written out, but not a script or a shortcut, which are text too.
            t if t.starts_with("text/") => {
                Some(matches!(self.group(), Group::Text | Group::Subtitle))
            }
            _ => None,
        }
    }
}

/// What a file named with `extension`, in lower case, says it's for.
pub(crate) fn claimed(extension: &str) -> Option<Group> {
    if COMICS.contains(&extension) {
        return Some(Group::Comic);
    }
    // Subtitles come under this name too, but it promises no more than text.
    if extension == "txt" {
        return Some(Group::Text);
    }
    KINDS
        .iter()
        .find(|(_, _, extensions)| extensions.contains(&extension))
        .map(|&(_, group, _)| group)
}

/// The container the probe read, as a kind.
pub(crate) fn of_container(container: Container) -> Kind {
    match container {
        Container::Matroska => Kind::Matroska,
        Container::WebM => Kind::WebM,
        Container::Mp4 => Kind::Mp4,
        Container::QuickTime => Kind::QuickTime,
        Container::MpegTs => Kind::MpegTs,
        Container::MpegPs => Kind::MpegPs,
        Container::Ogg => Kind::Ogg,
        Container::Avi => Kind::Avi,
        Container::Asf => Kind::Asf,
        Container::Flac => Kind::Flac,
        Container::Wave => Kind::Wave,
        Container::Aiff => Kind::Aiff,
        Container::WavPack => Kind::WavPack,
        Container::Ape => Kind::Ape,
        Container::Musepack => Kind::Musepack,
        Container::Mp3 => Kind::Mp3,
        Container::Adts => Kind::Adts,
        Container::Ac3 => Kind::Ac3,
        Container::Eac3 => Kind::Eac3,
        Container::Dts => Kind::Dts,
        Container::TrueHd => Kind::TrueHd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_but_the_last_two_is_listed_once() {
        for (i, (kind, ..)) in KINDS.iter().enumerate() {
            assert!(!KINDS[..i].iter().any(|(k, ..)| k == kind), "{kind:?}");
        }
        for (_, _, extensions) in KINDS {
            assert!(extensions.iter().all(|e| *e == e.to_ascii_lowercase()));
        }
    }

    #[test]
    fn an_extension_fits_claims_or_says_nothing() {
        assert_eq!(Kind::Matroska.fits("mkv"), Some(true));
        assert_eq!(Kind::Zip.fits("m2ts"), Some(false));
        assert_eq!(Kind::Unknown.fits("mkv"), Some(false));
        assert_eq!(Kind::Matroska.fits("part"), None);
        assert_eq!(claimed("m2ts"), Some(Group::Media));
        assert_eq!(claimed("cbr"), Some(Group::Comic));
        assert_eq!(claimed("exe"), Some(Group::Program));
        assert_eq!(claimed("txt"), Some(Group::Text));
        assert_eq!(claimed("part"), None);
    }
}
