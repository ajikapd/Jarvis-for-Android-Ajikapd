#!/usr/bin/env python3
"""Prepare fixed voice fixtures and replay the production Rust hearing path.

Run from jarvis-core after `cargo build --release -p jarvis-core --example voice_stage1`:
  python3 scripts/voice_stage1.py --out /tmp/opencode/jarvis-voice-stage1
Optional --baseline points to an ear_replay executable built before this stage (Pro/V3).
No live microphone is opened and no actions are executed. Generated WAVs are test fixtures.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import wave

ROOT = Path(__file__).resolve().parents[1]
RATE = 16000


def read(path):
    with wave.open(str(path)) as wav:
        assert (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) == (RATE, 1, 2)
        return wav.readframes(wav.getnframes())


def write(path, pcm):
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        wav.writeframes(pcm)


def prepare(out):
    cases = []
    for name, source, start, end, phrase in [
        ("joined", "wake_cmd.recovered.wav", 21.85, 28.0, "Джарвис, включи фонарик"),
        ("paused", "wake_pause.wav", 25.75, 33.0, "Джарвис … включи фонарик"),
        ("wake", "wake_only.wav", 1.6, 5.1, "Джарвис"),
    ]:
        pcm = read(ROOT / "corpus" / source)[round(start * RATE) * 2:round(end * RATE) * 2]
        if name == "wake":
            pcm += bytes(RATE * 5 * 2)  # let the existing 4 s no-command timeout expire
        write(out / f"{name}.wav", pcm)
        cases.append(dict(case=name, source=source, from_s=start, to_s=end, phrase=phrase))
    pcm = read(out / "joined.wav")
    write(out / "joined-zero-gap.wav", pcm[:round(2.8 * RATE) * 2] + pcm[round(3.0 * RATE) * 2:])
    cases.append(dict(case="joined-zero-gap", source="joined.wav", removed_s=[2.8, 3.0],
                      note="200 ms low-energy gap removed; synthetic edit, not a new human recording"))
    if shutil.which("espeak-ng") and shutil.which("ffmpeg"):
        chunks = []
        for index, phrase in enumerate(["Дарвин, включи фонарик", "Джазовый вечер", "Держись крепче",
                                        "Сервис временно недоступен", "Жарьте картошку", "Я же вас просил"]):
            raw, wav = out / f"similar-raw-{index}.wav", out / f"similar-{index}.wav"
            subprocess.run(["espeak-ng", "-v", "ru", "-s", "155", "-w", str(raw), phrase], check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            subprocess.run(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", "-i", str(raw),
                            "-ar", str(RATE), "-ac", "1", str(wav)], check=True)
            pcm = read(wav)
            start = sum(map(len, chunks)) / 2 / RATE + 2
            chunks.extend([bytes(RATE * 2 * 2), pcm, bytes(RATE * 5 * 2)])
            cases.append(dict(case="similar-negative", phrase=phrase, from_s=start,
                              to_s=start + len(pcm) / 2 / RATE, source="espeak-ng ru, speed 155"))
        write(out / "similar-negative.wav", b"".join(chunks))
    (out / "cases.json").write_text(json.dumps(cases, ensure_ascii=False, indent=2) + "\n")
    hashes = {str(path.relative_to(ROOT)): hashlib.sha256(path.read_bytes()).hexdigest()
              for path in [ROOT / "models/openwakeword/djarvis_v2.onnx", ROOT / "models/openwakeword/djarvis_v3.onnx",
                           ROOT / "models/asr/encoder.onnx", ROOT / "models/asr/decoder.onnx", ROOT / "models/asr/joiner.onnx"]}
    (out / "model-hashes.json").write_text(json.dumps(hashes, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/examples/voice_stage1")
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--prepare-only", action="store_true")
    parser.add_argument("--repeat", type=int, default=3)
    parser.add_argument("--variant", action="append", choices=["free", "pro", "free-v3-test"],
                        help="Repeat to compare explicit models; default remains Free/V2 and Pro/V3")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    prepare(args.out)
    if args.prepare_only:
        return
    assert args.binary.is_file(), "Build the voice_stage1 example first"
    fixtures = [args.out / f"{name}.wav" for name in ["wake", "paused", "joined", "joined-zero-gap"]]
    if (args.out / "similar-negative.wav").exists():
        fixtures.append(args.out / "similar-negative.wav")
    fixtures.extend([ROOT / "corpus/negative.wav", ROOT / "corpus/wake_cmd.recovered.wav"])
    summaries = []
    for fixture in fixtures:
        if args.baseline:
            result = subprocess.run([str(args.baseline.resolve()), str(fixture)], cwd=ROOT, capture_output=True, text=True)
            (args.out / f"before-{fixture.stem}.log").write_text(result.stdout + result.stderr)
            result.check_returncode()
        # free-v3-test uses HearingModels::for_free and overrides only its classifier path;
        # ASR, VAD, confirmation, sensitivity, and all other settings are identical to Free/V2.
        for variant in args.variant or ["free", "pro"]:
            chunk_sizes = [160, 1280, 4096] if fixture.stem in {"joined", "joined-zero-gap", "paused"} else [160]
            repeats = args.repeat if fixture.stem in {"joined", "joined-zero-gap", "paused", "wake"} else 1
            for size in chunk_sizes:
                for repeat in range(repeats):
                    result = subprocess.run([str(args.binary.resolve()), variant, str(fixture), str(size)],
                                            cwd=ROOT, capture_output=True, text=True)
                    (args.out / f"after-{variant}-{fixture.stem}-{size}-{repeat + 1}.jsonl").write_text(result.stdout + result.stderr)
                    result.check_returncode()
                    events = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
                    summary = next(e for e in events if e.get("stage") == "summary")
                    summary.update(fixture=fixture.name, repeat=repeat + 1)
                    summaries.append(summary)
                    print(json.dumps(summary, ensure_ascii=False), flush=True)
    (args.out / "summary.json").write_text(json.dumps(summaries, ensure_ascii=False, indent=2) + "\n")


if __name__ == "__main__":
    main()
