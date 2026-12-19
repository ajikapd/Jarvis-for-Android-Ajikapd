//! Отбор синтетического набора голоса: для каждой записи — что распознано (ошибка по буквам
//! относительно текста) и насколько голос похож на образец (CAM++, косинус к среднему образца).
//!   cargo run --release -p jarvis-asr --example tts_filter -- <папка wav 16k> <metadata.csv> <образцы wav 16k…> > report.tsv
//! Вывод: ключ, длительность, CER, сходство, распознанный текст.
use std::path::Path;

use jarvis_asr::{AsrModels, AsrStream};
use jarvis_voiceid::{VoiceModel, VoicePrint};

fn read(p: &Path) -> Vec<i16> {
    hound::WavReader::open(p).unwrap().samples::<i16>().map(|s| s.unwrap()).collect()
}

fn norm(s: &str) -> Vec<char> {
    s.to_lowercase()
        .replace('ё', "е")
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect()
}

fn lev(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + (ca != cb) as usize).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = Path::new(&a[1]);
    let asr = AsrModels::load(Path::new("models/asr")).unwrap();
    let vm = VoiceModel::load(Path::new("models/voice/campplus_zh_en.onnx")).unwrap();
    let refs: Vec<Vec<f32>> = a[3..].iter().filter_map(|p| vm.embed(&read(Path::new(p))).unwrap()).collect();
    let print = VoicePrint::from_embeddings(&refs).unwrap();
    for line in std::fs::read_to_string(&a[2]).unwrap().lines() {
        let mut f = line.split('|');
        let (Some(key), Some(text)) = (f.next(), f.next()) else { continue };
        let p = dir.join(format!("{key}.wav"));
        if !p.exists() {
            continue;
        }
        let pcm = read(&p);
        let mut s = AsrStream::new(asr.clone()).unwrap();
        s.accept(&pcm).unwrap();
        s.finish().unwrap();
        let got = s.text();
        let (r, h) = (norm(text), norm(&got));
        let cer = lev(&r, &h) as f32 / r.len().max(1) as f32;
        let sim = vm.embed(&pcm).unwrap().map(|e| print.score(&e)).unwrap_or(0.0);
        println!("{key}\t{:.2}\t{cer:.3}\t{sim:.3}\t{got}", pcm.len() as f32 / 16000.0);
    }
}
