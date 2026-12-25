"""Says how good a call was: how late, sharp and fluid pictures were, and how late and clear the voice was.

    python score.py <film.yuv> <ffmpeg with libvmaf> <results>...

Needs numpy, scipy, soundfile, pesq and speechmos.
"""

import json
import os
import subprocess
import sys
import tempfile
import threading

import numpy as np
import soundfile
from pesq import NoUtterancesError, pesq
from scipy.signal import correlate, resample_poly
from speechmos import plcmos

WIDTH, HEIGHT, PACE = 1280, 720, 30
SIZE = WIDTH * HEIGHT * 3 // 2
# Before this, a call still finds out how much fits through.
SETTLED = 10


def pictures(path):
    """The place of each picture in the file, by when it was seen."""
    kind = np.dtype([("n", "<u4"), ("filmed", "<f8"), ("seen", "<f8"), ("width", "<u4"), ("height", "<u4")])
    found = []
    with open(path, "rb") as file:
        while head := file.read(kind.itemsize):
            it = np.frombuffer(head, kind)[0]
            size = int(it["width"]) * int(it["height"]) * 3 // 2
            found.append((float(it["seen"]), float(it["filmed"]), int(it["n"]), int(it["width"]), int(it["height"]), file.tell()))
            file.seek(size, os.SEEK_CUR)
    return sorted(found)


def vmaf(ffmpeg, film, path, shown):
    """How close what was on the screen at each moment is to what was filmed then."""
    film = np.memmap(film, np.uint8, "r")
    count = film.size // SIZE

    def original(n):
        at = n % (2 * count - 2)
        at = at if at < count else 2 * count - 2 - at
        return film[at * SIZE : (at + 1) * SIZE]

    # Each size in turn is made as large as the film. What stays on the screen for longer is only made larger once.
    with tempfile.TemporaryDirectory(dir=os.path.dirname(path)) as place, open(path, "rb") as file:
        log = os.path.join(place, "log.json")
        raw = ["-f", "rawvideo", "-pix_fmt", "yuv420p", "-r", str(PACE)]
        pipes = [os.path.join(place, name) for name in ("seen", "filmed")]
        for pipe in pipes:
            os.mkfifo(pipe)
        size = f"{WIDTH}x{HEIGHT}"
        command = [ffmpeg, "-v", "error", *raw, "-s", size, "-i", pipes[0], *raw, "-s", size, "-i", pipes[1]]
        # The corner with the number says nothing about quality.
        cut = f"crop={WIDTH}:{HEIGHT - 32}:0:32"
        graph = f"[0]{cut}[a];[1]{cut}[b];[a][b]libvmaf=log_fmt=json:log_path={log}:n_threads=4"
        running = subprocess.Popen([*command, "-lavfi", graph, "-f", "null", "-"])

        def write_filmed():
            with open(pipes[1], "wb") as filmed:
                for _, n, _ in shown:
                    filmed.write(original(n))

        # ffmpeg reads from one of them before it opens the other.
        threading.Thread(target=write_filmed).start()
        with open(pipes[0], "wb") as seen:
            last, large = None, None
            for _, _, picture in shown:
                if picture != last:
                    _, _, _, width, height, at = last = picture
                    file.seek(at)
                    large = file.read(width * height * 3 // 2)
                    if (width, height) != (WIDTH, HEIGHT):
                        grow = [ffmpeg, "-v", "error", *raw, "-s", f"{width}x{height}", "-i", "-", "-vf"]
                        grow += [f"scale={WIDTH}:{HEIGHT}:flags=bicubic", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"]
                        large = subprocess.run(grow, input=large, stdout=subprocess.PIPE, check=True).stdout
                seen.write(large)
        assert running.wait() == 0
        with open(log) as said:
            return np.array([frame["metrics"]["vmaf"] for frame in json.load(said)["frames"]])


def score_pictures(ffmpeg, film, path, seconds):
    all_of_them = pictures(path)
    times = np.array([it[0] for it in all_of_them])
    late = np.array([it[0] - it[1] for it in all_of_them])
    settled = times > SETTLED * 1000
    if not settled.any():
        return {"a second": 0.0}
    middle = float(np.median(late[settled]))
    gaps = np.diff(times)
    pauses = gaps[(gaps > 200) & settled[1:]]
    # What is on the screen at each moment, and what was filmed as long before as pictures take at that time. When the
    # picture stands still, both move apart.
    shown, last = [], -1
    for slot in range(seconds * PACE):
        now = slot * 1000 / PACE
        while last + 1 < len(all_of_them) and all_of_them[last + 1][0] <= now:
            last += 1
        near = late[(times > now - 1000) & (times < now + 1000)]
        if last >= 0:
            behind = np.median(near) if near.size else middle
            due = (now - behind) * PACE / 1000
            n = all_of_them[last][2]
            # Nobody sees whether a picture comes one picture earlier or later than the others.
            if not -1 < due - n < 2:
                n = min(max(int(due), 0), seconds * PACE)
            shown.append((slot, n, all_of_them[last]))
    good = vmaf(ffmpeg, film, path, shown)
    at = np.array([slot for slot, _, _ in shown]) / PACE
    heights = np.array([picture[4] for _, _, picture in shown])
    return {
        "picture late": middle,
        "95 %": float(np.percentile(late[settled], 95)),
        "a second": float(settled.sum() / (seconds - SETTLED)),
        "paused s": float(pauses.sum() / 1000),
        "height": int(np.median(heights[at > SETTLED])),
        "vmaf 0-5 s": float(good[at < 5].sum() / (5 * PACE)),
        "vmaf": float(good[at >= SETTLED].mean()),
        "vmaf worst": float(np.percentile(good[at >= SETTLED], 5)),
    }


def score_sound(path):
    if os.path.exists(path + "/sound.wav"):
        both, rate = soundfile.read(path + "/sound.wav")
    else:
        both, rate = np.fromfile(path + "/sound.f32", np.float32).reshape(-1, 2), 48000
    said, heard = (np.clip(resample_poly(side, 1, 3), -1, 1) for side in both.T)
    rate //= 3
    late, clear, natural = [], [], []
    # As long as one of the recordings, which all have a pause at the end.
    for begin in range(8, len(said) // rate - 9, 8):
        one = said[begin * rate : (begin + 8) * rate]
        other = heard[begin * rate : (begin + 9) * rate]
        match = correlate(other, one[: 7 * rate], "valid", "fft")
        at = int(np.argmax(match))
        late.append(at * 1000 / rate)
        other = other[at : at + len(one)]
        try:
            clear.append(pesq(rate, one[: len(other)], other, "wb"))
        except NoUtterancesError:
            clear.append(1.0)
        natural.append(plcmos.run(other.astype(np.float32), sr=rate)["plcmos"])
    return {"voice late": float(np.median(late)), "pesq": float(np.mean(clear)), "plcmos": float(np.mean(natural))}


film, ffmpeg, *results = sys.argv[1:]
for path in results:
    score = score_sound(path) | score_pictures(ffmpeg, film, path + "/pictures", 39)
    with open(path + "/score.json", "w") as file:
        json.dump(score, file, indent=1)
    print(os.path.basename(path), ", ".join(f"{name} {value:.4g}" for name, value in score.items()), flush=True)
