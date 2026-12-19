//! Понимание фразы: каталог → кандидаты (слой 1: ключевые основы, слой 2: сходство с примерами)
//! → параметры → одна общая политика решения (выполнить / подтвердить / спросить / уточнить /
//! разговор). Плюс контекст: ожидание параметра или подтверждения, продолжения («а завтра?»,
//! «ещё»), отмена, составные команды («… и …»).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::catalog::{Catalog, Command, Risk, SlotKind, SlotSpec};
use crate::slots::{self, Found, SlotValue};
use crate::text::{stem, word_has_stem, words};

/// Чей голос сказал фразу (этап 2: проверка владельца).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Owner,
    /// Похоже на владельца, но не уверены — только безопасные (read) команды.
    Unsure,
    Stranger,
    /// Образца голоса нет — как владелец.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    /// Выполнить. `reply` — ответ; {параметры} результата (время, погода) подставит исполнитель.
    Execute { command: String, slots: BTreeMap<String, SlotValue>, reply: String },
    /// Спросить подтверждение (звонок, отправка).
    Confirm { command: String, slots: BTreeMap<String, SlotValue>, question: String },
    /// Не хватает параметра — спросить его.
    Ask { command: String, slot: String, question: String },
    /// Не уверены, какая команда — переспросить.
    Clarify { question: String, options: Vec<String> },
    /// Не команда — разговор (облачная модель).
    Chat,
    /// Нельзя выполнить для этого голоса.
    Denied { reason: String },
    /// Отменено.
    Cancelled { reply: String },
}

#[derive(Debug, Clone)]
struct Candidate {
    idx: usize,
    score: f32,
    /// Совпали ключевые основы (слой 1), а не только похожесть на примеры.
    keyword: bool,
    /// Где во фразе первое ключевое слово (главный глагол обычно раньше: «напомни … позвонить»).
    first: usize,
}

#[derive(Debug, Clone)]
enum Pending {
    Slot { idx: usize, slots: BTreeMap<String, SlotValue>, slot: String },
    Confirm { idx: usize, slots: BTreeMap<String, SlotValue> },
}

pub struct Brain {
    pub catalog: Catalog,
    examples: Vec<Vec<Vec<String>>>,
    pending: Option<Pending>,
    last: Option<(usize, BTreeMap<String, SlotValue>)>,
    /// Когда был прошлый запрос (перенос параметров — только в пределах пары минут).
    last_at: Option<std::time::Instant>,
    /// Слова текущей фразы (для «сейчас» — не переносить день).
    now_words: Vec<String>,
    turn: usize,
}

const STOP: &[&str] = &[
    "пожалуйста", "джарвис", "мне", "меня", "на", "в", "во", "и", "а", "с", "по", "до", "ну", "давай", "можешь", "сэр", "это",
    "еще", "ка", "мой", "мою", "моя", "мое", "мои", "у", "к", "за", "через", "для", "бы", "же", "то", "там", "тут", "сейчас",
];

fn content_stems(ws: &[String]) -> Vec<String> {
    ws.iter()
        .filter(|w| !STOP.contains(&w.as_str()) && !w.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .filter(|w| crate::numbers::parse_at(std::slice::from_ref(w), 0).is_none())
        .map(|w| stem(w))
        .filter(|s| !s.is_empty())
        .collect()
}

fn stems_match(a: &str, b: &str) -> bool {
    a == b || (a.chars().count() >= 4 && b.chars().count() >= 4 && (a.starts_with(b) || b.starts_with(a) || word_has_stem(a, b) || word_has_stem(b, a)))
}

/// Слово/фраза из каталога есть во фразе (фраза — слова подряд, каждое по основе).
fn has_entry(ws: &[String], entry: &str) -> bool {
    let parts: Vec<&str> = entry.split(' ').collect();
    if parts.len() == 1 {
        return ws.iter().any(|w| word_has_stem(w, entry));
    }
    ws.windows(parts.len()).any(|win| win.iter().zip(&parts).all(|(w, p)| word_has_stem(w, p)))
}

fn plural(n: u32, one: &str, few: &str, many: &str) -> String {
    let w = if n % 10 == 1 && n % 100 != 11 {
        one
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        few
    } else {
        many
    };
    format!("{n} {w}")
}

pub fn fmt_duration(secs: u32) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(plural(h, "час", "часа", "часов"));
    }
    if m > 0 {
        parts.push(plural(m, "минуту", "минуты", "минут"));
    }
    if s > 0 {
        parts.push(plural(s, "секунду", "секунды", "секунд"));
    }
    parts.join(" ")
}

