//! Текст для озвучки → только слова и знаки: числа, время, проценты, градусы, даты словами
//! (с согласованием: «одна минута», «двадцатое ноября», «сорок процентов»), латиница — кириллицей
//! («YouTube» → «ютуб», «SMS» → «эсэмэс»), эмодзи и значки — прочь.
//! espeak сам читает цифры с ошибками («40%» → «сорок процент»), поэтому разворачиваем до него.

#[derive(Clone, Copy, PartialEq)]
enum G {
    M,
    F,
    N,
}

const UNITS_M: [&str; 20] = [
    "ноль", "один", "два", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять", "десять", "одиннадцать", "двенадцать",
    "тринадцать", "четырнадцать", "пятнадцать", "шестнадцать", "семнадцать", "восемнадцать", "девятнадцать",
];
const TENS: [&str; 10] = ["", "", "двадцать", "тридцать", "сорок", "пятьдесят", "шестьдесят", "семьдесят", "восемьдесят", "девяносто"];
const HUNDREDS: [&str; 10] = ["", "сто", "двести", "триста", "четыреста", "пятьсот", "шестьсот", "семьсот", "восемьсот", "девятьсот"];

/// Форма слова после числа: 1 — `one`, 2–4 — `few`, 5+ / 11–14 — `many`.
fn plural<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    let (d, h) = (n % 10, n % 100);
    if (11..=14).contains(&h) {
        many
    } else if d == 1 {
        one
    } else if (2..=4).contains(&d) {
        few
    } else {
        many
    }
}

fn below_thousand(n: u64, g: G, out: &mut Vec<String>) {
    let h = n / 100;
    let r = n % 100;
    if h > 0 {
        out.push(HUNDREDS[h as usize].into());
    }
    if r == 0 {
        return;
    }
    if r < 20 {
        out.push(unit(r, g).into());
    } else {
        out.push(TENS[(r / 10) as usize].into());
        if r % 10 > 0 {
            out.push(unit(r % 10, g).into());
        }
    }
}

fn unit(n: u64, g: G) -> &'static str {
    match (n, g) {
        (1, G::F) => "одна",
        (1, G::N) => "одно",
        (2, G::F) => "две",
        _ => UNITS_M[n as usize],
    }
}

/// Количественное число словами.
fn cardinal(n: u64, g: G) -> String {
    if n == 0 {
        return "ноль".into();
    }
    let mut out = Vec::new();
    let groups = [(1_000_000_000, G::M, ("миллиард", "миллиарда", "миллиардов")), (1_000_000, G::M, ("миллион", "миллиона", "миллионов")), (1_000, G::F, ("тысяча", "тысячи", "тысяч"))];
    let mut rest = n;
    for (size, gg, (one, few, many)) in groups {
        let k = rest / size;
        if k > 0 {
            below_thousand(k, gg, &mut out);
            out.push(plural(k, one, few, many).into());
            rest %= size;
        }
    }
    below_thousand(rest, g, &mut out);
    out.join(" ")
}

