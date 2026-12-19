//! Текст для разбора: нормализация, слова, основы слов (Snowball для русского), расстояние правки.

/// Нижний регистр, «ё» → «е», всё кроме букв, цифр, «%», «:» и «-» внутри слова — пробел.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let c = match c {
            'Ё' | 'ё' => 'е',
            _ => c.to_lowercase().next().unwrap_or(c),
        };
        let inner = |i: usize| i > 0 && i + 1 < chars.len() && chars[i - 1].is_alphanumeric() && chars[i + 1].is_alphanumeric();
        if c.is_alphanumeric() || c == '%' || ((c == ':' || c == '-' || c == '.' || c == ',') && inner(i) && chars[i - 1].is_ascii_digit() == chars[i + 1].is_ascii_digit() && (c == '-' || chars[i - 1].is_ascii_digit())) {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Слова нормализованного текста.
pub fn words(text: &str) -> Vec<String> {
    normalize(text).split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Расстояние Левенштейна по символам.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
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

/// Слово начинается с основы — точно или с одной заменённой буквой (ошибка распознавания) в основе
/// от 5 букв. Вставки/пропуски и первые две буквы не прощаются: «включи» ≠ «выключи», «напомни» ≠ «запомни».
pub fn word_has_stem(word: &str, stem: &str) -> bool {
    if word.starts_with(stem) {
        return true;
    }
    let s: Vec<char> = stem.chars().collect();
    let w: Vec<char> = word.chars().collect();
    if s.len() < 5 || w.len() < s.len() || w[..2] != s[..2] {
        return false;
    }
    w[..s.len()].iter().zip(&s).filter(|(a, b)| a != b).count() <= 1
}

const VOWELS: &str = "аеиоуыэюя";

fn rv(word: &[char]) -> usize {
    word.iter().position(|c| VOWELS.contains(*c)).map(|i| i + 1).unwrap_or(word.len())
}

fn r2(word: &[char]) -> usize {
    // R1 — после первой пары «гласная, согласная»; R2 — то же внутри R1.
    let r = |from: usize| -> usize {
        let mut i = from;
        while i + 1 < word.len() {
            if VOWELS.contains(word[i]) && !VOWELS.contains(word[i + 1]) {
                return i + 2;
            }
            i += 1;
        }
        word.len()
    };
    let r1 = r(0);
    r(r1).max(r1)
}

fn ends(w: &[char], start: usize, suf: &str) -> bool {
    let s: Vec<char> = suf.chars().collect();
    w.len() >= s.len() && w.len() - s.len() >= start && w[w.len() - s.len()..] == s[..]
}

/// Снять самое длинное окончание из списка (в зоне с `start`). `after_a`: окончания группы 1,
/// перед которыми должна быть «а» или «я» (сама она остаётся).
fn strip(w: &mut Vec<char>, start: usize, group1: &[&str], group2: &[&str]) -> bool {
    let mut best: Option<usize> = None;
    for s in group1 {
        let n = s.chars().count();
        if ends(w, start, s) && w.len() > n && w.len() - n - 1 >= start.saturating_sub(1) && matches!(w[w.len() - n - 1], 'а' | 'я') && best.is_none_or(|b| n > b) {
            best = Some(n);
        }
    }
    for s in group2 {
        let n = s.chars().count();
        if ends(w, start, s) && best.is_none_or(|b| n > b) {
            best = Some(n);
        }
    }
    if let Some(n) = best {
        w.truncate(w.len() - n);
        true
    } else {
        false
    }
}

const PERF_1: &[&str] = &["в", "вши", "вшись"];
const PERF_2: &[&str] = &["ив", "ивши", "ившись", "ыв", "ывши", "ывшись"];
const ADJ: &[&str] = &[
    "ее", "ие", "ые", "ое", "ими", "ыми", "ей", "ий", "ый", "ой", "ем", "им", "ым", "ом", "его", "ого", "ему", "ому", "их",
    "ых", "ую", "юю", "ая", "яя", "ою", "ею",
];
const PART_1: &[&str] = &["ем", "нн", "вш", "ющ", "щ"];
const PART_2: &[&str] = &["ивш", "ывш", "ующ"];
const REFL: &[&str] = &["ся", "сь"];
const VERB_1: &[&str] = &["ла", "на", "ете", "йте", "ли", "й", "л", "ем", "н", "ло", "но", "ет", "ют", "ны", "ть", "ешь", "нно"];
const VERB_2: &[&str] = &[
    "ила", "ыла", "ена", "ейте", "уйте", "ите", "или", "ыли", "ей", "уй", "ил", "ыл", "им", "ым", "ен", "ило", "ыло", "ено",
    "ят", "ует", "уют", "ит", "ыт", "ены", "ить", "ыть", "ишь", "ую", "ю",
];
const NOUN: &[&str] = &[
    "а", "ев", "ов", "ие", "ье", "е", "иями", "ями", "ами", "еи", "ии", "и", "ией", "ей", "ой", "ий", "й", "иям", "ям", "ием",
    "ем", "ам", "ом", "о", "у", "ах", "иях", "ях", "ы", "ь", "ию", "ью", "ю", "ия", "ья", "я",
];

/// Основа русского слова (алгоритм Snowball). Нерусские слова и числа возвращаются как есть.
pub fn stem(word: &str) -> String {
    let mut w: Vec<char> = word.chars().map(|c| if c == 'ё' { 'е' } else { c }).collect();
    if !w.iter().all(|c| ('а'..='я').contains(c)) {
        return word.to_owned();
    }
    let rv = rv(&w);
    let r2 = r2(&w);
    // Шаг 1.
    if !strip(&mut w, rv, PERF_1, PERF_2) {
        strip(&mut w, rv, &[], REFL);
        let adj = {
            let before = w.len();
            if strip(&mut w, rv, &[], ADJ) {
                strip(&mut w, rv, PART_1, PART_2);
                true
            } else {
                w.len() != before
            }
        };
        if !adj && !strip(&mut w, rv, VERB_1, VERB_2) {
            strip(&mut w, rv, &[], NOUN);
        }
    }
    // Шаг 2.
    if ends(&w, rv, "и") {
        w.pop();
    }
    // Шаг 3.
    strip(&mut w, r2, &[], &["ост", "ость"]);
    // Шаг 4.
    if ends(&w, rv, "нн") {
        w.pop();
    } else if strip(&mut w, rv, &[], &["ейш", "ейше"]) {
        if ends(&w, rv, "нн") {
            w.pop();
        }
    } else if ends(&w, rv, "ь") {
        w.pop();
    }
    w.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_text() {
        assert_eq!(normalize("Джарвис, включи фонарик!"), "джарвис включи фонарик");
        assert_eq!(normalize("Таймер на 5 минут, в 19:30."), "таймер на 5 минут в 19:30");
        assert_eq!(normalize("Громкость 40%"), "громкость 40%");
        assert_eq!(normalize("Всё — ёлка"), "все елка");
    }

    #[test]
    fn snowball() {
        // Эталон — Snowball Russian.
        for (w, s) in [
            ("включи", "включ"),
            ("фонарик", "фонарик"),
            ("фонарика", "фонарик"),
            ("громкость", "громкост"),
            ("напомни", "напомн"),
            ("погоду", "погод"),
            ("будильник", "будильник"),
            ("минут", "минут"),
            ("красивейший", "красив"),
            ("вечерами", "вечер"),
            ("открой", "откр"),
            ("позвони", "позвон"),
        ] {
            assert_eq!(stem(w), s, "{w}");
        }
    }

    #[test]
    fn fuzzy_stem() {
        assert!(word_has_stem("фонарики", "фонар"));
        assert!(word_has_stem("будильнег", "будильн"));
        assert!(!word_has_stem("свет", "свеч"));
        assert!(!word_has_stem("включи", "выключ"));
        assert!(!word_has_stem("напомни", "запомн"));
    }
}
