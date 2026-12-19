//! Распознать WAV-файлы (16 кГц моно) — потоком, порциями по 100 мс.
use std::path::Path;
use std::time::Instant;
use jarvis_asr::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = AsrModels::load(Path::new(&std::env::var("ASR_DIR").unwrap_or("models/asr".into()))).unwrap();
    eprintln!("загрузка {} мс", m.load_ms);
    for f in &a[1..] {
        let pcm: Vec<i16> = hound::WavReader::open(f).unwrap().samples::<i16>().map(|s| s.unwrap()).collect();
        let t = Instant::now();
        let mut s = AsrStream::new(m.clone()).unwrap();
        for c in pcm.chunks(1600) { s.accept(c).unwrap(); }
        let before_finish = t.elapsed().as_secs_f64();
        s.finish().unwrap();
        let el = t.elapsed().as_secs_f64();
        println!("{:.2}s звука, {:.0} мс (хвост {:.0} мс): {}", pcm.len() as f64 / 16000.0, el * 1000.0, (el - before_finish) * 1000.0, s.text());
    }
}
