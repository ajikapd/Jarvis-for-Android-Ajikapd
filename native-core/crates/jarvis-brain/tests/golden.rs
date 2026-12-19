//! Золотой набор фраз (tests/phrases.tsv): каждая фраза → ожидаемое решение и параметры.
use std::collections::BTreeMap;

use jarvis_brain::slots::{DaySpec, SlotValue};
use jarvis_brain::{Brain, Decision, Voice};

fn short(v: &SlotValue) -> String {
    match v {
        SlotValue::Number(n) | SlotValue::Percent(n) => format!("{}", n),
        SlotValue::Duration(d) => d.to_string(),
        SlotValue::Time { hour, minute } => format!("{hour:02}:{minute:02}"),
        SlotValue::Day(d) => match d {
            DaySpec::Today => "today".into(),
            DaySpec::Tomorrow => "tomorrow".into(),
            DaySpec::DayAfterTomorrow => "after_tomorrow".into(),
            DaySpec::Weekday(n) => format!("weekday{n}"),
            DaySpec::InDays(n) => format!("in{n}"),
        },
        SlotValue::Repeat(r) => {
            if r.daily || r.days == 0b111_1111 {
                "daily".into()
            } else if r.days == 0b001_1111 {
                "weekdays".into()
            } else if r.days == 0b110_0000 {
                "weekends".into()
            } else {
                format!("days{}", r.days)
            }
        }
        SlotValue::Text(t) => t.clone(),
        SlotValue::Name { raw, .. } => raw.clone(),
    }
}

fn describe(ds: &[Decision]) -> (String, BTreeMap<String, String>) {
    let mut names = Vec::new();
    let mut slots = BTreeMap::new();
    for d in ds {
        let (n, s) = match d {
            Decision::Execute { command, slots, .. } => (command.clone(), Some(slots)),
            Decision::Confirm { command, slots, .. } => (format!("confirm:{command}"), Some(slots)),
            Decision::Ask { command, .. } => (format!("ask:{command}"), None),
            Decision::Clarify { .. } => ("clarify".into(), None),
            Decision::Chat => ("chat".into(), None),
            Decision::Denied { .. } => ("denied".into(), None),
            Decision::Cancelled { .. } => ("cancelled".into(), None),
        };
        names.push(n);
        if let Some(s) = s {
            for (k, v) in s {
                // Длительность напоминания хранится как «in».
                let k = if k == "in" { "duration_in".to_owned() } else { k.clone() };
                slots.insert(k, short(v));
            }
        }
    }
    (names.join("+"), slots)
}

#[test]
fn golden_phrases() {
    let data = include_str!("phrases.tsv");
    let mut brain = Brain::builtin();
    let (mut total, mut ok) = (0, 0);
    let mut fails = Vec::new();
    for line in data.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let cont = line.starts_with('>');
        let line = line.trim_start_matches('>');
        let mut f = line.split('\t');
        let phrase = f.next().unwrap();
        let want = f.next().unwrap_or("");
        let want_slots = f.next().unwrap_or("");
        if !cont {
            brain = Brain::builtin();
        }
        let ds = brain.understand(phrase, Voice::Owner);
        let (got, slots) = describe(&ds);
        total += 1;
        let mut good = got == want;
        let mut why = String::new();
        if good {
            for kv in want_slots.split(';').filter(|s| !s.is_empty()) {
                let (k, v) = kv.split_once('=').unwrap();
                if slots.get(k).map(String::as_str) != Some(v) {
                    good = false;
                    why = format!("{k}: ждали «{v}», получили {:?}", slots.get(k));
                }
            }
        }
        if good {
            ok += 1;
        } else {
            fails.push(format!("«{phrase}»: ждали {want} {want_slots} — получили {got} {slots:?} {why}"));
        }
    }
    println!("золотой набор: {ok}/{total}");
    assert!(fails.is_empty(), "{ok}/{total} верно, ошибки:\n{}", fails.join("\n"));
}

#[test]
fn voice_policy() {
    let mut b = Brain::builtin();
    assert!(matches!(b.understand("включи фонарик", Voice::Stranger)[0], Decision::Denied { .. }));
    assert!(matches!(b.understand("включи фонарик", Voice::Unsure)[0], Decision::Denied { .. }));
    assert!(matches!(&b.understand("который час", Voice::Unsure)[0], Decision::Execute { command, .. } if command == "time.now"));
}

#[test]
fn replies_are_filled() {
    let mut b = Brain::builtin();
    match &b.understand("поставь таймер на 5 минут", Voice::Owner)[0] {
        Decision::Execute { reply, .. } => assert!(reply.contains("5 минут"), "{reply}"),
        d => panic!("{d:?}"),
    }
    match &b.understand("напиши маме что я опоздаю", Voice::Owner)[0] {
        Decision::Confirm { question, .. } => assert_eq!(question, "Отправить маме: «я опоздаю»?"),
        d => panic!("{d:?}"),
    }
}
