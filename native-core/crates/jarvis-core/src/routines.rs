//! Сценарии: одна фраза — несколько обычных команд.
//!
//! - встроенные («режим сна», «я ухожу», …) — шаги и итоговая фраза заданы здесь;
//! - свои — голосом («когда я говорю поехали, включи музыку и выключи фонарик») или с экрана;
//! - по событиям телефона (наушники, зарядка, вайфай, разблокировка) — шаги без голоса.
//!
//! Шаг — обычная фраза-команда: её разбирает тот же разборщик, что и голос, поэтому сценарий
//! умеет всё, что умеют команды. Хранится в `<data_dir>/routines.json`.

use std::path::PathBuf;

use jarvis_brain::text::{edit_distance, words};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Routine {
    pub name: String,
    pub steps: Vec<String>,
    /// Итоговая фраза после всех шагов (пусто — «Готово, сэр.»).
    pub closing: String,
    /// Шаг, чей ответ произносится (например, погода перед «Хорошего пути»).
    pub report: Option<usize>,
    pub builtin: bool,
    /// Режим телефона (встроенные): сменить вместе с шагами.
    pub mode: Option<String>,
}

/// События телефона, которые запускают сценарий без голоса: (id, как называется).
pub(crate) const TRIGGERS: &[(&str, &str)] = &[
    ("HEADPHONES_ON", "подключены наушники"),
    ("HEADPHONES_OFF", "отключены наушники"),
    ("CHARGER_ON", "поставлен на зарядку"),
    ("CHARGER_OFF", "снят с зарядки"),
    ("WIFI_ON", "подключён вайфай"),
    ("WIFI_OFF", "отключён вайфай"),
    ("UNLOCK", "телефон разблокирован"),
    ("APP_OPEN", "открыто приложение"),
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EventRule {
    pub trigger: String,
    /// Для APP_OPEN — какое приложение (как сказано: «ютуб», «телеграм»).
    pub arg: String,
    pub steps: Vec<String>,
}

/// Готовые шаги для редактора.
const TEMPLATES: &[&str] = &[
    "поставь музыку на паузу", "включи музыку", "следующий трек", "выключи фонарик", "включи фонарик",
    "яркость на 30 процентов", "громкость на 50 процентов", "выключи звук", "включи не беспокоить",
    "выключи не беспокоить", "какая погода", "прочитай уведомления", "который час", "открой ютуб",
];

/// Встроенный режим: голосом («режим сна», «включи режим работы», «иду спать») и кнопкой на вкладке
/// «Режимы» выполняется одно и то же — шаги + смена режима телефона (`mode.set`: тишина, вибрация).
struct Builtin {
    /// id режима для вкладки «Режимы» и действия `mode.set`.
    mode: &'static str,
    /// Основной вариант режима (его запускает кнопка); «доброе утро» — тот же «обычный», но с погодой.
    primary: bool,
    phrases: &'static [&'static str],
    name: &'static str,
    steps: &'static [&'static str],
    closing: &'static str,
    report: Option<usize>,
}

