//! Явные команды к текущему окну. Разбираются локально, до каталога и облака.
use std::collections::BTreeMap;

use jarvis_brain::{numbers::parse_at, slots::SlotValue, text::normalize, Decision, Voice};

pub(crate) fn parse(text: &str, voice: Voice) -> Option<Decision> {
    let (op, target) = intent(text)?;
    if voice == Voice::Stranger || (voice == Voice::Unsure && !matches!(op, "read" | "list" | "read_target")) {
        return Some(Decision::Denied { reason: "Не уверен, что это голос владельца, сэр.".into() });
    }
    let slots = BTreeMap::from([
        ("op".into(), SlotValue::Text(op.into())),
        ("target".into(), SlotValue::Text(target)),
    ]);
    Some(Decision::Execute { command: "screen.control".into(), slots, reply: "{reply}".into() })
}

fn intent(text: &str) -> Option<(&'static str, String)> {
    let text = text.trim();
    let normalized = normalize(text);
    let global = match normalized.as_str() {
        "назад" | "вернись назад" | "нажми назад" | "нажми кнопку назад" | "нажми на кнопку назад" | "тапни назад" | "шаг назад" | "кнопка назад" | "верни предыдущий экран" => "back",
        "домой" | "на главный экран" | "вернись домой" | "нажми домой" | "нажми кнопку домой" | "нажми на кнопку домой" | "на рабочий стол" | "открой главный экран" | "сверни приложение" | "сверни это приложение" | "кнопка домой" => "home",
        "последние приложения" | "недавние приложения" | "покажи недавние приложения" | "открой недавние приложения" | "открой последние приложения" | "открой список приложений" | "открой многозадачность" | "многозадачность" | "покажи открытые приложения" => "recents",
        "открой шторку" | "опусти шторку" | "открой шторку уведомлений" | "покажи шторку уведомлений" | "открой панель уведомлений" => "notifications",
        "закрой шторку" | "подними шторку" | "сверни шторку уведомлений" => "dismiss_notifications",
        "открой меню приложений" | "покажи все приложения" | "открой все приложения" => "all_apps",
        "нажми стрелку вверх" | "стрелка вверх" => "dpad_up",
        "нажми стрелку вниз" | "стрелка вниз" => "dpad_down",
        "нажми стрелку влево" | "стрелка влево" => "dpad_left",
        "нажми стрелку вправо" | "стрелка вправо" => "dpad_right",
        "нажми ок на пульте" | "нажми центральную кнопку" => "dpad_ok",
        "быстрые настройки" | "открой быстрые настройки" | "покажи быстрые настройки" | "раскрой шторку полностью" => "quick_settings",
        "заблокируй телефон" | "заблокируй экран" => "lock",
        "открой меню питания" | "покажи меню питания" => "power",
        "раздели экран" | "раздели экран пополам" | "включи разделение экрана" => "split_screen",
        "открой специальные возможности" | "открой меню специальных возможностей" => "accessibility_menu",
        "сделай скриншот экрана" | "сделай снимок экрана" | "сделай скриншот" => "screenshot",
        "закрой клавиатуру" | "скрой клавиатуру" | "убери клавиатуру" => "hide_keyboard",
        "нажми ввод" | "нажми энтер" | "подтверди ввод" => "enter",
        "скопируй выделенное" | "скопируй выделенный текст" => "copy",
        "вырежи выделенное" | "вырежи выделенный текст" => "cut",
        "вставь из буфера" | "вставь из буфера обмена" | "вставь скопированный текст" => "paste",
        "выдели весь текст" | "выдели все в поле" => "select_all",
        "очисти поле" | "очисти поле ввода" | "сотри текст в поле" => "clear",
        "что на экране" | "прочитай экран" | "прочти экран" | "что написано на экране" | "прочитай что на экране" | "опиши экран" => "read",
        "какие кнопки на экране" | "пронумеруй элементы" | "пронумеруй кнопки" | "покажи элементы экрана" | "перечисли кнопки" | "перечисли элементы" | "какие элементы на экране" | "что можно нажать" => "list",
        "увеличь масштаб" | "приблизь экран" | "разведи пальцы" | "приблизь" => "zoom_in",
        "уменьши масштаб" | "отдали экран" | "сведи пальцы" | "отдали" => "zoom_out",
        "прокрути до начала" | "прокрути в начало" | "прокрути до верха" | "в начало списка" => "scroll_start",
        "прокрути до конца" | "прокрути в конец" | "прокрути до низа" | "в конец списка" => "scroll_end",
        _ => "",
    };
    if !global.is_empty() {
        return Some((global, String::new()));
    }
    let words: Vec<String> = normalized.split_whitespace().map(str::to_owned).collect();
    if let Some(first) = words.first().map(String::as_str) {
        let kind = match first {
            "свайпни" | "свайпай" | "смахни" | "проведи" | "свайп" => Some("swipe"),
            "прокрути" | "пролистай" | "пролистни" | "листай" | "скроль" | "скролль" => Some("scroll"),
            _ => None,
        };
        if let Some(kind) = kind {
            let tail: Vec<_> = words[1..].iter().map(String::as_str)
                .filter(|w| !matches!(*w, "экран" | "пальцем" | "список" | "страницу" | "чуть")).collect();
            let repeated = matches!(tail.last(), Some(&"раз" | &"раза"));
            let count = if repeated {
                (1..tail.len() - 1).find_map(|i| {
                    let numbers: Vec<_> = tail[i..tail.len() - 1].iter().map(|word| word.to_string()).collect();
                    let (n, used) = parse_at(&numbers, 0)?;
                    (used == numbers.len() && n.fract() == 0.0 && (1.0..=8.0).contains(&n))
                        .then_some((i, n as u8))
                })?
            } else {
                (tail.len(), 1)
            };
            let direction = match &tail[..count.0] {
                ["вверх"] | ["снизу", "вверх"] => "up",
                ["вниз"] | ["сверху", "вниз"] => "down",
                ["влево"] | ["справа", "налево"] | ["налево"] => "left",
                ["вправо"] | ["слева", "направо"] | ["направо"] => "right",
                _ => "",
            };
            if !direction.is_empty() {
                let argument = if count.1 == 1 { direction.into() } else { format!("{direction} {}", count.1) };
                return Some((kind, argument));
            }
        }
    }

    let youtube = strip(text, &["в ютубе", "на ютубе", "в ютюбе", "на ютюбе", "в youtube", "на youtube"]);
    if let Some(tail) = strip(youtube.unwrap_or(text), &["найди и включи видео", "включи видео", "запусти видео", "открой видео", "воспроизведи видео", "включи ролик", "открой ролик", "запусти ролик", "посмотри видео", "поставь видео"]) {
        return target(if youtube.is_some() { "youtube_video" } else { "video" },
            strip(tail, &["под названием", "с названием", "название"]).unwrap_or(tail));
    }
    if let Some(tail) = strip(text, &["найди и нажми", "найди и открой", "прокрути и нажми", "пролистай и нажми"]) {
        let tail = strip(tail, &["на"]).unwrap_or(tail);
        return target("find_tap", strip(tail, &["кнопку", "элемент", "пункт", "ссылку"]).unwrap_or(tail));
    }
    if let Some(tail) = strip(text, &["прокрути до", "пролистай до", "найди на экране", "найди элемент", "покажи на экране"]) {
        return target("find", strip(tail, &["элемента", "кнопки", "строки"]).unwrap_or(tail));
    }
    if let Some(tail) = strip(text, &["перетащи из точки", "перетяни из точки", "перетащи из", "перетяни из", "перетащи", "проведи из точки"]) {
        let argument = normalize(tail);
        let (from, to) = argument.split_once(" в ").or_else(|| argument.split_once(" до "))?;
        return Some(("drag", format!("{} {}", coordinates(from)?, coordinates(to.strip_prefix("точку ").unwrap_or(to))?)));
    }
    if let Some(tail) = strip(text, &["нажми по координатам", "тапни по координатам", "коснись точки", "нажми в точку", "нажми в точке", "тапни в точке"]) {
        return Some(("point", coordinates(tail)?));
    }
    const POSITIONS: &[(&str, &str)] = &[
        ("в центре экрана", "50 50 %"), ("по центру экрана", "50 50 %"), ("в центр экрана", "50 50 %"),
        ("в левом верхнем углу", "10 10 %"), ("в правом верхнем углу", "90 10 %"),
        ("в левом нижнем углу", "10 90 %"), ("в правом нижнем углу", "90 90 %"),
        ("в верхнем левом углу", "10 10 %"), ("в верхнем правом углу", "90 10 %"),
        ("в нижнем левом углу", "10 90 %"), ("в нижнем правом углу", "90 90 %"),
    ];
    if let Some(tail) = strip(text, &["нажми", "тапни", "коснись"]) {
        if let Some((_, point)) = POSITIONS.iter().find(|(name, _)| normalize(tail) == *name) {
            return Some(("point", (*point).into()));
        }
    }
    if let Some(tail) = strip(text, &["напечатай в поле", "введи в поле", "набери в поле", "впиши в поле"]) {
        let (field, body) = tail.split_once(" текст ")?;
        let field = trim_target(field);
        if !field.is_empty() && !body.trim().is_empty() {
            return Some(("type_target", format!("{field}\n{}", trim_target(body))));
        }
        return None;
    }
    if let Some(tail) = strip(text, &["введи текст", "напечатай текст", "набери текст", "впиши текст", "введи", "напечатай", "впиши"]) {
        return target("type", tail);
    }
    if let Some(tail) = strip(text, &["допечатай", "допиши текст", "допиши"]) {
        return target("append", tail);
    }
    for (op, prefixes) in [
        ("double", &["дважды нажми", "тапни дважды", "два раза нажми", "нажми дважды", "двойное нажатие", "двойной тап"][..]),
        ("long", &["долгое нажатие на", "долгое нажатие", "нажми и удерживай", "нажми с удержанием", "удерживай", "зажми", "длинный тап"][..]),
        ("focus", &["перейди к полю", "поставь курсор в поле", "выбери поле", "фокус на"][..]),
        ("check", &["поставь галочку на", "поставь галочку", "отметь", "включи переключатель"][..]),
        ("uncheck", &["убери галочку с", "сними галочку с", "сними галочку", "выключи переключатель"][..]),
        ("read_target", &["прочитай элемент", "прочитай кнопку", "прочитай поле", "прочти элемент"][..]),
        ("tap", &["нажми", "тапни", "кликни", "нажать", "коснись", "выбери пункт", "ткни"][..]),
    ] {
        if let Some(tail) = strip(text, prefixes) {
            if matches!(op, "long" | "double") {
                if let Some(point) = strip(tail, &["по координатам", "в точке", "в точку"]) {
                    return Some((if op == "long" { "point_long" } else { "point_double" }, coordinates(point)?));
                }
            }
            let tail = strip(tail, &["на", "по"]).unwrap_or(tail);
            let tail = strip(tail, &["кнопку", "кнопке", "элемент", "элементе", "пункт", "ссылку", "вкладку", "иконку", "значок", "поле", "переключатель"]).unwrap_or(tail);
            let tail = strip(tail, &["под названием", "с названием", "с текстом"]).unwrap_or(tail);
            if let Some(number) = strip(tail, &["под номером", "номер"]) {
                let w: Vec<_> = normalize(number).split_whitespace().map(str::to_owned).collect();
                let (n, used) = parse_at(&w, 0)?;
                if used == w.len() && n.fract() == 0.0 && (1.0..=30.0).contains(&n) {
                    return Some((op, format!("#{n}")));
                }
                return None;
            }
            return target(op, tail);
        }
    }
    None
}

