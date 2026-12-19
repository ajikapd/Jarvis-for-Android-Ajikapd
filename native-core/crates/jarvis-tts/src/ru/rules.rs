//! Правила чтения: русское слово с отмеченным ударением («мол+око») → фонемы IPA в стиле espeak-ng
//! (тот же набор символов и те же привычки, на которых обучены голоса Piper: ɭ для «л», ʌ/ɪ в
//! безударных слогах, ʲ — мягкость и т.д.). Сверка с espeak — пример `g2p_check`.
//!
//! Порядок: буквы → звуки (мягкость, «ё/е/ю/я» = j+гласная, ж/ш/ц твёрдые) → редукция гласных по
//! месту относительно ударения → озвончение/оглушение согласных → знак ударения перед ударной гласной.

/// Гласная буква (плюс «ӓ» — безударное ʌ из окончания -тся/-ться).
fn is_vowel(c: char) -> bool {
    super::stress::is_vowel(c) || c == 'ӓ'
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Vowel,
    Cons,
    J,
}

/// Один звук слова.
#[derive(Debug, Clone)]
struct Ph {
    s: &'static str,
    soft: bool,
    kind: Kind,
    /// Номер слога (для гласных) — по порядку гласных букв.
    syl: usize,
    /// Гласная — из какой буквы.
    letter: char,
    /// Гласная идёт после твёрдого шипящего/ц (ж, ш, ц).
    after_hard_sib: bool,
    /// Гласная после ч/щ.
    after_soft_sib: bool,
    /// Гласная после ц.
    after_ts: bool,
    /// Гласная после мягкого согласного (для «е, ё, ю, я, и»).
    after_soft: bool,
    /// Гласная — начало слова или после гласной/ь/ъ (тогда «е, ё, ю, я» дают j).
    iotated: bool,
    /// Гласная — последняя буква слова (открытый конечный слог).
    final_letter: bool,
    /// Мягкость не от следующей буквы, а от соседнего мягкого согласного.
    assim_soft: bool,
    /// Согласный смягчён следующей гласной (е, ё, и, ю, я), а не «ь».
    soft_by_vowel: bool,
    /// Не смягчать от соседа (с/з из «стн/здн»: espeak слышит там т/д).
    no_assim: bool,
}

fn cons(c: char) -> Option<&'static str> {
    Some(match c {
        'б' => "b",
        'в' => "v",
        'г' => "ɡ",
        'д' => "d",
        'ж' => "ʒ",
        'з' => "z",
        'к' => "k",
        'л' => "ɭ",
        'м' => "m",
        'н' => "n",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'ф' => "f",
        'х' => "x",
        'ц' => "ts",
        'ч' => "tʃ",
        // «ч» из чш/тш/дш: твёрдое (espeak: лучший → ɭˈutʃyj).
        'ӵ' => "tʃ",
        'ш' => "ʃ",
        'щ' => "ɕ",
        // с/з из «стн/здн» (т/д не слышно, но смягчения от соседа нет).
        'ꙃ' => "s",
        'ꙁ' => "z",
        _ => return None,
    })
}

const SOFTENING: &str = "еёиюяь";

fn always_hard(c: char) -> bool {
    matches!(c, 'ж' | 'ш' | 'ц' | 'ӵ')
}

fn voiced_pair(s: &str) -> Option<&'static str> {
    Some(match s {
        "p" => "b",
        "f" => "v",
        "k" => "ɡ",
        "t" => "d",
        "ʃ" => "ʒ",
        "s" => "z",
        _ => return None,
    })
}

fn voiceless_pair(s: &str) -> Option<&'static str> {
    Some(match s {
        "b" => "p",
        "v" => "f",
        "ɡ" => "k",
        "d" => "t",
        "ʒ" => "ʃ",
        "z" => "s",
        _ => return None,
    })
}

fn is_voiceless(s: &str) -> bool {
    matches!(s, "p" | "f" | "k" | "t" | "ʃ" | "s" | "ts" | "tʃ" | "x" | "ɕ")
}

/// Звонкий шумный, который озвончает предыдущий (в — не озвончает).
fn voices_previous(s: &str) -> bool {
    matches!(s, "b" | "ɡ" | "d" | "ʒ" | "z")
}

/// Слово (строчные буквы, «+» перед ударной гласной) → фонемы.
pub fn word_to_ipa(word: &str) -> String {
    let (letters, stress) = parse(word);
    let letters = lexical(&letters, stress);
    let (letters, stress) = (letters.0, letters.1);
    let mut ph = letters_to_ph(&letters);
    let n_syl = ph.iter().filter(|p| p.kind == Kind::Vowel).count();
    let stress = stress.or(if n_syl == 1 { Some(0) } else { None });
    reduce_vowels(&mut ph, stress);
    assimilate(&mut ph);
    render(&ph, stress)
}

