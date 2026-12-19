//! Параметры команд: проценты, длительность, время суток, день, свободный текст. Каждый разборщик
//! отдаёт значение и место во фразе (слова), чтобы свободный текст мог эти места вырезать.

use serde::{Deserialize, Serialize};

use crate::numbers::parse_at;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SlotValue {
    Number(f64),
    Percent(f64),
    /// Секунды.
    Duration(u32),
    /// Время суток.
    Time { hour: u8, minute: u8 },
    Day(DaySpec),
    Repeat(RepeatSpec),
    Text(String),
    /// Имя (контакт, город, приложение): как сказано и основа — для поиска по списку на телефоне.
    Name { raw: String, stem: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaySpec {
    Today,
    Tomorrow,
    DayAfterTomorrow,
    /// 1 = понедельник … 7 = воскресенье.
    Weekday(u8),
    /// Через N дней.
    InDays(u16),
}

/// Повтор будильника: битовая маска дней недели (бит 0 — понедельник … бит 6 — воскресенье)
/// и признак «каждый день».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepeatSpec {
    pub days: u8,
    pub daily: bool,
}

/// Найденный параметр: слова `[start, start+len)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub start: usize,
    pub len: usize,
    pub value: SlotValue,
}

fn unit_seconds(w: &str) -> Option<u32> {
    let s = if w.starts_with("сек") {
        1
    } else if w.starts_with("минут") || w == "мин" {
        60
    } else if w.starts_with("час") {
        3600
    } else {
        return None;
    };
    Some(s)
}

/// Проценты: «40%», «сорок процентов», «на 40 процентов».
pub fn percent(words: &[String]) -> Option<Found> {
    for i in 0..words.len() {
        if words[i].ends_with('%') {
            if let Some((v, n)) = parse_at(words, i) {
                return Some(Found { start: i, len: n, value: SlotValue::Percent(v) });
            }
        }
        if let Some((v, n)) = parse_at(words, i) {
            if words.get(i + n).is_some_and(|w| w.starts_with("процент")) {
                return Some(Found { start: i, len: n + 1, value: SlotValue::Percent(v) });
            }
        }
    }
    None
}

/// Длительность: «5 минут», «полчаса», «полтора часа», «час двадцать», «минуту», «2 часа 15 минут».
/// Время суток («в 7 утра») сюда не попадает.
pub fn duration(words: &[String]) -> Option<Found> {
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        let mut total = 0u32;
        let start = i;
        let mut j = i;
        // Одиночные слова.
        match w {
            "полчаса" | "получаса" => {
                total = 1800;
                j += 1;
            }
            "полминуты" => {
                total = 30;
                j += 1;
            }
            _ => {}
        }
        if total == 0 {
            // [число] единица, повторяясь: «2 часа 15 минут».
            loop {
                if let Some((v, n)) = parse_at(words, j) {
                    if let Some(u) = words.get(j + n).and_then(|w| unit_seconds(w)) {
                        total += (v * u as f64).round() as u32;
                        j += n + 1;
                        continue;
                    }
                    break;
                }
                if let Some(u) = words.get(j).and_then(|w| unit_seconds(w)) {
                    // «минуту», «час», «секунду» без числа = 1.
                    if j == start || total > 0 {
                        total += u;
                        j += 1;
                        // «час двадцать»: после «час» — число без единицы = минуты.
                        if u == 3600 {
                            if let Some((v, n)) = parse_at(words, j) {
                                if v < 60.0 && words.get(j + n).is_none_or(|w| unit_seconds(w).is_none()) {
                                    total += (v * 60.0) as u32;
                                    j += n;
                                }
                            }
                        }
                        continue;
                    }
                }
                break;
            }
        }
        if total > 0 {
            return Some(Found { start, len: j - start, value: SlotValue::Duration(total) });
        }
        i += 1;
    }
    None
}

