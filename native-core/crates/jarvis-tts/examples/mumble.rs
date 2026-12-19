//! Диагностика «мычания»: фонемы, число токенов, длина и энергия звука по предложениям, как их синтезирует ядро.
//!   cargo run --release -p jarvis-tts --example mumble -- "ИИ" "Пасмурно, ветер 3 м/с." [--wav каталог]
//! Для каждого предложения: токенов, кадров, секунд, RMS всего, RMS и частота нулей последних 150 мс,
//! доля «речи» (кадры 20 мс громче порога) — мычание обычно даёт мало речи и плоский низкий хвост.
use std::path::Path;

use jarvis_tts::ru::sentence::Phonemizer;
use jarvis_tts::ru::stress::Accentor;
use jarvis_tts::*;

fn rms(a: &[f32]) -> f32 {
    if a.is_empty() {
        return 0.0;
    }
    (a.iter().map(|v| v * v).sum::<f32>() / a.len() as f32).sqrt()
}

fn zcr(a: &[f32]) -> f32 {
    if a.len() < 2 {
        return 0.0;
    }
    a.windows(2).filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0)).count() as f32 / a.len() as f32
}

fn main() {
    let mut texts: Vec<String> = Vec::new();
    let mut wav_dir: Option<String> = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--wav" {
            wav_dir = it.next();
        } else if a == "--file" {
            let f = it.next().unwrap();
            texts.extend(std::fs::read_to_string(f).unwrap().lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned));
        } else {
            texts.push(a);
        }
    }
    let piper = Piper::load(Path::new("models/tts")).unwrap();
    let acc = Accentor::load(Path::new("models/g2p/accentor.bin")).unwrap();
    let ph = Phonemizer { accentor: &acc };
    let voice = Voice { noise_scale: 0.5, length_scale: 1.0, noise_w: 0.6 };
    for (ti, text) in texts.iter().enumerate() {
        println!("── «{text}»");
        for (si, s) in ph.sentences(text).iter().enumerate() {
            let ids = piper.phoneme_ids(s);
            let audio = piper.synth(&ids, voice, 1).unwrap();
            let sr = SAMPLE_RATE as usize;
            let tail = &audio[audio.len().saturating_sub(sr * 150 / 1000)..];
            let frame = sr / 50;
            let loud: Vec<bool> = audio.chunks(frame).map(|c| rms(c) > 0.02).collect();
            let speech = loud.iter().filter(|&&b| b).count() as f32 / loud.len().max(1) as f32;
            println!(
                "  [{si}] фонем-токенов {:>3} | {:.2} с | RMS {:.3} | хвост 150мс: RMS {:.3} ZCR {:.2} | доля речи {:.0}% | {s}",
                ids.len(),
                audio.len() as f32 / sr as f32,
                rms(&audio),
                rms(tail),
                zcr(tail),
                speech * 100.0
            );
            let env: Vec<String> = audio.chunks(sr / 10).map(|c| format!("{:.0}", rms(c) * 100.0)).collect();
            println!("      огибающая (RMS×100 по 100 мс): {}", env.join(" "));
            if std::env::var("MUMBLE_TAIL").is_ok() {
                let step = sr / 25;
                let from = audio.len().saturating_sub(sr * 9 / 10) / step * step;
                let t: Vec<String> = audio[from..].chunks(step).map(|c| format!("{:.0}/{:.2}", rms(c) * 100.0, zcr(c))).collect();
                println!("      хвост по 40 мс (RMS×100/ZCR): {}", t.join(" "));
            }
            if let Some(d) = &wav_dir {
                std::fs::create_dir_all(d).unwrap();
                let mut w = hound::WavWriter::create(
                    format!("{d}/{ti}_{si}.wav"),
                    hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int },
                )
                .unwrap();
                for v in audio {
                    w.write_sample((v.clamp(-1.0, 1.0) * 32767.0) as i16).unwrap();
                }
            }
        }
    }
}
