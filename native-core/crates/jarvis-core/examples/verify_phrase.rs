//! Проверка «фразы без слова только от владельца» на записях.
//!   cargo run --release -p jarvis-core --example verify_phrase -- <образец.wav> <фраза.wav>...
//! Образец: записи с «Джарвис» (берутся первые 5). Для каждой фразы: принята (текст) или отброшена.
use std::path::Path;

use jarvis_core::hearing::{Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels};

fn read(p: &str) -> Vec<i16> {
    hound::WavReader::open(p).unwrap().samples::<i16>().map(|s| s.unwrap()).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let m = HearingModels::in_dir(Path::new("models"));
    let eng = HearingEngines::load_with_voice(&m).unwrap();
    let asr = jarvis_core::hearing::load_asr(&m).unwrap();
    let mut h = Hearing::new(&eng, HearingConfig::default()).unwrap();
    h.start_enroll(5);
    let mut enroll: Vec<i16> = Vec::new();
    for p in a[1].split(',') {
        enroll.extend(read(p));
        enroll.extend(std::iter::repeat(0).take(16_000));
    }
    for c in enroll.chunks(160) {
        h.push(c, 0, |ev| if let HearingEvent::Enrolled(vp) = ev { println!("образец готов ({} записей)", vp.samples) }).unwrap();
    }
    let vp = h.voiceprint().expect("образец не набран");
    for f in &a[2..] {
        let mut n = Hearing::new(&eng, HearingConfig::default()).unwrap();
        n.set_voiceprint(Some(vp.clone()));
        n.set_asr_model(asr.clone());
        n.push(&vec![0i16; 1600], 0, |_| {}).unwrap();
        if std::env::var("VERIFY").map(|v| v == "0").unwrap_or(false) { n.listen_now() } else { n.listen_verified() }
        let mut pcm = read(f);
        pcm.extend(std::iter::repeat(0).take(32_000));
        let mut verdict = String::from("нет решения");
        for c in pcm.chunks(160) {
            n.push(c, 0, |ev| match ev {
                HearingEvent::Utterance(u) => verdict = format!("ПРИНЯТА: {:?}", u.text.unwrap_or_default()),
                HearingEvent::NoCommand => verdict = "ОТБРОШЕНА (чужой голос или тишина)".into(),
                _ => {}
            })
            .unwrap();
            if verdict != "нет решения" {
                break;
            }
        }
        println!("{f}: {verdict}");
    }
}
