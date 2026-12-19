//! Весь слух ядра на длинных записях: сколько раз сработало слово и сколько кандидатов отбросили проверки.
//!
//!   wake_gate_eval [--backend oww|vosk] [--no-vad] [--asr] [--no-asr-custom] [--sens 0|1|2] [--word слово.bin] [--labels align.tsv]
//!                  [--v2] [--patience N] [--enroll ФРАЗА ЧИСЛО ДУБЛИ.wav] <wav>...
//!
//! Без `--labels` любое срабатывание считается ложным (фон). С `--labels corpus/align.tsv` слова владельца
//! считаются найденными, если принятое срабатывание попало в [конец слова − 0,4 с; конец слова + 1,0 с].
//! Звук подаётся порциями по 10 мс, как с микрофона. Команда после слова не разбирается: слух работает
//! в режиме «только слово», чтобы ложное срабатывание не прятало следующие.
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use jarvis_core::hearing::{Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels, SAMPLE_RATE};

fn read(p: &str) -> Vec<i16> {
    let mut reader = hound::WavReader::open(p).unwrap_or_else(|e| panic!("{p}: {e}"));
    let spec = reader.spec();
    assert_eq!((spec.sample_rate as u64, spec.channels, spec.bits_per_sample), (SAMPLE_RATE, 1, 16), "{p}");
    reader.samples::<i16>().map(|s| s.unwrap()).collect()
}