fn fmt_value(v: &SlotValue) -> String {
    match v {
        SlotValue::Number(n) | SlotValue::Percent(n) => {
            if n.fract() == 0.0 { format!("{}", *n as i64) } else { format!("{n}") }
        }
        SlotValue::Duration(d) => fmt_duration(*d),
        SlotValue::Time { hour, minute } => format!("{hour}:{minute:02}"),
        SlotValue::Day(d) => match d {
            slots::DaySpec::Today => "сегодня".into(),
            slots::DaySpec::Tomorrow => "завтра".into(),
            slots::DaySpec::DayAfterTomorrow => "послезавтра".into(),
            slots::DaySpec::Weekday(n) => ["", "в понедельник", "во вторник", "в среду", "в четверг", "в пятницу", "в субботу", "в воскресенье"][*n as usize].into(),
            slots::DaySpec::InDays(n) => format!("через {}", plural(*n as u32, "день", "дня", "дней")),
        },
        SlotValue::Text(t) => t.clone(),
        SlotValue::Name { raw, .. } => raw.clone(),
        SlotValue::Repeat(r) => fmt_repeat(*r),
    }
}

fn fmt_repeat(r: slots::RepeatSpec) -> String {
    const NAMES: [&str; 7] = ["понедельникам", "вторникам", "средам", "четвергам", "пятницам", "субботам", "воскресеньям"];
    if r.daily || r.days == 0b111_1111 {
        "каждый день".into()
    } else if r.days == 0b001_1111 {
        "по будням".into()
    } else if r.days == 0b110_0000 {
        "по выходным".into()
    } else {
        let days: Vec<&str> = (0..7).filter(|b| r.days & (1 << b) != 0).map(|b| NAMES[b]).collect();
        format!("по {}", days.join(", "))
    }
}

impl Brain {
    pub fn new(catalog: Catalog) -> Self {
        let examples = catalog.commands.iter().map(|c| c.examples.iter().map(|e| content_stems(&words(e))).collect()).collect();
        Self { catalog, examples, pending: None, last: None, turn: 0, last_at: None, now_words: Vec::new() }
    }

    pub fn builtin() -> Self {
        Self::new(Catalog::builtin())
    }

    /// Фраза владельца → решения (обычно одно; для «… и …» — по одному на часть).
    /// Ждём ответа на вопрос Джарвиса (параметр или подтверждение).
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// Забыть незаданный вопрос (сценарий не оставляет Джарвиса в ожидании ответа).
    pub fn reset_pending(&mut self) {
        self.pending = None;
    }

    pub fn understand(&mut self, text: &str, voice: Voice) -> Vec<Decision> {
        self.turn += 1;
        let ws = words(text);
        self.now_words = ws.clone();
        if ws.is_empty() {
            return vec![Decision::Clarify { question: "Не расслышал, сэр.".into(), options: vec![] }];
        }
        if voice == Voice::Stranger {
            return vec![Decision::Denied { reason: "Я не узнаю ваш голос, сэр.".into() }];
        }
        if let Some(d) = self.continue_pending(&ws, voice) {
            return vec![d];
        }
        // «Через десять минут выключи фонарик» — действие позже: платформа запомнит фразу и выполнит её в срок.
        if let Some(d) = self.delayed(&ws) {
            return vec![d];
        }
        // Счёт без интернета: вся фраза — выражение. Платформе выполнять нечего, ответ уже готов.
        if let Some(reply) = crate::calc::answer(text) {
            return vec![Decision::Execute { command: "calc".into(), slots: BTreeMap::new(), reply }];
        }
        // Составная команда: обе части — уверенные команды.
        for sep in [&["а", "потом"][..], &["и", "потом"], &["затем"], &["и"]] {
            if let Some(pos) = ws.windows(sep.len()).position(|w| w.iter().zip(sep.iter()).all(|(a, b)| a == b)) {
                let (a, b) = (&ws[..pos], &ws[pos + sep.len()..]);
                if !a.is_empty() && !b.is_empty() && self.confident(a) && self.confident(b) {
                    let mut out = self.decide(a, voice);
                    out.extend(self.decide(b, voice));
                    return out;
                }
            }
        }
        self.decide(&ws, voice)
    }

