"""Prints, for each test file, what ffmpeg's decoder made of it: the name, channels, sample
rate, samples per channel, and the FNV-1a 64 hash of its samples, interleaved in ffmpeg's
channel order, as 32-bit little-endian integers (24-bit samples shifted up by 8)."""
import subprocess

for name in ["stereo16.thd", "surround24.thd", "mono44.thd", "stereo192.thd", "stereo16.mka"]:
    # A raw stream this short needs its format named.
    given = ["-f", "truehd"] if name.endswith(".thd") else []
    probe = subprocess.run(["ffprobe", "-v", "error"] + given + ["-show_entries",
                            "stream=channels,sample_rate", "-of", "csv=p=0", name],
                           capture_output=True, check=True, text=True).stdout.split(",")
    rate, channels = int(probe[0]), int(probe[1])
    data = subprocess.run(["ffmpeg", "-v", "error"] + given + ["-i", name, "-c:a", "pcm_s32le",
                           "-f", "s32le", "-"], capture_output=True, check=True).stdout
    h = 0xCBF29CE484222325
    for byte in data:
        h = ((h ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    print(name, channels, rate, len(data) // 4 // channels, "%016x" % h)
