//! Replay the production hearing path with positive and background intervals.
//! Run from the workspace root, for example:
//! cargo run -p jarvis-core --example wake_bench -- --backend oww \
//!   --labels corpus/align.tsv --json /tmp/wake-oww.json corpus/wake_only.wav corpus/negative_long.wav
//! cargo run -p jarvis-core --example wake_bench -- --backend vosk \
//!   --labels corpus/align.tsv --json /tmp/wake-vosk.json corpus/wake_only.wav corpus/negative_long.wav
//!
//! The label format is one tab-separated row per event:
//! `<filename>\t<interval-start-seconds>\t<interval-end-seconds>\t<positive-start-seconds>\t<word-end-seconds>\t...`
//! Entire recordings contribute to background exposure, except the allowed matching window around
//! each labeled positive wake. Any emitted wake outside those windows is a false accept.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use jarvis_core::hearing::{Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels};
use jarvis_wake::WakeBackendKind;
use serde_json::{json, Value};

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().replace(".recovered", "")
}

#[derive(Debug, Clone, Copy)]
struct LabelInterval {
    start: f64,
    end: f64,
    positive_end: Option<f64>,
}

fn nearest_rank(values: &[f64], percentile: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (percentile * sorted.len() as f64).ceil().max(1.0) as usize;
    Some(sorted[(rank - 1).min(sorted.len() - 1)])
}