fn target(op: &'static str, value: &str) -> Option<(&'static str, String)> {
    let value = trim_target(value);
    (!value.is_empty() && value.chars().count() <= 500).then(|| (op, value.to_owned()))
}

fn trim_target(value: &str) -> &str {
    let value = value.trim();
    value.trim_matches(['«', '»', '“', '”', '"', '\'']).trim()
}

/// Возвращает исходный хвост, чтобы не изменять регистр и знаки вводимого текста.
fn strip<'a>(input: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let mut matched = None;
    for (end, ch) in input.char_indices().skip(1) {
        if !(ch.is_whitespace() || matches!(ch, ':' | ',' | '«' | '"' | '“')) {
            continue;
        }
        let head = normalize(&input[..end]);
        if prefixes.iter().any(|prefix| *prefix == head) {
            let tail = input[end..].trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == ',');
            if !tail.is_empty() {
                matched = Some(tail);
            }
        }
        if head.chars().count() > 40 {
            break;
        }
    }
    matched
}

fn coordinates(text: &str) -> Option<String> {
    if text.contains(['-', '−']) {
        return None;
    }
    let normalized = normalize(text);
    let words: Vec<_> = normalized.split_whitespace().filter(|w| !matches!(*w, "x" | "y" | "икс" | "игрек" | "и" | "%" | "процентов" | "процента" | "процент" | "пикселей")).map(str::to_owned).collect();
    let mut i = 0;
    let mut xy = Vec::new();
    while i < words.len() {
        let (n, used) = parse_at(&words, i)?;
        if !n.is_finite() || n < 0.0 || xy.len() == 2 {
            return None;
        }
        xy.push(n);
        i += used;
    }
    if xy.len() == 1 {
        // «300,500» — обычная запись пары координат.
        let (x, y) = words.first()?.split_once(',')?;
        xy = vec![x.parse().ok()?, y.parse().ok()?];
    }
    let percent = text.contains('%') || normalized.contains("процент");
    if xy.len() != 2 || (percent && xy.iter().any(|n| *n > 100.0)) {
        return None;
    }
    Some(format!("{} {} {}", xy[0], xy[1], if percent { "%" } else { "px" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_routes_are_explicit_and_keep_literal_text() {
        for (phrase, expected) in [
            ("Нажми назад!", ("back", "")),
            ("открой недавние приложения", ("recents", "")),
            ("свайпни экран слева направо", ("swipe", "right")),
            ("прокрути страницу вверх", ("scroll", "up")),
            ("свайпни влево два раза", ("swipe", "left 2")),
            ("найди и нажми на кнопку Скачать", ("find_tap", "Скачать")),
            ("дважды нажми по координатам 100 200", ("point_double", "100 200 px")),
            ("Нажми на кнопку «Скачать»", ("tap", "Скачать")),
            ("включи видео «Какое-то там»", ("video", "Какое-то там")),
            ("в ютубе включи видео под названием «Луна»", ("youtube_video", "Луна")),
            ("кликни  по кнопке с названием «Скачать»", ("tap", "Скачать")),
            ("введи текст «Пример, точка.»", ("type", "Пример, точка.")),
            ("дважды нажми на элемент номер три", ("double", "#3")),
            ("введи в поле «Поиск» текст «YouTube: Новый ролик»", ("type_target", "Поиск\nYouTube: Новый ролик")),
            ("нажми по координатам 40% 60%", ("point", "40 60 %")),
            ("перетащи из точки 30 50 в точку 70 80", ("drag", "30 50 px 70 80 px")),
        ] {
            assert_eq!(intent(phrase), Some((expected.0, expected.1.into())), "{phrase}");
        }
        for phrase in ["включи музыку", "открой ютуб", "выключи фонарик", "нажмии что-то", "нажми по координатам 150% 40%", "нажми по координатам -30 40"] {
            assert!(intent(phrase).is_none(), "{phrase}");
        }
        assert!(matches!(parse("нажми кнопку скачать", Voice::Unsure), Some(Decision::Denied { .. })));
        assert!(matches!(parse("что на экране", Voice::Unsure), Some(Decision::Execute { .. })));
    }
}
