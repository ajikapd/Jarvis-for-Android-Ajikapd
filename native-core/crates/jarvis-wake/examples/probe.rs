//! Прогон WAV (16 кГц, моно, 16 бит) через детектор: оценки по шагам и срабатывания.
//!   cargo run --release -p jarvis-wake --example probe -- <file.wav> [порог]
use std::path::Path;
use std::time::Instant;

use jarvis_wake::{WakeConfig, WakeDetector, WakeModels, CHUNK, SAMPLE_RATE};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let wav = args.get(1).expect("укажите WAV");
    let thr: f32 = args.get(2).map(|s| s.parse().unwrap()).unwrap_or(0.05);
    let dir = Path::new("models/openwakeword");

    let t = Instant::now();
    let clf = std::env::var("MODEL").map(std::path::PathBuf::from).unwrap_or(dir.join("djarvis.onnx"));
    let models = WakeModels::load(dir, &clf).expect("модели");
    let mut det = WakeDetector::new(models, WakeConfig { threshold: thr, ..Default::default() })
        .expect("детектор");
    println!("загрузка + прогрев: {} мс", t.elapsed().as_millis());

    let mut r = hound::WavReader::open(wav).expect("WAV");
    let spec = r.spec();
    assert_eq!((spec.sample_rate, spec.channels), (SAMPLE_RATE as u32, 1), "нужен 16 кГц моно");
    let pcm: Vec<i16> = r.samples::<i16>().map(|s| s.unwrap()).collect();

    let t = Instant::now();
    let mut peak = (0f32, 0f64);
    let mut dump = std::env::var("SCORES").ok().map(|p| std::fs::File::create(p).unwrap());
    for chunk in pcm.chunks(CHUNK) {
        if let Some(h) = det.push(chunk).unwrap() {
            println!("HIT {:.3} на {:.2} с", h.score, h.end_sample as f64 / SAMPLE_RATE as f64);
        }
        let s = det.last_score();
        if let Some(f) = dump.as_mut() {
            use std::io::Write;
            writeln!(f, "{s:.6}").unwrap();
        }
        if s > peak.0 {
            peak = (s, det.samples_seen() as f64 / SAMPLE_RATE as f64);
        }
    }
    let audio_s = pcm.len() as f64 / SAMPLE_RATE as f64;
    let el = t.elapsed().as_secs_f64();
    println!(
        "звук {audio_s:.1} с, обработка {:.0} мс, RTF {:.4}, пик {:.3} на {:.2} с",
        el * 1000.0,
        el / audio_s,
        peak.0,
        peak.1
    );
}
