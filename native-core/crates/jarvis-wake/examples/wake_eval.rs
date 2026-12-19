//! Пакетная проверка детектора слова: ложные срабатывания в час и найденные слова.
//!
//!   wake_eval [--model m.onnx] [--thr 0.35,0.5,0.7] [--patience 1] [--no-gate] [--pos labels.tsv]
//!             [--gain-db N] <wav-или-папка>...
//! Pro replay: build with `--features adaptive-wake`, then add
//! `--adaptive-profile profile.bin --adaptive-route <microphone-id>` to compare
//! the base and proposed scores on the same frames without teaching the corpus.
//!
//! Файлы без `--pos` считаются фоном: любое срабатывание — ложное. С `--pos` (строки
//! «имя.wav⇥конец слова, с …») считается, сколько слов найдено в окне [конец−0,4; конец+1,0].
//! Срабатывания считаются так же, как в `WakeDetector` (patience, 1,5 с паузы после срабатывания),
//! но по оценкам шагов, поэтому все пороги прогоняются за один проход по звуку.
use std::path::{Path, PathBuf};
use std::time::Instant;

use jarvis_wake::{WakeConfig, WakeDetector, WakeModels, CHUNK, SAMPLE_RATE};

struct Args {
    model: PathBuf,
    thr: Vec<f32>,
    patience: Vec<u32>,
    gate: bool,
    gain_db: f32,
    pos: Option<PathBuf>,
    inputs: Vec<PathBuf>,
    #[cfg(feature = "adaptive-wake")]
    adaptive_profile: Option<PathBuf>,
    #[cfg(feature = "adaptive-wake")]
    adaptive_route: i32,
}

fn parse() -> Args {
    let mut a = Args {
        model: "models/openwakeword/djarvis_v2.onnx".into(),
        thr: vec![0.35, 0.5, 0.7],
        patience: vec![1],
        gate: true,
        gain_db: 0.0,
        pos: None,
        inputs: vec![],
        #[cfg(feature = "adaptive-wake")]
        adaptive_profile: None,
        #[cfg(feature = "adaptive-wake")]
        adaptive_route: 0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--model" => a.model = it.next().unwrap().into(),
            "--thr" => a.thr = it.next().unwrap().split(',').map(|s| s.parse().unwrap()).collect(),
            "--patience" => a.patience = it.next().unwrap().split(',').map(|s| s.parse().unwrap()).collect(),
            "--no-gate" => a.gate = false,
            "--gain-db" => a.gain_db = it.next().unwrap().parse().unwrap(),
            "--pos" => a.pos = Some(it.next().unwrap().into()),
            #[cfg(feature = "adaptive-wake")]
            "--adaptive-profile" => a.adaptive_profile = Some(it.next().expect("profile path").into()),
            #[cfg(feature = "adaptive-wake")]
            "--adaptive-route" => a.adaptive_route = it.next().expect("route id").parse().unwrap(),
            #[cfg(not(feature = "adaptive-wake"))]
            "--adaptive-profile" | "--adaptive-route" => panic!("rebuild with --features adaptive-wake"),
            _ => a.inputs.push(x.into()),
        }
    }
    a
}

fn collect(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect();
        v.sort();
        for c in v {
            collect(&c, out);
        }
    } else if p.extension().is_some_and(|e| e == "wav") {
        out.push(p.to_path_buf());
    }
}

fn read(p: &Path, gain: f32) -> Vec<i16> {
    let mut r = hound::WavReader::open(p).expect("WAV");
    let s = r.spec();
    assert_eq!((s.sample_rate, s.channels), (SAMPLE_RATE as u32, 1), "{}: нужен 16 кГц моно", p.display());
    r.samples::<i16>().map(|v| (v.unwrap() as f32 * gain).clamp(-32768.0, 32767.0) as i16).collect()
}

/// Срабатывания по оценкам шагов: (номер шага конца, оценка).
fn hits(scores: &[f32], thr: f32, patience: u32, refractory_steps: usize) -> Vec<(usize, f32)> {
    let (mut above, mut mute_until, mut out) = (0u32, 0usize, vec![]);
    for (i, &s) in scores.iter().enumerate() {
        let step = i + 1;
        if step <= mute_until {
            above = 0;
            continue;
        }
        above = if s >= thr { above + 1 } else { 0 };
        if above >= patience {
            above = 0;
            mute_until = step + refractory_steps;
            out.push((step, s));
        }
    }
    out
}

