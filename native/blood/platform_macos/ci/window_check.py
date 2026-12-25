#!/usr/bin/env python3
"""Plays platform's test clip in the streamer's own window and looks for it on the screen.

usage: window_check.py PARITY_PROGRAM PICTURE.png. The clip is a gray square, shown in the middle of a black window.
Metal on the hosted Apple silicon Macs never says that a frame reached the screen, not even for the simplest program,
so the streamer cannot report there that playback started and `PARITY_PROGRAM window` alone fails."""
import subprocess, sys, tempfile, time


def pixels(picture):
    with tempfile.NamedTemporaryFile(suffix=".bmp") as file:
        subprocess.run(["sips", "-s", "format", "bmp", picture, "--out", file.name], check=True, stdout=subprocess.DEVNULL)
        data = open(file.name, "rb").read()
    start, width, height = (int.from_bytes(data[at:at + 4], "little", signed=True) for at in (10, 18, 22))
    size = int.from_bytes(data[28:30], "little") // 8
    row = (width * size + 3) // 4 * 4
    return lambda x, y: tuple(data[start + (height - 1 - y if height > 0 else y) * row + x * size:][:3])


program, picture = sys.argv[1:3]
player = subprocess.Popen([program, "window"], stdout=subprocess.PIPE, text=True)
time.sleep(5)
subprocess.run(["screencapture", "-x", picture], check=True)
said, _ = player.communicate(timeout=60)
print(said)
at = pixels(picture)
inside, beside = at(330, 235), at(60, 235)
print(f"inside the clip {inside}, beside it {beside}")
gray = max(inside) - min(inside) <= 4 and 110 <= inside[0] <= 145
errors = [line for line in said.splitlines() if line.startswith("problem:") and "first picture" not in line]
sys.exit(not gray or max(beside) > 8 or bool(errors) or "frames: 0 " in said)