/// Родительный падеж количественного («от шести до десяти»).
fn genitive(card: &str) -> String {
    card.split(' ')
        .map(|w| match w {
            "ноль" => "нуля", "один" | "одно" => "одного", "одна" => "одной", "два" | "две" => "двух", "три" => "трёх",
            "четыре" => "четырёх", "пять" => "пяти", "шесть" => "шести", "семь" => "семи", "восемь" => "восьми",
            "девять" => "девяти", "десять" => "десяти", "одиннадцать" => "одиннадцати", "двенадцать" => "двенадцати",
            "тринадцать" => "тринадцати", "четырнадцать" => "четырнадцати", "пятнадцать" => "пятнадцати",
            "шестнадцать" => "шестнадцати", "семнадцать" => "семнадцати", "восемнадцать" => "восемнадцати",
            "девятнадцать" => "девятнадцати", "двадцать" => "двадцати", "тридцать" => "тридцати", "сорок" => "сорока",
            "пятьдесят" => "пятидесяти", "шестьдесят" => "шестидесяти", "семьдесят" => "семидесяти",
            "восемьдесят" => "восьмидесяти", "девяносто" => "девяноста", "сто" => "ста", "двести" => "двухсот",
            "триста" => "трёхсот", "четыреста" => "четырёхсот", "пятьсот" => "пятисот", "шестьсот" => "шестисот",
            "семьсот" => "семисот", "восемьсот" => "восьмисот", "девятьсот" => "девятисот", "тысяча" => "тысячи",
            "тысячи" => "тысяч", "миллион" => "миллиона", "миллиона" => "миллионов", "миллиард" => "миллиарда",
            "миллиарда" => "миллиардов",
            other => other,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Число стоит после предлога с родительным («от 6», «до 10», «около 5»).
fn gen_ctx(t: &[T], i: usize) -> bool {
    // «от минус 3» — минус уже вставлен словом; смотрим слово перед числом в исходном тексте.
    matches!(prev_word(t, i).as_deref(), Some("от" | "до" | "около" | "больше" | "меньше" | "более" | "менее" | "свыше" | "без"))
        || (matches!(t.get(i.wrapping_sub(1)), Some(T::Other('-' | '\u{2212}'))) && matches!(prev_word(t, i - 1).as_deref(), Some("от" | "до" | "около")))
}

/// Количественное с учётом падежа и форма слова после него: в родительном — «градуса/градусов».
fn counted(n: u64, g: G, gen: bool, forms: (&str, &str, &str), gen_forms: (&str, &str)) -> String {
    if gen {
        let noun = if n % 10 == 1 && n % 100 != 11 { gen_forms.0 } else { gen_forms.1 };
        format!("{} {noun}", genitive(&cardinal(n, g)))
    } else {
        format!("{} {}", cardinal(n, g), plural(n, forms.0, forms.1, forms.2))
    }
}

/// Порядковое: падеж/род — окончанием. Основа последнего разряда + окончание.
#[derive(Clone, Copy)]
enum Ord_ {
    NomM,
    NomF,
    NomN,
    GenM,
    PrepM,
}

fn ordinal(n: u64, case: Ord_) -> String {
    // Основы: (основа, «мягкая» — третий).
    fn stem(k: u64) -> (&'static str, bool) {
        match k {
            0 => ("нулев", false),
            1 => ("перв", false),
            2 => ("втор", false),
            3 => ("трет", true),
            4 => ("четвёрт", false),
            5 => ("пят", false),
            6 => ("шест", false),
            7 => ("седьм", false),
            8 => ("восьм", false),
            9 => ("девят", false),
            10 => ("десят", false),
            11 => ("одиннадцат", false),
            12 => ("двенадцат", false),
            13 => ("тринадцат", false),
            14 => ("четырнадцат", false),
            15 => ("пятнадцат", false),
            16 => ("шестнадцат", false),
            17 => ("семнадцат", false),
            18 => ("восемнадцат", false),
            19 => ("девятнадцат", false),
            20 => ("двадцат", false),
            30 => ("тридцат", false),
            40 => ("сороков", false),
            50 => ("пятидесят", false),
            60 => ("шестидесят", false),
            70 => ("семидесят", false),
            80 => ("восьмидесят", false),
            90 => ("девяност", false),
            100 => ("сот", false),
            1000 => ("тысячн", false),
            _ => ("", false),
        }
    }
    fn end(st: &str, soft: bool, case: Ord_) -> String {
        // Ударное окончание «-ой» у втор/шест/седьм/восьм/сороков.
        let stressed = matches!(st, "втор" | "шест" | "седьм" | "восьм" | "сороков");
        let e = match (case, soft) {
            (Ord_::NomM, true) => "ий",
            (Ord_::NomF, true) => "ья",
            (Ord_::NomN, true) => "ье",
            (Ord_::GenM, true) => "ьего",
            (Ord_::PrepM, true) => "ьем",
            (Ord_::NomM, false) => if stressed { "ой" } else { "ый" },
            (Ord_::NomF, false) => "ая",
            (Ord_::NomN, false) => "ое",
            (Ord_::GenM, false) => "ого",
            (Ord_::PrepM, false) => "ом",
        };
        format!("{st}{e}")
    }
    let (head, last): (u64, u64) = if n % 1000 == 0 && n >= 1000 {
        (n - 1000 * (n / 1000), 1000)
    } else if n % 100 == 0 && n >= 100 {
        (n / 1000 * 1000, n % 1000)
    } else if n % 100 < 20 {
        (n - n % 100, n % 100)
    } else if n % 10 == 0 {
        (n - n % 100, n % 100)
    } else {
        (n - n % 10, n % 10)
    };
    let mut words = Vec::new();
    if last == 1000 {
        // «двухтысячный» — редкость; «тысячный»
        let k = n / 1000;
        if k > 1 {
            words.push(cardinal(k, G::F));
        }
        let (st, soft) = stem(1000);
        words.push(end(st, soft, case));
        return words.join(" ");
    }
    if head > 0 {
        words.push(cardinal(head, G::M));
    }
    if last >= 100 {
        // «двухсотый» и т.п.: сотни — особые основы
        let h = last / 100;
        let st = ["", "сот", "двухсот", "трёхсот", "четырёхсот", "пятисот", "шестисот", "семисот", "восьмисот", "девятисот"][h as usize];
        words.push(end(st, false, case));
    } else {
        let (st, soft) = stem(last);
        words.push(end(st, soft, case));
    }
    words.join(" ")
}

/// Род существительного после числа (по основе): «минута» — ж., «сообщение» — ср.
fn gender_of(next: &str) -> G {
    const F: &[&str] = &["минут", "секунд", "недел", "тысяч", "штук", "заметк", "команд", "задач", "копе", "гривн", "ноч", "попыт", "серии", "сери", "книг", "песн", "строк", "цел", "десят", "сот", "мин"];
    const N: &[&str] = &["сообщени", "уведомлени", "напоминани", "письм", "дел", "событи", "окн", "мест", "очк"];
    if F.iter().any(|s| next.starts_with(s)) {
        G::F
    } else if N.iter().any(|s| next.starts_with(s)) {
        G::N
    } else {
        G::M
    }
}

const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

/// Латиница: известные названия, аббревиатуры по буквам, иначе — по буквам-звукам.
fn latin(word: &str) -> String {
    let lw = word.to_lowercase();
    let known = match lw.as_str() {
        "youtube" => "ютуб", "telegram" => "телеграм", "tiktok" => "тикток", "whatsapp" => "ватсап", "google" => "гугл",
        "gmail" => "джимейл", "wifi" | "wi-fi" => "вайфай", "bluetooth" => "блютуз", "android" => "андроид", "samsung" => "самсунг",
        "xiaomi" => "сяоми", "redmi" => "редми", "spotify" => "спотифай", "vk" => "вэка", "ok" => "окей", "groq" => "грок",
        "gemini" => "джемини", "gigachat" => "гигачат", "max" => "макс", "pro" => "про", "jarvis" => "джарвис", "sms" => "эсэмэс",
        "gps" => "джипиэс", "usb" => "юэсби", "ai" => "эйай", "chatgpt" => "чат джипити", "gpt" => "джипити", "safev" => "сейфви",
        "nemotron" => "немотрон", "ollama" => "оллама", "iphone" => "айфон", "apple" => "эпл", "instagram" => "инстаграм",
        "facebook" => "фейсбук", "viber" => "вайбер", "zoom" => "зум", "netflix" => "нетфликс", "windows" => "виндоус",
        "microsoft" => "майкрософт", "ozon" => "озон", "wildberries" => "вайлдберриз", "avito" => "авито", "mts" => "эмтээс",
        "lm" => "эл эм", "studio" => "студио", "music" => "мьюзик", "maps" => "мэпс", "chrome" => "хром", "yandex" => "яндекс",
        "mnn" => "эм эн эн", "pocket" => "покет", "wear" => "веар", "os" => "оу эс", "auto" => "авто", "id" => "айди",
        "email" | "e-mail" => "имейл", "online" => "онлайн", "app" => "эп", "play" => "плей", "store" => "стор", "x" => "икс",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    // Аббревиатура (всё заглавными, до 5 букв) — по буквам.
    if word.chars().count() <= 5 && word.chars().all(|c| c.is_ascii_uppercase()) {
        return word
            .chars()
            .map(|c| match c {
                'A' => "эй", 'B' => "би", 'C' => "си", 'D' => "ди", 'E' => "и", 'F' => "эф", 'G' => "джи", 'H' => "эйч", 'I' => "ай",
                'J' => "джей", 'K' => "кей", 'L' => "эл", 'M' => "эм", 'N' => "эн", 'O' => "оу", 'P' => "пи", 'Q' => "кью", 'R' => "ар",
                'S' => "эс", 'T' => "ти", 'U' => "ю", 'V' => "ви", 'W' => "дабл ю", 'X' => "икс", 'Y' => "уай", _ => "зед",
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    // По буквам-звукам (грубо, но лучше, чем английские фонемы, которых модель почти не слышала).
    let s: Vec<char> = lw.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        let two: String = s[i..(i + 2).min(s.len())].iter().collect();
        let (rep, n) = match two.as_str() {
            "sh" => ("ш", 2), "ch" => ("ч", 2), "zh" => ("ж", 2), "kh" => ("х", 2), "ts" => ("ц", 2), "th" => ("т", 2),
            "ph" => ("ф", 2), "ya" => ("я", 2), "yu" => ("ю", 2), "yo" => ("ё", 2), "ee" => ("и", 2), "oo" => ("у", 2),
            "ck" => ("к", 2), "qu" => ("кв", 2),
            _ => (match s[i] {
                'a' => "а", 'b' => "б", 'c' => if s.get(i + 1).is_some_and(|c| "eiy".contains(*c)) { "с" } else { "к" }, 'd' => "д",
                'e' => if i + 1 == s.len() && i > 0 { "" } else { "е" }, 'f' => "ф", 'g' => "г", 'h' => "х", 'i' => "и", 'j' => "дж",
                'k' => "к", 'l' => "л", 'm' => "м", 'n' => "н", 'o' => "о", 'p' => "п", 'q' => "к", 'r' => "р", 's' => "с", 't' => "т",
                'u' => "у", 'v' => "в", 'w' => "в", 'x' => "кс", 'y' => if i == 0 { "й" } else { "и" }, 'z' => "з", _ => "",
            }, 1),
        };
        out.push_str(rep);
        i += n;
    }
    out
}

/// Метка «читать букву по названию»: «ˈи» — буква И, её читает [super::sentence] (ударное название буквы).
pub const SPELL_MARK: char = 'ˈ';

/// Аббревиатуры с гласными, которые читают по буквам (без гласных и из одних гласных — по буквам всегда).
const SPELLED: &[&str] = &["ИП", "ЕГЭ", "ОГЭ"];

/// Аббревиатуры, у которых есть своё слово.
fn abbrev_word(w: &str) -> Option<&'static str> {
    Some(match w {
        "ОК" => "окей",
        _ => return None,
    })
}

fn is_vowel_ru(c: char) -> bool {
    "аеёиоуыэюя".contains(c)
}

/// Заглавная кириллица 2–6 букв: «ИИ», «ТВ», «СМС», «МЧС» — их надо назвать по буквам. Иначе фонемы
/// получаются без гласных («tf», «sms») или сливаются в один гудящий звук («ɪˈɪ»), и модель мычит.
fn is_spelled_abbrev(part: &str) -> bool {
    let n = part.chars().count();
    if !(2..=6).contains(&n) || !part.chars().all(|c| matches!(c, 'А'..='Я' | 'Ё')) {
        return false;
    }
    let lower = part.to_lowercase();
    let vowels = lower.chars().filter(|&c| is_vowel_ru(c)).count();
    vowels == 0 || vowels == n || SPELLED.contains(&part)
}

/// «ИИ-модель» → «ˈи ˈи модель»; None — в слове нет аббревиатур.
fn spell_abbrevs(word: &str) -> Option<String> {
    let parts: Vec<&str> = word.split('-').filter(|p| !p.is_empty()).collect();
    if !parts.iter().any(|p| is_spelled_abbrev(p) || abbrev_word(p).is_some()) {
        return None;
    }
    let out: Vec<String> = parts
        .iter()
        .map(|p| {
            if let Some(w) = abbrev_word(p) {
                w.to_owned()
            } else if is_spelled_abbrev(p) {
                p.to_lowercase().chars().map(|c| format!("{SPELL_MARK}{c}")).collect::<Vec<_>>().join(" ")
            } else {
                (*p).to_owned()
            }
        })
        .collect();
    Some(out.join(" "))
}

#[derive(Debug, Clone, PartialEq)]
enum T {
    Num(String),
    Word(String),
    Other(char),
}

fn lex(text: &str) -> Vec<T> {
    let mut out = Vec::new();
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_ascii_digit() {
            let mut s = String::new();
            while i < cs.len() && cs[i].is_ascii_digit() {
                s.push(cs[i]);
                i += 1;
            }
            out.push(T::Num(s));
            continue;
        }
        if c.is_alphabetic() {
            let mut s = String::new();
            while i < cs.len() && (cs[i].is_alphabetic() || (cs[i] == '-' && i + 1 < cs.len() && cs[i + 1].is_alphabetic() && !s.is_empty())) {
                s.push(cs[i]);
                i += 1;
            }
            out.push(T::Word(s));
            continue;
        }
        out.push(T::Other(c));
        i += 1;
    }
    out
}

/// Следующее слово после позиции (пропуская пробелы).
fn next_word(t: &[T], i: usize) -> Option<(usize, String)> {
    let mut j = i + 1;
    while j < t.len() {
        match &t[j] {
            T::Other(' ') => j += 1,
            T::Word(w) => return Some((j, w.to_lowercase())),
            _ => return None,
        }
    }
    None
}

fn prev_word(t: &[T], i: usize) -> Option<String> {
    let mut j = i;
    while j > 0 {
        j -= 1;
        match &t[j] {
            T::Other(' ') => continue,
            T::Word(w) => return Some(w.to_lowercase()),
            _ => return None,
        }
    }
    None
}

pub fn normalize(text: &str) -> String {
    let t = lex(text);
    let mut out = String::with_capacity(text.len() + 32);
    let mut i = 0;
    let push = |out: &mut String, s: &str| {
        if !out.is_empty() && !out.ends_with(' ') && !s.starts_with([',', '.', '!', '?', ':', ';']) {
            out.push(' ');
        }
        out.push_str(s);
    };
    while i < t.len() {
        match &t[i] {
            T::Num(a) => {
                let n: u64 = a.parse().unwrap_or(0);
                // Время «23:34», «7:05».
                if let (Some(T::Other(':')), Some(T::Num(b))) = (t.get(i + 1), t.get(i + 2)) {
                    if b.len() == 2 && n < 24 {
                        let m: u64 = b.parse().unwrap_or(0);
                        let mins = if m == 0 { "ноль ноль".to_owned() } else if m < 10 { format!("ноль {}", cardinal(m, G::F)) } else { cardinal(m, G::F) };
                        push(&mut out, &format!("{} {mins}", cardinal(n, G::M)));
                        i += 3;
                        continue;
                    }
                }
                // Десятичная дробь «2,98», «1.5».
                if let (Some(T::Other(',' | '.')), Some(T::Num(b))) = (t.get(i + 1), t.get(i + 2)) {
                    if b.len() <= 3 {
                        let f: u64 = b.parse().unwrap_or(0);
                        let den = match b.len() { 1 => ("десятая", "десятых"), 2 => ("сотая", "сотых"), _ => ("тысячная", "тысячных") };
                        let fr = if f % 10 == 1 && f % 100 != 11 { den.0 } else { den.1 };
                        let unit_word = if n % 10 == 1 && n % 100 != 11 { "целая" } else { "целых" };
                        let mut s = format!("{} {unit_word} {} {fr}", cardinal(n, G::F), cardinal(f, G::F));
                        i += 3;
                        // «2,5%» → «процента»
                        if let Some(T::Other('%')) = t.get(i) {
                            s.push_str(" процента");
                            i += 1;
                        }
                        push(&mut out, &s);
                        continue;
                    }
                }
                // Порядковое с наращением «1-й», «2-го».
                if let (Some(T::Other('-')), Some(T::Word(e))) = (t.get(i + 1), t.get(i + 2)) {
                    let case = match e.as_str() { "й" | "ый" | "ой" | "ий" => Some(Ord_::NomM), "я" | "ая" => Some(Ord_::NomF), "е" | "ое" => Some(Ord_::NomN), "го" | "ого" => Some(Ord_::GenM), "м" | "ом" => Some(Ord_::PrepM), _ => None };
                    if let Some(c) = case {
                        push(&mut out, &ordinal(n, c));
                        i += 3;
                        continue;
                    }
                }
                // Знак перед числом: «-5» → «минус», «+3» — без «плюс» (так говорят о погоде).
                let neg = matches!(out.trim_end().chars().last(), Some('\u{2212}'));
                if neg {
                    let tr = out.trim_end().trim_end_matches('\u{2212}').to_owned();
                    out = tr;
                    push(&mut out, "минус");
                }
                let mut j = i + 1;
                // «%», «°», «м/с» сразу (или через пробел) после числа.
                let skip_sp = |j: &mut usize| { while matches!(t.get(*j), Some(T::Other(' '))) { *j += 1; } };
                skip_sp(&mut j);
                match t.get(j) {
                    Some(T::Other('%')) => {
                        push(&mut out, &counted(n, G::M, gen_ctx(&t, i), ("процент", "процента", "процентов"), ("процента", "процентов")));
                        i = j + 1;
                        continue;
                    }
                    Some(T::Other('°')) => {
                        let mut k = j + 1;
                        if let Some(T::Word(w)) = t.get(k) { if w == "C" || w == "С" { k += 1; } }
                        push(&mut out, &counted(n, G::M, gen_ctx(&t, i), ("градус", "градуса", "градусов"), ("градуса", "градусов")));
                        i = k;
                        continue;
                    }
                    _ => {}
                }
                if let Some((k, w)) = next_word(&t, i) {
                    // «м/с», «км/ч»
                    if (w == "м" || w == "км") && matches!(t.get(k + 1), Some(T::Other('/'))) {
                        if let Some(T::Word(u)) = t.get(k + 2) {
                            let (one, few, many) = if w == "м" { ("метр", "метра", "метров") } else { ("километр", "километра", "километров") };
                            let per = if u == "с" { "в секунду" } else { "в час" };
                            push(&mut out, &format!("{} {} {per}", cardinal(n, G::M), plural(n, one, few, many)));
                            i = k + 3;
                            continue;
                        }
                    }
                    // Сокращения единиц.
                    let unit = match w.as_str() {
                        "мин" => Some(("минута", "минуты", "минут", G::F)),
                        "сек" => Some(("секунда", "секунды", "секунд", G::F)),
                        "ч" => Some(("час", "часа", "часов", G::M)),
                        "км" => Some(("километр", "километра", "километров", G::M)),
                        "кг" => Some(("килограмм", "килограмма", "килограммов", G::M)),
                        "руб" | "р" => Some(("рубль", "рубля", "рублей", G::M)),
                        "мб" | "мб." => Some(("мегабайт", "мегабайта", "мегабайт", G::M)),
                        "дн" => Some(("день", "дня", "дней", G::M)),
                        _ => None,
                    };
                    if let Some((one, few, many, g)) = unit {
                        push(&mut out, &format!("{} {}", cardinal(n, g), plural(n, one, few, many)));
                        i = k + 1;
                        if matches!(t.get(i), Some(T::Other('.'))) && matches!(next_word(&t, i), Some(_)) { i += 1; }
                        continue;
                    }
                    // Дата «20 ноября»: порядковое; «до/с/от/после 20 ноября» — родительный.
                    if MONTHS.contains(&w.as_str()) && (1..=31).contains(&n) {
                        let gen = matches!(prev_word(&t, i).as_deref(), Some("до" | "с" | "со" | "от" | "после" | "около" | "кроме" | "из"));
                        push(&mut out, &ordinal(n, if gen { Ord_::GenM } else { Ord_::NomN }));
                        i += 1;
                        continue;
                    }
                    // Год: «в 2026 году», «2026 года», «2026 год».
                    if w.starts_with("год") && (1000..=2999).contains(&n) {
                        let case = match w.as_str() { "году" => Ord_::PrepM, "года" => Ord_::GenM, _ => Ord_::NomM };
                        push(&mut out, &ordinal(n, case));
                        i += 1;
                        continue;
                    }
                    let g = gender_of(&w);
                    let mut c = cardinal(n, g);
                    // «от 6 до 10 градусов» → «от шести до десяти»; «около 5 минут» → «около пяти».
                    if gen_ctx(&t, i) {
                        c = genitive(&c);
                    }
                    // «на одну минуту» — винительный у женского рода.
                    if g == G::F && n % 10 == 1 && n % 100 != 11 && (w.ends_with('у') || w.ends_with('ю')) && c.ends_with("одна") {
                        c.truncate(c.len() - "одна".len());
                        c.push_str("одну");
                    }
                    push(&mut out, &c);
                } else if gen_ctx(&t, i) {
                    push(&mut out, &genitive(&cardinal(n, G::M)));
                } else {
                    push(&mut out, &cardinal(n, G::M));
                }
                i += 1;
            }
            T::Word(w) => {
                if w.chars().any(|c| c.is_ascii_alphabetic()) {
                    push(&mut out, &latin(w));
                } else if let Some(spelled) = spell_abbrevs(w) {
                    push(&mut out, &spelled);
                } else {
                    push(&mut out, w);
                }
                i += 1;
            }
            T::Other(c) => {
                match c {
                    ' ' | '\t' | '\n' => {
                        if !out.ends_with(' ') && !out.is_empty() {
                            out.push(' ');
                        }
                    }
                    ',' | '.' | '!' | '?' | ':' | ';' | '—' | '–' | '…' => {
                        let tr = out.trim_end().to_owned();
                        out = tr;
                        out.push(*c);
                    }
                    '-' | '\u{2212}' => {
                        // Минус перед числом или тире между словами.
                        let before_num = matches!(t.get(i + 1), Some(T::Num(_)));
                        let after_space = i == 0 || matches!(t.get(i - 1), Some(T::Other(' ' | '(' | '\n')));
                        if before_num && after_space {
                            if !out.ends_with(' ') && !out.is_empty() {
                                out.push(' ');
                            }
                            out.push('\u{2212}');
                        } else if matches!(t.get(i + 1), Some(T::Other(' '))) || matches!(t.get(i.wrapping_sub(1)), Some(T::Other(' '))) {
                            let tr = out.trim_end().to_owned();
                            out = tr;
                            out.push('—');
                        } else {
                            out.push(' ');
                        }
                    }
                    '+' | '«' | '»' | '"' | '“' | '”' | '„' | '(' | ')' | '[' | ']' | '*' | '_' | '#' | '/' | '\\' | '|' | '~' | '^' | '<' | '>' | '=' => {
                        if !out.ends_with(' ') && !out.is_empty() {
                            out.push(' ');
                        }
                    }
                    '%' => push(&mut out, "процентов"),
                    '№' => push(&mut out, "номер"),
                    '&' => push(&mut out, "и"),
                    '@' => push(&mut out, "собака"),
                    _ => {} // эмодзи и прочие значки — не произносятся
                }
                i += 1;
            }
        }
    }
    // Пробелы и висящие знаки.
    let mut s = out.split_whitespace().collect::<Vec<_>>().join(" ");
    s = s.replace(" ,", ",").replace(" .", ".").replace(" !", "!").replace(" ?", "?").replace(" :", ":").replace(" ;", ";");
    s.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(normalize("Сейчас 23:34, сэр."), "Сейчас двадцать три тридцать четыре, сэр.");
        assert_eq!(normalize("Будильник на 7:05."), "Будильник на семь ноль пять.");
        assert_eq!(normalize("Громкость 40%."), "Громкость сорок процентов.");
        assert_eq!(normalize("Таймер на 1 минуту и 2 секунды"), "Таймер на одну минуту и две секунды");
        assert_eq!(normalize("1 сообщение"), "одно сообщение");
        assert_eq!(normalize("Сегодня пятница, 20 ноября."), "Сегодня пятница, двадцатое ноября.");
        assert_eq!(normalize("до 3 марта"), "до третьего марта");
        assert_eq!(normalize("в 2026 году"), "в две тысячи двадцать шестом году");
        assert_eq!(normalize("сейчас -5°C, ветер 5 м/с"), "сейчас минус пять градусов, ветер пять метров в секунду");
        assert_eq!(normalize("UTMOS 2,98"), "ю ти эм оу эс две целых девяносто восемь сотых");
        assert_eq!(normalize("Открываю YouTube 😀"), "Открываю ютуб");
        assert_eq!(normalize("Любимая жена❤ — 3 раза"), "Любимая жена— три раза");
        assert_eq!(normalize("1-й этаж, 2-го числа"), "первый этаж, второго числа");
        assert_eq!(normalize("1250 рублей"), "одна тысяча двести пятьдесят рублей");
        assert_eq!(normalize("от 6 до 10 градусов"), "от шести до десяти градусов");
        assert_eq!(normalize("от -3 до 2 градусов"), "от минус трёх до двух градусов");
        assert_eq!(normalize("около 21 минуты"), "около двадцати одной минуты");
        assert_eq!(normalize("до 2%"), "до двух процентов");
        assert_eq!(normalize("до 1°"), "до одного градуса");
    }

    #[test]
    fn abbreviations_are_spelled() {
        assert_eq!(normalize("ИИ"), "ˈи ˈи");
        assert_eq!(normalize("Это ИИ."), "Это ˈи ˈи.");
        assert_eq!(normalize("ТВ"), "ˈт ˈв");
        assert_eq!(normalize("Пришла СМС от Ивана"), "Пришла ˈс ˈм ˈс от Ивана");
        assert_eq!(normalize("ИИ-модель готова"), "ˈи ˈи модель готова");
        assert_eq!(normalize("Включи ТВ, сэр"), "Включи ˈт ˈв, сэр");
        assert_eq!(normalize("ПК и МТС"), "ˈп ˈк и ˈм ˈт ˈс");
        assert_eq!(normalize("ЕГЭ"), "ˈе ˈг ˈэ");
        assert_eq!(normalize("ОК"), "окей");
        // Обычные слова, слова заглавными и аббревиатуры-слова не трогаем.
        assert_eq!(normalize("Привет, ИРА"), "Привет, ИРА");
        assert_eq!(normalize("НАТО и США"), "НАТО и США");
        assert_eq!(normalize("Я и ты"), "Я и ты");
        assert_eq!(normalize("что-нибудь"), "что-нибудь");
        assert_eq!(normalize("Wi-Fi"), "вайфай");
    }

    #[test]
    fn weather_phrases() {
        assert_eq!(
            normalize("В городе Москва сейчас -5 градусов, ощущается как -10 градусов. Пасмурно, ветер 3 м/с."),
            "В городе Москва сейчас минус пять градусов, ощущается как минус десять градусов. Пасмурно, ветер три метра в секунду."
        );
        assert_eq!(normalize("Ясно, ветер 12 м/с."), "Ясно, ветер двенадцать метров в секунду.");
        assert_eq!(normalize("ветер 0 м/с"), "ветер ноль метров в секунду");
        assert_eq!(
            normalize("Завтра в городе Москва от -3 до 2 градусов. Дождь, вероятность осадков 40%."),
            "Завтра в городе Москва от минус трёх до двух градусов. Дождь, вероятность осадков сорок процентов."
        );
        assert_eq!(normalize("сейчас +21°C, ветер 4 км/ч"), "сейчас двадцать один градус, ветер четыре километра в час");
        assert_eq!(normalize("Влажность 80%."), "Влажность восемьдесят процентов.");
    }
}
