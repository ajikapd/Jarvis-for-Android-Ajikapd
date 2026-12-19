//! Reproducible local replay of the production Hearing + ASR, with a fixed test vocabulary.
//! voice_stage1 free|pro|free-v3-test <16k-mono.wav> [capture_chunk_samples]
//! Prints only diagnostic metadata and matches against fixed test commands, never arbitrary text.
use std::path::Path;
use std::time::Instant;

use jarvis_core::hearing::{load_asr, Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels};
use serde_json::json;

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool { m.target() == "jarvis.voice" }
    fn log(&self, r: &log::Record) { if self.enabled(r.metadata()) { println!("{}", r.args()); } }
    fn flush(&self) {}
}
static LOGGER: Logger = Logger;

fn replay_models(variant: &str, dir: &Path) -> HearingModels {
    match variant {
        "free" => HearingModels::for_free(dir),
        "pro" => HearingModels::for_pro(dir),
        "free-v3-test" => {
            let mut models = HearingModels::for_free(dir);
            models.wake_classifier = models.oww_dir.join("djarvis_v3.onnx");
            models
        }
        _ => panic!("free|pro|free-v3-test"),
    }
}

fn main() {
    log::set_logger(&LOGGER).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    let args: Vec<String> = std::env::args().collect();
    assert!(args.len() >= 3, "voice_stage1 free|pro|free-v3-test <wav> [chunk_samples]");
    let models = replay_models(&args[1], Path::new("models"));
    let size = args.get(3).map(|v| v.parse::<usize>().unwrap()).unwrap_or(160);
    assert!(size > 0, "capture chunk must be positive");
    let config = HearingConfig::default();
    let endpoint = config.endpoint;
    println!("{}", json!({
        "stage": "replay_configuration",
        "variant": args[1],
        "wake_backend": "oww",
        "wake_classifier": models.wake_classifier.display().to_string(),
        "wake_threshold": config.wake.threshold,
        "wake_patience": config.wake.patience,
        "wake_refractory_ms": config.wake.refractory_ms,
        "wake_silence_gate": config.wake.silence_gate,
        "confirm_speech_gate": config.confirm.speech_gate,
        "confirm_asr_jarvis": config.confirm.asr_jarvis,
        "confirm_asr_custom": config.confirm.asr_custom,
        "vad_speech_on": endpoint.speech_on,
        "vad_speech_off": endpoint.speech_off,
        "vad_end_silence_ms": endpoint.end_silence_ms,
        "vad_short_end_silence_ms": endpoint.short_end_silence_ms,
        "vad_no_speech_timeout_ms": endpoint.no_speech_timeout_ms,
        "vad_max_utterance_ms": endpoint.max_utterance_ms,
    }));
    let engines = HearingEngines::load(&models).unwrap();
    let asr = load_asr(&models).unwrap().expect("installed local ASR");
    let mut hearing = Hearing::new(&engines, config).unwrap();
    hearing.set_asr_model(Some(asr));
    println!("{}", json!({"stage": "replay_loaded", "wake_backend": engines.backend().as_str(),
        "wake_classifier": models.wake_classifier.display().to_string(),
        "classifier_bytes": std::fs::metadata(&models.wake_classifier).unwrap().len(),
        "asr": "local_zipformer2_small_ru_tract"}));
    let mut reader = hound::WavReader::open(&args[2]).unwrap();
    let spec = reader.spec();
    assert_eq!((spec.sample_rate, spec.channels, spec.bits_per_sample), (16000, 1, 16));
    let pcm: Vec<i16> = reader.samples::<i16>().map(Result::unwrap).collect();
    let start = Instant::now();
    let (mut wakes, mut utterances, mut no_command, mut dismissed) = (0, 0, 0, 0);
    let mut sample = 0;
    for chunk in pcm.chunks(size) {
        sample += chunk.len();
        let mut events = Vec::new();
        hearing.push(chunk, 0, |e| events.push(e)).unwrap();
        for event in events {
            let mut data = match event {
                HearingEvent::Wake { end_sample, score, .. } => {
                    wakes += 1;
                    json!({"stage": "replay_wake", "detection_sample": end_sample, "score": score})
                }
                HearingEvent::Utterance(u) => {
                    utterances += 1;
                    let text = u.text.as_deref().unwrap_or("");
                    json!({"stage": "replay_utterance", "fixed_phrase_match": match text {
                        "включи фонарик" => "flashlight_on", "который час" => "time",
                        "какая погода" => "weather", _ if text.is_empty() => "empty", _ => "other"},
                        "starts_with_command": text.starts_with("включи"),
                        "contains_wake_word": text.contains("джарвис"),
                        "audio_samples": u.pcm.len(), "endpoint_ms": u.endpoint_ms, "asr_tail_ms": u.asr_tail_ms})
                }
                HearingEvent::NoCommand => { no_command += 1; json!({"stage": "replay_no_command"}) }
                HearingEvent::WakeDismissed { .. } => { dismissed += 1; continue; }
                _ => continue,
            };
            data["attempt_id"] = json!(hearing.attempt_id());
            data["audio_ms"] = json!(sample as u64 * 1000 / 16000);
            data["replay_wall_ms"] = json!(start.elapsed().as_millis() as u64);
            println!("{data}");
        }
    }
    println!("{}", json!({"stage": "summary", "variant": args[1], "chunk_samples": size,
        "duration_ms": pcm.len() as u64 * 1000 / 16000, "replay_wall_ms": start.elapsed().as_millis() as u64,
        "wakes": wakes, "utterances": utterances, "no_command": no_command, "dismissed": dismissed}));
}

