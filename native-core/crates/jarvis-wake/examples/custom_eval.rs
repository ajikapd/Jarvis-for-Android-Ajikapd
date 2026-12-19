//! Своё слово по записям владельца: запись k образцов из корпуса → шаблон → детектор на остальном звуке.
//!
//!   custom_eval [--k 5] [--seeds 0,1,2] [--from wake_only.wav] [--corpus corpus] [--out слово.bin]
//!               [--min-sim] <папка с фоном wav>...
//!
//! Образцы берутся из изолированных «Джарвис» файла `--from` (как при настоящей записи: слово окружено
//! тишиной), слово ищется на всех остальных «Джарвис» корпуса (в команде, с паузой, издалека),
//! ложные срабатывания считаются на фоне корпуса (`negative*.wav`) и на папках из аргументов.
//! Модель «Джарвис» (djarvis_v2/v3) тут НЕ участвует: только mel + эмбеддинги + шаблон.
use std::path::{Path, PathBuf};

use jarvis_wake::{CustomWord, Recording, WakeConfig, WakeDetector, WakeModels, CHUNK, SAMPLE_RATE};

fn read(p: &Path) -> Vec<i16> {
    let mut r = hound::WavReader::open(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert_eq!((r.spec().sample_rate, r.spec().channels), (SAMPLE_RATE as u32, 1), "{}", p.display());
    r.samples::<i16>().map(|s| s.unwrap()).collect()
}

struct Word {
    file: String,
    /// Начало/конец фразы и конец слова, с.
    a: f32,
    b: f32,
    end: f32,
}

fn align(corpus: &Path) -> Vec<Word> {
    std::fs::read_to_string(corpus.join("align.tsv"))
        .unwrap()
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            (c.len() >= 5 && c[4] != "-").then(|| Word {
                file: c[0].replace(".recovered", ""),
                a: c[1].parse().unwrap(),
                b: c[2].parse().unwrap(),
                end: c[4].parse().unwrap(),
            })
        })
        .collect()
}

fn collect(p: &Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        let mut v: Vec<_> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()).collect();
        v.sort();
        v.iter().for_each(|c| collect(c, out));
    } else if p.extension().is_some_and(|e| e == "wav") {
        out.push(p.to_path_buf());
    }
}

/// Срабатывания детектора на звуке: времена конца шага, с.
fn run(models: &std::sync::Arc<WakeModels>, word: &std::sync::Arc<CustomWord>, pcm: &[i16], thr: f32) -> Vec<f32> {
    let cfg = WakeConfig { threshold: thr, patience: 1, refractory_ms: 1500, silence_gate: true };
    let mut det = WakeDetector::new(models.clone(), cfg).unwrap();
    det.set_custom(Some(word.clone()));
    let mut hits = vec![];
    for c in pcm.chunks_exact(CHUNK) {
        if let Some(h) = det.push(c).unwrap() {
            hits.push(h.end_sample as f32 / SAMPLE_RATE as f32);
        }
    }
    hits
}