    /// Команда, которую распознало облако (слой 4): та же политика — спросить недостающее,
    /// подтвердить звонок/отправку, отказать чужому голосу.
    pub fn from_cloud(&mut self, id: &str, slots: BTreeMap<String, SlotValue>, voice: Voice) -> Decision {
        match self.catalog.commands.iter().position(|c| c.id == id) {
            Some(idx) => self.finish(idx, slots, voice),
            None => Decision::Chat,
        }
    }

    fn confident(&self, ws: &[String]) -> bool {
        self.candidates(ws).first().is_some_and(|c| c.keyword)
    }

    fn candidates(&self, ws: &[String]) -> Vec<Candidate> {
        let utt = content_stems(ws);
        let mut out = Vec::new();
        for (idx, cmd) in self.catalog.commands.iter().enumerate() {
            if cmd.none.iter().any(|n| has_entry(ws, n)) {
                continue;
            }
            let keyword = !cmd.all.is_empty() && cmd.all.iter().all(|g| g.iter().any(|e| has_entry(ws, e)));
            // Слой 2: лучшее сходство (Дайс) по основам с примерами.
            let sim = self.examples[idx]
                .iter()
                .map(|ex| {
                    if ex.is_empty() || utt.is_empty() {
                        return 0.0;
                    }
                    let hit = ex.iter().filter(|e| utt.iter().any(|u| stems_match(u, e))).count();
                    2.0 * hit as f32 / (ex.len() + utt.len()) as f32
                })
                .fold(0.0f32, f32::max);
            let score = if keyword { 0.9 + 0.08 * sim } else { 0.85 * sim };
            let first = if keyword {
                cmd.all.iter().flatten().filter_map(|e| ws.iter().position(|w| word_has_stem(w, e.split(' ').next().unwrap_or(e)))).min().unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            if score > 0.3 {
                out.push(Candidate { idx, score, keyword, first });
            }
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        out
    }

    fn decide(&mut self, ws: &[String], voice: Voice) -> Vec<Decision> {
        if let Some(d) = self.follow_up(ws, voice) {
            return vec![d];
        }
        let cands = self.candidates(ws);
        let Some(mut best) = cands.first().cloned() else { return vec![Decision::Chat] };
        // Две команды по ключевым словам: главная — та, чьё слово раньше во фразе.
        if let Some(s) = cands.get(1) {
            if best.keyword && s.keyword && best.score - s.score < 0.05 && s.first < best.first {
                best = s.clone();
            }
        }
        if best.score < 0.5 {
            return vec![Decision::Chat];
        }
        let cmd = &self.catalog.commands[best.idx];
        let second = cands.iter().find(|c| c.idx != best.idx);
        let close = second.is_some_and(|s| (best.score - s.score).abs() < 0.05 && s.keyword == best.keyword && s.first == best.first);
        // Записи и отправки — только по явной формулировке (болтовня не станет напоминанием).
        let explicit_needed = matches!(cmd.risk, Risk::Write | Risk::Send) && !best.keyword;
        if best.score < 0.75 || close || explicit_needed {
            let mut options = vec![label(cmd)];
            if let Some(s) = second {
                options.push(label(&self.catalog.commands[s.idx]));
            }
            let question = if options.len() > 1 {
                format!("Вы имели в виду «{}» или «{}», сэр?", options[0], options[1])
            } else {
                format!("Вы имели в виду «{}», сэр?", options[0])
            };
            return vec![Decision::Clarify { question, options }];
        }
        let slots = extract(cmd, ws);
        vec![self.finish(best.idx, slots, voice)]
    }

    /// Команда выбрана, параметры собраны: спросить недостающее / подтвердить / выполнить.
    fn finish(&mut self, idx: usize, mut slots: BTreeMap<String, SlotValue>, voice: Voice) -> Decision {
        let cmd = self.catalog.commands[idx].clone();
        // Продолжение того же запроса: день/город из прошлого раза, если сейчас не названы.
        let fresh = self.last_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(120));
        // «А сейчас какая там погода?» — день не переносим (сейчас), город — да («там»).
        let now_said = self.now_words.iter().any(|w| matches!(w.as_str(), "сейчас" | "щас" | "теперь"));
        // Переносим только в уточнение («так зонт нужен?»). Новый полный вопрос — с главным словом
        // команды («какая погода») или со своим параметром («погода в москве») — начинается с чистого листа.
        let main_said = cmd.all.first().and_then(|g| g.first()).is_some_and(|stem| self.now_words.iter().any(|w| w.starts_with(stem.as_str())));
        let own_said = cmd.carry.iter().any(|k| slots.contains_key(k));
        if let Some((li, ls)) = self.last.as_ref().filter(|_| fresh && !main_said && !own_said) {
            if *li == idx {
                for k in &cmd.carry {
                    if now_said && k == "day" {
                        continue;
                    }
                    if !slots.contains_key(k) {
                        if let Some(v) = ls.get(k) {
                            slots.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }
        if voice == Voice::Unsure && cmd.risk != Risk::Read {
            return Decision::Denied { reason: "Не уверен, что это вы, сэр. Повторите, пожалуйста.".into() };
        }
        if !cmd.need_one_of.is_empty() && !cmd.need_one_of.iter().any(|n| slots.contains_key(n)) && missing_slot(&cmd, &slots).is_none() {
            let question = cmd.ask_one_of.clone().unwrap_or_else(|| "Уточните, пожалуйста, сэр.".into());
            self.pending = Some(Pending::Slot { idx, slots, slot: "@one_of".into() });
            return Decision::Ask { command: cmd.id.clone(), slot: cmd.need_one_of.join("|"), question };
        }
        if let Some(missing) = missing_slot(&cmd, &slots) {
            let question = missing.ask.clone().unwrap_or_else(|| "Уточните, пожалуйста, сэр.".into());
            self.pending = Some(Pending::Slot { idx, slots, slot: missing.name.clone() });
            return Decision::Ask { command: cmd.id.clone(), slot: missing.name.clone(), question };
        }
        if cmd.risk == Risk::Send {
            let question = strip_unfilled(&render(cmd.confirm.as_deref().unwrap_or("Выполнить, сэр?"), &slots));
            self.pending = Some(Pending::Confirm { idx, slots: slots.clone() });
            return Decision::Confirm { command: cmd.id.clone(), slots, question };
        }
        self.execute(idx, slots)
    }

    fn execute(&mut self, idx: usize, slots: BTreeMap<String, SlotValue>) -> Decision {
        let cmd = &self.catalog.commands[idx];
        let tpl = if cmd.replies.is_empty() { "Готово, сэр." } else { &cmd.replies[self.turn % cmd.replies.len()] };
        let mut s2 = slots.clone();
        if !s2.contains_key("when") {
            if let Some(w) = when_text(&slots) {
                s2.insert("when".into(), SlotValue::Text(w));
            }
        }
        let reply = render(tpl, &s2);
        self.last = Some((idx, slots.clone()));
        self.last_at = Some(std::time::Instant::now());
        Decision::Execute { command: cmd.id.clone(), slots, reply }
    }

    /// Ответ на вопрос Джарвиса (недостающий параметр или подтверждение), либо отмена.
    fn continue_pending(&mut self, ws: &[String], voice: Voice) -> Option<Decision> {
        let p = self.pending.take()?;
        let joined = ws.join(" ");
        let cancel = ["отмена", "отмени", "не надо", "стоп", "забудь", "нет", "не нужно"].iter().any(|c| joined == *c || joined.starts_with(&format!("{c} ")));
        if cancel {
            return Some(Decision::Cancelled { reply: "Отменил, сэр.".into() });
        }
        match p {
            Pending::Confirm { idx, slots } => {
                let yes = ["да", "давай", "подтверждаю", "отправляй", "отправь", "звони", "конечно", "ага", "верно", "выполняй"];
                if ws.iter().any(|w| yes.contains(&w.as_str())) {
                    return Some(self.execute(idx, slots));
                }
                // Не ответ на вопрос — новая фраза.
                None
            }
            Pending::Slot { idx, mut slots, slot } => {
                // Вместо ответа сказали другую команду («напомни через две минуты» на вопрос о громкости) —
                // это новая фраза, а не «две» как ответ.
                if self.candidates(ws).first().is_some_and(|c| c.keyword && c.idx != idx) {
                    return None;
                }
                let cmd = self.catalog.commands[idx].clone();
                if slot == "@one_of" {
                    // Ответ «через час», «завтра в 9» — любой из нужных параметров.
                    let mut got = false;
                    for spec in cmd.slots.iter().filter(|s| cmd.need_one_of.contains(&s.name)) {
                        if let Some(v) = extract_one(spec, ws, &[], false) {
                            slots.insert(spec.name.clone(), v.value);
                            got = true;
                        }
                    }
                    return got.then(|| self.finish(idx, slots, voice));
                }
                let spec = cmd.slots.iter().find(|s| s.name == slot)?;
                let v = extract_one(spec, ws, &[], true)?;
                slots.insert(slot, v.value);
                // Новая команда вместо ответа — не перехватываем.
                Some(self.finish(idx, slots, voice))
            }
        }
    }

    /// «через 10 минут выключи фонарик», «спустя час включи не беспокоить»: длительность в начале,
    /// дальше уверенная команда-действие. Время у команды своё (таймер, напоминание, будильник) — не трогаем.
    fn delayed(&self, ws: &[String]) -> Option<Decision> {
        if !matches!(ws.first()?.as_str(), "через" | "спустя") {
            return None;
        }
        let f = slots::duration(ws)?;
        if f.start > 1 || f.len == 0 {
            return None;
        }
        let SlotValue::Duration(secs) = f.value else { return None };
        let rest: Vec<String> = ws[f.start + f.len..].to_vec();
        let best = self.candidates(&rest).into_iter().next()?;
        let cmd = &self.catalog.commands[best.idx];
        const OWN_TIME: &[&str] = &["timer.set", "alarm.set", "reminder.create", "calendar.add", "weather.get", "day.plan", "brief.today"];
        if !best.keyword || cmd.risk != Risk::Act || OWN_TIME.contains(&cmd.id.as_str()) || secs == 0 {
            return None;
        }
        let mut slots = BTreeMap::new();
        slots.insert("duration".to_string(), SlotValue::Duration(secs));
        slots.insert("text".to_string(), SlotValue::Text(rest.join(" ")));
        Some(Decision::Execute { command: "delay.run".into(), slots, reply: format!("Сделаю через {}, сэр.", fmt_duration(secs)) })
    }

    /// «а завтра?», «а в москве?» — те же команда и параметры с новым; «ещё» — повторить.
    fn follow_up(&mut self, ws: &[String], voice: Voice) -> Option<Decision> {
        let (idx, mut slots) = self.last.clone()?;
        let cmd = self.catalog.commands[idx].clone();
        let first = ws[0].as_str();
        if matches!(first, "еще" | "снова" | "повтори") && ws.len() <= 3 && cmd.risk == Risk::Act {
            return Some(self.finish(idx, slots, voice));
        }
        if first != "а" || self.candidates(ws).first().is_some_and(|c| c.keyword) {
            return None;
        }
        let mut changed = false;
        for spec in &cmd.slots {
            if let Some(v) = extract_one(spec, ws, &[], false) {
                slots.insert(spec.name.clone(), v.value);
                changed = true;
            }
        }
        changed.then(|| self.finish(idx, slots, voice))
    }
}

fn label(cmd: &Command) -> String {
    cmd.examples.first().cloned().unwrap_or_else(|| cmd.id.clone())
}

fn missing_slot<'a>(cmd: &'a Command, slots: &BTreeMap<String, SlotValue>) -> Option<&'a SlotSpec> {
    // Напоминанию нужен текст и хоть какое-то «когда».
    cmd.slots.iter().find(|s| s.required && !slots.contains_key(&s.name))
}

fn when_text(slots: &BTreeMap<String, SlotValue>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(d) = slots.get("in") {
        parts.push(format!("через {}", fmt_value(d)));
    }
    if let Some(d) = slots.get("day") {
        parts.push(fmt_value(d));
    }
    if let Some(r) = slots.get("repeat") {
        parts.push(fmt_value(r));
    }
    if let Some(t) = slots.get("time") {
        parts.push(format!("в {}", fmt_value(t)));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn render(tpl: &str, slots: &BTreeMap<String, SlotValue>) -> String {
    let mut out = tpl.to_owned();
    for (k, v) in slots {
        out = out.replace(&format!("{{{k}}}"), &fmt_value(v));
    }
    out
}

/// В вопросе подтверждения не должно звучать «{sender}»: необязательный параметр не назван — убрать.
fn strip_unfilled(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        out.push_str(rest[..i].trim_end_matches(' '));
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

/// Название мессенджера («в телеграм»): не имя контакта и не текст сообщения.
fn is_messenger(w: &str) -> bool {
    ["телеграм", "телег", "тг", "ватсап", "вотсап", "вацап", "вайбер", "вконтакт"].iter().any(|m| w.starts_with(m))
}

/// Все параметры команды из фразы.
pub fn extract(cmd: &Command, ws: &[String]) -> BTreeMap<String, SlotValue> {
    let mut out = BTreeMap::new();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    // Сначала «структурные» (время, длительность, день, проценты) — их места потом вырезаются из текста.
    let mut order: Vec<&SlotSpec> = cmd.slots.iter().collect();
    order.sort_by_key(|s| matches!(s.kind, SlotKind::Text | SlotKind::Contact | SlotKind::Message | SlotKind::City) as u8);
    for spec in order {
        if let Some(f) = extract_one(spec, ws, &spans, false) {
            // Предлог перед длительностью («через», «на», «за») — тоже не текст.
            let mut start = f.start;
            if start > 0 && matches!(ws[start - 1].as_str(), "через" | "на" | "за" | "в" | "во") && !matches!(spec.kind, SlotKind::Text | SlotKind::Message | SlotKind::Contact) {
                start -= 1;
            }
            spans.push((start, f.start + f.len - start));
            out.insert(spec.name.clone(), f.value);
        }
    }
    // Что открыть: слова после «открой/зайди», без предлога («зайди в настройки») и до союза
    // («открой телеграм и найди избранное»). Общий разбор текста пропускал «телеграм» как место.
    if cmd.id == "app.open" {
        let marker = |w: &String| cmd.slots.iter().find(|s| s.name == "app").is_some_and(|s| s.after.iter().any(|m| word_has_stem(w, m)));
        if let Some(pos) = ws.iter().position(marker) {
            let rest: Vec<&str> = ws[pos + 1..]
                .iter()
                .map(String::as_str)
                .skip_while(|w| matches!(*w, "в" | "во" | "на" | "мне" | "пожалуйста" | "приложение"))
                .take_while(|w| !matches!(*w, "и" | "а" | "затем" | "потом" | "пожалуйста"))
                .collect();
            // «открой эту…» общий разбор отклонил (переспросим) — не подменяем; предлог — особый случай.
            let after_prep = ws.get(pos + 1).is_some_and(|w| matches!(w.as_str(), "в" | "во" | "на"));
            if !rest.is_empty() && (out.contains_key("app") || after_prep) {
                out.insert("app".into(), SlotValue::Text(rest.join(" ")));
            }
        }
    }
    out
}

/// Один параметр. `answer` — фраза целиком является ответом на вопрос («пять минут», «маме»).
fn extract_one(spec: &SlotSpec, ws: &[String], skip: &[(usize, usize)], answer: bool) -> Option<Found> {
    let free = |f: &Found| !skip.iter().any(|&(s, l)| f.start < s + l && s < f.start + f.len);
    match spec.kind {
        SlotKind::Duration => slots::duration(ws).filter(free),
        SlotKind::Time => slots::time_of_day(ws).filter(free).or_else(|| {
            // Ответ «семь тридцать» без предлога.
            if answer {
                let mut w2 = vec!["в".to_owned()];
                w2.extend_from_slice(ws);
                slots::time_of_day(&w2).map(|f| Found { start: 0, len: ws.len(), value: f.value })
            } else {
                None
            }
        }),
        SlotKind::Day => slots::day(ws).filter(free),
        SlotKind::Repeat => slots::repeat(ws).filter(free),
        SlotKind::Percent => slots::percent(ws).filter(free).or_else(|| {
            // «громкость на 40» без «процентов».
            crate::numbers::find(ws).filter(|(_, v, _)| (0.0..=100.0).contains(v)).map(|(i, v, n)| Found { start: i, len: n, value: SlotValue::Percent(v) })
        }),
        SlotKind::Number => crate::numbers::find(ws).map(|(i, v, n)| Found { start: i, len: n, value: SlotValue::Number(v) }),
        SlotKind::Text => {
            if answer {
                let t = ws.join(" ");
                return (!t.is_empty()).then(|| Found { start: 0, len: ws.len(), value: SlotValue::Text(t) });
            }
            slots::text_after(ws, &spec.after, skip)
        }
        SlotKind::Contact => {
            let from = if answer {
                0
            } else {
                // «=у» — точное слово (иначе «у» совпало бы с любым словом на «у»).
                ws.iter().position(|w| spec.after.iter().any(|m| m.strip_prefix('=').map_or_else(|| word_has_stem(w, m), |x| w == x)))? + 1
            };
            let filler = ["пожалуйста", "мне", "сообщение", "смс", "эсэмэс", "на", "джарвис", "в", "во", "через", "у", "для", "номер", "телефон", "телефона", "контакт", "контакта", "мобильный"];
            let i = (from..ws.len()).find(|&i| !filler.contains(&ws[i].as_str()) && !is_messenger(&ws[i]))?;
            let raw = ws[i].clone();
            Some(Found { start: i, len: 1, value: SlotValue::Name { stem: stem(&raw), raw } })
        }
        SlotKind::Message => {
            // Имя контакта уже найдено — текст после него, без «в телеграм» и «что/чтобы».
            if !answer {
                let marker = ws.iter().position(|w| matches!(w.as_str(), "напиши" | "напишите" | "отправь" | "смс" | "сообщение" | "эсэмэс" | "передай" | "черкни" | "скажи"));
                if let (Some(m), Some(&(cs, cl))) = (marker, skip.iter().filter(|&&(s, _)| marker.is_some_and(|m| s > m)).min_by_key(|&&(s, _)| s)) {
                    if ws[m + 1..cs].iter().all(|w| matches!(w.as_str(), "в" | "во" | "через" | "пожалуйста" | "мне" | "сообщение" | "смс" | "на") || is_messenger(w)) {
                        let mut i = cs + cl;
                        loop {
                            match ws.get(i).map(String::as_str) {
                                Some("в" | "во" | "через") if ws.get(i + 1).is_some_and(|w| is_messenger(w)) => i += 2,
                                Some(w) if is_messenger(w) => i += 1,
                                Some("что" | "чтобы" | "текст") => i += 1,
                                _ => break,
                            }
                        }
                        return (i < ws.len()).then(|| Found { start: i, len: ws.len() - i, value: SlotValue::Text(ws[i..].join(" ")) });
                    }
                }
            }
            // Всё после имени контакта (и после «что/чтобы»).
            let marker = ws.iter().position(|w| matches!(w.as_str(), "напиши" | "напишите" | "отправь" | "смс" | "сообщение" | "эсэмэс"));
            let base = if answer { 0 } else { marker? + 1 };
            let filler = ["пожалуйста", "мне", "сообщение", "смс", "на"];
            let mut i = base;
            while i < ws.len() && filler.contains(&ws[i].as_str()) {
                i += 1;
            }
            if !answer {
                i += 1; // имя контакта
            }
            while i < ws.len() && matches!(ws[i].as_str(), "что" | "чтобы" | "текст") {
                i += 1;
            }
            (i < ws.len()).then(|| Found { start: i, len: ws.len() - i, value: SlotValue::Text(ws[i..].join(" ")) })
        }
        SlotKind::Sender => slots::sender(ws, if answer { &[] } else { &spec.after }, skip),
        SlotKind::City => {
            let i = (0..ws.len().saturating_sub(1)).find(|&i| {
                matches!(ws[i].as_str(), "в" | "во")
                    && crate::numbers::parse_at(ws, i + 1).is_none()
                    && slots::day(&ws[i..i + 2]).is_none()
                    && !matches!(ws[i + 1].as_str(), "городе" | "полдень" | "полночь" | "течение")
            })? + 1;
            let raw = ws[i].clone();
            Some(Found { start: i, len: 1, value: SlotValue::Name { stem: stem(&raw), raw } })
        }
    }
}
