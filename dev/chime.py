# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy", "soundfile"]
# ///
"""把颤音琴单音录音混成两段提示音，写到 sounds/。改了旋律或音量才需要重跑：

    uv run --script dev/chime.py <录音目录>

录音来自 VCSL（CC0，https://github.com/sgossner/VCSL），目录 Idiophones/Struck Idiophones/Vibraphone/Soft Mallets，
用到 Vibes_soft_{C3,E3,G3,B3,D4,C5}_v2_rr1_Main.wav，保持原文件名。文件名里的音高比实际低一个八度。
"""
import sys
from pathlib import Path

import numpy as np
import soundfile as sf

RATE = 44100
SECONDS = 2.8
PEAK = 0.5
# 录音时没开转盘，颤音在这里加：每秒几次、多深
TREMOLO = (5.2, 0.28)
# (什么时候敲, 录音, 力度)
TUNES = {
    # 实际音高 C4 E4 G4 C6：上行滚奏，最后高音点一下
    "done": [(0.0, "C3", 1.0), (0.09, "E3", 0.8), (0.18, "G3", 0.8), (0.30, "C5", 0.35)],
    # 实际音高 D5，再落到 B4 加 G4：像门铃，有人在等你
    "ask": [(0.0, "D4", 0.85), (0.34, "B3", 0.9), (0.34, "G3", 0.7)],
}


def note(folder: Path, name: str) -> np.ndarray:
    x, rate = sf.read(folder / f"Vibes_soft_{name}_v2_rr1_Main.wav", always_2d=True)
    assert rate == RATE and x.shape[1] == 2, name
    # 有的录音偏在一边，往中间收一半；各录音音量差很多，先拉平
    x = 0.5 * x + 0.5 * x.mean(axis=1, keepdims=True)
    return x / np.abs(x).max()


def mix(folder: Path, tune: list) -> np.ndarray:
    n = int(RATE * SECONDS)
    out = np.zeros((n, 2))
    for at, name, vel in tune:
        i, x = int(at * RATE), note(folder, name)[: n - int(at * RATE)]
        out[i : i + len(x)] += vel * x
    t = np.arange(n) / RATE
    # 真琴能响十几秒，提示音从 0.7 秒起慢慢收到零
    k = np.clip((t - 0.7) / (SECONDS - 0.7), 0, 1)
    fade = (0.5 + 0.5 * np.cos(np.pi * k)) ** 1.5
    wobble = 0.5 - 0.5 * np.cos(2 * np.pi * TREMOLO[0] * t[:, None] + np.array([0.0, 0.5]))
    out *= fade[:, None] * (1 - TREMOLO[1] * wobble)
    return out * PEAK / np.abs(out).max()


if __name__ == "__main__":
    dest = Path(__file__).resolve().parent.parent / "sounds"
    for name, tune in TUNES.items():
        sf.write(dest / f"{name}.wav", mix(Path(sys.argv[1]), tune), RATE, subtype="PCM_16")
