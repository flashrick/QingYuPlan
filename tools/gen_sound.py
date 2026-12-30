"""合成完成任务的音效,只用 Python 标准库。用法:python tools/gen_sound.py

- done.wav  完成任务:像木琴一样往上跳的四个音(G5 C6 E6 G6),最后落在一个亮的大三和弦上
- step.wav  勾掉一个子任务:轻轻的两个音,比完成任务的短、小声
"""

import math
import struct
import wave
from pathlib import Path

RATE = 44100
OUT = Path(__file__).resolve().parent.parent / "crates/app/resources"
G5, C6, E6, G6, C7 = 783.99, 1046.50, 1318.51, 1567.98, 2093.00
# 音色:(几倍频, 多响, 衰减快慢)。高的泛音很快消失,敲击感就来自它们
PARTIALS = [(1, 1.0, 1.0), (2, 0.22, 1.7), (3.93, 0.16, 4.5), (9.2, 0.05, 12)]


def note(buf, at, freq, gain, ring):
    """在 at 秒敲一下;ring 是衰减到约三分之一要多少秒"""
    start = int(at * RATE)
    for i in range(min(len(buf) - start, int(ring * 7 * RATE))):
        t = i / RATE
        attack = min(1.0, t / 0.003)
        s = sum(a * math.sin(2 * math.pi * freq * k * t) * math.exp(-t * d / ring) for k, a, d in PARTIALS if freq * k < 16000)
        buf[start + i] += gain * attack * s


def finish(buf, peak):
    # 很轻的回声,声音不干
    for delay, g in ((0.043, 0.20), (0.071, 0.14), (0.113, 0.08)):
        d = int(delay * RATE)
        for i in range(len(buf) - 1, d - 1, -1):
            buf[i] += g * buf[i - d]
    # 结尾收干净,不能有"啪"的一声
    fade = int(0.08 * RATE)
    for i in range(fade):
        buf[-1 - i] *= i / fade
    top = max(map(abs, buf))
    return [x / top * peak for x in buf]


def save(name, buf):
    with wave.open(str(OUT / name), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<h", round(x * 32767)) for x in buf))


done = [0.0] * int(1.25 * RATE)
for at, freq, gain, ring in [
    (0.00, G5, 0.70, 0.10),
    (0.08, C6, 0.80, 0.11),
    (0.16, E6, 0.85, 0.13),
    (0.25, G6, 0.90, 0.24),
    (0.25, C6, 0.45, 0.26),
    (0.25, E6, 0.40, 0.24),
    (0.33, C7, 0.30, 0.20),
]:
    note(done, at, freq, gain, ring)
save("done.wav", finish(done, 0.50))

step = [0.0] * int(0.42 * RATE)
note(step, 0.00, C6, 0.8, 0.045)
note(step, 0.055, E6, 0.8, 0.07)
save("step.wav", finish(step, 0.26))
print("已生成 done.wav、step.wav")
