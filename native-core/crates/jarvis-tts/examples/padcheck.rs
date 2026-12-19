//! Короткая фраза: окно с нулевым хвостом против точного прогона — где и насколько отличается звук.
use std::path::Path;
use jarvis_tts::*;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = Piper::load(Path::new("models/tts")).unwrap();
    let ids = p.phoneme_ids(&a[1]);
    let v = Voice { noise_w: 0.0, ..Voice::default() };
    let padded = p.synth(&ids, v, 7).unwrap();
    std::env::set_var("PIPER_EXACT", "1");
    let exact = p.synth(&ids, v, 7).unwrap();
    let n = padded.len().min(exact.len());
    let seg = 22050 / 10;
    let per: Vec<String> = (0..n / seg).map(|k| { let r = k*seg..(k+1)*seg; let e: f32 = padded[r.clone()].iter().zip(&exact[r]).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max); format!("{e:.3}") }).collect();
    println!("макс. разница по 0,1 с: {}", per.join(" "));
}
