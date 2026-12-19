//! Сверка правил чтения с espeak: training/g2p/work/espeak_words.tsv (слово → фонемы espeak).
//! Ударение берётся из ответа espeak (номер гласной перед «ˈ»), чтобы проверялись только правила.
//!   cargo run --release -p jarvis-tts --example g2p_check -- training/g2p/work/espeak_words.tsv [сколько примеров]
use std::collections::HashMap;

use jarvis_tts::ru::rules::word_to_ipa;
use jarvis_tts::ru::stress::is_vowel;

const VOWEL_PH: &str = "aɑʌoeɛiɪuyɵə";

fn strip(s: &str) -> String {
    s.chars().filter(|c| *c != 'ˈ' && *c != 'ˌ').collect()
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let show: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(40);
    let data = std::fs::read_to_string(&a[1]).unwrap();
    let (mut all, mut ok, mut ok_nostress, mut skipped) = (0, 0, 0, 0);
    let mut diffs: HashMap<String, (usize, String)> = HashMap::new();
    for line in data.lines() {
        let Some((w, want)) = line.split_once('\t') else { continue };
        if want.contains('^') {
            skipped += 1;
            continue;
        }
        let Some(pos) = want.find('ˈ') else { skipped += 1; continue };
        let stress_vowel = want[..pos].chars().filter(|c| VOWEL_PH.contains(*c)).count();
        let letters_v = w.chars().filter(|c| is_vowel(*c)).count();
        let want_v = want.chars().filter(|c| VOWEL_PH.contains(*c)).count();
        if letters_v != want_v {
            skipped += 1;
            continue;
        }
        // Слово с «+» перед ударной гласной.
        let mut marked = String::new();
        let mut vi = 0;
        for c in w.chars() {
            if is_vowel(c) {
                if vi == stress_vowel {
                    marked.push('+');
                }
                vi += 1;
            }
            marked.push(c);
        }
        all += 1;
        let got = word_to_ipa(&marked);
        let want_plain = want.replace('ˌ', "");
        if got == want_plain {
            ok += 1;
        } else {
            if strip(&got) == strip(want) {
                ok_nostress += 1;
            }
            let e = diffs.entry(format!("{got} ≠ {want_plain}")).or_insert((0, marked.clone()));
            e.0 += 1;
        }
    }
    println!("слов {all} (пропущено {skipped}): совпало {ok} ({:.1} %), ещё {ok_nostress} — только знак ударения", ok as f64 * 100.0 / all as f64);
    let mut v: Vec<_> = diffs.into_iter().collect();
    v.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
    for (d, (_, w)) in v.iter().take(show) {
        println!("{w:20} {d}");
    }
}
