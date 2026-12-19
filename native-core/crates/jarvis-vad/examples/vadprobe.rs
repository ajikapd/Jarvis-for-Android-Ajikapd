//! Конец фразы на WAV: для каждого начала (секунды) — когда началась и кончилась команда.
//!   cargo run --release -p jarvis-vad --example vadprobe -- <file.wav> <тишина_мс> <t1> <t2> ...
use std::path::Path;
use std::time::Instant;

use jarvis_vad::{Endpoint, EndpointConfig, Endpointer, Vad, VadModel, FRAME, FRAME_MS, SAMPLE_RATE};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let silence: u32 = a[2].parse().unwrap();
    let starts: Vec<f64> = a[3..].iter().map(|s| s.parse().unwrap()).collect();
    let model = VadModel::load(Path::new("models/silero/silero_vad_16k.onnx")).expect("VAD");
    let pcm: Vec<i16> = hound::WavReader::open(&a[1]).unwrap().samples::<i16>().map(|s| s.unwrap()).collect();

    // Вероятности на весь файл (VAD потоковый, состояние сквозное).
    let t = Instant::now();
    let mut vad = Vad::new(model);
    let mut probs = Vec::new();
    vad.push(&pcm, |p| probs.push(p)).unwrap();
    let el = t.elapsed().as_secs_f64();
    let dur = pcm.len() as f64 / SAMPLE_RATE as f64;
    eprintln!("VAD: {:.0} мс на {dur:.1} с звука (RTF {:.4})", el * 1000.0, el / dur);

    let cfg = EndpointConfig { end_silence_ms: silence, ..Default::default() };
    for s in starts {
        let f0 = (s * SAMPLE_RATE as f64 / FRAME as f64) as usize;
        let mut ep = Endpointer::new(cfg);
        let mut started = None;
        let mut res = "конца нет".to_string();
        for (i, &p) in probs[f0.min(probs.len())..].iter().enumerate() {
            let t = s + (i as f64 + 1.0) * FRAME_MS as f64 / 1000.0;
            match ep.step(p) {
                Endpoint::SpeechStarted { at_frame } => started = Some(s + at_frame as f64 * FRAME_MS as f64 / 1000.0),
                Endpoint::Done { last_speech_frame } => {
                    let last = s + (last_speech_frame as f64 + 1.0) * FRAME_MS as f64 / 1000.0;
                    res = format!("речь {:.2}–{last:.2}, решение на {t:.2} (через {:.0} мс)", started.unwrap_or(0.0), (t - last) * 1000.0);
                    break;
                }
                Endpoint::NoSpeech => { res = format!("речи нет (решение на {t:.2})"); break; }
                Endpoint::TooLong => { res = format!("слишком долго (на {t:.2})"); break; }
                Endpoint::Listening => {}
            }
        }
        println!("{s:7.2}: {res}");
    }
}