const BUILTINS: &[Builtin] = &[
    Builtin {
        mode: "normal",
        primary: true,
        phrases: &["обычный режим", "режим обычный", "обычный", "выключи режим", "режим дома"],
        name: "обычный режим",
        steps: &[],
        closing: "Обычный режим, сэр.",
        report: None,
    },
    Builtin {
        mode: "normal",
        primary: false,
        phrases: &["я проснулся", "я встал", "доброе утро", "режим дня"],
        name: "доброе утро",
        steps: &["яркость на 60 процентов", "какая погода"],
        closing: "Доброе утро, сэр.",
        report: Some(1),
    },
    Builtin {
        mode: "sleep",
        primary: true,
        phrases: &["режим сна", "сон", "я ложусь спать", "иду спать", "пора спать", "я спать", "спокойной ночи"],
        name: "режим сна",
        steps: &["поставь музыку на паузу", "выключи фонарик", "яркость на 10 процентов"],
        closing: "Спокойной ночи, сэр.",
        report: None,
    },
    Builtin {
        mode: "work",
        primary: true,
        phrases: &["режим работы", "рабочий режим", "работа", "я работаю", "я на работе"],
        name: "режим работы",
        steps: &["поставь музыку на паузу"],
        closing: "Рабочий режим, сэр: звонки — вибрацией.",
        report: None,
    },
    Builtin {
        mode: "drive",
        primary: true,
        phrases: &["режим дороги", "режим дорога", "дорога", "я за рулем", "я в машине", "режим машины", "режим вождения"],
        name: "режим дороги",
        steps: &[],
        closing: "Режим дороги, сэр. Говорите «Джарвис» — я слушаю.",
        report: None,
    },
    Builtin {
        mode: "focus",
        primary: true,
        phrases: &["режим фокуса", "режим фокус", "фокус", "режим концентрации", "мне нужно сосредоточиться"],
        name: "режим фокуса",
        steps: &["поставь музыку на паузу"],
        closing: "Вас не потревожат, сэр: только важные звонки.",
        report: None,
    },
    Builtin {
        mode: "movie",
        primary: true,
        phrases: &["режим кино", "кино", "киносеанс", "смотрю фильм", "включаю фильм"],
        name: "режим кино",
        steps: &["поставь музыку на паузу", "яркость на 30 процентов"],
        closing: "Приятного просмотра, сэр.",
        report: None,
    },
];

/// «включи режим сна», «переключи на режим работы», «поставь режим фокуса» → «режим сна».
fn mode_key(text: &str) -> String {
    let k = key(text);
    let mut ws: Vec<&str> = k.split(' ').collect();
    while ws.len() > 1 && matches!(ws[0], "включи" | "поставь" | "переключи" | "переключись" | "перейди" | "активируй" | "давай" | "на" | "в") {
        ws.remove(0);
    }
    ws.join(" ")
}

/// Фраза как ключ: без «джарвис», «сэр», «пожалуйста» и знаков, «ё» → «е».
pub(crate) fn key(text: &str) -> String {
    let mut ws = words(text);
    while ws.first().is_some_and(|w| matches!(w.as_str(), "джарвис" | "пожалуйста" | "ну" | "а")) {
        ws.remove(0);
    }
    while ws.last().is_some_and(|w| matches!(w.as_str(), "сэр" | "пожалуйста" | "джарвис" | "мисс")) {
        ws.pop();
    }
    ws.join(" ")
}

/// Свои настройки встроенного режима (редактор режимов): шаги, итоговая фраза и параметры экрана.
#[derive(Debug, Clone, Default)]
pub(crate) struct ModeOverride {
    pub steps: Vec<String>,
    pub closing: String,
    /// Значения редактора (яркость, музыка, свои шаги…) — платформе, как сохранила.
    pub cfg: String,
}

#[derive(Default)]
pub(crate) struct Routines {
    path: Option<PathBuf>,
    user: Vec<Routine>,
    events: Vec<EventRule>,
    modes: std::collections::HashMap<String, ModeOverride>,
}

