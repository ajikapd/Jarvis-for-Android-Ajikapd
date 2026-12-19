//! Озвучить текст как ядро (фонемы ядра → Piper по предложениям) в wav.
//!   cargo run --release -p jarvis-tts --example speak_cmp -- "<текст>" out.wav [noise noise_w length]
//! PIPER_F16=1 — как на телефоне; PIPER_EXACT=1 — короткие фразы без окон.
use jarvis_tts::ru::sentence::Phonemizer;
use jarvis_tts::ru::stress::Accentor;
use jarvis_tts::{Piper, Voice, SAMPLE_RATE};
use std::path::Path;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let f = |i: usize, d: f32| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let voice = Voice { noise_scale: f(3, 0.5), noise_w: f(4, 0.6), length_scale: f(5, 1.0) };
    let piper = Piper::load(Path::new("models/tts")).map_err(|e| anyhow::anyhow!("{e}"))?;
    let acc = Accentor::load(Path::new("models/g2p/accentor.bin"))?;
    let mut w = hound::WavWriter::create(&a[2], hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int })?;
    for s in (Phonemizer { accentor: &acc }).sentences(&a[1]) {
        println!("{s}");
        let t = std::time::Instant::now();
        let mut n = 0usize;
        piper.synth_stream(&piper.phoneme_ids(&s), voice, 1, |c| { n += c.len(); for x in c { let _ = w.write_sample((x.clamp(-1.0, 1.0) * 32767.0) as i16); } }).map_err(|e| anyhow::anyhow!("{e}"))?;
        println!("  {:.2} с звука за {} мс", n as f32 / SAMPLE_RATE as f32, t.elapsed().as_millis());
    }
    w.finalize()?;
    Ok(())
}
