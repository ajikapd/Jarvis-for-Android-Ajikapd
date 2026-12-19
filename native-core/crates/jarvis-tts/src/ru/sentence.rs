//! Фраза → фонемы, как их видел Piper при обучении (espeak-ng на уровне предложения):
//! слова через пробел, знаки препинания приклеены к слову, тире → «;», кавычки и скобки — нет;
//! служебные слова («в», «на», «не», «что»…) без ударения в той форме, что даёт espeak.
//! Числа, время, проценты и латиница сначала разворачиваются словами ([super::normalize]).

use super::normalize::normalize;
use super::rules::word_to_ipa;
use super::stress::Accentor;

/// Служебные слова внутри фразы: так их произносит espeak (без ударения, свои формы).
/// Сверено с espeak-ng («мама X мама»).
fn clitic(w: &str) -> Option<&'static str> {
    Some(match w {
        "в" => "v",
        "во" => "vʌ",
        "на" => "nə",
        "не" => "nʲɪ",
        "ни" => "nʲɪ",
        "и" => "ɪ",
        "а" => "a",
        "но" => "no",
        "что" => "ʃto",
        "же" => "ʒy",
        "бы" => "by",
        "по" => "pʌ",
        "за" => "za",
        "из" => "ɪs",
        "к" => "k",
        "с" => "s",
        "со" => "sʌ",
        "у" => "u",
        "о" => "ʌ",
        "об" => "ʌb",
        "от" => "ʌt",
        "для" => "dɭʲɑ",
        "при" => "prʲɪ",
        "над" => "nɑt",
        "под" => "pʌt",
        "или" => "ˌɪɭʲɪ",
        "ли" => "ɭʲˈɪ",
        _ => return None,
    })
}

/// Связки и вспомогательные глаголы: в речи без полного ударения (как у espeak).
fn weak(w: &str) -> Option<&'static str> {
    Some(match w {
        "был" => "byɭ",
        "было" => "bˌyɭʌ",
        "были" => "bˌyɭʲɪ",
        "быть" => "bytʲ",
        "будет" => "bˌudʲit",
        "будут" => "bˌudut",
        "буду" => "bˌudu",
        "может" => "mˌoʒyt",
        "могут" => "mˌoɡut",
        "есть" => "jestʲ",
        "мог" => "mok",
        // Частные слова, где чтение у espeak (и в речи) — не по общим правилам.
        "часа" => "tʃʲisˈɑ",
        "кофе" => "kˈofʲi",
        _ => return None,
    })
}

/// «не был», «не было», «не были» — одно слово с ударением на «не» (как в речи и у espeak).
fn ne_merge(next: &str) -> Option<&'static str> {
    Some(match next {
        "был" => "nʲˈebyɭ",
        "было" => "nʲˈebyɭʌ",
        "были" => "nʲˈebyɭʲɪ",
        "была" => "nʲibyɭˈɑ",
        _ => return None,
    })
}

/// Имена и названия, где ударятор ошибается (ударение — «+»).
fn named(w: &str) -> Option<&'static str> {
    Some(match w {
        "джарвис" => "дж+арвис",
        "телеграм" => "телегр+ам",
        "ютуб" => "ют+уб",
        "тикток" => "тикт+ок",
        "вайфай" => "вайф+ай",
        "блютуз" => "блют+уз",
        "андроид" => "андро+ид",
        "гигачат" => "гигач+ат",
        "гугл" => "г+угл",
        "грок" => "гр+ок",
        "джемини" => "дж+емини",
        "редми" => "р+едми",
        "сяоми" => "сяом+и",
        "была" => "был+а",
        "сэр" => "с+эр",
        "мисс" => "м+исс",
        _ => return None,
    })
}

/// Название буквы с ударением («ˈи» → «ˈi», «ˈт» → «tˈɛ»): так аббревиатуры читают по буквам, как их
/// называет диктор («и-и», «тэ-вэ», «эс-эм-эс»). Без этого фонемы «ТВ» — «tf», «ИИ» — «ɪˈɪ»: гудение.
pub fn letter_name(c: char) -> Option<&'static str> {
    Some(match c {
        'а' => "ˈɑ", 'б' => "bˈɛ", 'в' => "vˈɛ", 'г' => "ɡˈɛ", 'д' => "dˈɛ", 'е' => "jˈe", 'ё' => "jˈɵ", 'ж' => "ʒˈɛ",
        'з' => "zˈɛ", 'и' => "ˈi", 'й' => "ˈi krˈɑtkʌjɪ", 'к' => "kˈɑ", 'л' => "ˈɛɭʲ", 'м' => "ˈɛm", 'н' => "ˈɛn", 'о' => "ˈo",
        'п' => "pˈɛ", 'р' => "ˈɛr", 'с' => "ˈɛs", 'т' => "tˈɛ", 'у' => "ˈu", 'ф' => "ˈɛf", 'х' => "xˈɑ", 'ц' => "tsˈɛ",
        'ч' => "tʃʲˈɛ", 'ш' => "ʃˈɑ", 'щ' => "ɕˈɑ", 'ы' => "ˈɨ", 'э' => "ˈɛ", 'ю' => "jˈu", 'я' => "jˈɑ",
        _ => return None,
    })
}