fn main() {
    let a = parse();
    let dir = Path::new("models/openwakeword");
    let models = WakeModels::load(dir, &a.model).expect("модели");
    #[cfg(feature = "adaptive-wake")]
    let profile = a.adaptive_profile.as_ref().map(|path| {
        let bytes = std::fs::read(path).expect("adaptive profile");
        let profile = jarvis_wake::AdaptiveWakeProfile::from_bytes(&bytes).expect("valid adaptive profile");
        assert_eq!(profile.model_key(), models.adaptive_key(), "profile belongs to another model");
        assert_eq!(profile.target(), "джарвис", "this eval uses the default word classifier");
        jarvis_wake::shared_adaptive_wake(profile)
    });
    let gain = 10f32.powf(a.gain_db / 20.0);
    let mut files = vec![];
    for p in &a.inputs {
        collect(p, &mut files);
    }
    let labels: std::collections::HashMap<String, Vec<f32>> = a
        .pos
        .as_ref()
        .map(|p| {
            std::fs::read_to_string(p)
                .unwrap()
                .lines()
                .filter_map(|l| {
                    let (n, e) = l.split_once('\t')?;
                    Some((n.to_string(), e.split_whitespace().map(|v| v.parse().unwrap()).collect()))
                })
                .collect()
        })
        .unwrap_or_default();
    let refractory = (1500 * SAMPLE_RATE / 1000 + CHUNK - 1) / CHUNK;

    let mut all: Vec<(String, f64, Vec<f32>)> = vec![];
    #[cfg(feature = "adaptive-wake")]
    let mut all_proposed: Vec<(String, f64, Vec<f32>)> = vec![];
    let t = Instant::now();
    let mut gated = (0u64, 0u64);
    for f in &files {
        let pcm = read(f, gain);
        let cfg = WakeConfig { threshold: 2.0, patience: 1, refractory_ms: 0, silence_gate: a.gate };
        let mut det = WakeDetector::new(models.clone(), cfg).unwrap();
        #[cfg(feature = "adaptive-wake")]
        {
            use jarvis_wake::WakeEngine;
            det.set_adaptive_profile(profile.clone());
            det.set_adaptive_route(a.adaptive_route);
        }
        let mut scores = Vec::with_capacity(pcm.len() / CHUNK);
        #[cfg(feature = "adaptive-wake")]
        let mut proposed = Vec::with_capacity(pcm.len() / CHUNK);
        for c in pcm.chunks_exact(CHUNK) {
            det.push(c).unwrap();
            scores.push(det.last_score());
            #[cfg(feature = "adaptive-wake")]
            proposed.push(det.adaptive_scores().1);
        }
        gated.0 += det.gated_steps;
        gated.1 += det.total_steps;
        all.push((f.file_name().unwrap().to_string_lossy().into_owned(), pcm.len() as f64 / SAMPLE_RATE as f64, scores));
        #[cfg(feature = "adaptive-wake")]
        all_proposed.push((f.file_name().unwrap().to_string_lossy().into_owned(), pcm.len() as f64 / SAMPLE_RATE as f64, proposed));
    }
    let hours: f64 = all.iter().map(|x| x.1).sum::<f64>() / 3600.0;
    println!(
        "модель {}, файлов {}, звука {:.2} ч, обработка {:.0} с (RTF {:.4}), шлюз пропустил {:.0}% шагов, усиление {} дБ",
        a.model.display(), all.len(), hours, t.elapsed().as_secs_f64(),
        t.elapsed().as_secs_f64() / (hours * 3600.0).max(1e-9),
        100.0 * gated.0 as f64 / gated.1.max(1) as f64, a.gain_db
    );
    #[allow(unused_mut)]
    let mut comparisons = vec![("base", &all)];
    #[cfg(feature = "adaptive-wake")]
    if profile.is_some() { comparisons.push(("proposed", &all_proposed)); }
    for (variant, all) in comparisons {
    for &p in &a.patience {
        for &thr in &a.thr {
            let (mut found, mut total, mut fa) = (0usize, 0usize, 0usize);
            let mut worst: Vec<(f32, String, f64)> = vec![];
            for (name, _, sc) in all {
                let h = hits(sc, thr, p, refractory);
                let ends = labels.get(name);
                let mut used = vec![false; h.len()];
                if let Some(ends) = ends {
                    for &e in ends {
                        total += 1;
                        let m = h.iter().position(|&(st, _)| {
                            let t = st as f32 * CHUNK as f32 / SAMPLE_RATE as f32;
                            t >= e - 0.4 && t <= e + 1.0
                        });
                        if let Some(i) = m {
                            if !used[i] {
                                used[i] = true;
                                found += 1;
                            }
                        }
                    }
                }
                for (i, &(st, s)) in h.iter().enumerate() {
                    if !used[i] {
                        fa += 1;
                        worst.push((s, name.clone(), st as f64 * CHUNK as f64 / SAMPLE_RATE as f64));
                    }
                }
            }
            let pos = if a.pos.is_some() { format!("найдено {found}/{total}, ") } else { String::new() };
            println!(
                "{variant}: порог {thr:<4} patience {p}: {pos}ложных {fa} = {:.1}/час",
                fa as f64 / hours.max(1e-9)
            );
            if std::env::var("WORST").is_ok() {
                worst.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap());
                for (s, n, t) in worst.iter().take(8) {
                    println!("    {s:.3} {n} @ {t:.1} с");
                }
            }
        }
    }
    }
    if let Ok(dir) = std::env::var("DUMP") {
        std::fs::create_dir_all(&dir).unwrap();
        for (name, _, sc) in &all {
            let bytes: Vec<u8> = sc.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::write(Path::new(&dir).join(format!("{name}.f32")), bytes).unwrap();
        }
    }
}