/// «мол+око» → (буквы, номер ударной гласной).
fn parse(word: &str) -> (Vec<char>, Option<usize>) {
    let mut letters = Vec::new();
    let mut stress = None;
    let mut vowels = 0;
    let mut mark = false;
    for c in word.chars() {
        if c == '+' {
            mark = true;
            continue;
        }
        if is_vowel(c) {
            if mark || (c == 'ё' && stress.is_none()) {
                stress = Some(vowels);
            }
            vowels += 1;
            mark = false;
        }
        letters.push(c);
    }
    (letters, stress)
}

/// Особые написания, которые espeak читает иначе (что → што, -ого → -ово, сч → щ, -тся → -цца …).
fn lexical(letters: &[char], stress: Option<usize>) -> (Vec<char>, Option<usize>) {
    let w: String = letters.iter().collect();
    let mut s = w.clone();
    // «что», «чтобы» и их производные: ч → ш.
    if matches!(s.as_str(), "что" | "чтобы" | "чтоб" | "ничто" | "кое-что") || s.starts_with("что-") {
        if let Some(i) = s.find("чт") {
            s.replace_range(i..i + "ч".len(), "ш");
        }
    }
    // Родительный падеж прилагательных и местоимений: -ого/-его → -ово/-ево.
    const NOT_GEN: &[&str] = &["много", "немного", "намного", "строго", "дорого", "недорого", "убого", "полого", "отлого", "ого"];
    if (s.ends_with("ого") || s.ends_with("его")) && s.chars().count() > 3 && !NOT_GEN.contains(&s.as_str()) {
        let i = s.len() - "го".len();
        s.replace_range(i..i + "г".len(), "в");
    } else if s.ends_with("огося") || s.ends_with("егося") {
        let i = s.len() - "гося".len();
        s.replace_range(i..i + "г".len(), "в");
    }
    // Заимствования, где «е» после согласной — твёрдое «э» (как в словаре espeak).
    const HARD_E: &[(&str, &str)] = &[
        ("интернет", "интэрнэт"), ("интер", "интэр"), ("энер", "энэр"), ("проект", "проэкт"),
        ("модел", "модэл"), ("тенден", "тэндэн"), ("компьютер", "компьютэр"), ("дисплей", "дисплэй"),
        ("протекц", "протэкц"), ("альтерн", "альтэрн"), ("тест", "тэст"), ("отел", "отэл"),
        ("кафе", "кафэ"), ("кофе", "кофэ"), ("резюме", "резюмэ"), ("сервер", "сэрвэр"),
        ("планшет", "планшэт"), ("бизнес", "бизнэс"), ("менеджер", "мэнэджэр"), ("тенни", "тэнни"),
    ];
    for (a, b) in HARD_E {
        if let Some(i) = s.find(a) {
            // «интерес» — мягко (это не приставка интер-).
            if (i == 0 || *a == "интер" || *a == "энер") && !s[i..].starts_with("интерес") {
                s.replace_range(i..i + a.len(), b);
            }
        }
    }
    // «чн» как «шн» в части слов (конечно, скучно …).
    for (a, b) in [("конечно", "конешно"), ("скучн", "скушн"), ("нарочн", "нарошн"), ("яичниц", "яишниц"), ("скворечн", "скворешн")] {
        if s.starts_with(a) {
            s.replace_range(0..a.len(), b);
        }
    }
    // гк/гч → хк/хч (легко → ɭʲixkˈo).
    s = s.replace("гк", "хк").replace("гч", "хч");
    if s == "его" {
        s = "ево".into();
    }
    // сч, зч, жч → щ.
    for pat in ["сч", "зч", "жч"] {
        s = s.replace(pat, "щ");
    }
    // -тся/-ться → ца/цца (как espeak: «ться» с долгим ц).
    if s.ends_with("ться") {
        let i = s.len() - "ться".len();
        s.replace_range(i.., "цӓ");
    } else if s.ends_with("тся") {
        let i = s.len() - "тся".len();
        s.replace_range(i.., "цӓ");
    }
    // чш → ч(ш не слышно), тш/дш → ч, сш/зш → шш, сж/зж → жж.
    s = s.replace("чш", "ӵ").replace("тш", "ӵ").replace("дш", "ӵ");
    s = s.replace("сш", "шш").replace("зш", "шш").replace("сж", "жж").replace("зж", "жж");
    if s.starts_with("сегодн") {
        s.replace_range(0.."сегодн".len(), "севодн");
    }
    // Непроизносимые: вств → ств, стн → сн, здн → зн.
    s = s.replace("здравств", "здраств").replace("чувств", "чуств").replace("стн", "ꙃн").replace("здн", "ꙁн").replace("стл", "ꙃл");
    // дц/тц → ц (двадцать → dvˈɑtsʌtʲ).
    s = s.replace("дц", "ц").replace("тц", "ц");
    let out: Vec<char> = s.chars().collect();
    (out, stress)
}