/// Первая буква слова — глухой согласный («в субботу» → «f subbˈotu»).
fn starts_voiceless(w: &str) -> bool {
    w.chars().next().is_some_and(|c| "пфктшсхцчщ".contains(c))
}

#[derive(Debug, PartialEq)]
enum Tok {
    Word(String),
    /// Знак, который espeak оставляет: , . ! ? : ; (тире → ;)
    Punct(char),
}

fn tokenize(text: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut w = String::new();
    let flush = |w: &mut String, out: &mut Vec<Tok>| {
        let t = w.trim_matches('-').to_owned();
        if !t.is_empty() {
            out.push(Tok::Word(t));
        }
        w.clear();
    };
    for c in text.chars() {
        let lc = c.to_lowercase().next().unwrap_or(c);
        if lc.is_alphabetic() || (c == '-' && !w.is_empty()) {
            w.push(if lc == 'ё' { 'ё' } else { lc });
            continue;
        }
        flush(&mut w, &mut out);
        match c {
            ',' | '.' | '!' | '?' | ':' | ';' => out.push(Tok::Punct(c)),
            '—' | '–' => out.push(Tok::Punct(';')),
            '-' => out.push(Tok::Punct(';')),
            '…' => out.push(Tok::Punct('.')),
            _ => {}
        }
    }
    flush(&mut w, &mut out);
    out
}

pub struct Phonemizer<'a> {
    pub accentor: &'a Accentor,
}

