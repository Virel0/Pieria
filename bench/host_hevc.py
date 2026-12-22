"""Check out-of-order host fMP4 reads against locally generated HEVC clips.

Run from Pieria with python3 bench/host_hevc.py after building pieria-cli.
Requires ffmpeg with libx265 and ffprobe. No network or library files.
"""
import argparse
import json
import struct
import subprocess
import tempfile
from pathlib import Path
from threading import Timer


def served(binary, path, *args):
    """Serve reads with the same traffic and output ceilings as a host."""
    with path.open("rb") as source, subprocess.Popen(
        [binary, *map(str, args)], stdin=-1, stdout=-1, stderr=-1, env={}
    ) as child:
        timer = Timer(45, child.kill)
        timer.start()
        try:
            size = path.stat().st_size
            child.stdin.write(struct.pack(">Q", size))
            child.stdin.flush()
            total = 0
            for reads in range(4097):
                kind = child.stdout.read(1)
                if kind == b"J":
                    data = child.stdout.read(16 * 1024 * 1024 + 1)
                    assert 0 < len(data) <= 16 * 1024 * 1024 and child.wait() == 0
                    return data, dict(reads=reads, input_bytes=total, output_bytes=len(data))
                if kind != b"R":
                    raise RuntimeError(child.stderr.read(256))
                offset, count = struct.unpack(">QI", child.stdout.read(12))
                total += count
                assert reads < 4096 and total <= 32 * 1024 * 1024
                assert offset + count <= size and 0 < count <= 262144
                source.seek(offset)
                chunk = source.read(count)
                assert len(chunk) == count
                child.stdin.write(chunk)
                child.stdin.flush()
            raise RuntimeError("read ceiling exceeded")
        finally:
            timer.cancel()


FF = ["ffmpeg", "-nostdin", "-v", "error", "-xerror"]


def fingerprint(path):
    output = subprocess.check_output([
        *FF, "-i", path, "-map", "0:v:0", "-fps_mode", "passthrough", "-f", "framemd5", "-"
    ])
    return [row.split(b",")[-1] for row in output.splitlines() if row.startswith(b"0,")]


def check(binary, directory, extension, transfer, open_gop, audio_codec):
    path = directory / f"{transfer}-{open_gop}-{audio_codec}.{extension}"
    params = f"pools=1:frame-threads=1:log-level=error:open-gop={int(open_gop)}:scenecut=0:repeat-headers=1"
    if transfer == "smpte2084":
        params += (":master-display=G(13250,34500)B(7500,3000)R(34000,16000)"
                   "WP(15635,16450)L(10000000,1):max-cll=1000,400")
    subprocess.run([
        *FF, "-f", "lavfi", "-i", "testsrc2=size=256x144:rate=24:duration=8",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=8",
        "-vf", f"format=yuv420p10le,setparams=color_primaries=bt2020:color_trc={transfer}:colorspace=bt2020nc:range=tv",
        "-pix_fmt", "yuv420p10le", "-color_primaries", "bt2020", "-colorspace", "bt2020nc",
        "-color_trc", transfer, "-c:v", "libx265", "-preset", "ultrafast", "-g", "24",
        "-x265-params", params, "-c:a", audio_codec, "-ac", "2" if audio_codec == "aac" else "6", path
    ], check=True)
    keys = json.loads(served(binary, path, "keyframes-source", 0)[0])["keyframes"]
    times = [key["pts_ns"] for key in keys][::2]
    assert len(times) == 4
    init, _ = served(binary, path, "init-source", 0, 1)
    assert b"hvcC" in init and b"nclx" in init
    reference = fingerprint(path)
    parts = []
    stats = []
    for index in reversed(range(len(times))):
        start = times[index] if index else "first"
        end = times[index + 1] if index + 1 < len(times) else "end"
        part, row = served(binary, path, "fragment-source", 0, 1, start, end, index + 1)
        isolated = directory / "seek.mp4"
        isolated.write_bytes(init + part)
        # Open GOPs can store the last few pictures after the next CRA.
        # Check the first visible frame after every seek and every following
        # picture, then check every frame across uninterrupted boundaries.
        pictures = fingerprint(isolated)
        row["isolated_frames"] = len(pictures)
        assert (44 <= len(pictures) <= 48) if open_gop else len(pictures) == 48
        assert pictures == reference[48 * index:48 * index + len(pictures)]
        parts.insert(0, part)
        stats.insert(0, row)
    combined = directory / "all.mp4"
    combined.write_bytes(init + b"".join(parts))
    pictures = fingerprint(combined)
    assert len(pictures) == 192 and pictures == reference
    def audio_packets(file):
        return subprocess.check_output([
            "ffprobe", "-v", "error", "-select_streams", "a:0", "-show_packets",
            "-show_entries", "packet=data_hash", "-show_data_hash", "sha256",
            "-of", "json", file
        ])
    def hashes(file):
        return [p["data_hash"] for p in json.loads(audio_packets(file))["packets"]]
    audio = hashes(combined)
    assert audio and audio == hashes(path)
    subprocess.run([*FF, "-i", combined, "-map", "0:a", "-f", "null", "-"], check=True)
    probe = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_streams",
        "-read_intervals", "%+#4", "-show_frames", "-of", "json", combined
    ]))
    stream = probe["streams"][0]
    assert stream["color_transfer"] == transfer and stream["color_primaries"] == "bt2020"
    assert stream["color_space"] == "bt2020nc" and stream["pix_fmt"] == "yuv420p10le"
    if transfer == "smpte2084":
        metadata = {d["side_data_type"] for frame in probe["frames"]
                    for d in frame.get("side_data_list", [])}
        assert {"Mastering display metadata", "Content light level metadata"} <= metadata
    print(json.dumps(dict(container=extension, transfer=transfer, codec=audio_codec, open_gop=open_gop, segments=stats,
                          video_frames=len(pictures), audio_packets=len(audio))), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pieria", default="target/debug/pieria")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        for suffix in ("mp4", "mkv"):
            for trc in ("smpte2084", "arib-std-b67"):
                for opened in (False, True):
                    check(args.pieria, Path(temp), suffix, trc, opened, "aac")
            for codec in ("ac3", "eac3"):
                check(args.pieria, Path(temp), suffix, "smpte2084", False, codec)