fn letters_to_ph(l: &[char]) -> Vec<Ph> {
    let mut out: Vec<Ph> = Vec::new();
    let mut syl = 0;
    let base = |s: &'static str, kind: Kind| Ph {
        s,
        soft: false,
        kind,
        syl: 0,
        letter: ' ',
        after_hard_sib: false,
        after_soft_sib: false,
        after_ts: false,
        after_soft: false,
        iotated: false,
        final_letter: false,
        assim_soft: false,
        soft_by_vowel: false,
        no_assim: false,
    };
    for (i, &c) in l.iter().enumerate() {
        let next = l.get(i + 1).copied();
        let prev = if i > 0 { Some(l[i - 1]) } else { None };
        if let Some(s) = cons(c) {
            let mut p = base(s, Kind::Cons);
            p.soft = matches!(c, 'ч' | 'щ') || (!always_hard(c) && next.is_some_and(|n| SOFTENING.contains(n)));
            p.soft_by_vowel = p.soft && next.is_some_and(|n| n != 'ь');
            p.no_assim = matches!(c, 'ꙃ' | 'ꙁ');
            // espeak: «ль/нь» не перед гласной — твёрдые (больше → bˈoɭʃy, оттепель → …pʲiɭ, хорошенько → …nkʌ).
            if matches!(c, 'л' | 'н') && next == Some('ь') && !l.get(i + 2).is_some_and(|n| is_vowel(*n)) {
                p.soft = false;
            }
            // «ь» перед «е, ё, ю, я, и»: мягкость остаётся только у т и м (тье → tʲj, бье → bj).
            if next == Some('ь') && l.get(i + 2).is_some_and(|n| "еёиюя".contains(*n)) && !matches!(c, 'т' | 'м' | 'з' | 'ч') {
                p.soft = false;
            }
            // «бь/вь/пь/фь» не перед гласной — твёрдые (бровь → brˈof, всыпьте → …ptʲi).
            if matches!(c, 'б' | 'в' | 'п' | 'ф') && next == Some('ь') && !l.get(i + 2).is_some_and(|n| is_vowel(*n)) {
                p.soft = false;
            }
            // «х» у espeak не смягчается (хитрый → xˈitryj).
            if c == 'х' {
                p.soft = false;
            }
            out.push(p);
        } else if c == 'й' {
            out.push(base("j", Kind::J));
        } else if c == 'ь' || c == 'ъ' {
            // Разделительный перед гласной: j.
            if next.is_some_and(|n| "еёиюя".contains(n)) {
                // espeak: «тье» → tʲ j jɪ (лишняя j) — повторяем.
                out.push(base("j", Kind::J));
            }
        } else if is_vowel(c) {
            let mut p = base("", Kind::Vowel);
            p.letter = c;
            p.syl = syl;
            syl += 1;
            let pc = prev;
            p.after_hard_sib = pc.is_some_and(always_hard);
            p.after_soft_sib = pc.is_some_and(|c| matches!(c, 'ч' | 'щ'));
            p.after_ts = pc == Some('ц');
            p.after_soft = pc.is_some_and(|c| cons(c).is_some() && !always_hard(c));
            p.iotated = pc.is_none_or(|c| is_vowel(c) || c == 'ь' || c == 'ъ');
            p.final_letter = i + 1 == l.len();
            out.push(p);
        }
    }
    out
}

/// Гласные: ударная / безударная (первый предударный, начало слова, остальные, конец слова).
fn reduce_vowels(ph: &mut [Ph], stress: Option<usize>) {
    for p in ph.iter_mut().filter(|p| p.kind == Kind::Vowel) {
        let st = stress == Some(p.syl);
        let pre1 = stress.is_some_and(|s| p.syl + 1 == s);
        let first = p.syl == 0;
        let after_cons = !p.iotated;
        p.s = match p.letter {
            'а' | 'о' => {
                if st {
                    if p.letter == 'о' { "o" } else { "ɑ" }
                } else if p.letter == 'а' && p.after_soft_sib && p.final_letter {
                    "ʌ"
                } else if p.letter == 'а' && (pre1 || (first && !after_cons) || p.final_letter) {
                    "a"
                } else {
                    "ʌ"
                }
            }
            'ӓ' => "ʌ",
            'у' => "u",
            'ы' => "y",
            'э' => {
                if st { "ɛ" } else { "ɛ" }
            }
            'и' => {
                if p.after_hard_sib {
                    "y"
                } else if p.final_letter || (first && !after_cons) {
                    // espeak: «и» на краю слова — ɪ (и под ударением тоже: идт+и → tʲˈɪ).
                    "ɪ"
                } else {
                    "i"
                }
            }
            'е' => {
                if p.after_hard_sib {
                    if st { "ɛ" } else { "y" }
                } else if st {
                    "e"
                } else if p.iotated && (p.final_letter || first) {
                    "ɪ"
                } else {
                    "i"
                }
            }
            'ё' => {
                if p.after_hard_sib { "o" } else { "ɵ" }
            }
            'ю' => "u",
            'я' => {
                let post = stress.is_some_and(|s| p.syl > s);
                if st {
                    if p.iotated { "a" } else { "ɑ" }
                } else if p.iotated {
                    "a"
                } else if pre1 {
                    "a"
                } else if post || p.final_letter {
                    "ʌ"
                } else {
                    "ʌ"
                }
            }
            _ => "",
        };
        let _ = after_cons;
    }
}