impl Phonemizer<'_> {
    /// Слово (строчное) → фонемы: ударение — ударятором, чтение — правилами.
    fn word(&self, w: &str) -> String {
        // «ˈи» — буква аббревиатуры (см. normalize): читаем названием буквы.
        let mut cs = w.chars();
        if cs.next() == Some(super::normalize::SPELL_MARK) {
            if let (Some(c), None) = (cs.next(), cs.next()) {
                if let Some(n) = letter_name(c) {
                    return n.to_owned();
                }
            }
        }
        if w.contains('-') {
            // «что-нибудь» → «ʃto» + «nʲibˈutʲ» одним словом, как у espeak.
            let parts: Vec<&str> = w.split('-').filter(|p| !p.is_empty()).collect();
            return parts
                .iter()
                .enumerate()
                .map(|(i, p)| if i + 1 < parts.len() { clitic(p).map(str::to_owned).unwrap_or_else(|| self.word(p)) } else { self.word(p) })
                .collect();
        }
        if let Some(x) = weak(w) {
            return x.to_owned();
        }
        let marked = named(w).map(str::to_owned).unwrap_or_else(|| self.accentor.accentuate(w));
        word_to_ipa(&marked)
    }

    /// Текст → предложения фонем (Piper синтезирует их по одному).
    pub fn sentences(&self, text: &str) -> Vec<String> {
        let toks = tokenize(&normalize(text));
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut skip_next = false;
        for (i, t) in toks.iter().enumerate() {
            if std::mem::take(&mut skip_next) {
                continue;
            }
            match t {
                Tok::Word(w) => {
                    if !cur.is_empty() && !cur.ends_with(' ') {
                        cur.push(' ');
                    }
                    let next = toks.get(i + 1);
                    let next_word = match next {
                        Some(Tok::Word(n)) => Some(n.as_str()),
                        _ => None,
                    };
                    // Служебное слово — без ударения, если за ним идёт слово (не конец фразы).
                    if w == "не" {
                        if let Some(m) = next_word.and_then(ne_merge) {
                            cur.push_str(m);
                            skip_next = true;
                            continue;
                        }
                    }
                    let ph = match (clitic(w), next_word) {
                        (Some(_), Some(n)) if w == "в" && starts_voiceless(n) => "f".to_owned(),
                        (Some(c), Some(_)) => c.to_owned(),
                        _ if w == "и" => "ˈi".to_owned(),
                        _ => self.word(w),
                    };
                    cur.push_str(&ph);
                }
                Tok::Punct(p) => {
                    if cur.trim().is_empty() {
                        continue; // знак в начале фразы espeak не произносит
                    }
                    let cur_t = cur.trim_end().to_owned();
                    cur = cur_t;
                    // Подряд два знака («»: …») — оставляем последний значимый.
                    if cur.ends_with([',', ';', ':']) && matches!(p, ',' | ';' | ':' | '.' | '!' | '?') {
                        cur.pop();
                    }
                    cur.push(*p);
                    if matches!(p, '.' | '!' | '?') {
                        out.push(std::mem::take(&mut cur));
                    } else {
                        cur.push(' ');
                    }
                }
            }
        }
        let rest = cur.trim().to_owned();
        if !rest.is_empty() {
            out.push(rest);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Option<Accentor> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/g2p/accentor.bin");
        p.exists().then(|| Accentor::load(&p).unwrap())
    }

    /// Короткие слова и аббревиатуры: у каждого есть ударная гласная и согласные, а не «tf», «sms» или «ɪˈɪ».
    #[test]
    fn short_words_and_abbreviations_have_real_phonemes() {
        let Some(m) = model() else { return };
        let ph = Phonemizer { accentor: &m };
        assert_eq!(ph.sentences("ИИ"), vec!["ˈi ˈi"]);
        assert_eq!(ph.sentences("ТВ"), vec!["tˈɛ vˈɛ"]);
        assert_eq!(ph.sentences("СМС"), vec!["ˈɛs ˈɛm ˈɛs"]);
        assert_eq!(ph.sentences("Это ИИ."), vec!["ˈɛtʌ ˈi ˈi."]);
        assert!(ph.sentences("ИИ-модель готова")[0].starts_with("ˈi ˈi mʌ"), "{:?}", ph.sentences("ИИ-модель готова"));
        assert_eq!(ph.sentences("Wi-Fi"), vec!["vajfˈɑj"]);
        for t in ["ИИ", "ТВ", "СМС", "Wi-Fi", "ПК", "МТС", "Да.", "Нет.", "Ой!", "Ну."] {
            for s in ph.sentences(t) {
                let vowels = s.chars().filter(|c| "ɑɛieoɵuɨyaʌɪ".contains(*c)).count();
                assert!(vowels >= 1 && s.chars().count() >= 3, "«{t}» → «{s}»");
            }
        }
    }

    /// Последнее предложение прогноза погоды: единицы читаются словами, на конце — обычная гласная и точка.
    #[test]
    fn weather_sentence_ends_cleanly() {
        let Some(m) = model() else { return };
        let ph = Phonemizer { accentor: &m };
        let s = ph.sentences("В городе Москва сейчас -5 градусов, ощущается как -10 градусов. Пасмурно, ветер 3 м/с.");
        assert_eq!(s.len(), 2, "{s:?}");
        assert!(s[0].contains("mʲˈinus pʲˈɑtʲ ɡrˈɑdusʌf"), "{}", s[0]);
        assert!(s[1].ends_with("mʲˈetra f sʲikˈundu."), "{}", s[1]);
        let s = ph.sentences("Дождь, вероятность осадков 40%.");
        assert!(s[0].ends_with("sˈorʌk prʌtsˈɛntʌf."), "{s:?}");
    }

    #[test]
    fn letter_names_cover_alphabet_with_vowels() {
        for c in "абвгдеёжзийклмнопрстуфхцчшщыэюя".chars() {
            let n = letter_name(c).unwrap_or_else(|| panic!("нет названия буквы {c}"));
            assert!(n.contains('ˈ'), "название буквы {c} без ударения: {n}");
            assert!(n.chars().any(|v| "ɑɛieoɵuɨ".contains(v)), "в названии буквы {c} нет гласной: {n}");
        }
        assert_eq!(letter_name('ь'), None);
    }

    #[test]
    fn spelled_word_is_not_a_clitic() {
        // «ˈи» — буква, а не союз «и»: ударная, не «ɪ».
        let toks = tokenize("ˈи ˈи модель");
        assert_eq!(toks, vec![Tok::Word("ˈи".into()), Tok::Word("ˈи".into()), Tok::Word("модель".into())]);
    }

    #[test]
    fn tokens() {
        assert_eq!(
            tokenize("Сообщение от «Ивана»: привет — что-нибудь!"),
            vec![
                Tok::Word("сообщение".into()),
                Tok::Word("от".into()),
                Tok::Word("ивана".into()),
                Tok::Punct(':'),
                Tok::Word("привет".into()),
                Tok::Punct(';'),
                Tok::Word("что-нибудь".into()),
                Tok::Punct('!'),
            ]
        );
    }
}
