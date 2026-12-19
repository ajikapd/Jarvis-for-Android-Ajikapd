//! Цикл команды в ядре: текст фразы → решение (jarvis-brain) → действие для платформы →
//! результат → ответ Джарвиса.
//!
//! События для платформы (JSON через [`crate::Listener::on_event`]):
//! - `{"t":"decision", ...}` — что решил разборщик (для экрана и журнала);
//! - `{"t":"action","id":N,"command":"timer.set","slots":{…}}` — выполнить на телефоне; ответ —
//!   [`crate::Core::action_result`] с тем же `id`;
//! - `{"t":"say","text":"…","listen":bool}` — сказать; `listen` — сразу слушать ответ (вопрос,
//!   подтверждение) без слова «Джарвис»;
//! - `{"t":"chat","text":"…"}` — не команда: разговор (облачная модель, этап 5).

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use jarvis_brain::cloud::{Cloud, CloudOutcome, Transport};
use jarvis_brain::{Brain, Decision, Voice};

use crate::routines::{self, Request, Routine, Routines};
use crate::{json_str, AssistantState, Core};

pub(crate) struct Commands {
    brain: Mutex<Brain>,
    next_id: AtomicU64,
    /// Ждём результата от платформы: id → шаблон ответа.
    waiting: Mutex<HashMap<u64, Waiting>>,
    /// Облако (слой 4) — появляется, когда платформа дала HTTP.
    cloud: OnceLock<Arc<Cloud>>,
    /// Ключи, пришедшие до подключения HTTP.
    early_keys: Mutex<Vec<(String, String)>>,
    /// Смещение местного времени от UTC, минут (от платформы).
    utc_offset_min: AtomicI32,
    /// Владелец: как обращаться, пол, факты, «отзываться только на владельца».
    pub(crate) owner: Mutex<Owner>,
    /// Сценарии: встроенные, свои, по событиям.
    routines: Mutex<Routines>,
    /// «Где думать» и «свободный разговор» из настроек ИИ.
    ai: Mutex<Ai>,
    /// Профиль и персона, пришедшие до подключения облака.
    style: Mutex<(jarvis_brain::cloud::Profile, String)>,
    personality: Mutex<AssistantPersonality>,
    custom: Mutex<(String, String)>,
    /// Идущие сценарии: id → сколько шагов ждём и что сказать в конце.
    groups: Mutex<HashMap<u64, Group>>,
}

/// Где понимать фразы.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Router {
    /// Команды — на телефоне; разговор и непонятное — облако; неясное — переспросить.
    Hybrid,
    /// Только телефон: облако не используется вовсе.
    Local,
    /// Неясные фразы тоже разбирает облако (а не переспрашивает Джарвис).
    Cloud,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Ai {
    pub router: Router,
    /// Свободный разговор (ответы облака не на команды).
    pub chat: bool,
}

/// Сценарий выполняется: шаги-действия идут молча, в конце — одна фраза.
struct Group {
    generation: u64,
    left: usize,
    /// None — запуск по событию: при успехе молчим.
    closing: Option<String>,
    /// Ответы шагов, которые надо произнести (погода в «я ухожу»).
    said: Vec<String>,
    fails: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Owner {
    pub name: String,
    pub female: bool,
    pub facts: Vec<String>,
    pub voice_lock: bool,
}

impl Owner {
    /// Обращение: имя, а если не задано — «сэр» / «мисс».
    pub fn address(&self) -> String {
        let n = self.name.trim();
        if !n.is_empty() {
            n.to_owned()
        } else if self.female {
            "мисс".into()
        } else {
            "сэр".into()
        }
    }

    /// Для облака: кто владелец и что о нём известно.
    fn profile(&self) -> String {
        let mut p = format!(
            "Владелец — {}. Обращайся к {} «{}» (вместо «сэр» везде используй это обращение){}.",
            if self.female { "женщина" } else { "мужчина" },
            if self.female { "ней" } else { "нему" },
            self.address(),
            if self.female { "; в словах о владельце — женский род («вы правы», «вы забыли», «вы готова» — нет, «вы были правы»)" } else { "" }
        );
        if !self.facts.is_empty() {
            p.push_str("\nЧто ты знаешь о владельце (используй, когда к месту, не перечисляй без повода):");
            for f in self.facts.iter().take(40) {
                p.push_str("\n- ");
                p.push_str(f);
            }
        }
        p
    }

