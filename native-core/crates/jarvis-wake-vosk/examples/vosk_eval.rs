//! PC-eval Vosk wake + latency to first hit.
//!
//!   vosk_eval [--model DIR] [--thr 0.5,0.7] [--patience 1] [--no-gate] <wav...>
use std::path::{Path, PathBuf};
use std::time::Instant;

use jarvis_wake::{WakeConfig, SAMPLE_RATE};
use jarvis_wake_vosk::{VoskModels, VoskWakeDetector};

fn main() {
    let mut model = PathBuf::from("models/vosk");
    let mut thr = vec![0.5f32, 0.7];
    let mut patience = vec![1u32];
    let mut gate = true;
    let mut inputs = vec![];
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--model" => model = it.next().unwrap().into(),
            "--thr" => thr = it.next().unwrap().split(',').map(|s| s.parse().unwrap()).collect(),
            "--patience" => {
                patience = it.next().unwrap().split(',').map(|s| s.parse().unwrap()).collect()
            }
            "--no-gate" => gate = false,
            _ => inputs.push(PathBuf::from(x)),
        }
    }
    let models = VoskModels::load(&model).expect("vosk model");
    println!("модель {}", models.path().display());

    let mut files = vec![];
    for p in &inputs {
        collect(p, &mut files);
    }

    let mut pcm_cache: Vec<(String, f64, Vec<i16>)> = vec![];
    for f in &files {
        let pcm = read(f);
        let secs = pcm.len() as f64 / SAMPLE_RATE as f64;
        pcm_cache.push((
            f.file_name().unwrap().to_string_lossy().into_owned(),
            secs,
            pcm,
        ));
    }
    let hours: f64 = pcm_cache.iter().map(|x| x.1).sum::<f64>() / 3600.0;
    println!("файлов {}, звука {:.3} ч", pcm_cache.len(), hours);

    for &p in &patience {
        for &threshold in &thr {
            let t = Instant::now();
            let mut total_hits = 0usize;
            let mut fa = 0usize;
            let mut fa_secs = 0.0f64;
            let mut pos_secs = 0.0f64;
            let mut pos_hits = 0usize;
            let mut first_lat_ms: Vec<f64> = vec![];
            for (name, secs, pcm) in &pcm_cache {
                let cfg = WakeConfig {
                    threshold,
                    patience: p,
                    refractory_ms: 1500,
                    silence_gate: gate,
                };
                let mut det = VoskWakeDetector::new(models.clone(), cfg).unwrap();
                let mut hits = 0usize;
                let mut first_hit_sample: Option<u64> = None;
                let speech_start = first_loud_sample(pcm);
                let step = 1280usize; // 80 мс
                for c in pcm.chunks(step) {
                    if let Ok(Some(h)) = det.push(c) {
                        hits += 1;
                        if first_hit_sample.is_none() {
                            first_hit_sample = Some(h.end_sample);
                        }
                    }
                }
                let expect_pos =
                    name.contains("owner") || name.contains("wake") || name.contains("enroll");
                if expect_pos {
                    pos_secs += secs;
                    pos_hits += hits;
                    if let (Some(hit), Some(start)) = (first_hit_sample, speech_start) {
                        let lat = (hit as f64 - start as f64) * 1000.0 / SAMPLE_RATE as f64;
                        first_lat_ms.push(lat);
                        println!(
                            "  pos {name}: hits={hits} ({secs:.1}s), first_hit_after_speech={lat:.0} мс"
                        );
                    } else {
                        println!("  pos {name}: hits={hits} ({secs:.1}s)");
                    }
                } else {
                    fa_secs += secs;
                    fa += hits;
                    if hits > 0 {
                        println!("  FA  {name}: hits={hits} ({secs:.1}s)");
                    }
                }
                total_hits += hits;
            }
            let wall = t.elapsed().as_secs_f64();
            let fa_rate = if fa_secs > 0.0 {
                fa as f64 / (fa_secs / 3600.0)
            } else {
                0.0
            };
            let lat_avg = if first_lat_ms.is_empty() {
                f64::NAN
            } else {
                first_lat_ms.iter().sum::<f64>() / first_lat_ms.len() as f64
            };
            println!(
                "thr={threshold:.2} patience={p}: hits={total_hits} (pos {pos_hits} / {pos_secs:.1}s), FA={fa} (~{fa_rate:.1}/ч), avg_lat_after_speech={lat_avg:.0} мс, RTF={rtf:.3}",
                rtf = wall / (hours * 3600.0).max(1e-9)
            );
        }
    }
}

fn first_loud_sample(pcm: &[i16]) -> Option<u64> {
    const WIN: usize = 1600; // 100 мс
    let mut i = 0usize;
    while i + WIN <= pcm.len() {
        let mut sum = 0.0f64;
        for &s in &pcm[i..i + WIN] {
            let v = s as f64;
            sum += v * v;
        }
        let rms = (sum / WIN as f64).sqrt();
        if rms > 500.0 {
            return Some(i as u64);
        }
        i += WIN / 2;
    }
    None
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

fn read(p: &Path) -> Vec<i16> {
    let mut r = hound::WavReader::open(p).expect("wav");
    let s = r.spec();
    assert_eq!(
        (s.sample_rate, s.channels),
        (SAMPLE_RATE as u32, 1),
        "{}: 16k mono",
        p.display()
    );
    r.samples::<i16>().map(|v| v.unwrap()).collect()
}
