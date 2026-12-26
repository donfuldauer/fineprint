#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
"""Measures how close this version sounds to the web version. Nobody listens here: these are numbers.

  node tools/export/audio.mjs --reference <dir>/web
  tools/export/audio_check.py <dir>              plays what is missing in <dir>/godot, then compares
  tools/export/audio_check.py <dir> --loops      also the seam of every loop file

Needs numpy, ffmpeg, xvfb-run and `godot` on the path."""
import json
import pathlib
import re
import subprocess
import sys

import numpy as np

HERE = pathlib.Path(__file__).resolve().parent
PROJECT = HERE.parent.parent
BANDS = [(20, 60), (60, 200), (200, 500), (500, 2000), (2000, 5000), (5000, 10000), (10000, 20000)]
SR = 48000


def load(path):
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f", "f32le", "-ar", str(SR), "-ac", "2", "-"], capture_output=True, check=True).stdout
    return np.frombuffer(raw, "<f4").reshape(-1, 2).astype(float)


def db(power):
    return 10 * np.log10(np.asarray(power) + 1e-14)


def loudness(x):
    """Integrated loudness of ITU-R BS.1770, in LUFS."""
    out = subprocess.run(["ffmpeg", "-hide_banner", "-f", "f32le", "-ar", str(SR), "-ac", "2", "-i", "-", "-af", "ebur128", "-f", "null", "-"], input=x.astype("<f4").tobytes(), capture_output=True).stderr.decode()
    return float(re.findall(r"I:\s+(-?[\d.]+) LUFS", out)[-1])


def spectrum(x, n=8192):
    window = np.hanning(n)
    blocks = [np.abs(np.fft.rfft(x[o:o + n] * window[:, None], axis=0)) ** 2 for o in range(0, len(x) - n, n // 2)]
    power, f = np.mean(blocks, axis=0).sum(1), np.fft.rfftfreq(n, 1 / SR)
    return db([power[(f >= a) & (f < b)].sum() for a, b in BANDS]) - db((n * n) * 0.375 / 2 * 2)


def envelope(x, seconds=0.1):
    n = int(seconds * SR)
    return db((x[:len(x) // n * n] ** 2).reshape(-1, n, 2).mean(1).mean(1))


def align(a, b):
    """Shifts b, which starts later by an unknown time, onto a."""
    n = 1 << 21
    fa, fb = np.fft.rfft(a.sum(1)[:n // 2], n), np.fft.rfft(b.sum(1)[:n // 2], n)
    lag = int(np.argmax(np.fft.irfft(fb * np.conj(fa), n)[:SR * 3]))
    b = b[lag:]
    n = min(len(a), len(b))
    return a[:n], b[:n], lag


def play(job, folder):
    out = folder / "godot" / job["path"]
    if out.exists():
        return out
    out.parent.mkdir(exist_ok=True)
    movie = out.with_suffix(".avi")
    subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 64x64x24", "godot", "--path", PROJECT, "--rendering-method", "gl_compatibility", "--resolution", "64x64", "--fixed-fps", "20",
                    "--disable-vsync", "--write-movie", movie, "--script", "res://tools/export/audio_check.gd", "--", job["path"]], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", movie, "-vn", "-c:a", "copy", out], check=True)
    movie.unlink()
    return out


def compare(job, folder):
    a, b, lag = load(folder / "web" / job["path"]), load(play(job, folder)), 0
    if job["what"] == "ambience":
        a, b = a[5 * SR:], b[6 * SR:]
        n = min(len(a), len(b))
        a, b = a[:n], b[:n]
    else:
        a, b, lag = align(a, b)
    la, lb = loudness(a), loudness(b)
    ea, eb = envelope(a), envelope(b)
    heard = np.maximum(ea, eb) > -55
    off = np.abs(ea - eb)[heard]
    bands = np.round(spectrum(b) - spectrum(a), 1)
    print(f"{job['path']:18} LUFS {la:6.1f} {lb:6.1f}  peak {db((a ** 2).max()):5.1f} {db((b ** 2).max()):5.1f}  clipped {int((np.abs(b) >= 0.999).sum())}"
          f"  100 ms level off by {np.median(off):.2f} (95 %: {np.percentile(off, 95):.2f}) dB  bands {bands}  lag {lag / SR:.3f}")
    return a, b


def loops():
    """Decodes each loop and looks at the seam: last sample to loop point, against the usual step."""
    for file in sorted((PROJECT / "audio").rglob("*.ogg.import")):
        offset = float(re.search(r"loop_offset=(.*)", file.read_text())[1])
        if not offset:
            continue
        x, at = load(str(file)[:-7]), int(offset * SR)
        step = np.abs(np.diff(x[at - SR // 2:at + SR // 2], axis=0)).max()
        a, b = x[at - SR // 4:at], x[-SR // 4:]
        same = db(((a - b) ** 2).mean()) - db((a ** 2).mean())
        print(f"{str(file.relative_to(PROJECT))[6:-7]:26} loop {offset:7.2f} to {len(x) / SR:7.2f} s  seam {np.abs(x[at] - x[-1]).max():.5f}  usual step up to {step:.5f}"
              f"  level {db((a ** 2).mean()):6.1f} dB, both ends differ by {same:6.1f} dB")


if __name__ == "__main__":
    target = pathlib.Path(sys.argv[1]).resolve()
    for entry in json.loads((HERE / "audio_check.json").read_text()):
        if entry["what"] != "chain":
            compare(entry, target)
    if "--loops" in sys.argv:
        loops()
