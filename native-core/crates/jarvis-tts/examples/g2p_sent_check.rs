//! Сверка фонем целых фраз с espeak: training/g2p/work/espeak_sents.tsv (текст → фонемы, предложения через « ‖ »).
//!   cargo run --release -p jarvis-tts --example g2p_sent_check -- training/g2p/work/espeak_sents.tsv [сколько расхождений показать]
use std::collections::HashMap;
use std::path::Path;

use jarvis_tts::ru::sentence::Phonemizer;
use jarvis_tts::ru::stress::Accentor;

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
    let show: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
    let acc = Accentor::load(Path::new("models/g2p/accentor.bin")).unwrap();
    let ph = Phonemizer { accentor: &acc };
    let data = std::fs::read_to_string(&a[1]).unwrap();
    let (mut n, mut exact, mut err, mut total) = (0usize, 0usize, 0usize, 0usize);
    let (mut wn, mut wok) = (0usize, 0usize);
    let mut words: HashMap<(String, String), usize> = HashMap::new();
    for line in data.lines() {
        let Some((text, want)) = line.split_once('\t') else { continue };
        let got = ph.sentences(text).join(" ‖ ");
        n += 1;
        let (g, w): (Vec<char>, Vec<char>) = (got.chars().collect(), want.chars().collect());
        let e = lev(&g, &w);
        err += e;
        total += w.len();
        if e == 0 {
            exact += 1;
        }
        let gw: Vec<&str> = got.split([' ', '‖']).filter(|s| !s.is_empty()).collect();
        let ww: Vec<&str> = want.split([' ', '‖']).filter(|s| !s.is_empty()).collect();
        if gw.len() == ww.len() {
            for (x, y) in gw.iter().zip(&ww) {
                wn += 1;
                if x == y {
                    wok += 1;
                } else {
                    *words.entry((x.to_string(), y.to_string())).or_default() += 1;
                }
            }
        } else if show > 0 && e > 0 {
            eprintln!("СЛОВ НЕ СТОЛЬКО: {text}\n   мы: {got}\n   es: {want}");
        }
    }
    let mut ws: Vec<_> = words.into_iter().collect();
    ws.sort_by(|a, b| b.1.cmp(&a.1));
    println!("фраз {n}: совпало целиком {exact} ({:.1}%), ошибок по символам {:.2}%, слов совпало {:.1}% ({wok}/{wn})", exact as f64 * 100.0 / n as f64, err as f64 * 100.0 / total as f64, wok as f64 * 100.0 / wn.max(1) as f64);
    for ((g, w), c) in ws.iter().take(show) {
        println!("{c:4}  мы {g:20} es {w}");
    }
}