fn main() {
    let mut cfg = HearingConfig::default();
    let (mut sens, mut word, mut labels) = (1u8, None::<String>, None::<String>);
    let mut files = vec![];
    let mut v2 = false;
    let mut backend = jarvis_wake::WakeBackendKind::Oww;
    let mut enroll = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--v2" => v2 = true,
            "--backend" => backend = jarvis_wake::WakeBackendKind::parse(&it.next().expect("backend")).expect("oww or vosk"),
            "--enroll" => {
                let text = it.next().expect("фраза");
                let count = it.next().expect("число дублей").parse().unwrap();
                enroll = Some((text, count, it.next().expect("запись дублей")));
            }
            "--no-vad" => cfg.confirm.speech_gate = false,
            "--asr" => cfg.confirm.asr_jarvis = true,
            "--no-asr-custom" => cfg.confirm.asr_custom = false,
            "--sens" => sens = it.next().unwrap().parse().unwrap(),
            "--word" => word = it.next(),
            "--labels" => labels = it.next(),
            "--patience" => cfg.wake.patience = it.next().unwrap().parse().unwrap(),
            _ => files.push(a),
        }
    }
    let dir = Path::new("models");
    let mut models = if v2 { HearingModels::in_dir(dir) } else { HearingModels::for_pro(dir) };
    if v2 { models.wake_classifier = models.oww_dir.join("djarvis_v2.onnx"); }
    println!("backend: {}; модель: {}", backend.as_str(), if backend == jarvis_wake::WakeBackendKind::Oww {
        models.wake_classifier.display().to_string()
    } else {
        models.vosk_dir.display().to_string()
    });
    let eng = HearingEngines::load_backend(&models, backend).unwrap();
    assert!(word.is_none() || enroll.is_none(), "выберите один способ загрузки шаблона");
    let asr = jarvis_core::hearing::load_asr(&models).unwrap();
    let mut custom = word.map(|p| Arc::new(jarvis_wake::CustomWord::from_bytes(&std::fs::read(p).unwrap()).expect("слово")));
    if let Some((text, count, file)) = enroll {
        let mut h = Hearing::new(&eng, cfg).unwrap();
        h.set_asr_model(asr.clone());
        assert!(h.start_word_enroll(&text, count), "запись слова недоступна");
        for chunk in read(&file).chunks(160) {
            h.push(chunk, 0, |event| match event {
                HearingEvent::WordEnrollProgress { got, need, heard, similarity, .. } => {
                    println!("дубль {got}/{need}: «{heard}», сходство {similarity:.2}");
                }
                HearingEvent::WordEnrollRejected { reason } => println!("дубль отклонён: {reason}"),
                HearingEvent::WordEnrolled(word) => {
                    custom = Some(Arc::new(jarvis_wake::CustomWord::from_bytes(&word.to_bytes()).unwrap()));
                }
                _ => {}
            }).unwrap();
            if custom.is_some() {
                break;
            }
        }
        assert!(custom.is_some(), "шаблон не построен");
    }
    if let Some(w) = &custom {
        println!("своё слово «{}», порог {:.2}, записей {}, услышано: {:?}", w.text, w.threshold, w.recordings, w.heard);
    }
    let truth: Vec<(String, f32)> = labels
        .map(|p| {
            std::fs::read_to_string(p)
                .unwrap()
                .lines()
                .filter_map(|l| {
                    let c: Vec<&str> = l.split('\t').collect();
                    (c.len() >= 5 && c[4] != "-").then(|| (c[0].replace(".recovered", ""), c[4].parse().unwrap()))
                })
                .collect()
        })
        .unwrap_or_default();

    let (mut hours, mut accepted_all, mut dismissed_all, mut found, mut total) = (0f64, 0usize, 0usize, 0usize, 0usize);
    let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
    for f in &files {
        let pcm = read(f);
        let name = Path::new(f).file_name().unwrap().to_string_lossy().replace("wake_cmd.recovered", "wake_cmd");
        let mut h = Hearing::new(&eng, cfg).unwrap();
        h.set_asr_model(asr.clone());
        h.set_custom_word(custom.clone());
        h.set_wake_sensitivity(sens);
        let mut at = 0u64;
        let (mut acc, mut dis) = (Vec::<f32>::new(), 0usize);
        let t = Instant::now();
        for c in pcm.chunks(160) {
            at += c.len() as u64;
            let now = at as f32 / SAMPLE_RATE as f32;
            h.push(c, 0, |ev| match ev {
                HearingEvent::Wake { .. } => {
                    acc.push(now);
                    // Слух «только слово»: сразу забываем команду, чтобы следующее слово не пропустить.
                }
                HearingEvent::WakeDismissed { reason, .. } => {
                    dis += 1;
                    let key = if reason.starts_with("услышано") { "распознавание: другое слово".to_string() } else { reason };
                    *reasons.entry(key).or_default() += 1;
                }
                _ => {}
            })
            .unwrap();
            if h.is_listening() {
                h.cancel_command();
            }
        }
        let dur = pcm.len() as f64 / SAMPLE_RATE as f64;
        hours += dur / 3600.0;
        let ends: Vec<f32> = truth.iter().filter(|(n, _)| *n == name).map(|(_, e)| *e).collect();
        let mut used = vec![false; acc.len()];
        for e in &ends {
            total += 1;
            if let Some(i) = acc.iter().enumerate().position(|(i, &t)| !used[i] && t >= e - 0.4 && t <= e + 1.0) {
                used[i] = true;
                found += 1;
            }
        }
        let fa = used.iter().filter(|u| !**u).count();
        accepted_all += fa;
        dismissed_all += dis;
        println!(
            "{name}: {:.1} мин (RTF {:.3}); слов найдено {}/{}, ложных принято {fa}, отброшено проверками {dis}",
            dur / 60.0,
            t.elapsed().as_secs_f64() / dur,
            used.iter().filter(|u| **u).count(),
            ends.len()
        );
    }
    println!(
        "ИТОГО backend={} sensitivity={} threshold={:.2}; {hours:.2} ч; слов найдено {found}/{total}; ложных принято {accepted_all} = {:.1}/ч; кандидатов отброшено {dismissed_all} ({:.1}/ч) {reasons:?}",
        backend.as_str(), sens, jarvis_core::hearing::wake_threshold(sens),
        accepted_all as f64 / hours,
        dismissed_all as f64 / hours
    );
}
