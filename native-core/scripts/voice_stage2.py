#!/usr/bin/env python3
"""Compare stock V2/V3 on the same Rust hearing path, without executing commands.

Run from jarvis-core after building the existing `wake_bench` and `voice_stage1` examples.
The fixed synthetic regression WAV is kept in scripts/fixtures/voice_stage2.
This script scores wake acceptance; use voice_stage1.py for full command/ASR replay.
The project corpus contains the owner's voice, not a multi-speaker evaluation set.
V3's training script already used its development portion: never call that an independent test.
All generated audio stays below --out; corpus/ and production settings are never changed.
"""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import wave

ROOT = Path(__file__).resolve().parents[1]
RATE = 16000
SIMILAR_SHA256 = "8608c7cc3ab8d76518741ddf15af9aa93b35fa419b60f19a19f494f0288a7363"
SIMILAR_PHRASES = ["Дарвин, включи фонарик", "Джазовый вечер", "Держись крепче",
                   "Сервис временно недоступен", "Жарьте картошку", "Я же вас просил"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def dump(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")


def audio(path):
    with wave.open(str(path), "rb") as wav:
        assert (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) == (RATE, 1, 2), path
        return wav.readframes(wav.getnframes())


def clip(path, pcm, intervals):
    data = b"".join(pcm[round(a * RATE) * 2:round(b * RATE) * 2] for a, b in intervals)
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
        wav.writeframes(data)
    return len(data) / (RATE * 2)


def prepare(out, regression):
    source = ROOT / "corpus"
    labels = list(csv.reader((source / "align.tsv").open(), delimiter="\t"))
    full = out / "full"
    full.mkdir(exist_ok=True)
    # ASR-derived matches in TV speech are not intentional wake calls.
    full_rows = [row if not row[0].startswith("negative") else
                 [row[0], row[1], row[2], "-", "-", "ambient-negative"] for row in labels]
    (full / "labels.tsv").write_text("".join("\t".join(row) + "\n" for row in full_rows))
    splits = []
    for name, last in [("wake_cmd.recovered.wav", 5), ("wake_pause.wav", 2),
                       ("far.wav", 2), ("wake_only.wav", 2)]:
        positives = sorted([row for row in labels if row[0] == name and row[4] != "-"],
                           key=lambda row: float(row[4]))
        cut = max(0, float(positives[-last][1]) - 0.3)
        pcm = audio(source / name)
        duration = len(pcm) / (RATE * 2)
        for split, start, end in [("tuning", 0, cut), ("control", cut, duration)]:
            folder = out / split
            folder.mkdir(exist_ok=True)
            filename = f"{split}_{name.replace('.recovered', '')}"
            clip(folder / filename, pcm, [(start, end)])
            split_rows = []
            for row in positives:
                a, b, ws, we = map(float, row[1:5])
                if a >= start and b <= end:
                    split_rows.append([filename, *(f"{x-start:.5f}" for x in [a, b, ws, we]), row[5]])
            splits.append({"file": filename, "split": split, "source": name,
                           "source_sha256": digest(source / name), "source_interval_s": [start, end],
                           "sha256": digest(folder / filename), "automatic_labels": len(split_rows)})
            with (folder / "labels.tsv").open("a") as handle:
                handle.write("".join("\t".join(row) + "\n" for row in split_rows))
    for name, cut in [("negative.wav", 60), ("negative_long.wav", 360)]:
        pcm = audio(source / name)
        duration = len(pcm) / (RATE * 2)
        for split, intervals in [("tuning", [(0, 13), (18, cut)] if name == "negative.wav" else [(0, cut)]),
                                 ("control", [(cut, duration)])]:
            folder = out / split
            filename = f"{split}_{name}"
            seconds = clip(folder / filename, pcm, intervals)
            with (folder / "labels.tsv").open("a") as handle:
                handle.write(f"{filename}\t0\t{seconds:.5f}\t-\t-\tambient-negative\n")
            splits.append({"file": filename, "split": split, "source": name,
                           "source_intervals_s": intervals, "duration_s": seconds,
                           "sha256": digest(folder / filename)})
    assert digest(regression) == SIMILAR_SHA256, "stage 1 regression recording differs"
    shutil.copyfile(regression, out / "similar-negative.wav")
    dump(out / "regression.json", {"sha256": SIMILAR_SHA256, "phrases": SIMILAR_PHRASES,
                                   "duration_s": len(audio(regression)) / (RATE * 2),
                                   "source": "stage 1: eSpeak NG 1.52.0, ru, speed 155",
                                   "stratum": "synthetic regression; never household background"})
    dump(out / "split-manifest.json", {
        "definition": "training/wake/prepare.py EVAL_LAST and negative 60s/360s cutoffs",
        "training_overlap": "development portions were used for V3 training; control is the existing holdout",
        "speakers": "one owner recording protocol; no new multi-speaker recordings supplied",
        "boundary_quality": "ASR-derived align.tsv; no independent manual word boundaries",
        "splits": splits,
    })


def strata(data):
    """Keep household recordings separate from synthetic negatives and unlabelled positives."""
    household = [row for row in data["files"] if Path(row["path"]).name.startswith(
        ("negative", "tuning_negative", "control_negative"))]
    synthetic = [row for row in data["files"] if Path(row["path"]).name == "similar-negative.wav"]
    positives = [row for row in data["files"] if row["expected"]]
    return {"expected_automatic_labels": sum(row["expected"] for row in positives),
            "found_automatic_labels": sum(row["found"] for row in positives),
            "household_seconds": sum(row["seconds"] for row in household),
            "household_false_activations": sum(row["false_accepts"] for row in household),
            "synthetic_seconds": sum(row["seconds"] for row in synthetic),
            "synthetic_false_activations": sum(row["false_accepts"] for row in synthetic),
            "unmatched_hits_on_positive_files": sum(row["false_accepts"] for row in positives),
            "latency_against_automatic_boundary_ms": data["latency_from_word_end_ms"]}


def run_bench(out, name, model, files, labels, threshold=None):
    target = out / f"{name}-{model}.json"
    cmd = [str(ROOT / "target/release/examples/wake_bench"), "--backend", "oww",
           "--labels", str(labels), "--json", str(target)]
    if model == "v2":
        cmd.append("--v2")
    if threshold is not None:
        cmd.extend(["--threshold", str(threshold)])
    cmd.extend(map(str, files))
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    (out / f"{name}-{model}.log").write_text(proc.stdout + proc.stderr)
    proc.check_returncode()
    data = json.loads(target.read_text())
    assert data["classifier"] == f"djarvis_{model}.onnx", data["classifier"]
    row = {"command_argv": cmd, "classifier": data["classifier"], "threshold": threshold or 0.5,
           "configuration": {key: data[key] for key in ["backend", "model", "sensitivity", "patience",
                                                       "speech_gate", "asr_check", "positive_early_tolerance_ms"]},
           "voiceprint_used": False,
           "summary": strata(data)}
    print(json.dumps({"run": name, "model": model, **row["summary"]}, ensure_ascii=False), flush=True)
    return row


def prompt_counts(out, model):
    """A missing ASR word label must not silently remove a real prompted far-field attempt."""
    data = json.loads((out / f"continuous-{model}.json").read_text())
    result = []
    for row in data["files"]:
        filename = Path(row["path"]).name
        if filename.startswith("negative"):
            continue
        hits = [item["at_s"] for item in row["hits"]]
        if filename == "wake_cmd.recovered.wav":
            # The original 20-command prompt file was recovered without timestamps.
            result.append({"file": filename, "expected": 20, "found": row["found"],
                           "basis": "20-command recording protocol and 20 automatic word spans"})
            continue
        prompts = []
        for label in (ROOT / "corpus" / filename.replace(".wav", ".labels.tsv")).read_text().splitlines():
            prompts.append(float(label.split("\t")[0]))
        used = set()
        outcomes = []
        for index, start in enumerate(prompts):
            end = prompts[index + 1] if index + 1 < len(prompts) else row["seconds"]
            match = next((i for i, hit in enumerate(hits) if i not in used and start <= hit < end), None)
            if match is not None:
                used.add(match)
            outcomes.append({"prompt_start_s": start, "prompt_end_s": end,
                             "accepted_at_s": hits[match] if match is not None else None})
        result.append({"file": filename, "expected": len(prompts), "found": len(used),
                       "basis": "recorded human prompt schedule; no precise acoustic end boundary",
                       "outcomes": outcomes})
    return {"expected": sum(row["expected"] for row in result),
            "found": sum(row["found"] for row in result), "files": result}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--regression", type=Path,
                        default=ROOT / "scripts/fixtures/voice_stage2/similar-negative.wav",
                        help="fixed synthetic regression WAV; SHA-256 must match stage 1")
    parser.add_argument("--stage1", type=Path,
                        help="legacy override: take similar-negative.wav from this stage 1 directory")
    parser.add_argument("--threshold-sweep", action="store_true",
                        help="exploratory development sweep only; does not select a production threshold")
    args = parser.parse_args()
    out = args.out.resolve()
    # Reject an existing directory before creating files: a failed rerun must not append
    # duplicate labels or partially mutate an earlier result set.
    if out.exists() and any(out.iterdir()):
        parser.error("use a fresh --out directory")
    out.mkdir(parents=True, exist_ok=True)
    regression = (args.stage1 / "similar-negative.wav") if args.stage1 else args.regression
    prepare(out, regression.resolve())
    models = [ROOT / "models/openwakeword" / f"djarvis_{model}.onnx" for model in ["v2", "v3"]]
    dump(out / "models.json", {p.name: {"sha256": digest(p), "bytes": p.stat().st_size} for p in models})
    recordings = [ROOT / "corpus" / name for name in ["wake_only.wav", "wake_pause.wav", "far.wav",
                                                     "wake_cmd.recovered.wav", "negative.wav", "negative_long.wav"]]
    comparison = {"stock": {}, "exploratory_development": {}, "continuous_prompt_scoring": {}}
    comparison["scope"] = "Rust Hearing wake acceptance, speech gate enabled, no owner voiceprint or command execution"
    comparison["synthetic_usage"] = "Fixed regression reused across runs; not an independent control set or additional exposure"
    for model in ["v2", "v3"]:
        comparison["stock"][model] = {}
        for split in ["control", "tuning"]:
            folder = out / split
            files = sorted(folder.glob("*.wav")) + [out / "similar-negative.wav"]
            comparison["stock"][model][split] = run_bench(out, split, model, files, folder / "labels.tsv")
        comparison["stock"][model]["continuous"] = run_bench(out, "continuous", model, recordings,
                                                              out / "full/labels.tsv")
        comparison["continuous_prompt_scoring"][model] = prompt_counts(out, model)
        if args.threshold_sweep:
            folder = out / "tuning"
            files = sorted(folder.glob("*.wav")) + [out / "similar-negative.wav"]
            comparison["exploratory_development"][model] = [
                run_bench(out, f"tuning-threshold-{threshold:.2f}", model, files,
                          folder / "labels.tsv", threshold) for threshold in [0.35, 0.65]]
    comparison["threshold_decision"] = "No threshold selected: one speaker, training overlap, automatic labels; stock 0.50 retained."
    comparison["limitations"] = ["Control clips restart detector state; continuous recording can produce different hits.",
                                  "Unmatched hits on positive files are not household false activations.",
                                  "Prompt scoring includes all ten far-field attempts, not just seven ASR-labelled ones.",
                                  "Full negative.wav includes the 13-18 s spoken recording instruction; split background excludes it.",
                                  "The historical owner holdout has already been inspected during model development; it is not new unseen data."]
    dump(out / "comparison.json", comparison)


if __name__ == "__main__":
    main()
