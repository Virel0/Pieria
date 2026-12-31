"""ffmpeg tuned for speed, for `compare.py --tuned`: the media server's command for a job with
faster options, each a guess at what someone who tunes ffmpeg would try. A variant counts only
where its answer is right too and its pictures no worse than Pieria's."""
import re

# What each metric may lose against Pieria's and still be called as good.
AS_GOOD = {"ssim": 0.0005, "vmaf": 0.25}
# How much more than the media server's command a variant may spend, as a share of its bytes.
SPENT = 0.02


def swapped(command, changes):
    """`command` with each argument that a pattern of `changes` matches rewritten; None if a
    pattern matches nothing."""
    args = [str(a) for a in command]
    for pattern, new in changes:
        done = [re.sub(pattern, new, a) for a in args]
        if done == args:
            return None
        args = done
    return args


def variants(commands):
    """The tuned forms of a job's ffmpeg commands, by name."""
    args = [str(a) for a in commands[-1]]
    rough = [(r"(?<![a-z_])scale=(-2:\d+|\d+:-?\d+)", r"scale=\1:flags=fast_bilinear")]
    tries = {"quick scaling": rough}
    if "libx264" in args or "libx265" in args:
        for preset in ("superfast", "ultrafast"):
            tries[preset] = [("^veryfast$", preset)]
            tries[f"{preset}, quick scaling"] = [("^veryfast$", preset), *rough]
    if any(a.endswith("_nvenc") for a in args):
        for preset in ("p1", "p2"):
            tries[f"preset {preset}"] = [("^p4$", preset)]
    if any("loudnorm" in a for a in args):
        tries["ebur128 as the meter"] = [("loudnorm=print_format=json", "ebur128=framelog=quiet")]
    made = {name: swapped(args, changes) for name, changes in tries.items()}
    if any(a.endswith("_vaapi") for a in args):
        at = next(n for n, a in enumerate(args) if a.endswith("_vaapi")) + 1
        # 7 is the fastest quality level Intel's driver has.
        for name, added in (("fastest level", ["-compression_level", "7"]),
                            ("four pictures in flight", ["-async_depth", "4"]),
                            ("both", ["-compression_level", "7", "-async_depth", "4"])):
            made[name] = [*args[:at], *added, *args[at:]]
    return {name: [*commands[:-1], command] for name, command in made.items() if command}


def spending(commands, share):
    """`commands` with the bit rate aimed at, not its cap, times `share`."""
    if share == 1.0:
        return commands
    args = list(commands[-1])
    at = args.index("-b:v") + 1
    args[at] = str(round(int(args[at]) * share))
    return [*commands[:-1], args]


def as_good(tuned, ours):
    """Whether a variant's pictures are no worse than Pieria's by any metric both have, of which
    there must be one."""
    return bool(tuned.keys() & ours.keys()) and all(tuned[key] >= ours[key] - lost for key, lost in AS_GOOD.items()
               if key in tuned and key in ours)