impl Routines {
    pub fn load(dir: &str) -> Self {
        let path = PathBuf::from(dir).join("routines.json");
        let mut r = Self { path: Some(path.clone()), ..Default::default() };
        let Ok(text) = std::fs::read_to_string(&path) else { return r };
        let v: Value = serde_json::from_str(&text).unwrap_or_default();
        let strs = |x: &Value| -> Vec<String> { x.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default() };
        for x in v["routines"].as_array().into_iter().flatten() {
            let name = x["name"].as_str().unwrap_or("").to_owned();
            let steps = strs(&x["steps"]);
            if !name.is_empty() && !steps.is_empty() {
                r.user.push(Routine { name, steps, closing: String::new(), report: None, builtin: false, mode: None });
            }
        }
        for x in v["events"].as_array().into_iter().flatten() {
            let trigger = x["trigger"].as_str().unwrap_or("").to_owned();
            let arg = x["arg"].as_str().unwrap_or("").to_owned();
            let steps = strs(&x["steps"]);
            if TRIGGERS.iter().any(|(id, _)| *id == trigger) && !steps.is_empty() {
                r.events.push(EventRule { trigger, arg, steps });
            }
        }
        if let Some(m) = v["modes"].as_object() {
            for (id, x) in m {
                if BUILTINS.iter().any(|b| b.mode == id && b.primary) {
                    r.modes.insert(id.clone(), ModeOverride { steps: strs(&x["steps"]), closing: x["closing"].as_str().unwrap_or("").to_owned(), cfg: x["cfg"].as_str().unwrap_or("").to_owned() });
                }
            }
        }
        log::info!("сценарии: своих {}, по событиям {}, своих режимов {}", r.user.len(), r.events.len(), r.modes.len());
        r
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let v = json!({
            "routines": self.user.iter().map(|r| json!({"name": r.name, "steps": r.steps})).collect::<Vec<_>>(),
            "events": self.events.iter().map(|e| json!({"trigger": e.trigger, "arg": e.arg, "steps": e.steps})).collect::<Vec<_>>(),
            "modes": self.modes.iter().map(|(k, m)| (k.clone(), json!({"steps": m.steps, "closing": m.closing, "cfg": m.cfg}))).collect::<serde_json::Map<_, _>>(),
        });
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, path)).is_err() {
            log::warn!("сценарии: не удалось сохранить {}", path.display());
        }
    }

    fn builtin(&self, b: &Builtin) -> Routine {
        // Свой вариант режима из редактора — для основного варианта («режим сна», а не «доброе утро»).
        let over = if b.primary { self.modes.get(b.mode) } else { None };
        Routine {
            name: b.name.into(),
            steps: over.map(|o| o.steps.clone()).unwrap_or_else(|| b.steps.iter().map(|s| (*s).into()).collect()),
            closing: over.map(|o| o.closing.clone()).filter(|c| !c.is_empty()).unwrap_or_else(|| b.closing.into()),
            report: if over.is_some() { None } else { b.report },
            builtin: true,
            mode: Some(b.mode.into()),
        }
    }

    /// Сохранить свой вариант режима. Шаги уже проверены разборщиком.
    pub fn put_mode(&mut self, id: &str, steps: Vec<String>, closing: &str, cfg: &str) -> Result<(), String> {
        if !BUILTINS.iter().any(|b| b.mode == id && b.primary) {
            return Err("Нет такого режима".into());
        }
        self.modes.insert(id.to_owned(), ModeOverride { steps, closing: closing.trim().to_owned(), cfg: cfg.to_owned() });
        self.save();
        Ok(())
    }

    /// Вернуть режим к стандартному.
    pub fn reset_mode(&mut self, id: &str) -> bool {
        let had = self.modes.remove(id).is_some();
        if had {
            self.save();
        }
        had
    }

    /// Для редактора: стандартные шаги и фразы каждого режима и свой вариант (если есть).
    pub fn modes_json(&self) -> String {
        let v: Vec<Value> = BUILTINS
            .iter()
            .filter(|b| b.primary)
            .map(|b| {
                let phrases: Vec<&str> = BUILTINS.iter().filter(|x| x.mode == b.mode).flat_map(|x| x.phrases.iter().copied()).filter(|p| p.contains(' ')).collect();
                json!({
                    "mode": b.mode, "name": b.name, "phrases": phrases, "steps": b.steps, "closing": b.closing,
                    "custom": self.modes.get(b.mode).map(|o| json!({"steps": o.steps, "closing": o.closing, "cfg": o.cfg})),
                })
            })
            .collect();
        json!({"items": v, "templates": TEMPLATES}).to_string()
    }

    /// Режим по id (кнопка на вкладке «Режимы»).
    pub fn mode(&self, id: &str) -> Option<Routine> {
        BUILTINS.iter().find(|b| b.mode == id && b.primary).map(|b| self.builtin(b))
    }

    /// Фраза целиком — сценарий? («я ухожу через час» — нет: это уже другая фраза.)
    pub fn find(&self, text: &str) -> Option<Routine> {
        let k = key(text);
        if k.is_empty() {
            return None;
        }
        let mk = mode_key(text);
        // Одно слово («сон», «кино») — только с глаголом («включи сон»): обрывок фразы режим не меняет.
        let hit = |p: &str| {
            let pk = key(p);
            pk == k && (pk.contains(' ') || k != mk || !matches!(pk.as_str(), "сон" | "кино" | "работа" | "фокус" | "дорога" | "обычный")) || (pk == mk && mk != k)
        };
        if let Some(b) = BUILTINS.iter().find(|b| b.phrases.iter().any(|p| hit(p))) {
            return Some(self.builtin(b));
        }
        let close = |name: &str| {
            let n = key(name);
            n == k || (n.chars().count() >= 6 && edit_distance(&n, &k) <= 1)
        };
        self.user.iter().find(|r| close(&r.name)).cloned()
    }

    fn is_builtin_name(name: &str) -> bool {
        let k = key(name);
        BUILTINS.iter().any(|b| b.phrases.iter().any(|p| key(p) == k))
    }

    /// Сохранить свою команду (`old` — прежнее имя при правке). Шаги уже проверены разборщиком.
    pub fn put(&mut self, old: &str, name: &str, steps: Vec<String>) -> Result<(), String> {
        let name = key(name);
        if name.is_empty() {
            return Err("Задайте фразу команды".into());
        }
        if steps.is_empty() {
            return Err("Добавьте хотя бы один шаг".into());
        }
        if Self::is_builtin_name(&name) {
            return Err(format!("«{name}» — встроенная команда, выберите другую фразу"));
        }
        let old = key(old);
        self.user.retain(|r| key(&r.name) != old && key(&r.name) != name);
        self.user.push(Routine { name, steps, closing: String::new(), report: None, builtin: false, mode: None });
        self.save();
        Ok(())
    }

    pub fn delete(&mut self, name: &str) -> bool {
        let k = key(name);
        let n = self.user.len();
        self.user.retain(|r| key(&r.name) != k);
        let removed = self.user.len() != n;
        if removed {
            self.save();
        }
        removed
    }

    pub fn names(&self) -> Vec<String> {
        self.user.iter().map(|r| r.name.clone()).collect()
    }

    pub fn put_event(&mut self, trigger: &str, arg: &str, steps: Vec<String>) -> Result<(), String> {
        if !TRIGGERS.iter().any(|(id, _)| *id == trigger) {
            return Err("Неизвестное событие".into());
        }
        let arg = if trigger == "APP_OPEN" { key(arg) } else { String::new() };
        if trigger == "APP_OPEN" && arg.is_empty() {
            return Err("Укажите приложение".into());
        }
        if steps.is_empty() {
            return Err("Добавьте хотя бы один шаг".into());
        }
        self.events.retain(|e| !(e.trigger == trigger && e.arg == arg));
        self.events.push(EventRule { trigger: trigger.into(), arg, steps });
        self.save();
        Ok(())
    }

    pub fn delete_event(&mut self, trigger: &str, arg: &str) -> bool {
        let arg = key(arg);
        let n = self.events.len();
        self.events.retain(|e| !(e.trigger == trigger && e.arg == arg));
        let removed = self.events.len() != n;
        if removed {
            self.save();
        }
        removed
    }

    /// Шаги для события. APP_OPEN — `arg` = название приложения на телефоне; совпадает, если одно
    /// содержит другое или похожи с точностью до окончания («ютуб» ↔ «YouTube» — по транслиту не сравниваем).
    pub fn for_trigger(&self, trigger: &str, arg: &str) -> Option<Vec<String>> {
        let a = key(arg);
        self.events
            .iter()
            .find(|e| e.trigger == trigger && (trigger != "APP_OPEN" || (!a.is_empty() && (a.contains(&e.arg) || e.arg.contains(&a) || edit_distance(&a, &e.arg) <= 1))))
            .map(|e| e.steps.clone())
    }

    /// Приложения, открытие которых что-то запускает (платформе — следить ли вообще).
    pub fn watched_apps(&self) -> Vec<String> {
        self.events.iter().filter(|e| e.trigger == "APP_OPEN").map(|e| e.arg.clone()).collect()
    }

    /// Для экранов: свои команды и готовые шаги.
    pub fn json(&self) -> String {
        json!({
            "items": self.user.iter().map(|r| json!({"name": r.name, "steps": r.steps, "mode": "CHAIN", "body": r.steps.join("\n")})).collect::<Vec<_>>(),
            "modes": BUILTINS.iter().map(|b| json!({"mode": b.mode, "name": b.name, "phrases": b.phrases, "steps": b.steps})).collect::<Vec<_>>(),
            "templates": TEMPLATES,
        })
        .to_string()
    }

    pub fn events_json(&self) -> String {
        let title = |id: &str| TRIGGERS.iter().find(|(t, _)| *t == id).map(|(_, n)| *n).unwrap_or(id).to_owned();
        json!({
            "items": self.events.iter().map(|e| json!({
                "trigger": e.trigger, "title": title(&e.trigger), "arg": e.arg, "name": e.steps.join(", "),
                "hasSteps": !e.steps.is_empty(), "steps": e.steps,
            })).collect::<Vec<_>>(),
            "triggers": TRIGGERS.iter().map(|(id, t)| json!({"id": id, "title": t})).collect::<Vec<_>>(),
        })
        .to_string()
    }
}

