//! Отпечаток голоса для WAV → печать первых чисел и времени (для сверки с sherpa-onnx).
use std::path::Path;
use std::time::Instant;
use jarvis_voiceid::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let m = VoiceModel::load(Path::new(&a[1])).unwrap();
    eprintln!("загрузка {} мс", t.elapsed().as_millis());
    for f in &a[2..] {
        let pcm: Vec<i16> = hound::WavReader::open(f).unwrap().samples::<i16>().map(|s| s.unwrap()).collect();
        let t = Instant::now();
        let e = m.embed(&pcm).unwrap().unwrap();
        println!("{} {:.0}ms {}", f, t.elapsed().as_secs_f64() * 1000.0, e.iter().map(|v| format!("{v:.6}")).collect::<Vec<_>>().join(","));
    }
}