/// Время суток: «в 7», «на 7 утра», «в 19:30», «в семь тридцать», «в восемь вечера», «в полдень».
pub fn time_of_day(words: &[String]) -> Option<Found> {
    for i in 0..words.len() {
        let w = words[i].as_str();
        let prep = matches!(w, "в" | "на" | "к" | "до" | "около");
        if !prep {
            continue;
        }
        let j = i + 1;
        let Some(next) = words.get(j) else { continue };
        match next.as_str() {
            "полдень" => return Some(Found { start: i, len: 2, value: SlotValue::Time { hour: 12, minute: 0 } }),
            "полночь" => return Some(Found { start: i, len: 2, value: SlotValue::Time { hour: 0, minute: 0 } }),
            _ => {}
        }
        // «19:30».
        if let Some((h, m)) = next.split_once(':') {
            if let (Ok(h), Ok(m)) = (h.parse::<u8>(), m.parse::<u8>()) {
                if h < 24 && m < 60 {
                    let len = 2 + day_part(words.get(j + 1)).is_some() as usize;
                    let h = apply_part(h, day_part(words.get(j + 1)));
                    return Some(Found { start: i, len, value: SlotValue::Time { hour: h, minute: m } });
                }
            }
        }
        let Some((h, n)) = parse_at(words, j) else { continue };
        if h.fract() != 0.0 || !(0.0..24.0).contains(&h) {
            continue;
        }
        let mut k = j + n;
        // Это длительность, а не время: «на 5 минут».
        if words.get(k).is_some_and(|w| unit_seconds(w).is_some() && !w.starts_with("час")) {
            continue;
        }
        if words.get(k).is_some_and(|w| w.starts_with("час")) {
            // «в 7 часов» — время; «на 2 часа» без «утра/вечера» — скорее длительность.
            if w == "на" && day_part(words.get(k + 1)).is_none() {
                continue;
            }
            k += 1;
        }
        let mut minute = 0u8;
        if let Some((m, n2)) = parse_at(words, k) {
            if m.fract() == 0.0 && (0.0..60.0).contains(&m) && words.get(k + n2).is_none_or(|w| !w.starts_with("процент")) {
                minute = m as u8;
                k += n2;
                if words.get(k).is_some_and(|w| w.starts_with("минут")) {
                    k += 1;
                }
            }
        }
        let part = day_part(words.get(k));
        if part.is_some() {
            k += 1;
        }
        // Без «утра/вечера», «часов» и минут одно число после «на» — не время (громкость на 7).
        if part.is_none() && minute == 0 && k == j + n && w != "в" && w != "к" {
            continue;
        }
        return Some(Found { start: i, len: k - i, value: SlotValue::Time { hour: apply_part(h as u8, part), minute } });
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Morning,
    Day,
    Evening,
    Night,
}

fn day_part(w: Option<&String>) -> Option<Part> {
    match w?.as_str() {
        "утра" | "утром" => Some(Part::Morning),
        "дня" | "днем" => Some(Part::Day),
        "вечера" | "вечером" => Some(Part::Evening),
        "ночи" | "ночью" => Some(Part::Night),
        _ => None,
    }
}

fn apply_part(h: u8, p: Option<Part>) -> u8 {
    match p {
        Some(Part::Day | Part::Evening) if h < 12 => h + 12,
        Some(Part::Night) if h == 12 => 0,
        _ => h,
    }
}

/// День: «сегодня», «завтра», «послезавтра», «в пятницу», «через 3 дня».
pub fn day(words: &[String]) -> Option<Found> {
    for i in 0..words.len() {
        let w = words[i].as_str();
        let simple = match w {
            "сегодня" => Some(DaySpec::Today),
            "завтра" => Some(DaySpec::Tomorrow),
            "послезавтра" => Some(DaySpec::DayAfterTomorrow),
            _ => None,
        };
        if let Some(d) = simple {
            return Some(Found { start: i, len: 1, value: SlotValue::Day(d) });
        }
        let wd = weekday(w);
        if let Some(n) = wd {
            let prep = i > 0 && matches!(words[i - 1].as_str(), "в" | "во" | "на" | "к");
            let start = if prep { i - 1 } else { i };
            return Some(Found { start, len: i - start + 1, value: SlotValue::Day(DaySpec::Weekday(n)) });
        }
        if w == "через" {
            if let Some((v, n)) = parse_at(words, i + 1) {
                if words.get(i + 1 + n).is_some_and(|w| w.starts_with("дн") || w == "день") {
                    return Some(Found { start: i, len: n + 2, value: SlotValue::Day(DaySpec::InDays(v as u16)) });
                }
            }
            if words.get(i + 1).is_some_and(|w| w == "день") {
                return Some(Found { start: i, len: 2, value: SlotValue::Day(DaySpec::InDays(1)) });
            }
            if words.get(i + 1).is_some_and(|w| w == "неделю") {
                return Some(Found { start: i, len: 2, value: SlotValue::Day(DaySpec::InDays(7)) });
            }
        }
    }
    None
}

/// Повтор: «каждый день», «ежедневно», «по будням», «по выходным», «по понедельникам и средам».
pub fn repeat(words: &[String]) -> Option<Found> {
    const ALL: u8 = 0b111_1111;

    for i in 0..words.len() {
        let w = words[i].as_str();
        if w.starts_with("ежеднев") || w.starts_with("каждоднев") {
            return Some(Found { start: i, len: 1, value: SlotValue::Repeat(RepeatSpec { days: ALL, daily: true }) });
        }
        // «каждый день».
        if matches!(w, "каждый" | "каждое") && words.get(i + 1).is_some_and(|n| n == "день") {
            return Some(Found { start: i, len: 2, value: SlotValue::Repeat(RepeatSpec { days: ALL, daily: true }) });
        }
        // «каждый понедельник», «каждую пятницу».
        if matches!(w, "каждый" | "каждую" | "каждое") {
            if let Some(d) = words.get(i + 1).and_then(|n| repeat_weekday(n)) {
                return Some(Found { start: i, len: 2, value: SlotValue::Repeat(RepeatSpec { days: d, daily: false }) });
            }
        }
        if matches!(w, "по" | "в" | "во") {
            let Some(next) = words.get(i + 1) else { continue };
            if let Some(mask) = repeat_group(next) {
                // «по рабочим дням» — «дням» тоже часть повтора.
                let len = if next.starts_with("рабоч") && words.get(i + 2).is_some_and(|n| n.starts_with("дн")) { 3 } else { 2 };
                return Some(Found { start: i, len, value: SlotValue::Repeat(RepeatSpec { days: mask, daily: false }) });
            }
            // «по понедельникам и средам» — список дней.
            let mut mask = 0u8;
            let mut k = i + 1;
            loop {
                let Some(d) = words.get(k).and_then(|n| repeat_weekday(n)) else { break };
                mask |= d;
                k += 1;
                let mut j = k;
                while words.get(j).is_some_and(|n| matches!(n.as_str(), "и" | "а" | "по")) {
                    j += 1;
                }
                if words.get(j).and_then(|n| repeat_weekday(n)).is_some() {
                    k = j;
                } else {
                    break;
                }
            }
            if mask != 0 {
                return Some(Found { start: i, len: k - i, value: SlotValue::Repeat(RepeatSpec { days: mask, daily: false }) });
            }
        }
    }
    None
}

/// День повтора по любой форме слова: «понедельник», «понедельникам», «пятницу».
fn repeat_weekday(w: &str) -> Option<u8> {
    let n = if w.starts_with("понедельник") {
        1
    } else if w.starts_with("вторник") {
        2
    } else if w.starts_with("сред") {
        3
    } else if w.starts_with("четверг") {
        4
    } else if w.starts_with("пятниц") {
        5
    } else if w.starts_with("суббот") {
        6
    } else if w.starts_with("воскресен") {
        7
    } else {
        return None;
    };
    Some(1 << (n - 1))
}

/// Группа дней: «будням», «рабочим», «выходным».
fn repeat_group(w: &str) -> Option<u8> {
    if w.starts_with("будн") || w.starts_with("рабоч") {
        Some(0b001_1111)
    } else if w.starts_with("выходн") {
        Some(0b110_0000)
    } else {
        None
    }
}

fn weekday(w: &str) -> Option<u8> {
    Some(match w {
        "понедельник" => 1,
        "вторник" => 2,
        "среду" | "среда" => 3,
        "четверг" => 4,
        "пятницу" | "пятница" => 5,
        "субботу" | "суббота" => 6,
        "воскресенье" => 7,
        _ => return None,
    })
}

/// Свободный текст после слов-маркеров (без найденных мест других параметров и вежливых слов).
/// Кто сейчас ждёт ответа (имена из уведомлений мессенджеров): (имя как в уведомлении, основы его слов).
static SENDERS: std::sync::RwLock<Vec<(String, Vec<String>)>> = std::sync::RwLock::new(Vec::new());

/// Обновить список тех, кому можно ответить («ответь Ивану …»). Зовёт исполнитель при новых уведомлениях.
pub fn set_senders(names: &[String]) {
    let list = names
        .iter()
        .filter(|n| !n.trim().is_empty())
        .map(|n| (n.trim().to_owned(), crate::text::words(n).iter().map(|w| crate::text::stem(w)).filter(|s| s.chars().count() >= 2).collect()))
        .collect();
    if let Ok(mut g) = SENDERS.write() {
        *g = list;
    }
}

/// Имя отправителя сразу после маркера («ответь Ивану Петрову что …»). Только из [set_senders]:
/// иначе «ответь скоро буду» приняло бы «скоро» за имя. Пустой `markers` — фраза целиком ответ на вопрос.
pub fn sender(words: &[String], markers: &[String], skip: &[(usize, usize)]) -> Option<Found> {
    let from = if markers.is_empty() { 0 } else { words.iter().position(|w| markers.iter().any(|m| crate::text::word_has_stem(w, m)))? + 1 };
    let i = (from..words.len()).find(|&i| !matches!(words[i].as_str(), "пожалуйста" | "джарвис") && !skip.iter().any(|&(s, l)| i >= s && i < s + l))?;
    let g = SENDERS.read().ok()?;
    let hit = |w: &str, stems: &[String]| {
        let st = crate::text::stem(w);
        stems.iter().any(|s| *s == st || (s.chars().count() >= 3 && crate::text::word_has_stem(w, s)))
    };
    let (name, stems) = g.iter().find(|(_, stems)| hit(&words[i], stems))?;
    // Фамилия следом («Ивану Петрову») — тоже часть имени.
    let mut len = 1;
    while i + len < words.len() && hit(&words[i + len], stems) {
        len += 1;
    }
    let raw = words[i..i + len].join(" ");
    Some(Found { start: i, len, value: SlotValue::Name { raw, stem: name.clone() } })
}

/// Куда/на что (а не сам текст) в начале: «на сообщение», «в телеграме», «на смс».
const WHERE: &[&str] = &["сообщен", "смс", "эсэмэс", "письм", "него", "нее", "неё", "телеграм", "ватсап", "вотсап", "вконтакт", "вайбер", "чат", "личк"];

/// Слова без предмета: местоимения, указатели, заминки. Текст только из них — не значение.
const VAGUE: &[&str] = &[
    "это", "эту", "этот", "эта", "эти", "этого", "этой", "то", "ту", "тот", "та", "те", "того", "той",
    "там", "тут", "вот", "ну", "э", "эм", "ээ", "м", "мм", "ммм", "а", "и", "как", "его", "её", "ее",
    "их", "ему", "ей", "самое", "штуку", "штука", "что-то", "чего-то", "что-нибудь", "какой-то",
    "какую-то", "какое-то", "какой", "какую", "какое", "кое-что", "так", "типа", "короче",
];

pub fn text_after(words: &[String], markers: &[String], skip: &[(usize, usize)]) -> Option<Found> {
    // «=о» — точное слово (иначе «о» совпало бы с любым словом на «о»).
    let hit = |w: &str, m: &str| m.strip_prefix('=').map_or_else(|| crate::text::word_has_stem(w, m), |x| w == x);
    let pos = words.iter().position(|w| markers.iter().any(|m| hit(w, m)))?;
    let filler = ["пожалуйста", "мне", "джарвис", "что", "чтобы", "о", "об", "про", "ему", "ей", "им"];
    let mut out = Vec::new();
    let mut first = None;
    let mut drop_next = false;
    for (k, w) in words.iter().enumerate().skip(pos + 1) {
        if skip.iter().any(|&(s, l)| k >= s && k < s + l) {
            continue;
        }
        if std::mem::take(&mut drop_next) {
            continue;
        }
        // «ответь на сообщение …», «ответь в телеграме …» — куда, а не что: не текст.
        if out.is_empty() && matches!(w.as_str(), "на" | "в" | "во") {
            if let Some(next) = words.get(k + 1) {
                if WHERE.iter().any(|m| crate::text::word_has_stem(next, m)) {
                    drop_next = true;
                    continue;
                }
            }
        }
        if out.is_empty() && WHERE.iter().any(|m| crate::text::word_has_stem(w, m)) && words.get(k + 1).is_some() {
            continue;
        }
        // В начале — вежливые слова и повтор маркера («запиши заметку …»).
        if out.is_empty() && (filler.contains(&w.as_str()) || markers.iter().any(|m| hit(w, m))) {
            continue;
        }
        first.get_or_insert(k);
        out.push(w.as_str());
    }
    while out.last().is_some_and(|w| filler.contains(w)) {
        out.pop();
    }
    // «открой эту…», «запиши это», «ну как его» — распознано обрывком или сказано без предмета:
    // слота нет, Джарвис переспросит, а не станет искать приложение «эту».
    if out.iter().all(|w| VAGUE.contains(w)) {
        return None;
    }
    let start = first.unwrap_or(pos + 1);
    Some(Found { start, len: words.len() - start, value: SlotValue::Text(out.join(" ")) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::words;

    #[test]
    fn sender_only_known() {
        set_senders(&["Иван Петров".into(), "Мама".into()]);
        let m = vec!["ответ".to_owned()];
        let f = sender(&words("ответь ивану петрову что буду через час"), &m, &[]).unwrap();
        assert_eq!((f.start, f.len), (1, 2));
        assert!(matches!(f.value, SlotValue::Name { ref stem, .. } if stem == "Иван Петров"));
        assert!(sender(&words("ответь маме скоро буду"), &m, &[]).is_some());
        assert!(sender(&words("ответь скоро буду"), &m, &[]).is_none());
        set_senders(&[]);
    }

    fn dur(s: &str) -> Option<u32> {
        duration(&words(s)).map(|f| match f.value {
            SlotValue::Duration(d) => d,
            _ => 0,
        })
    }

    fn tod(s: &str) -> Option<(u8, u8)> {
        time_of_day(&words(s)).map(|f| match f.value {
            SlotValue::Time { hour, minute } => (hour, minute),
            _ => (99, 99),
        })
    }

    #[test]
    fn durations() {
        assert_eq!(dur("таймер на 5 минут"), Some(300));
        assert_eq!(dur("поставь таймер на пять минут"), Some(300));
        assert_eq!(dur("через полчаса"), Some(1800));
        assert_eq!(dur("через полтора часа"), Some(5400));
        assert_eq!(dur("на две минуты"), Some(120));
        assert_eq!(dur("таймер на минуту"), Some(60));
        assert_eq!(dur("через 2 часа 15 минут"), Some(8100));
        assert_eq!(dur("на час двадцать"), Some(4800));
        assert_eq!(dur("на тридцать секунд"), Some(30));
        assert_eq!(dur("будильник на 7 утра"), None);
    }

    #[test]
    fn times() {
        assert_eq!(tod("разбуди меня в 7 утра"), Some((7, 0)));
        assert_eq!(tod("будильник на семь тридцать"), Some((7, 30)));
        assert_eq!(tod("на 19:30"), Some((19, 30)));
        assert_eq!(tod("в восемь вечера"), Some((20, 0)));
        assert_eq!(tod("в полдень"), Some((12, 0)));
        assert_eq!(tod("в 7 часов"), Some((7, 0)));
        assert_eq!(tod("на 7 часов утра"), Some((7, 0)));
        assert_eq!(tod("в шесть"), Some((6, 0)));
        assert_eq!(tod("таймер на 5 минут"), None);
        assert_eq!(tod("громкость на 7"), None);
        assert_eq!(tod("на 2 часа"), None);
    }

    #[test]
    fn days() {
        let d = |s: &str| day(&words(s)).map(|f| f.value);
        assert_eq!(d("погода на завтра"), Some(SlotValue::Day(DaySpec::Tomorrow)));
        assert_eq!(d("в пятницу"), Some(SlotValue::Day(DaySpec::Weekday(5))));
        assert_eq!(d("через 3 дня"), Some(SlotValue::Day(DaySpec::InDays(3))));
        assert_eq!(d("через неделю"), Some(SlotValue::Day(DaySpec::InDays(7))));
    }

    #[test]
    fn repeats() {
        let r = |s: &str| {
            repeat(&words(s)).map(|f| match f.value {
                SlotValue::Repeat(r) => r,
                _ => panic!("не повтор"),
            })
        };
        assert_eq!(r("будильник каждый день в 7"), Some(RepeatSpec { days: 0b111_1111, daily: true }));
        assert_eq!(r("ежедневно в шесть"), Some(RepeatSpec { days: 0b111_1111, daily: true }));
        assert_eq!(r("по будням"), Some(RepeatSpec { days: 0b001_1111, daily: false }));
        assert_eq!(r("по рабочим дням"), Some(RepeatSpec { days: 0b001_1111, daily: false }));
        assert_eq!(r("по выходным"), Some(RepeatSpec { days: 0b110_0000, daily: false }));
        assert_eq!(r("по понедельникам"), Some(RepeatSpec { days: 1, daily: false }));
        assert_eq!(r("каждую пятницу"), Some(RepeatSpec { days: 0b001_0000, daily: false }));
        assert_eq!(r("по понедельникам и средам"), Some(RepeatSpec { days: 0b000_0101, daily: false }));
        assert_eq!(r("в семь утра"), None);
    }

    #[test]
    fn percents() {
        let p = |s: &str| percent(&words(s)).map(|f| f.value);
        assert_eq!(p("громкость на 40%"), Some(SlotValue::Percent(40.0)));
        assert_eq!(p("яркость сорок процентов"), Some(SlotValue::Percent(40.0)));
    }

    #[test]
    fn free_text() {
        let w = words("напомни мне через 10 минут купить хлеб");
        let d = duration(&w).unwrap();
        let skip = [(d.start - 1, d.len + 1)];
        let t = text_after(&w, &["напомн".into()], &skip).unwrap();
        assert_eq!(t.value, SlotValue::Text("купить хлеб".into()));
    }
}