/// Шаги из текста редактора: строка — шаг (или «; »).
pub(crate) fn steps_from_body(body: &str) -> Vec<String> {
    body.split(['\n', ';']).map(|s| s.trim().trim_end_matches(['.', ',']).trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

/// Что сказали про сами сценарии.
#[derive(Debug, PartialEq)]
pub(crate) enum Request {
    /// «когда я говорю поехали, включи музыку и выключи фонарик»
    Define { name: String, steps: Vec<String> },
    /// «когда подключаю наушники, включи музыку»
    DefineEvent { trigger: &'static str, arg: String, steps: Vec<String> },
    /// «удали команду поехали»
    Delete(String),
    /// «какие у меня команды»
    List,
    /// «называй телеграм телегой», «синоним телега для телеграма»
    Alias { alias: String, app: String },
    /// «удали синоним телега»
    AliasDelete(String),
}

const VERBS: &[&str] = &[
    "включи", "выключи", "открой", "запусти", "поставь", "сделай", "останови", "убавь", "прибавь", "отключи", "закрой",
    "скажи", "расскажи", "прочитай", "громкость", "яркость", "позвони", "напомни", "запиши", "какая", "который", "следующий",
    "предыдущий", "пауза",
];
const LINKS: &[&str] = &["то", "тогда", "это", "ты", "пусть", "джарвис"];

pub(crate) fn parse_request(text: &str) -> Option<Request> {
    let ws = words(text);
    let ws: Vec<&str> = ws.iter().map(String::as_str).skip_while(|w| *w == "джарвис").collect();
    let s = ws.join(" ");
    if matches!(s.as_str(), "какие у меня команды" | "мои команды" | "какие у меня сценарии" | "мои сценарии" | "список команд") {
        return Some(Request::List);
    }
    if ws.len() >= 3 && matches!(ws[0], "удали" | "убери" | "забудь") && matches!(ws[1], "команду" | "сценарий") {
        return Some(Request::Delete(ws[2..].join(" ")));
    }
    if ws.len() >= 3 && matches!(ws[0], "удали" | "убери" | "забудь") && matches!(ws[1], "синоним" | "псевдоним") {
        return Some(Request::AliasDelete(ws[2..].join(" ")));
    }
    // «называй телеграм телегой» — приложение, потом как называть (последнее слово).
    if ws.len() >= 3 && matches!(ws[0], "называй" | "зови") {
        let rest: Vec<&str> = ws[1..].iter().copied().filter(|w| *w != "приложение").collect();
        if rest.len() >= 2 {
            return Some(Request::Alias { alias: rest[rest.len() - 1].to_owned(), app: rest[..rest.len() - 1].join(" ") });
        }
    }
    // «синоним телега для телеграма», «добавь синоним телега к телеграму»
    let si = ws.iter().position(|w| matches!(*w, "синоним" | "псевдоним"));
    if let Some(i) = si {
        if let Some(j) = ws.iter().position(|w| matches!(*w, "для" | "к")) {
            if j > i + 1 && j + 1 < ws.len() {
                let app: Vec<&str> = ws[j + 1..].iter().copied().filter(|w| !matches!(*w, "приложения" | "приложению")).collect();
                return Some(Request::Alias { alias: ws[i + 1..j].join(" "), app: app.join(" ") });
            }
        }
    }
    // «когда я говорю X, …», «создай команду X …»
    let body: Option<&[&str]> = if ws.len() > 3 && matches!(ws[0], "когда" | "если") {
        let i = if ws[1] == "я" { 2 } else { 1 };
        if matches!(ws.get(i).copied(), Some("говорю" | "скажу")) {
            Some(&ws[i + 1..])
        } else {
            return event(&ws[1..]);
        }
    } else if ws.len() > 3 && matches!(ws[0], "создай" | "добавь" | "сделай") && matches!(ws[1], "команду" | "сценарий") {
        Some(&ws[2..])
    } else {
        None
    };
    let body = body?;
    let verb = body.iter().position(|w| VERBS.contains(w))?;
    if verb == 0 {
        return None;
    }
    let mut name: Vec<&str> = body[..verb].to_vec();
    while name.last().is_some_and(|w| LINKS.contains(w)) {
        name.pop();
    }
    let steps = split_steps(&body[verb..]);
    (!name.is_empty() && !steps.is_empty()).then(|| Request::Define { name: name.join(" "), steps })
}

/// «подключаю наушники, включи музыку»: условие до первого глагола команды.
fn event(ws: &[&str]) -> Option<Request> {
    let verb = ws.iter().position(|w| VERBS.contains(w))?;
    let cond = ws[..verb].join(" ");
    let off = ["отключ", "сним", "выним", "вытащ", "отсоедин", "теря", "пропад", "убира"].iter().any(|m| cond.contains(m));
    let trigger = if cond.contains("наушник") || cond.contains("гарнитур") {
        if off { "HEADPHONES_OFF" } else { "HEADPHONES_ON" }
    } else if cond.contains("заряд") {
        if off { "CHARGER_OFF" } else { "CHARGER_ON" }
    } else if cond.contains("вайфа") || cond.contains("wifi") || cond.contains("вай фа") {
        if off { "WIFI_OFF" } else { "WIFI_ON" }
    } else if cond.contains("разблокир") {
        "UNLOCK"
    } else if let Some(i) = ws[..verb].iter().position(|w| matches!(*w, "открываю" | "запускаю" | "открою" | "запущу" | "захожу" | "зайду")) {
        let mut app: Vec<&str> = ws[i + 1..verb].iter().copied().filter(|w| !matches!(*w, "в" | "во" | "приложение")).collect();
        while app.last().is_some_and(|w| LINKS.contains(w)) {
            app.pop();
        }
        if app.is_empty() {
            return None;
        }
        let steps = split_steps(&ws[verb..]);
        return (!steps.is_empty()).then(|| Request::DefineEvent { trigger: "APP_OPEN", arg: app.join(" "), steps });
    } else {
        return None;
    };
    let steps = split_steps(&ws[verb..]);
    (!steps.is_empty()).then_some(Request::DefineEvent { trigger, arg: String::new(), steps })
}

/// «включи блютуз и музыку, потом выключи фонарик»: глагол переходит на следующую часть.
fn split_steps(ws: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut verb = ws.first().copied().unwrap_or("");
    for &w in ws {
        if matches!(w, "и" | "потом" | "затем" | "а") {
            if !cur.is_empty() {
                out.push(cur.join(" "));
            }
            cur.clear();
        } else if cur.is_empty() && !VERBS.contains(&w) {
            cur.push(verb);
            cur.push(w);
        } else {
            if cur.is_empty() {
                verb = w;
            }
            cur.push(w);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn define_by_voice() {
        assert_eq!(
            parse_request("Джарвис, когда я говорю поехали, включи музыку и выключи фонарик"),
            Some(Request::Define { name: "поехали".into(), steps: vec!["включи музыку".into(), "выключи фонарик".into()] })
        );
        assert_eq!(
            parse_request("когда я говорю я дома то включи фонарик и музыку"),
            Some(Request::Define { name: "я дома".into(), steps: vec!["включи фонарик".into(), "включи музыку".into()] })
        );
        assert_eq!(
            parse_request("когда подключаю наушники включи музыку"),
            Some(Request::DefineEvent { trigger: "HEADPHONES_ON", arg: String::new(), steps: vec!["включи музыку".into()] })
        );
        assert_eq!(parse_request("когда снимаю с зарядки скажи который час").map(|r| matches!(r, Request::DefineEvent { trigger: "CHARGER_OFF", .. })), Some(true));
        assert_eq!(
            parse_request("когда открываю ютуб выключи звук"),
            Some(Request::DefineEvent { trigger: "APP_OPEN", arg: "ютуб".into(), steps: vec!["выключи звук".into()] })
        );
        assert_eq!(parse_request("удали команду поехали"), Some(Request::Delete("поехали".into())));
        assert_eq!(parse_request("какие у меня команды"), Some(Request::List));
        assert_eq!(parse_request("называй телеграм телегой"), Some(Request::Alias { alias: "телегой".into(), app: "телеграм".into() }));
        assert_eq!(parse_request("добавь синоним телега для телеграма"), Some(Request::Alias { alias: "телега".into(), app: "телеграма".into() }));
        assert_eq!(parse_request("удали синоним телега"), Some(Request::AliasDelete("телега".into())));
        assert_eq!(parse_request("включи музыку"), None);
        assert_eq!(parse_request("когда будет дождь"), None);
    }

    #[test]
    fn find_and_store() {
        let dir = std::env::temp_dir().join(format!("jr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut r = Routines::load(dir.to_str().unwrap());
        assert!(r.find("Джарвис, доброе утро").is_some_and(|x| x.builtin && x.report == Some(1) && x.mode.as_deref() == Some("normal")));
        assert_eq!(r.find("включи режим сна").and_then(|x| x.mode), Some("sleep".into()));
        assert_eq!(r.find("переключи на режим работы").and_then(|x| x.mode), Some("work".into()));
        assert_eq!(r.find("я за рулём").and_then(|x| x.mode), Some("drive".into()));
        assert_eq!(r.mode("normal").map(|x| x.name), Some("обычный режим".into()));
        r.put_mode("sleep", vec!["яркость на 2 процента".into()], "Спокойной ночи.", "{}").unwrap();
        assert_eq!(r.find("иду спать").map(|x| x.steps), Some(vec!["яркость на 2 процента".to_owned()]));
        assert!(r.reset_mode("sleep"));
        assert_eq!(r.find("иду спать").map(|x| x.steps.len()), Some(3));
        assert!(r.find("иду спать через час").is_none());
        assert!(r.find("кино").is_none());
        assert_eq!(r.find("включи кино").and_then(|x| x.mode), Some("movie".into()));
        assert!(r.put("", "режим сна", vec!["включи музыку".into()]).is_err());
        r.put("", "Поехали!", vec!["включи музыку".into()]).unwrap();
        assert_eq!(r.find("поехали, сэр").map(|x| x.steps), Some(vec!["включи музыку".to_owned()]));
        r.put_event("HEADPHONES_ON", "", vec!["включи музыку".into()]).unwrap();
        r.put_event("APP_OPEN", "Телеграм", vec!["выключи звук".into()]).unwrap();
        let again = Routines::load(dir.to_str().unwrap());
        assert_eq!(again.names(), vec!["поехали".to_owned()]);
        assert!(again.for_trigger("HEADPHONES_ON", "").is_some());
        assert!(again.for_trigger("APP_OPEN", "Telegram").is_none());
        assert!(again.for_trigger("APP_OPEN", "телеграм").is_some());
        assert_eq!(again.watched_apps(), vec!["телеграм".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_steps_are_commands() {
        let mut b = jarvis_brain::Brain::builtin();
        for x in BUILTINS {
            for s in x.steps {
                let d = b.understand(s, jarvis_brain::Voice::Owner);
                assert!(matches!(d.as_slice(), [jarvis_brain::Decision::Execute { .. }]), "«{s}» → {d:?}");
            }
        }
        for s in TEMPLATES {
            let d = b.understand(s, jarvis_brain::Voice::Owner);
            assert!(matches!(d.as_slice(), [jarvis_brain::Decision::Execute { .. }]), "шаблон «{s}» → {d:?}");
        }
    }
}
