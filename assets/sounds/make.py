"""Makes Glint's two sounds: `needs-you.ogg`, a rising two-note chime for a chat that needs the
person, and `done.ogg`, one gentle falling note for a turn that ended.

    python3 assets/sounds/make.py

Needs numpy and ffmpeg (with libvorbis). The sounds are synthesized here, so they are
Glint's own: mono, 48 kHz, each under half a second, peaking at -10 dBFS so they sit
softly beside other apps' sounds. Tune the parameters below and run it again; don't edit
the .ogg files by hand.
"""
import os
import subprocess
import sys
import tempfile
import wave

import numpy as np

RATE = 48000
HERE = os.path.dirname(os.path.abspath(__file__))


def tone(freq, length, start=0.0, glide=0.0, level=1.0):
    t = np.arange(int(RATE * length)) / RATE
    f = freq * (1.0 + glide * t / length)
    phase = 2 * np.pi * np.cumsum(f) / RATE
    # A warm tone: the fundamental, a soft octave and a faint fifth above it.
    samples = np.sin(phase) + 0.25 * np.sin(2 * phase) + 0.08 * np.sin(3 * phase)
    attack = np.minimum(1.0, t / 0.008)
    decay = np.exp(-t * 7.5)
    return start, level * samples * attack * decay


def render(parts, length):
    out = np.zeros(int(RATE * length))
    for start, samples in parts:
        at = int(RATE * start)
        end = min(len(out), at + len(samples))
        out[at:end] += samples[: end - at]
    # Fade the tail to silence and set the peak at -10 dBFS.
    fade = int(RATE * 0.04)
    out[-fade:] *= np.linspace(1.0, 0.0, fade)
    out *= 10 ** (-10 / 20) / np.max(np.abs(out))
    return out


def write_ogg(name, samples):
    with tempfile.TemporaryDirectory() as scratch:
        wav = os.path.join(scratch, name + ".wav")
        with wave.open(wav, "wb") as f:
            f.setnchannels(1)
            f.setsampwidth(2)
            f.setframerate(RATE)
            f.writeframes((samples * 32767).astype("<i2").tobytes())
        subprocess.run(
            ["ffmpeg", "-v", "error", "-y", "-i", wav, "-c:a", "libvorbis", "-q:a", "4",
             os.path.join(HERE, name + ".ogg")],
            check=True,
        )


def main():
    # needs-you: E5 then A5, the second a little louder: "look here".
    needs = render([tone(659.25, 0.30), tone(880.0, 0.28, start=0.11, level=1.1)], 0.42)
    # done: one A5 that settles a fourth down as it fades: "finished".
    done = render([tone(880.0, 0.36, glide=-0.25, level=1.0)], 0.38)
    write_ogg("needs-you", needs)
    write_ogg("done", done)
    return 0


if __name__ == "__main__":
    sys.exit(main())