    /// Заменить «сэр» в ответе на обращение владельца (с сохранением заглавной буквы).
    pub fn apply(&self, text: &str) -> String {
        let addr = self.address();
        if addr == "сэр" {
            return text.to_owned();
        }
        let mut out = String::with_capacity(text.len() + 8);
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let is_word_start = i == 0 || !chars[i - 1].is_alphabetic();
            if is_word_start && i + 3 <= chars.len() {
                let w: String = chars[i..i + 3].iter().collect();
                let after_ok = i + 3 == chars.len() || !chars[i + 3].is_alphabetic();
                if after_ok && (w == "сэр" || w == "Сэр") {
                    let mut a = addr.clone();
                    if w == "Сэр" {
                        let mut cs = a.chars();
                        a = cs.next().map(|c| c.to_uppercase().collect::<String>() + cs.as_str()).unwrap_or_default();
                    }
                    out.push_str(&a);
                    i += 3;
                    continue;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    }
}

#[derive(Debug)]
struct AssistantPersonality {
    name: String,
    description: String,
}

impl Default for AssistantPersonality {
    fn default() -> Self {
        Self { name: "Джарвис".to_owned(), description: String::new() }
    }
}

impl AssistantPersonality {
    fn reply(&self, text: &str, persona: &str) -> Option<String> {
        use jarvis_brain::text::normalize;

        let text = normalize(text);
        let name = normalize(&self.name);
        let phrase = text.strip_prefix(&name)
            .and_then(|rest| rest.strip_prefix(' '))
            .unwrap_or(&text);
        let reply = match phrase {
            "как тебя зовут" | "как к тебе обращаться" | "твое имя" => match persona {
                "FRIENDLY" => format!("Я {}. Рад нашему знакомству!", self.name),
                "MINIMAL" => format!("{}.", self.name),
                "DEVELOPER" => format!("Имя ассистента — {}.", self.name),
                _ => format!("Меня зовут {}, сэр.", self.name),
            },
            "ты тут" | "ты здесь" | "ты на связи" => match persona {
                "FRIENDLY" => "Да, я здесь. Чем помочь?".to_owned(),
                "MINIMAL" => "Да.".to_owned(),
                "DEVELOPER" => "На связи. Готов принять команду.".to_owned(),
                _ => "Я на связи, сэр.".to_owned(),
            },
            _ => return None,
        };
        Some(reply)
    }
}

fn local_time_reply(persona: &str, values: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let time = values.get("time")?.as_str().filter(|time| !time.trim().is_empty())?;
    match persona {
        "FRIENDLY" => Some(format!("Сейчас {time}.")),
        "MINIMAL" => Some(format!("{time}.")),
        "DEVELOPER" => Some(format!("Местное время — {time}.")),
        _ => None,
    }
}

struct Waiting {
    generation: u64,
    command: String,
    reply: String,
    /// Шаг сценария: (id сценария, произносить ли ответ шага).
    group: Option<(u64, bool)>,
}

impl Commands {
    pub(crate) fn new(data_dir: &str) -> Self {
        Self {
            routines: Mutex::new(if data_dir.is_empty() { Routines::default() } else { Routines::load(data_dir) }),
            groups: Mutex::new(HashMap::new()),
            ai: Mutex::new(Ai { router: Router::Hybrid, chat: true }),
            style: Mutex::new((jarvis_brain::cloud::Profile::Balanced, String::new())),
            personality: Mutex::new(AssistantPersonality::default()),
            custom: Mutex::new((String::new(), String::new())),
            brain: Mutex::new(Brain::builtin()),
            next_id: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
            cloud: OnceLock::new(),
            early_keys: Mutex::new(Vec::new()),
            utc_offset_min: AtomicI32::new(180),
            owner: Mutex::new(Owner { name: String::new(), female: false, facts: Vec::new(), voice_lock: true }),
        }
    }
}

pub(crate) fn voice_of(v: Option<jarvis_voiceid::Verdict>) -> Voice {
    match v {
        Some(jarvis_voiceid::Verdict::Owner) => Voice::Owner,
        Some(jarvis_voiceid::Verdict::Unsure) => Voice::Unsure,
        Some(jarvis_voiceid::Verdict::Stranger) => Voice::Stranger,
        None => Voice::Unknown,
    }
}

impl Core {
    pub(crate) fn awaiting_command_response(&self) -> bool {
        self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).is_waiting()
    }

    /// Фраза (распознанная или набранная) → решения и действия.
    pub fn handle_text(&self, text: &str, voice: Voice) {
        let text = text.trim();
        // «Отзываться только на владельца» выключено — чужой и неуверенный голос считаем владельцем.
        let voice = if self.commands.owner.lock().unwrap_or_else(|p| p.into_inner()).voice_lock { voice } else { Voice::Owner };
        if text.is_empty() {
            return;
        }
        self.set_state(AssistantState::Thinking);
        if self.conversation_control(text, voice) { return; }
        if self.commitment_control(text, voice) { return; }
        self.begin_conversation(text);
        if self.opts.commands && !matches!(voice, Voice::Stranger | Voice::Unsure) {
            // Платформа может синхронно выполнить личную команду и ответить через
            // complete_personal. Текстовый и голосовой ввод проходят один путь,
            // с проверкой владельца и сохранением ответа в текущей беседе.
            self.event(serde_json::json!({"t":"personal_request","text":text}).to_string());
            if self.suppressed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                self.set_state(AssistantState::Ready);
                return;
            }
        }
        if self.opts.commands {
            if let Some(decision) = crate::screen_commands::parse(text, voice) {
                if matches!(decision, Decision::Execute { .. }) {
                    self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).reset_pending();
                }
                self.apply(text, vec![decision], voice);
                return;
            }
        }
        // Сценарии — только когда Джарвис не ждёт ответа на свой вопрос («да», «пять минут»).
        let waiting = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).is_waiting();
        if !waiting {
            if let Some(req) = routines::parse_request(text) {
                self.routine_request(req, voice);
                return;
            }
            let found = self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).find(text);
            if let Some(r) = found {
                self.run_routine(text, &r, voice);
                return;
            }
            if self.opts.commands {
                let persona = self.commands.style.lock().unwrap_or_else(|p| p.into_inner()).1.clone();
                let reply = self.commands.personality.lock().unwrap_or_else(|p| p.into_inner()).reply(text, &persona);
                if let Some(reply) = reply {
                    self.say(&reply, false);
                    self.set_state(AssistantState::Ready);
                    return;
                }
            }
        }
        let t = std::time::Instant::now();
        let decisions = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).understand(text, voice);
        log::info!("решение за {} мкс: {} решений", t.elapsed().as_micros(), decisions.len());
        self.apply(text, decisions, voice);
    }

    fn apply(&self, text: &str, decisions: Vec<Decision>, voice: Voice) {
        let mut listen = false;
        let mut sent_action = false;
        let mut chat = false;
        // «Какая завтра погода? И нужен ли зонт?» — две одинаковые команды: выполнить один раз.
        let mut seen: Vec<(String, String)> = Vec::new();
        let decisions: Vec<Decision> = decisions
            .into_iter()
            .filter(|d| match d {
                Decision::Execute { command, slots, .. } => {
                    let key = (command.clone(), serde_json::to_string(slots).unwrap_or_default());
                    if seen.contains(&key) {
                        false
                    } else {
                        seen.push(key);
                        true
                    }
                }
                _ => true,
            })
            .collect();
        for d in decisions {
            let dj = serde_json::to_string(&d).unwrap_or_default();
            self.event(format!(r#"{{"t":"decision","text":{},"d":{dj}}}"#, json_str(text)));
            match d {
                Decision::Execute { command, slots, reply } => {
                    let id = self.commands.next_id.fetch_add(1, Ordering::Relaxed);
                    self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).insert(id, Waiting { generation: self.conversation_generation(), command: command.clone(), reply, group: None });
                    let sj = serde_json::to_string(&slots).unwrap_or_else(|_| "{}".into());
                    self.set_state(AssistantState::Executing);
                    // Исходная фраза — исполнителю (например, «нужен ли зонт» — ответить прямо да/нет).
                    self.event(format!(r#"{{"t":"action","id":{id},"command":{},"slots":{sj},"text":{}}}"#, json_str(&command), json_str(text)));
                    sent_action = true;
                }
                // «Где думать: облако» — неясное разбирает облако, а не вопрос Джарвиса.
                Decision::Clarify { .. } if self.commands.ai.lock().unwrap_or_else(|p| p.into_inner()).router == Router::Cloud => {
                    self.event(format!(r#"{{"t":"chat","text":{}}}"#, json_str(text)));
                    chat = true;
                }
                Decision::Confirm { question, .. } | Decision::Ask { question, .. } | Decision::Clarify { question, .. } => {
                    self.say(&question, true);
                    listen = true;
                }
                Decision::Denied { reason } => self.say(&reason, false),
                Decision::Cancelled { reply } => self.say(&reply, false),
                Decision::Chat => {
                    self.event(format!(r#"{{"t":"chat","text":{}}}"#, json_str(text)));
                    chat = true;
                }
            }
        }
        if chat {
            if self.commands.ai.lock().unwrap_or_else(|p| p.into_inner()).router == Router::Local {
                self.say("Сейчас я думаю только на телефоне, сэр: понимаю команды, а для разговора включите облако в настройках ИИ.", false);
                self.set_state(AssistantState::Ready);
                return;
            }
            self.ask_cloud(text, voice);
            return;
        }
        // Вопрос: слушать ответ без «Джарвис» — но после того, как платформа договорит
        // (`say.listen`), иначе микрофон услышит самого Джарвиса.
        if listen {
            self.set_state(AssistantState::Speaking);
        } else if !sent_action {
            self.set_state(AssistantState::Ready);
        }
    }

    /// Результат действия от платформы. `data` — JSON-объект со значениями для ответа
    /// (`{"time":"14:05"}`, `{"weather":"…"}`, `{"app":"YouTube"}`); `ok=false` + `{"error":"…"}` — не вышло.
    pub fn action_result(&self, id: u64, ok: bool, data: &str) {
        let Some(w) = self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).remove(&id) else {
            log::warn!("результат для неизвестного действия {id}");
            return;
        };
        let vals: serde_json::Map<String, serde_json::Value> = serde_json::from_str(data).unwrap_or_default();
        let text = if ok {
            let styled = if self.opts.commands && w.command == "time.now" {
                let style = self.commands.style.lock().unwrap_or_else(|p| p.into_inner());
                local_time_reply(&style.1, &vals)
            } else {
                None
            };
            styled.unwrap_or_else(|| fill(&w.reply, &vals))
        } else {
            vals.get("error").and_then(|e| e.as_str()).map(str::to_owned).unwrap_or_else(|| "Не получилось, сэр.".into())
        };
        log::info!("действие {} ({id}): ok={ok}", w.command);
        match w.group {
            Some((gid, speak)) => self.step_done(gid, ok, speak, text),
            None => self.say_for_generation(w.generation, &text, false),
        }
        if self.conversation_current(w.generation) && self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
            self.set_state(AssistantState::Ready);
        }
    }

    /// Только понять фразу (Free): решения разборщика JSON-массивом, ничего не выполняется.
    /// Контекст (уточнения, «а завтра?», ответы на вопросы) — тот же, что у голосового цикла.
    pub fn understand_json(&self, text: &str) -> String {
        let d = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).understand(text, Voice::Owner);
        serde_json::to_string(&d).unwrap_or_else(|_| "[]".into())
    }

    /// Забыть незаданный вопрос разборщика (платформа сама подтверждает и уточняет).
    pub fn reset_understanding(&self) {
        self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).reset_pending();
    }

    pub(crate) fn forget_conversation_context(&self) {
        let mut brain = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner());
        *brain = Brain::new(brain.catalog.clone());
        if let Some(cloud) = self.commands.cloud.get() { cloud.forget_history(); }
    }

    // ── сценарии ────────────────────────────────────────────────────────────

    /// Шаги сценария через тот же разборщик, действия — молча; в конце одна фраза.
    /// `closing` None — запуск по событию (при успехе молчим).
    fn run_steps(&self, text: &str, name: &str, steps: &[String], report: Option<usize>, closing: Option<String>, voice: Voice) {
        self.run_steps_mode(text, name, steps, report, closing, None, voice)
    }

    /// `mode` — сменить режим телефона первым действием (`mode.set`).
    #[allow(clippy::too_many_arguments)]
    fn run_steps_mode(&self, text: &str, name: &str, steps: &[String], report: Option<usize>, closing: Option<String>, mode: Option<&str>, voice: Voice) {
        let gid = self.commands.next_id.fetch_add(1, Ordering::Relaxed);
        let mut actions = Vec::new();
        if let Some(m) = mode {
            let mut slots = std::collections::BTreeMap::new();
            slots.insert("mode".to_owned(), jarvis_brain::slots::SlotValue::Text(m.to_owned()));
            actions.push(("mode.set".to_owned(), slots, String::new(), false));
        }
        let mut fails = Vec::new();
        {
            let mut brain = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner());
            for (i, step) in steps.iter().enumerate() {
                for d in brain.understand(step, voice) {
                    match d {
                        // Шаг-сведение (время, погода, уведомления, сводка) произносит ответ; шаг-действие — молча.
                        Decision::Execute { command, slots, reply } => {
                            let informs = brain.catalog.commands.iter().any(|c| c.id == command && c.risk == jarvis_brain::catalog::Risk::Read);
                            actions.push((command, slots, reply, report == Some(i) || informs))
                        }
                        Decision::Denied { reason } => fails.push(reason),
                        // Шаг требует вопроса (не хватает параметра) — в сценарии не спрашиваем.
                        Decision::Ask { .. } | Decision::Clarify { .. } => fails.push(format!("шаг «{step}» неполный")),
                        // Отправка и звонки из сценария — только с подтверждением: не выполняем молча.
                        Decision::Confirm { .. } => fails.push(format!("шаг «{step}» требует подтверждения")),
                        Decision::Chat | Decision::Cancelled { .. } => fails.push(format!("не понял шаг «{step}»")),
                    }
                }
            }
            // Сценарий не оставляет Джарвиса в ожидании ответа.
            brain.reset_pending();
        }
        self.event(format!(r#"{{"t":"routine","name":{},"steps":{},"text":{}}}"#, json_str(name), actions.len(), json_str(text)));
        log::info!("сценарий «{name}»: {} действий, {} не вышло", actions.len(), fails.len());
        let generation = self.conversation_generation();
        self.commands.groups.lock().unwrap_or_else(|p| p.into_inner()).insert(gid, Group { generation, left: actions.len(), closing, said: Vec::new(), fails });
        if actions.is_empty() {
            self.finish_group(gid);
            return;
        }
        self.set_state(AssistantState::Executing);
        for (command, slots, reply, speak) in actions {
            let id = self.commands.next_id.fetch_add(1, Ordering::Relaxed);
            self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).insert(id, Waiting { generation, command: command.clone(), reply, group: Some((gid, speak)) });
            let sj = serde_json::to_string(&slots).unwrap_or_else(|_| "{}".into());
            self.event(format!(r#"{{"t":"action","id":{id},"command":{},"slots":{sj}}}"#, json_str(&command)));
        }
    }

    fn run_routine(&self, text: &str, r: &Routine, voice: Voice) {
        // Режимы меняют телефон — только владелец.
        if r.mode.is_some() && matches!(voice, Voice::Stranger) {
            self.say("Режимы переключает только владелец, сэр.", false);
            self.set_state(AssistantState::Ready);
            return;
        }
        let closing = if r.closing.is_empty() { format!("Готово, сэр: «{}».", r.name) } else { r.closing.clone() };
        self.run_steps_mode(text, &r.name, &r.steps, r.report, Some(closing), r.mode.as_deref(), voice);
    }

    /// Кнопка режима на экране: платформа уже сменила режим телефона сама — здесь только шаги, молча.
    pub fn run_mode(&self, id: &str) -> bool {
        let r = self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).mode(id);
        let Some(r) = r else { return false };
        self.run_steps(id, &r.name, &r.steps, None, None, Voice::Owner);
        true
    }

    fn step_done(&self, gid: u64, ok: bool, speak: bool, text: String) {
        let done = {
            let mut g = self.commands.groups.lock().unwrap_or_else(|p| p.into_inner());
            let Some(x) = g.get_mut(&gid) else { return };
            if !ok {
                x.fails.push(text.trim_end_matches('.').to_owned());
            } else if speak {
                x.said.push(text);
            }
            x.left = x.left.saturating_sub(1);
            x.left == 0
        };
        if done {
            self.finish_group(gid);
        }
    }

    fn finish_group(&self, gid: u64) {
        let Some(g) = self.commands.groups.lock().unwrap_or_else(|p| p.into_inner()).remove(&gid) else { return };
        let mut parts = g.said;
        if !g.fails.is_empty() {
            parts.push(format!("Не всё вышло: {}.", g.fails.join("; ")));
        }
        if let Some(c) = g.closing {
            parts.push(c);
        }
        if !parts.is_empty() {
            self.say_for_generation(g.generation, &parts.join(" "), false);
        }
        if self.conversation_current(g.generation) && self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
            self.set_state(AssistantState::Ready);
        }
    }

    /// Шаги понятны разборщику как команды? Ошибка — какой шаг не понят.
    fn check_steps(&self, steps: &[String]) -> Result<(), String> {
        let mut b = jarvis_brain::Brain::builtin();
        for s in steps {
            let d = b.understand(s, Voice::Owner);
            let ok = !d.is_empty() && d.iter().all(|x| matches!(x, Decision::Execute { .. }));
            if !ok {
                return Err(format!("Не понимаю шаг «{s}» — напишите его как обычную команду, например «включи фонарик»"));
            }
        }
        Ok(())
    }

    /// Одно действие для платформы с готовым ответом (синонимы приложений и т.п.).
    fn direct_action(&self, command: &str, slots: &[(&str, &str)], reply: &str) {
        let mut map = std::collections::BTreeMap::new();
        for (k, v) in slots {
            map.insert((*k).to_owned(), jarvis_brain::slots::SlotValue::Text((*v).to_owned()));
        }
        let id = self.commands.next_id.fetch_add(1, Ordering::Relaxed);
        self.commands.waiting.lock().unwrap_or_else(|p| p.into_inner()).insert(id, Waiting { generation: self.conversation_generation(), command: command.into(), reply: reply.into(), group: None });
        let sj = serde_json::to_string(&map).unwrap_or_else(|_| "{}".into());
        self.set_state(AssistantState::Executing);
        self.event(format!(r#"{{"t":"action","id":{id},"command":{},"slots":{sj}}}"#, json_str(command)));
    }

    fn routine_request(&self, req: Request, voice: Voice) {
        if matches!(voice, Voice::Stranger | Voice::Unsure) {
            self.say("Менять команды может только владелец, сэр.", false);
            self.set_state(AssistantState::Ready);
            return;
        }
        let reply = match req {
            Request::Define { name, steps } => match self.check_steps(&steps).and_then(|_| self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).put("", &name, steps.clone())) {
                Ok(()) => format!("Запомнил, сэр. На «{}»: {}.", routines::key(&name), steps.join(", ")),
                Err(e) => format!("{e}, сэр."),
            },
            Request::DefineEvent { trigger, arg, steps } => {
                let title = routines::TRIGGERS.iter().find(|(t, _)| *t == trigger).map(|(_, n)| *n).unwrap_or(trigger);
                let title = if arg.is_empty() { title.to_owned() } else { format!("открыт {arg}") };
                match self.check_steps(&steps).and_then(|_| self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).put_event(trigger, &arg, steps.clone())) {
                    Ok(()) => format!("Хорошо, сэр. Когда {title}: {}.", steps.join(", ")),
                    Err(e) => format!("{e}, сэр."),
                }
            }
            Request::Alias { alias, app } => {
                self.direct_action("alias.add", &[("alias", &alias), ("app", &app)], "Хорошо, сэр: «{alias}» — это {app}.");
                return;
            }
            Request::AliasDelete(alias) => {
                self.direct_action("alias.del", &[("alias", &alias)], "Синоним «{alias}» удалён, сэр.");
                return;
            }
            Request::Delete(name) => {
                if self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).delete(&name) {
                    format!("Команда «{}» удалена, сэр.", routines::key(&name))
                } else {
                    format!("Команды «{}» у меня нет, сэр.", routines::key(&name))
                }
            }
            Request::List => {
                let names = self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).names();
                if names.is_empty() {
                    "Своих команд пока нет, сэр. Скажите, например: «когда я говорю поехали, включи музыку».".into()
                } else {
                    format!("Ваши команды, сэр: {}.", names.iter().map(|n| format!("«{n}»")).collect::<Vec<_>>().join(", "))
                }
            }
        };
        self.say(&reply, false);
        self.set_state(AssistantState::Ready);
    }

    /// Событие телефона (наушники, зарядка, …) — сценарий для него, если задан.
    pub fn trigger(&self, id: &str, arg: &str) {
        let steps = self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).for_trigger(id, arg);
        if let Some(steps) = steps {
            log::info!("событие {id}: {} шагов", steps.len());
            self.run_steps(id, id, &steps, None, None, Voice::Owner);
        }
    }

    /// Для экранов: свои команды, встроенные и готовые шаги (JSON).
    pub fn routines_json(&self) -> String {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).json()
    }

    /// Сохранить свою команду с экрана; пустая строка — сохранено, иначе — почему нет.
    pub fn routine_save(&self, old: &str, name: &str, body: &str) -> String {
        let steps = routines::steps_from_body(body);
        match self.check_steps(&steps).and_then(|_| self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).put(old, name, steps)) {
            Ok(()) => String::new(),
            Err(e) => e,
        }
    }

    pub fn routine_delete(&self, name: &str) -> bool {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).delete(name)
    }

    pub fn events_json(&self) -> String {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).events_json()
    }

    pub fn event_save(&self, trigger: &str, arg: &str, body: &str) -> String {
        let steps = routines::steps_from_body(body);
        match self.check_steps(&steps).and_then(|_| self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).put_event(trigger, arg, steps)) {
            Ok(()) => String::new(),
            Err(e) => e,
        }
    }

    /// Режимы для редактора (JSON).
    pub fn modes_json(&self) -> String {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).modes_json()
    }

    /// Свой вариант режима из редактора: шаги построчно (могут быть пустыми), итоговая фраза, значения экрана.
    pub fn mode_save(&self, id: &str, body: &str, closing: &str, cfg: &str) -> String {
        let steps = routines::steps_from_body(body);
        let checked = if steps.is_empty() { Ok(()) } else { self.check_steps(&steps) };
        match checked.and_then(|_| self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).put_mode(id, steps, closing, cfg)) {
            Ok(()) => String::new(),
            Err(e) => e,
        }
    }

    pub fn mode_reset(&self, id: &str) -> bool {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).reset_mode(id)
    }

    pub fn event_delete(&self, trigger: &str, arg: &str) -> bool {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).delete_event(trigger, arg)
    }

    /// Приложения, открытие которых запускает сценарий (платформа следит за ними, только если список не пуст).
    pub fn watched_apps(&self) -> Vec<String> {
        self.commands.routines.lock().unwrap_or_else(|p| p.into_inner()).watched_apps()
    }

    /// HTTP платформы — включает облако (ключи, пришедшие раньше, применяются).
    pub fn set_cloud_transport(&self, t: Arc<dyn Transport>) {
        let cat = self.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).catalog.clone();
        let cloud = self.commands.cloud.get_or_init(|| Arc::new(Cloud::new(t, &cat)));
        cloud.set_profile(&self.commands.owner.lock().unwrap_or_else(|p| p.into_inner()).profile());
        let (pr, persona) = self.commands.style.lock().unwrap_or_else(|p| p.into_inner()).clone();
        cloud.set_style(pr, &persona);
        {
            let personality = self.commands.personality.lock().unwrap_or_else(|p| p.into_inner());
            cloud.set_personality(&personality.name, &personality.description);
        }
        let (url, model) = self.commands.custom.lock().unwrap_or_else(|p| p.into_inner()).clone();
        cloud.set_custom(&url, &model);
        for (p, k) in self.commands.early_keys.lock().unwrap_or_else(|p| p.into_inner()).drain(..) {
            cloud.set_key(&p, &k);
        }
    }

    /// Ключ API провайдера облака (groq, gemini, gigachat, safev); пустой — убрать.
    pub fn set_cloud_key(&self, provider: &str, key: &str) {
        match self.commands.cloud.get() {
            Some(c) => c.set_key(provider, key),
            None => self.commands.early_keys.lock().unwrap_or_else(|p| p.into_inner()).push((provider.into(), key.into())),
        }
    }

    /// Состояние провайдеров для экрана настроек (JSON-массив).
    pub fn cloud_status(&self) -> String {
        self.commands.cloud.get().map(|c| c.status_json()).unwrap_or_else(|| "[]".into())
    }

    /// Смещение местного времени от UTC (минуты) — для «сегодня/завтра» в облаке.
    pub fn set_utc_offset(&self, minutes: i32) {
        self.commands.utc_offset_min.store(minutes, Ordering::Relaxed);
    }

    /// Не команда — разговор в облаке (в своём потоке: сеть не держит слух).
    /// Настройки ИИ: «где думать» (HYBRID / LOCAL / CLOUD), свободный разговор, профиль модели, персона.
    pub fn set_ai(&self, router: &str, chat: bool, profile: &str, persona: &str) {
        let router = match router.to_ascii_uppercase().as_str() {
            "LOCAL" => Router::Local,
            "CLOUD" => Router::Cloud,
            _ => Router::Hybrid,
        };
        *self.commands.ai.lock().unwrap_or_else(|p| p.into_inner()) = Ai { router, chat };
        let pr = jarvis_brain::cloud::Profile::parse(profile);
        let persona = persona.to_ascii_uppercase();
        *self.commands.style.lock().unwrap_or_else(|p| p.into_inner()) = (pr, persona.to_owned());
        if let Some(c) = self.commands.cloud.get() {
            c.set_style(pr, &persona);
        }
        log::info!("ИИ: {router:?}, разговор {chat}, профиль {pr:?}, персона {persona}");
    }

    pub fn set_personality(&self, name: &str, description: &str) -> bool {
        if !self.opts.commands {
            return false;
        }
        let name = name.trim();
        let description = description.trim();
        if name.chars().count() > 40 || name.chars().any(|c| c.is_control())
            || (!name.is_empty() && !name.chars().any(char::is_alphabetic))
            || description.chars().count() > 500
        {
            return false;
        }
        let name = if name.is_empty() { "Джарвис" } else { name };
        let mut personality = self.commands.personality.lock().unwrap_or_else(|p| p.into_inner());
        *personality = AssistantPersonality { name: name.to_owned(), description: description.to_owned() };
        if let Some(cloud) = self.commands.cloud.get() {
            cloud.set_personality(name, description);
        }
        true
    }

    /// Свой OpenAI-совместимый сервер; пустой адрес — убрать.
    pub fn set_custom_server(&self, url: &str, model: &str) {
        *self.commands.custom.lock().unwrap_or_else(|p| p.into_inner()) = (url.to_owned(), model.to_owned());
        if let Some(c) = self.commands.cloud.get() {
            c.set_custom(url, model);
        }
    }

    /// Модели облака текущего профиля для экрана (JSON).
    pub fn cloud_models(&self) -> String {
        self.commands.cloud.get().map(|c| c.chain_json()).unwrap_or_else(|| "[]".into())
    }

    /// Проверка одной модели цепочки живым запросом (JSON, см. `Cloud::probe`). Блокирует.
    pub fn cloud_probe(&self, provider: &str, model: &str) -> String {
        match self.commands.cloud.get() {
            Some(c) => c.probe(provider, model),
            None => r#"{"ok":false,"error":"облако не подключено","ms":0}"#.into(),
        }
    }

    /// Черновик ответа на сообщение (кнопка «Сгенерировать»). Блокирует до ответа облака.
    /// Ответ облака на свою инструкцию (агент «Сделай сам»). Блокирует.
    pub fn cloud_complete(&self, system: &str, user: &str) -> Option<String> {
        let cloud = self.commands.cloud.get()?.clone();
        match cloud.complete(system, user) {
            Ok(t) if !t.is_empty() => Some(t),
            Ok(_) => None,
            Err(e) => {
                log::warn!("облако (агент): {e}");
                None
            }
        }
    }

    pub fn draft_reply(&self, from: &str, message: &str) -> Option<String> {
        let cloud = self.commands.cloud.get()?.clone();
        match cloud.draft(from, message) {
            Ok(t) if !t.is_empty() => Some(t),
            Ok(_) => None,
            Err(e) => {
                log::warn!("черновик ответа: {e}");
                None
            }
        }
    }

    fn ask_cloud(&self, text: &str, voice: Voice) {
        let Some(cloud) = self.commands.cloud.get().cloned() else {
            self.say("Облако не подключено, сэр. Добавьте ключ в настройках.", false);
            self.set_state(AssistantState::Ready);
            return;
        };
        if !cloud.has_any_key() {
            self.say("Для разговора нужен ключ облака, сэр. Добавьте его в настройках.", false);
            self.set_state(AssistantState::Ready);
            return;
        }
        let me = self.self_arc();
        let text = text.to_owned();
        let generation = self.conversation_generation();
        let context = self.conversation_context();
        std::thread::Builder::new()
            .name("jarvis-cloud".into())
            .spawn(move || {
                let cat = me.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).catalog.clone();
                let now = local_now(me.commands.utc_offset_min.load(Ordering::Relaxed));
                let t = std::time::Instant::now();
                let first = std::sync::atomic::AtomicBool::new(true);
                // Свободный разговор выключен: облако только распознаёт команду, ответ-болтовню не произносим.
                let chat_on = me.commands.ai.lock().unwrap_or_else(|p| p.into_inner()).chat;
                let leaked = std::sync::atomic::AtomicBool::new(false);
                // Что уже сказано в этом ответе: модель иногда повторяет предложение — вторично не произносим.
                let said: Mutex<Vec<String>> = Mutex::new(Vec::new());
                let on_sentence = |sentence: &str| {
                    if !me.conversation_current(generation) || !chat_on || leaked.load(Ordering::Relaxed) {
                        return;
                    }
                    let key = sentence_key(sentence);
                    if !key.is_empty() {
                        let mut said = said.lock().unwrap_or_else(|p| p.into_inner());
                        if said.contains(&key) {
                            log::info!("облако: повтор предложения пропущен");
                            return;
                        }
                        said.push(key);
                    }
                    // Рассуждения модели («User asks… We have…») не произносим — ни их, ни всё после.
                    let (sentence, tail) = jarvis_brain::cloud::split_glued(sentence);
                    if tail.is_some_and(jarvis_brain::cloud::is_reasoning_leak) {
                        leaked.store(true, Ordering::Relaxed);
                    }
                    if jarvis_brain::cloud::is_reasoning_leak(sentence) {
                        leaked.store(true, Ordering::Relaxed);
                        return;
                    }
                    if first.swap(false, Ordering::Relaxed) {
                        me.event(serde_json::json!({"t":"speech_stream","open":true,"generation_id":generation}).to_string());
                        log::info!("облако: первое предложение через {} мс", t.elapsed().as_millis());
                        me.set_state(AssistantState::Speaking);
                    }
                    me.say_for_generation(generation, sentence, false);
                };
                let outcome = match &context {
                    Some(context) => cloud.ask_in_conversation(&text, &cat, &now, context, &on_sentence),
                    None => cloud.ask(&text, &cat, &now, &on_sentence),
                };
                // A late completion must not repopulate a forgotten topic or execute
                // a cloud command requested by an obsolete turn.
                if !me.conversation_current(generation) { return; }
                match outcome {
                    CloudOutcome::Answer { provider, .. } => {
                        me.event(format!(r#"{{"t":"cloud","provider":{},"ms":{}}}"#, json_str(&provider), t.elapsed().as_millis()));
                        if !chat_on {
                            me.say("Это не похоже на команду, сэр. Свободный разговор выключен в настройках ИИ.", false);
                        }
                        me.set_state(AssistantState::Ready);
                    }
                    CloudOutcome::Command { id, slots } => {
                        log::info!("облако распознало команду {id}");
                        let d = me.commands.brain.lock().unwrap_or_else(|p| p.into_inner()).from_cloud(&id, slots, voice);
                        if d == Decision::Chat {
                            me.set_state(AssistantState::Ready);
                        } else {
                            me.apply(&text, vec![d], voice);
                        }
                    }
                    CloudOutcome::Unavailable { reason } => {
                        log::warn!("облако недоступно: {reason}");
                        me.event(format!(r#"{{"t":"cloud_error","text":{}}}"#, json_str(&reason)));
                        let keys_bad = reason.split("; ").all(|r| r.contains("ключ не принят") || r.contains("токен GigaChat: 4"));
                        let limits = reason.contains("лимит");
                        me.say(
                            if keys_bad {
                                "Ключи облака не приняты, сэр. Проверьте их в настройках."
                            } else if limits {
                                "Лимиты облака на сегодня исчерпаны, сэр. Добавьте ещё один ключ или попробуйте позже."
                            } else {
                                "Облако сейчас недоступно, сэр. Попробуйте чуть позже."
                            },
                            false,
                        );
                        me.set_state(AssistantState::Ready);
                    }
                }
                me.event(serde_json::json!({"t":"speech_stream","open":false,"generation_id":generation}).to_string());
            })
            .ok();
    }

    /// Профиль владельца из настроек: имя (пусто — «сэр»/«мисс»), пол, факты, проверка голоса.
    pub fn set_owner(&self, name: &str, female: bool, facts: Vec<String>, voice_lock: bool) {
        let o = Owner { name: name.trim().to_owned(), female, facts, voice_lock };
        log::info!("владелец: обращение «{}», {} фактов, только владелец: {voice_lock}", o.address(), o.facts.len());
        if let Some(c) = self.commands.cloud.get() {
            c.set_profile(&o.profile());
        }
        *self.commands.owner.lock().unwrap_or_else(|p| p.into_inner()) = o;
        self.push_voice_lock();
    }

    pub(crate) fn push_voice_lock(&self) {
        let on = self.commands.owner.lock().unwrap_or_else(|p| p.into_inner()).voice_lock;
        self.send_ear(crate::ear::Cmd::VoiceLock(on));
    }

    pub(crate) fn say(&self, text: &str, listen: bool) {
        self.say_for_generation(self.conversation_generation(), text, listen);
    }

    pub(crate) fn say_for_generation(&self, generation: u64, text: &str, listen: bool) {
        let text = self.commands.owner.lock().unwrap_or_else(|p| p.into_inner()).apply(text);
        if let Some(journal) = &self.conversation {
            let result = journal.lock().unwrap_or_else(|p| p.into_inner()).reply(generation, &text, listen);
            let full = match result {
                Ok(None) => return,
                Err(error) => { self.conversation_error(error); text.clone() },
                Ok(Some(full)) => full,
            };
            self.conversation_changed();
            self.event(serde_json::json!({"t":"say","text":text,"full_text":full,"listen":listen,"generation_id":generation}).to_string());
        } else {
            self.event(format!(r#"{{"t":"say","text":{},"listen":{listen}}}"#, json_str(&text)));
        }
    }
}

/// Предложение без регистра, знаков и лишних пробелов — чтобы узнать повтор.
fn sentence_key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Подставить значения результата в {поля} ответа; неподставленные {поля} убрать аккуратно.
fn fill(tpl: &str, vals: &serde_json::Map<String, serde_json::Value>) -> String {
    let mut out = tpl.to_owned();
    for (k, v) in vals {
        let s = match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out = out.replace(&format!("{{{k}}}"), &s);
    }
    // Если исполнитель не дал значения — ответ без него («Открываю, сэр.» вместо «Открываю {app}»).
    while let (Some(a), Some(b)) = (out.find('{'), out.find('}')) {
        if b < a {
            break;
        }
        out.replace_range(a..=b, "");
    }
    out.replace(" ,", ",").replace("  ", " ").replace(" .", ".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_address() {
        let mut o = Owner { name: String::new(), female: false, facts: vec![], voice_lock: true };
        assert_eq!(o.apply("Готово, сэр."), "Готово, сэр.");
        o.female = true;
        assert_eq!(o.apply("Готово, сэр. Сэр, ещё?"), "Готово, мисс. Мисс, ещё?");
        o.name = "Андрей".into();
        assert_eq!(o.apply("Сейчас 14:05, сэр."), "Сейчас 14:05, Андрей.");
        assert_eq!(o.apply("Сэрвис не трогаем, сэр"), "Сэрвис не трогаем, Андрей");
    }

    #[test]
    fn repeated_sentence_is_recognised() {
        assert_eq!(sentence_key("  Сегодня, ясно!  "), sentence_key("сегодня ясно."));
        assert_ne!(sentence_key("Сегодня ясно."), sentence_key("Завтра ясно."));
    }

    #[test]
    fn local_date() {
        let s = local_now(180);
        assert!(s.contains(" 20") && s.split(',').count() == 3, "{s}");
    }

    #[test]
    fn fill_reply() {
        let mut m = serde_json::Map::new();
        m.insert("time".into(), "14:05".into());
        assert_eq!(fill("Сейчас {time}, сэр.", &m), "Сейчас 14:05, сэр.");
        assert_eq!(fill("Открываю {app}, сэр.", &serde_json::Map::new()), "Открываю, сэр.");
    }
}

/// «пятница, 20 ноября 2026, 19:20» по местному времени (смещение от UTC — от платформы).
fn local_now(offset_min: i32) -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + offset_min as i64 * 60;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Гражданская дата из числа дней (алгоритм Хиннанта).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    const WD: [&str; 7] = ["четверг", "пятница", "суббота", "воскресенье", "понедельник", "вторник", "среда"];
    const MON: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    format!("{}, {} {} {}, {}:{:02}", WD[days.rem_euclid(7) as usize], d, MON[(m - 1) as usize], y, sod / 3600, sod % 3600 / 60)
}
