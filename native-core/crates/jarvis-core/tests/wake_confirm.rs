//! Проверки кандидата в слово-активатор: речь (VAD) и сверка текста. Нужны модели (`models/`); без них тесты пропускаются.
use std::path::Path;

use jarvis_core::hearing::{Hearing, HearingConfig, HearingEngines, HearingModels, SAMPLE_RATE};

fn engines() -> Option<std::sync::Arc<HearingEngines>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    let m = HearingModels::in_dir(&dir);
    (m.wake_classifier.exists() && m.vad.exists()).then(|| HearingEngines::load(&m).expect("модели слуха"))
}

fn noise(n: usize, amp: f32, seed: &mut u32) -> Vec<i16> {
    (0..n)
        .map(|_| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            (((*seed % 2000) as f32 / 1000.0 - 1.0) * amp) as i16
        })
        .collect()
}

fn feed(h: &mut Hearing, pcm: &[i16]) {
    for c in pcm.chunks(160) {
        h.push(c, 0, |_| {}).unwrap();
    }
}

#[test]
fn no_speech_before_candidate_is_dismissed() {
    let Some(eng) = engines() else { return };
    let mut seed = 5u32;
    for (name, amp) in [("тишина", 20.0), ("шум комнаты", 300.0), ("громкий шум", 6000.0)] {
        let mut h = Hearing::new(&eng, HearingConfig::default()).unwrap();
        feed(&mut h, &noise(SAMPLE_RATE as usize * 3, amp, &mut seed));
        assert!(!h.word_has_speech(h.total_samples()), "{name}: речи нет, кандидат должен быть отброшен");
    }
}

#[test]
fn spoken_word_passes_speech_check() {
    let Some(eng) = engines() else { return };
    let wav = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/wake_only.wav");
    let Ok(mut r) = hound::WavReader::open(&wav) else { return };
    let pcm: Vec<i16> = r.samples::<i16>().map(|s| s.unwrap()).collect();
    // wake_only: первое «Джарвис» звучит с 3,60 до 4,55 с (corpus/align.tsv); кандидат приходит чуть позже конца слова.
    let end = (4.7 * SAMPLE_RATE as f32) as usize;
    let mut h = Hearing::new(&eng, HearingConfig::default()).unwrap();
    feed(&mut h, &pcm[..end]);
    assert!(h.word_has_speech(h.total_samples()), "слово владельца должно пройти проверку речи");
}
