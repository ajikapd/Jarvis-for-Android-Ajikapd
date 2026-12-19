//! Синтез по готовым фонемам (IPA): cargo run --release -p jarvis-tts --example say -- "<фонемы>" out.wav [noise]
use std::path::Path;
use std::time::Instant;
use jarvis_tts::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let p = Piper::load(Path::new("models/tts")).unwrap();
    eprintln!("загрузка {} мс", t.elapsed().as_millis());
    let ids = p.phoneme_ids(&a[1]);
    let noise: f32 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(0.667);
    let length: f32 = std::env::var("LENGTH").ok().map(|s| s.parse().unwrap()).unwrap_or(1.0);
    let noise_w: f32 = std::env::var("NOISE_W").ok().map(|s| s.parse().unwrap()).unwrap_or(if noise == 0.0 { 0.0 } else { 0.8 });
    let v = Voice { noise_scale: noise, noise_w, length_scale: length };
    let t = Instant::now();
    p.warm(64.max(ids.len().next_power_of_two())).unwrap();
    let mut first = None;
    let t1 = Instant::now();
    p.synth_stream(&ids, v, 1, |_c| { first.get_or_insert(t1.elapsed().as_millis()); }).unwrap();
    eprintln!("первый кусок звука через {} мс", first.unwrap_or(0));
    eprintln!("encoder под длину: {} мс", t.elapsed().as_millis());
    let t = Instant::now();
    let audio = p.synth(&ids, v, 1).unwrap();
    let el = t.elapsed().as_secs_f64();
    let dur = audio.len() as f64 / SAMPLE_RATE as f64;
    eprintln!("фонем {}, звук {dur:.2} с, синтез {:.0} мс, RTF {:.3}", ids.len(), el * 1000.0, el / dur);
    let mut w = hound::WavWriter::create(&a[2], hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int }).unwrap();
    for s in audio { w.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16).unwrap(); }
}