/// Мягкость от следующего мягкого согласного (как в espeak): с/з перед мягкими т, д, н, с, з.
fn soften(ph: &mut [Ph]) {
    for i in (0..ph.len().saturating_sub(1)).rev() {
        if ph[i].kind != Kind::Cons || ph[i].soft || ph[i + 1].kind != Kind::Cons || !ph[i + 1].soft {
            continue;
        }
        let (a, b) = (ph[i].s, ph[i + 1].s);
        // Только если соседа смягчает гласная, а не «ь» (часть → tʃʲˈɑstʲ, но вместе → …sʲtʲi).
        if !ph[i + 1].soft_by_vowel {
            continue;
        }
        if ph[i].no_assim {
            continue;
        }
        let soften = (matches!(a, "s" | "z") && matches!(b, "t" | "d" | "n"))
            || (matches!(a, "t" | "d") && matches!(b, "t" | "d" | "s" | "z"))
            || (a == "t" && b == "n")
            || (a == "m" && matches!(b, "p" | "b"))
            || (a == b && matches!(a, "s" | "z" | "t" | "d"));
        if soften {
            ph[i].soft = true;
            ph[i].assim_soft = true;
        }
    }
}

/// Озвончение/оглушение: справа налево; конец слова оглушает.
fn assimilate(ph: &mut [Ph]) {
    soften(ph);
    let n = ph.len();
    for i in (0..n).rev() {
        if ph[i].kind != Kind::Cons {
            continue;
        }
        let next = ph.get(i + 1);
        let end = next.is_none();
        let next_cons = next.filter(|p| p.kind == Kind::Cons).map(|p| p.s);
        if !end && ph[i].s == "d" && next_cons == Some("t") {
            continue;
        }
        if end || next_cons.is_some_and(is_voiceless) {
            if let Some(v) = voiceless_pair(ph[i].s) {
                ph[i].s = v;
            }
        } else if next_cons.is_some_and(voices_previous) {
            if let Some(v) = voiced_pair(ph[i].s) {
                ph[i].s = v;
            }
        }
    }
}

fn render(ph: &[Ph], stress: Option<usize>) -> String {
    let mut out = String::new();
    for p in ph {
        match p.kind {
            Kind::Cons => {
                if p.soft && p.s == "z" {
                    out.push('ʑ'); // espeak мягкое з всегда пишет ʑ
                } else {
                    out.push_str(p.s);
                    if p.soft && p.s != "ɕ" {
                        out.push('ʲ');
                    }
                }
            }
            Kind::J => {
                out.push('j');
            }
            Kind::Vowel => {
                let st = stress == Some(p.syl);
                let jot = p.iotated && matches!(p.letter, 'е' | 'ё' | 'ю' | 'я');
                if jot {
                    // Начало слова: ˈja; «я/ю» после гласной: ˈja; «е/ё» после гласной: jˈe.
                    if st && matches!(p.letter, 'я' | 'ю') {
                        out.push('ˈ');
                        out.push('j');
                    } else {
                        out.push('j');
                        if st {
                            out.push('ˈ');
                        }
                    }
                } else if st {
                    out.push('ˈ');
                }
                out.push_str(p.s);
                // espeak: «ю» после согласного — u с меткой « " » (люди → ɭʲˈu"dʲɪ); модель её видела.
                if p.letter == 'ю' && !p.iotated {
                    out.push('"');
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        assert_eq!(word_to_ipa("д+обрый"), "dˈobryj");
        assert_eq!(word_to_ipa("в+ечер"), "vʲˈetʃʲir");
        assert_eq!(word_to_ipa("с+эр"), "sˈɛr");
        assert_eq!(word_to_ipa("гр+адусов"), "ɡrˈɑdusʌf");
    }
}