/// Return the complement of the wake scoring windows; unmarked gaps in a continuous
/// recording are background too. The excluded window matches the true-positive scoring rule.
fn background_intervals(
    duration: f64,
    intervals: &[LabelInterval],
    early_tolerance: f64,
) -> Vec<(f64, f64)> {
    let mut positives: Vec<_> = intervals
        .iter()
        .filter_map(|interval| interval.positive_end)
        .map(|end| ((end - early_tolerance).max(0.0), (end + 1.0).min(duration)))
        .filter(|(start, end)| start < end)
        .collect();
    positives.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));

    let mut background = Vec::with_capacity(positives.len() + 1);
    let mut cursor = 0.0;
    for (start, end) in positives {
        if start > cursor {
            background.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if cursor < duration {
        background.push((cursor, duration));
    }
    background
}

fn background_exposure_seconds(
    duration: f64,
    intervals: &[LabelInterval],
    early_tolerance: f64,
) -> f64 {
    background_intervals(duration, intervals, early_tolerance)
        .iter()
        .map(|(start, end)| end - start)
        .sum()
}

fn background_false_accepts(
    duration: f64,
    intervals: &[LabelInterval],
    early_tolerance: f64,
    hit_times: &[f64],
    matched: &[bool],
) -> usize {
    assert_eq!(hit_times.len(), matched.len());
    let background = background_intervals(duration, intervals, early_tolerance);
    hit_times
        .iter()
        .zip(matched)
        .filter(|(at, is_matched)| {
            !**is_matched && background.iter().any(|(start, end)| **at >= *start && **at < *end)
        })
        .count()
}

/// Exact one-sided Poisson upper confidence limit at 95%, solving
/// P(X <= observed events) = 0.05; evaluate the Poisson CDF in log space.
fn false_accept_upper_95_per_hour(false_accepts: usize, exposure_seconds: f64) -> Option<f64> {
    if exposure_seconds <= 0.0 {
        return None;
    }
    let hours = exposure_seconds / 3600.0;
    let events = false_accepts as f64;
    let mut low = 0.0;
    let mut high = ((events + 1.0) * 8.0 + 50.0) / hours;
    for _ in 0..80 {
        let rate = (low + high) * 0.5;
        let mu = rate * hours;
        let tail = if events == 0.0 {
            (-mu).exp()
        } else {
            let mut log_mass = -mu;
            let mut log_cdf = log_mass;
            for k in 1..=false_accepts {
                log_mass += mu.ln() - (k as f64).ln();
                let high = log_cdf.max(log_mass);
                let low = log_cdf.min(log_mass);
                log_cdf = high + (low - high).exp().ln_1p();
            }
            log_cdf.exp().min(1.0)
        };
        if tail > 0.05 {
            low = rate;
        } else {
            high = rate;
        }
    }
    Some(high)
}

fn main() {
    let mut backend = WakeBackendKind::Vosk;
    let mut labels = None::<PathBuf>;
    let mut output = None::<PathBuf>;
    let mut sensitivity = 1u8;
    let mut asr_check = false;
    let mut voiceprint = None::<PathBuf>;
    let mut threshold = None::<f32>;
    let mut patience = None::<u32>;
    let mut speech_gate = None::<bool>;
    let mut early_ms = 800.0f64;
    let mut use_v2 = false;
    let mut files = Vec::<PathBuf>::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--backend" => backend = WakeBackendKind::parse(&args.next().expect("backend")).expect("oww or vosk"),
            "--labels" => labels = Some(args.next().expect("labels").into()),
            "--json" => output = Some(args.next().expect("output").into()),
            "--sens" => sensitivity = args.next().expect("sensitivity").parse().unwrap(),
            "--threshold" => threshold = Some(args.next().expect("threshold").parse().unwrap()),
            "--patience" => patience = Some(args.next().expect("patience").parse().unwrap()),
            "--speech-gate" => speech_gate = Some(true),
            "--no-speech-gate" => speech_gate = Some(false),
            "--early-ms" => early_ms = args.next().expect("early tolerance").parse().unwrap(),
            "--v2" => use_v2 = true,
            "--asr" => asr_check = true,
            "--voiceprint" => voiceprint = Some(args.next().expect("voiceprint").into()),
            _ if arg.starts_with('-') => panic!("unknown argument: {arg}"),
            _ => files.push(arg.into()),
        }
    }
    assert!(!files.is_empty(), "provide WAV files");
    assert!(early_ms.is_finite() && early_ms >= 0.0, "early tolerance must be a non-negative finite number");
    let mut truth = BTreeMap::<String, Vec<LabelInterval>>::new();
    if let Some(path) = labels {
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let columns: Vec<_> = line.split('\t').collect();
            if columns.len() < 5 {
                continue;
            }
            let parse = |field: &str, name: &str, line: &str| -> f64 {
                let value = field.parse::<f64>().unwrap_or_else(|e| panic!("labels: {line:?}: invalid {name}: {e}"));
                assert!(value.is_finite(), "labels: {line:?}: {name} must be finite");
                value
            };
            let (start, end) = (parse(columns[1], "interval start", line), parse(columns[2], "interval end", line));
            assert!(start >= 0.0 && end > start, "labels: {line:?}: invalid interval [{start}, {end})");
            let positive_end = if columns[4] == "-" {
                None
            } else {
                let word_start = parse(columns[3], "word start", line);
                let word_end = parse(columns[4], "word end", line);
                assert!(word_start >= start && word_end >= word_start && word_end <= end,
                    "labels: {line:?}: positive span [{word_start}, {word_end}] outside interval [{start}, {end}]");
                Some(word_end)
            };
            truth.entry(columns[0].replace(".recovered", "")).or_default().push(LabelInterval { start, end, positive_end });
        }
    }
    let paths = if use_v2 {
        HearingModels::in_dir(Path::new("models"))
    } else {
        HearingModels::for_pro(Path::new("models"))
    };
    let mut paths = paths;
    // `in_dir` now also prefers the latest classifier; force V2 explicitly for
    // a real, reproducible V2/V3 comparison.
    if use_v2 { paths.wake_classifier = paths.oww_dir.join("djarvis_v2.onnx"); }
    let detector_model = if backend == WakeBackendKind::Oww {
        paths.wake_classifier.display().to_string()
    } else {
        paths.vosk_dir.display().to_string()
    };
    let classifier = if backend == WakeBackendKind::Vosk {
        "vosk"
    } else if use_v2 {
        "djarvis_v2.onnx"
    } else {
        paths.wake_classifier.file_name().and_then(|file| file.to_str()).unwrap_or("unknown")
    };
    println!("backend: {}; model: {detector_model}", backend.as_str());
    let engines = HearingEngines::load_backend(&paths, backend).expect("hearing models");
    let asr = if asr_check { jarvis_core::hearing::load_asr(&paths).unwrap() } else { None };
    let (voice_model, print) = if let Some(path) = voiceprint {
        let model = jarvis_core::hearing::load_voice(&paths).unwrap();
        let print = jarvis_voiceid::VoicePrint::from_bytes(&std::fs::read(path).unwrap()).expect("voiceprint");
        (model, Some(print))
    } else { (None, None) };
    let mut rows = Vec::new();
    let (mut total_expected, mut total_found, mut total_false) = (0usize, 0usize, 0usize);
    let (mut background_seconds, mut background_false) = (0.0, 0usize);
    let mut latencies = Vec::<f64>::new();
    for path in files {
        let mut reader = hound::WavReader::open(&path).expect("WAV");
        let spec = reader.spec();
        assert_eq!((spec.sample_rate, spec.channels, spec.bits_per_sample), (16_000, 1, 16));
        let pcm: Vec<i16> = reader.samples::<i16>().map(Result::unwrap).collect();
        let seconds = pcm.len() as f64 / 16_000.0;
        let intervals = truth.get(&name(&path)).cloned().unwrap_or_default();
        for interval in &intervals {
            assert!(interval.start < seconds && interval.end <= seconds + 0.005,
                "labels for {} extend beyond the {:.3}s recording: [{:.3}, {:.3})",
                path.display(), seconds, interval.start, interval.end);
            if let Some(word_end) = interval.positive_end {
                assert!(word_end <= seconds, "positive label for {} extends beyond the recording", path.display());
            }
        }
        let mut cfg = HearingConfig::default();
        // Same stock-word speech-confirmation gate as Ear::start, for either backend.
        cfg.confirm.speech_gate = true;
        cfg.confirm.asr_jarvis = asr_check;
        if let Some(enabled) = speech_gate { cfg.confirm.speech_gate = enabled; }
        if let Some(patience) = patience { cfg.wake.patience = patience.max(1); }
        let mut hearing = Hearing::new(&engines, cfg).unwrap();
        hearing.set_wake_sensitivity(sensitivity);
        if let Some(threshold) = threshold {
            let mut wake = cfg.wake;
            wake.threshold = threshold;
            hearing.set_wake_config(wake);
        }
        hearing.set_asr_model(asr.clone());
        hearing.set_voice_model(voice_model.clone());
        hearing.set_voiceprint(print.clone());
        let mut hits = Vec::<Value>::new();
        let mut rejected = BTreeMap::<String, usize>::new();
        let start = Instant::now();
        let mut processed = 0usize;
        for chunk in pcm.chunks(160) {
            processed += chunk.len();
            hearing.push(chunk, 0, |event| match event {
                HearingEvent::Wake { score, end_sample, voice } => hits.push(json!({
                    "at_s": processed as f64 / 16_000.0,
                    "word_end_s": end_sample as f64 / 16_000.0,
                    "score": score,
                    "voice": voice.map(|(score, verdict)| format!("{verdict:?}:{score:.3}")),
                })),
                HearingEvent::WakeDismissed { reason, .. } => {
                    let reason = if reason.starts_with("услышано") { "different_asr_text".into() } else { reason };
                    *rejected.entry(reason).or_default() += 1;
                }
                HearingEvent::WakeRejected { .. } => *rejected.entry("voice".into()).or_default() += 1,
                _ => {},
            }).unwrap();
            // Do not hide subsequent false accepts inside a command-listening timeout.
            if hearing.is_listening() { hearing.cancel_command(); }
        }
        let wall_seconds = start.elapsed().as_secs_f64();
        let expected: Vec<_> = intervals.iter().filter_map(|interval| interval.positive_end).collect();
        let mut used = vec![false; hits.len()];
        let mut file_latencies = Vec::new();
        for end in &expected {
            if let Some(index) = hits.iter().enumerate().position(|(i, hit)| {
                let at = hit["word_end_s"].as_f64().unwrap();
                !used[i] && at >= end - early_ms / 1000.0 && at <= end + 1.0
            }) {
                used[index] = true;
                let latency = (hits[index]["at_s"].as_f64().unwrap() - end) * 1000.0;
                file_latencies.push(latency);
                latencies.push(latency);
            }
        }
        let found = used.iter().filter(|&&x| x).count();
        let false_accepts = hits.len() - found;
        // Count the whole file as exposure, excluding only the positive wake scoring windows.
        let hit_times: Vec<_> = hits.iter().map(|hit| hit["word_end_s"].as_f64().unwrap()).collect();
        let early_tolerance = early_ms / 1000.0;
        let file_background_seconds = background_exposure_seconds(seconds, &intervals, early_tolerance);
        let file_background_false = background_false_accepts(seconds, &intervals, early_tolerance, &hit_times, &used);
        background_seconds += file_background_seconds;
        background_false += file_background_false;
        total_expected += expected.len(); total_found += found; total_false += false_accepts;
        println!("{}: {found}/{} words, {false_accepts} false ({} in measured background, {:.1}s), {:.1}s audio, RTF {:.3}, rejected {rejected:?}",
            path.display(), expected.len(), file_background_false, file_background_seconds, seconds, wall_seconds / seconds);
        rows.push(json!({"path": path, "seconds": seconds, "expected": expected.len(), "found": found,
            "false_accepts": false_accepts, "background_seconds": file_background_seconds,
            "background_false_accepts": file_background_false, "latency_from_word_end_ms": file_latencies,
            "wall_seconds": wall_seconds, "hits": hits, "rejected": rejected}));
    }
    let observed_false_per_hour = if background_seconds > 0.0 {
        Some(background_false as f64 * 3600.0 / background_seconds)
    } else { None };
    let upper_false_per_hour = false_accept_upper_95_per_hour(background_false, background_seconds);
    let summary = json!({"backend": backend.as_str(), "model": detector_model, "sensitivity": sensitivity, "threshold_override": threshold,
        "patience": patience.unwrap_or(1), "speech_gate": speech_gate.unwrap_or(true), "classifier": classifier,
        "positive_early_tolerance_ms": early_ms, "asr_check": asr_check,
        "expected": total_expected, "found": total_found, "false_accepts": total_false,
        "background_seconds": background_seconds, "background_false_accepts": background_false,
        "background_false_accepts_per_hour": observed_false_per_hour,
        "background_false_accepts_per_hour_upper_95": upper_false_per_hour,
        "background_definition": "full WAV duration excluding only labeled wake match windows [word_end - early tolerance, word_end + 1 s]",
        "latency_from_word_end_ms": {"p50": nearest_rank(&latencies, 0.50), "p95": nearest_rank(&latencies, 0.95)},
        "files": rows});
    println!("TOTAL {total_found}/{total_expected} words; {total_false} false; {:.2} false/hour on {:.1} min measured background (upper 95% {:.2}/h); latency p50 {:.0} ms, p95 {:.0} ms",
        observed_false_per_hour.unwrap_or(f64::NAN), background_seconds / 60.0,
        upper_false_per_hour.unwrap_or(f64::NAN), nearest_rank(&latencies, 0.50).unwrap_or(f64::NAN),
        nearest_rank(&latencies, 0.95).unwrap_or(f64::NAN));
    if let Some(path) = output { std::fs::write(path, serde_json::to_string_pretty(&summary).unwrap()).unwrap(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_exposure_counts_recording_around_positive_events() {
        let intervals = [
            LabelInterval { start: 3.0, end: 5.0, positive_end: Some(4.3) },
            LabelInterval { start: 8.0, end: 9.0, positive_end: None },
        ];
        // No positive wake: the whole recording, including unmarked gaps, is negative exposure.
        assert_eq!(background_exposure_seconds(13.0, &intervals[1..], 0.5), 13.0);
        // Positive wake excludes only [4.3 - 0.5, 4.3 + 1.0], not its entire label/file.
        assert_eq!(background_exposure_seconds(13.0, &intervals, 0.5), 11.5);
    }

    #[test]
    fn false_accepts_are_counted_outside_the_positive_wake_matching_windows() {
        let intervals = [
            LabelInterval { start: 0.0, end: 5.0, positive_end: Some(5.0) },
            LabelInterval { start: 5.0, end: 5.5, positive_end: Some(5.5) },
        ];
        // The overlapping [4.5, 6.5) wake windows merge, so they cannot inflate FAR exposure.
        assert_eq!(background_intervals(100.0, &intervals, 0.5), vec![(0.0, 4.5), (6.5, 100.0)]);
        assert_eq!(background_false_accepts(
            100.0, &intervals, 0.5, &[4.49, 4.5, 6.49, 6.5, 99.0], &[false; 5]), 3);
    }

    #[test]
    fn background_exposure_includes_negative_speech_and_gaps_in_mixed_recordings() {
        let intervals = [
            LabelInterval { start: 0.0, end: 5.0, positive_end: Some(4.0) },
            LabelInterval { start: 5.0, end: 65.0, positive_end: None },
            LabelInterval { start: 65.0, end: 70.0, positive_end: Some(69.0) },
            LabelInterval { start: 70.0, end: 130.0, positive_end: None },
        ];
        // Only [3.6, 5.0) and [68.6, 70.0) are removed for a 0.4s early tolerance;
        // the speech segments outside them and all unlabeled gaps remain exposure.
        assert!((background_exposure_seconds(130.0, &intervals, 0.4) - 127.2).abs() < 1e-9);
    }

    #[test]
    fn poisson_upper_confidence_interval_is_explicit_for_zero_false_accepts() {
        let upper = false_accept_upper_95_per_hour(0, 30.0 * 3600.0).unwrap();
        assert!((upper - 0.0998577).abs() < 1e-5, "{upper}");
        assert!(false_accept_upper_95_per_hour(0, 0.0).is_none());
    }

    #[test]
    fn poisson_upper_bound_exceeds_observed_false_accepts_per_hour() {
        let hours = 2.0;
        let observed = 2.0 / hours;
        let upper = false_accept_upper_95_per_hour(2, hours * 3600.0).unwrap();
        assert!(upper > observed, "upper={upper}, observed={observed}");
        // The Poisson upper mean for two observed events is 6.2957936 over 2 hours.
        assert!((upper - 3.14789681).abs() < 1e-6, "upper={upper}");
    }

    #[test]
    fn latency_percentiles_use_nearest_rank() {
        assert_eq!(nearest_rank(&[300.0, 100.0, 200.0, 400.0], 0.50), Some(200.0));
        assert_eq!(nearest_rank(&[300.0, 100.0, 200.0, 400.0], 0.95), Some(400.0));
        assert_eq!(nearest_rank(&[], 0.95), None);
    }
}