fn main() {
    let mut k = 5usize;
    let mut seeds = vec![0u64];
    let mut from = "wake_only.wav".to_string();
    let mut corpus = PathBuf::from("corpus");
    let mut out: Option<PathBuf> = None;
    let mut dirs: Vec<PathBuf> = vec![];
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--k" => k = it.next().unwrap().parse().unwrap(),
            "--seeds" => seeds = it.next().unwrap().split(',').map(|s| s.parse().unwrap()).collect(),
            "--from" => from = it.next().unwrap(),
            "--corpus" => corpus = it.next().unwrap().into(),
            "--out" => out = Some(it.next().unwrap().into()),
            _ => dirs.push(a.into()),
        }
    }
    let models = WakeModels::load(Path::new("models/openwakeword"), Path::new("models/openwakeword/djarvis_v2.onnx")).unwrap();
    let words = align(&corpus);
    let mut audio = std::collections::HashMap::new();
    for w in &words {
        audio.entry(w.file.clone()).or_insert_with(|| read(&corpus.join(&w.file).with_file_name(if w.file == "wake_cmd.wav" { "wake_cmd.recovered.wav".into() } else { w.file.clone() })));
    }
    let mut bg_files = vec![];
    for n in ["negative.wav", "negative_long.wav"] {
        bg_files.push(corpus.join(n));
    }
    for d in &dirs {
        collect(d, &mut bg_files);
    }
    let bg: Vec<Vec<i16>> = bg_files.iter().map(|p| read(p)).collect();
    let bg_hours: f64 = bg.iter().map(|b| b.len() as f64).sum::<f64>() / SAMPLE_RATE as f64 / 3600.0;

    let (mut tot_found, mut tot_words, mut tot_fa) = (0usize, 0usize, 0usize);
    for &seed in &seeds {
        let pool: Vec<usize> = words.iter().enumerate().filter(|(_, w)| w.file == from).map(|(i, _)| i).collect();
        let mut s = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mut idx = pool.clone();
        for i in (1..idx.len()).rev() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            idx.swap(i, (s >> 33) as usize % (i + 1));
        }
        let enroll: Vec<usize> = idx.into_iter().take(k).collect();
        let recs: Vec<(Vec<i16>, usize)> = enroll
            .iter()
            .map(|&i| {
                let w = &words[i];
                let pcm = &audio[&w.file];
                let from_s = ((w.a - 0.3).max(0.0) * SAMPLE_RATE as f32) as usize;
                let to_s = (((w.b + 0.5) * SAMPLE_RATE as f32) as usize).min(pcm.len());
                (pcm[from_s..to_s].to_vec(), (w.end * SAMPLE_RATE as f32) as usize - from_s)
            })
            .collect();
        let rr: Vec<Recording> = recs.iter().map(|(p, e)| Recording::new(&models, p, *e).unwrap()).collect();
        let word = match CustomWord::build("джарвис", &[], &rr) {
            Ok(w) => std::sync::Arc::new(w),
            Err(e) => {
                println!("seed {seed}: {e}");
                continue;
            }
        };
        if let Some(p) = &out {
            std::fs::write(p, word.to_bytes()).unwrap();
        }
        let thr = word.threshold;
        let (mut found, mut total) = (0, 0);
        for (i, w) in words.iter().enumerate() {
            if enroll.contains(&i) {
                continue;
            }
            // кусок вокруг слова: 3 с до и 2 с после, чтобы не гонять весь файл для каждого слова
            let pcm = &audio[&w.file];
            let a = ((w.end - 3.0).max(0.0) * SAMPLE_RATE as f32) as usize / CHUNK * CHUNK;
            let b = (((w.end + 2.0) * SAMPLE_RATE as f32) as usize).min(pcm.len());
            let hits = run(&models, &word, &pcm[a..b], thr);
            let t0 = a as f32 / SAMPLE_RATE as f32;
            total += 1;
            if hits.iter().any(|h| (h + t0) >= w.end - 0.4 && (h + t0) <= w.end + 1.0) {
                found += 1;
            }
        }
        let fa: usize = bg.iter().map(|b| run(&models, &word, b, thr).len()).sum();
        println!(
            "seed {seed}: качество {:.2}, порог {:.2}; слов найдено {found}/{total}; ложных {fa} на {:.2} ч = {:.1}/ч",
            word.quality, thr, bg_hours, fa as f64 / bg_hours
        );
        tot_found += found;
        tot_words += total;
        tot_fa += fa;
    }
    println!(
        "итого: найдено {tot_found}/{tot_words} ({:.0} %), ложных {:.1}/ч",
        100.0 * tot_found as f64 / tot_words.max(1) as f64,
        tot_fa as f64 / bg_hours / seeds.len() as f64
    );
}
