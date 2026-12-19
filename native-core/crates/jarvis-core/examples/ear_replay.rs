//! Прогон записи через весь слух ядра (как с микрофона, порциями по 10 мс).
//!   cargo run --release -p jarvis-core --example ear_replay -- <file.wav> [папка для команд]
//! ENROLL=<wav> — сначала записать образец голоса из первых 5 «Джарвис» этого файла.
use std::path::Path;
use std::time::Instant;

use jarvis_core::hearing::{Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels, SAMPLE_RATE};

fn read(p: &str) -> Vec<i16> {
    hound::WavReader::open(p).unwrap().samples::<i16>().map(|s| s.unwrap()).collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let pcm = read(&a[1]);
    let out = a.get(2);
    let eng = HearingEngines::load_with_voice(&HearingModels::in_dir(Path::new("models"))).unwrap();
    println!("модели: {} мс (голос: {})", eng.load_ms, eng.has_voice());
    let asr = jarvis_core::hearing::load_asr(&HearingModels::in_dir(Path::new("models"))).unwrap();
    let mut h = Hearing::new(&eng, HearingConfig::default()).unwrap();
    h.set_asr_model(asr.clone());
    let gate = std::env::var("GATE").map(|v| v != "0").unwrap_or(true);
    h.set_silence_gate(gate);
    if let Ok(e) = std::env::var("ENROLL") {
        h.start_enroll(5);
        for chunk in read(&e).chunks(160) {
            h.push(chunk, 0, |ev| match ev {
                HearingEvent::EnrollProgress { got, need, .. } => print!("образец {got}/{need}  "),
                HearingEvent::Enrolled(vp) => println!("— образец готов ({} записей)", vp.samples),
                _ => {}
            })
            .unwrap();
        }
        h = {
            // Новый слух с тем же образцом: состояние детекторов не тянется из записи образца.
            let mut n = Hearing::new(&eng, HearingConfig::default()).unwrap();
            n.set_voiceprint(h_voiceprint(&mut h));
            n.set_silence_gate(gate);
            n.set_asr_model(asr.clone());
            n
        };
    }
    let t = Instant::now();
    let mut pos = 0u64;
    let (mut n, mut rejected) = (0, 0);
    for chunk in pcm.chunks(160) {
        pos += chunk.len() as u64;
        let at = pos as f64 / SAMPLE_RATE as f64;
        h.push(chunk, 0, |ev| match ev {
            HearingEvent::Wake { score, voice, .. } => {
                print!("{at:7.2} «Джарвис» {score:.2} голос {} → ", voice.map(|(s, v)| format!("{s:.2} {v:?}")).unwrap_or("-".into()))
            }
            HearingEvent::WakeRejected { score, voice, .. } => {
                rejected += 1;
                println!("{at:7.2} «Джарвис» {score:.2}, голос чужой {voice:.2} — отказ");
            }
            HearingEvent::NoCommand => println!("без команды"),
            HearingEvent::Utterance(u) => {
                n += 1;
                println!("«{}» — {:.2} с (речь {} мс), дораспознавание {} мс", u.text.as_deref().unwrap_or("—"), u.pcm.len() as f64 / SAMPLE_RATE as f64, u.speech_ms, u.asr_tail_ms);
                if let Some(d) = out {
                    std::fs::create_dir_all(d).unwrap();
                    let mut w = hound::WavWriter::create(
                        format!("{d}/cmd_{n:02}.wav"),
                        hound::WavSpec { channels: 1, sample_rate: 16000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int },
                    )
                    .unwrap();
                    for s in &u.pcm {
                        w.write_sample(*s).unwrap();
                    }
                }
            }
            _ => {}
        })
        .unwrap();
    }
    let el = t.elapsed().as_secs_f64();
    let dur = pcm.len() as f64 / SAMPLE_RATE as f64;
    println!("команд: {n}, отказов по голосу: {rejected}; звук {dur:.0} с, обработка {:.1} с (RTF {:.3}), шлюз тишины пропустил {:.0} %", el, el / dur, h.gated_share() * 100.0);
}

fn h_voiceprint(h: &mut Hearing) -> Option<jarvis_voiceid::VoicePrint> {
    h.voiceprint()
}
