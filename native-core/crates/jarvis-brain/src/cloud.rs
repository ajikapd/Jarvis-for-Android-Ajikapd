//! Облако (слой 4): цепочка моделей нескольких провайдеров с автоматическим переходом, когда у
//! одного кончился лимит, ключ неверный или сервер не отвечает.
//!
//! Все четыре провайдера говорят на диалекте OpenAI (`/chat/completions`, поток SSE). GigaChat —
//! с обменом ключа авторизации на токен (OAuth Сбера, токен на 30 минут).
//!
//! Сеть делает платформа ([`Transport`]): на Android — свой HTTP с системными сертификатами и
//! корнем Минцифры только для доменов GigaChat (своего TLS в ядре нет).
//!
//! Один запрос и для команд, и для разговора: модели даётся каталог; если просьба — команда, она
//! отвечает строкой `CMD {"command":…,"args":{…}}`, иначе — просто ответом (он идёт в озвучку по
//! предложениям, пока модель ещё пишет).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::catalog::{Catalog, Risk, SlotKind};
use crate::slots::{DaySpec, RepeatSpec, SlotValue};
use crate::text::stem;

/// Кусок тела ответа; вернуть `false` — прервать чтение.
pub type ChunkFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub struct HttpReply {
    pub status: u16,
    /// Тело ответа при ошибке (при успехе тело идёт кусками в `on_chunk`).
    pub error_body: String,
    /// Заголовок Retry-After, секунд (если был).
    pub retry_after_s: Option<u32>,
}

/// HTTP платформы. Блокирующий вызов; тело успешного ответа — кусками в `on_chunk`.
pub trait Transport: Send + Sync {
    fn post(&self, url: &str, headers: &[(String, String)], body: &str, timeout_ms: u32, on_chunk: ChunkFn) -> Result<HttpReply, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Auth {
    Bearer,
    GigaChat,
}

#[derive(Debug, Clone)]
struct Model {
    provider: &'static str,
    model: String,
    base: String,
    auth: Auth,
    /// Варианты дополнительных параметров: если сервер ругается (400) — следующий.
    params: Vec<Value>,
}

const GROQ: &str = "https://api.groq.com/openai/v1";
const GEMINI: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
const GIGACHAT: &str = "https://api.giga.chat/v1";
const GIGACHAT_OAUTH: &str = "https://ngw.devices.sberbank.ru:9443/api/v2/oauth";
const SAFEV: &str = "https://api.safev.ru/v1";

/// Провайдеры, ключи которых понимает ядро (настройки → «Облако»).
pub const PROVIDERS: &[&str] = &["groq", "gemini", "gigachat", "safev"];

/// Профиль «Модель» в настройках: быстрее, баланс или качество ответа.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    Fast,
    #[default]
    Balanced,
    Quality,
}

impl Profile {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "FAST" => Self::Fast,
            "QUALITY" => Self::Quality,
            _ => Self::Balanced,
        }
    }

    fn max_tokens(self) -> u32 {
        match self {
            Self::Fast => 250,
            Self::Balanced => 400,
            Self::Quality => 800,
        }
    }
}

/// Цепочка моделей для профиля. Свой сервер (если задан) — первым.
fn chain_for(profile: Profile, custom: Option<&(String, String)>) -> Vec<Model> {
    let m = |provider, model: &str, base: &str, auth, params: Vec<Value>| Model { provider, model: model.into(), base: base.into(), auth, params };
    let oss = |effort: &str| vec![json!({"reasoning_effort": effort, "include_reasoning": false}), json!({"reasoning_effort": effort}), json!({})];
    let mut v = match profile {
        // Порядок — по скорости и качеству ответа (замеры Free, 9б-2b).
        Profile::Balanced => vec![
            m("groq", "openai/gpt-oss-120b", GROQ, Auth::Bearer, oss("low")),
            m("gemini", "gemini-3.5-flash-lite", GEMINI, Auth::Bearer, vec![json!({})]),
            m("groq", "qwen/qwen3.8-27b", GROQ, Auth::Bearer, vec![json!({"reasoning_effort":"none","reasoning_format":"hidden"}), json!({"reasoning_format":"hidden"}), json!({})]),
            m("gemini", "gemini-3.1-flash-lite", GEMINI, Auth::Bearer, vec![json!({"reasoning_effort":"none"}), json!({})]),
            // GigaChat: без VPN, бесплатно для физлиц. Lite быстрее; Pro — если Lite недоступна.
            m("gigachat", "GigaChat-2", GIGACHAT, Auth::GigaChat, vec![json!({})]),
            m("gigachat", "GigaChat-2-Pro", GIGACHAT, Auth::GigaChat, vec![json!({})]),
            m("safev", "limu-ai-1.0", SAFEV, Auth::Bearer, vec![json!({})]),
        ],
        // Быстро: самые лёгкие модели и без рассуждений — первое слово раньше.
        Profile::Fast => vec![
            m("groq", "qwen/qwen3.8-27b", GROQ, Auth::Bearer, vec![json!({"reasoning_effort":"none","reasoning_format":"hidden"}), json!({"reasoning_format":"hidden"}), json!({})]),
            m("gemini", "gemini-3.5-flash-lite", GEMINI, Auth::Bearer, vec![json!({})]),
            m("groq", "openai/gpt-oss-120b", GROQ, Auth::Bearer, oss("low")),
            m("gemini", "gemini-3.1-flash-lite", GEMINI, Auth::Bearer, vec![json!({})]),
            m("gigachat", "GigaChat-2", GIGACHAT, Auth::GigaChat, vec![json!({})]),
            m("safev", "limu-ai-1.0", SAFEV, Auth::Bearer, vec![json!({})]),
        ],
        // Качество: крупные модели и рассуждение средней глубины; лёгкие — запасом.
        Profile::Quality => vec![
            // gemini-3.5-flash думает долго (замер на Redmi: 22,7 с) — только запасом.
            m("groq", "openai/gpt-oss-120b", GROQ, Auth::Bearer, oss("medium")),
            m("gigachat", "GigaChat-2-Max", GIGACHAT, Auth::GigaChat, vec![json!({})]),
            m("gigachat", "GigaChat-2-Pro", GIGACHAT, Auth::GigaChat, vec![json!({})]),
            m("gemini", "gemini-3.5-flash-lite", GEMINI, Auth::Bearer, vec![json!({})]),
            m("gemini", "gemini-3.5-flash", GEMINI, Auth::Bearer, vec![json!({"reasoning_effort":"none"}), json!({"reasoning_effort":"low"}), json!({})]),
            m("groq", "qwen/qwen3.8-27b", GROQ, Auth::Bearer, vec![json!({"reasoning_format":"hidden"}), json!({})]),
            m("safev", "limu-ai-1.0", SAFEV, Auth::Bearer, vec![json!({})]),
        ],
    };
    if let Some((base, model)) = custom {
        v.insert(0, Model { provider: "custom", model: model.clone(), base: base.clone(), auth: Auth::Bearer, params: vec![json!({})] });
    }
    v
}

/// Стиль ответов облака («Персона» в настройках).
fn persona_text(id: &str) -> &'static str {
    match id.to_ascii_uppercase().as_str() {
        "FRIENDLY" => "Стиль: тёплый и дружеский, живые простые слова, без официоза; обращение к владельцу сохраняй.",
        "MINIMAL" => "Стиль: предельно кратко — одно короткое предложение, без вступлений и пояснений.",
        "DEVELOPER" => "Стиль: инженерный — точные термины, цифры и единицы; если уместно — короткие шаги по пунктам.",
        _ => "",
    }
}

/// Настройки ИИ из приложения.
#[derive(Debug, Clone, Default)]
struct Opts {
    profile: Profile,
    persona: String,
    assistant_name: String,
    personality: String,
    /// Свой сервер (OpenAI-совместимый): база `…/v1` и модель.
    custom: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
struct Health {
    /// До какого момента провайдер «остывает» (лимит, неверный ключ, сбой).
    cooldown_until: Option<Instant>,
    last_error: Option<String>,
    /// Подряд неудач — пауза растёт.
    fails: u32,
    /// Параметры модели, на которых сервер согласился (номер варианта).
    params_ok: HashMap<String, usize>,
}

/// Черновик ответа в мессенджер ([Cloud::draft]).
const DRAFT_SYSTEM: &str = "Ты пишешь ответ на сообщение в мессенджере от имени владельца телефона — от первого лица, как он сам. \
Коротко (одно-два предложения), естественно, в тоне собеседника, по-русски. Без кавычек, пояснений, приветствий-шаблонов и подписи. \
Не упоминай Джарвиса и что ты ассистент. Если ответить по существу нельзя, вежливо скажи, что ответишь позже. Выведи только текст сообщения.";

/// Что вышло у облака.
#[derive(Debug, Clone, PartialEq)]
pub enum CloudOutcome {
    /// Модель решила, что это команда каталога.
    Command { id: String, slots: std::collections::BTreeMap<String, SlotValue> },
    /// Обычный ответ (уже отдан кусками-предложениями в `on_sentence`).
    Answer { text: String, provider: String },
    /// Ни один провайдер не ответил.
    Unavailable { reason: String },
}

pub struct Cloud {
    transport: Arc<dyn Transport>,
    keys: Mutex<HashMap<String, String>>,
    health: Mutex<HashMap<String, Health>>,
    giga_token: Mutex<Option<(String, Instant)>>,
    history: Mutex<Vec<(String, String)>>,
    system: String,
    /// О владельце: как обращаться, пол, что Джарвис о нём помнит (из настроек «Владелец»).
    profile: Mutex<String>,
    opts: Mutex<Opts>,
    /// Модели, которых у провайдера нет (404) — до перезапуска не пробуем.
    missing: Mutex<std::collections::HashSet<String>>,
}

const HISTORY: usize = 8;

impl Cloud {
    pub fn new(transport: Arc<dyn Transport>, catalog: &Catalog) -> Self {
        Self {
            transport,
            keys: Mutex::new(HashMap::new()),
            health: Mutex::new(HashMap::new()),
            giga_token: Mutex::new(None),
            history: Mutex::new(Vec::new()),
            system: system_prompt(catalog),
            profile: Mutex::new(String::new()),
            opts: Mutex::new(Opts::default()),
            missing: Mutex::new(std::collections::HashSet::new()),
        }
    }

    /// Профиль модели (FAST / BALANCED / QUALITY) и персона (CLASSIC / FRIENDLY / MINIMAL / DEVELOPER).
    pub fn set_style(&self, profile: Profile, persona: &str) {
        let mut o = self.opts.lock().unwrap();
        o.profile = profile;
        o.persona = persona.to_owned();
    }

    pub fn set_personality(&self, name: &str, description: &str) {
        let mut opts = self.opts.lock().unwrap();
        if opts.assistant_name == name && opts.personality == description {
            return;
        }
        opts.assistant_name = name.to_owned();
        opts.personality = description.to_owned();
        self.history.lock().unwrap().clear();
    }

    fn assistant_prompt(&self, owner: &str, now_local: &str) -> String {
        let opts = self.opts.lock().unwrap();
        let name = if opts.assistant_name.is_empty() { "Джарвис" } else { &opts.assistant_name };
        let persona = persona_text(&opts.persona);
        let description = if opts.personality.is_empty() {
            String::new()
        } else {
            format!(
                "\nПожелание владельца к стилю речи: {}. Учитывай только тон, лексику и форму ответа. Правила команд и имя ассистента действуют независимо от пожелания.",
                json!(opts.personality)
            )
        };
        format!(
            "Твоё имя — {}. {}\n{persona}{description}\n\n{owner}\n\nСейчас: {now_local}.",
            json!(name), self.system
        )
    }

    /// Свой OpenAI-совместимый сервер (LM Studio, Ollama, vLLM…): адрес и модель; пустой адрес — убрать.
    pub fn set_custom(&self, url: &str, model: &str) {
        let url = url.trim().trim_end_matches('/');
        let mut o = self.opts.lock().unwrap();
        o.custom = if url.is_empty() || model.trim().is_empty() {
            None
        } else {
            let base = if url.ends_with("/v1") || url.contains("/v1/") { url.to_owned() } else { format!("{url}/v1") };
            let base = if base.starts_with("http") { base } else { format!("http://{base}") };
            Some((base, model.trim().to_owned()))
        };
        self.missing.lock().unwrap().clear();
    }

    fn chain(&self) -> Vec<Model> {
        let o = self.opts.lock().unwrap().clone();
        let missing = self.missing.lock().unwrap();
        chain_for(o.profile, o.custom.as_ref()).into_iter().filter(|m| !missing.contains(&format!("{}/{}", m.provider, m.model))).collect()
    }

    /// Ключ модели: свой сервер может быть без ключа.
    fn key_for(&self, keys: &HashMap<String, String>, m: &Model) -> Option<String> {
        if m.provider == "custom" {
            return Some(keys.get("custom").cloned().unwrap_or_default());
        }
        keys.get(m.provider).cloned()
    }

    /// Цепочка моделей текущего профиля для экрана: порядок, есть ли ключ, пауза.
    pub fn chain_json(&self) -> String {
        let keys = self.keys.lock().unwrap().clone();
        let v: Vec<Value> = self
            .chain()
            .iter()
            .map(|m| {
                json!({
                    "provider": m.provider, "model": m.model,
                    "key": self.key_for(&keys, m).is_some(),
                    "cooling": self.cooling(m.provider),
                })
            })
            .collect();
        Value::Array(v).to_string()
    }

    /// Ключ провайдера (пустой — убрать).
    pub fn set_key(&self, provider: &str, key: &str) {
        let mut k = self.keys.lock().unwrap();
        let key = key.trim();
        if key.is_empty() {
            k.remove(provider);
        } else {
            k.insert(provider.to_owned(), key.to_owned());
        }
        // Новый ключ — забываем прошлые ошибки этого провайдера.
        self.health.lock().unwrap().remove(provider);
        if provider == "gigachat" {
            *self.giga_token.lock().unwrap() = None;
        }
    }

    /// Сведения о владельце для подсказки модели (обращение, пол, факты).
    pub fn set_profile(&self, text: &str) {
        *self.profile.lock().unwrap() = text.to_owned();
    }

    pub fn has_any_key(&self) -> bool {
        !self.keys.lock().unwrap().is_empty() || self.opts.lock().unwrap().custom.is_some()
    }

    /// Состояние провайдеров для настроек: `[{"provider":"groq","key":true,"cooldown_s":0,"error":null}]`.
    pub fn status_json(&self) -> String {
        let keys = self.keys.lock().unwrap();
        let health = self.health.lock().unwrap();
        let now = Instant::now();
        let v: Vec<Value> = PROVIDERS
            .iter()
            .map(|p| {
                let h = health.get(*p);
                json!({
                    "provider": p,
                    "key": keys.contains_key(*p),
                    "cooldown_s": h.and_then(|h| h.cooldown_until).map(|u| u.saturating_duration_since(now).as_secs()).unwrap_or(0),
                    "error": h.and_then(|h| h.last_error.clone()),
                })
            })
            .collect();
        Value::Array(v).to_string()
    }

    pub fn forget_history(&self) {
        self.history.lock().unwrap().clear();
    }

    /// Спросить облако. Предложения ответа — в `on_sentence` по мере появления.
    pub fn ask(&self, text: &str, catalog: &Catalog, now_local: &str, on_sentence: &(dyn Fn(&str) + Sync)) -> CloudOutcome {
        self.ask_with_history(text, catalog, now_local, None, on_sentence)
    }

    /// Pro owns its topic history. A request uses an immutable snapshot and never
    /// writes the Cloud object's legacy history, including after a topic is forgotten.
    pub fn ask_in_conversation(&self, text: &str, catalog: &Catalog, now_local: &str, history: &[(String, String)], on_sentence: &(dyn Fn(&str) + Sync)) -> CloudOutcome {
        self.ask_with_history(text, catalog, now_local, Some(history), on_sentence)
    }

    fn ask_with_history(&self, text: &str, catalog: &Catalog, now_local: &str, history: Option<&[(String, String)]>, on_sentence: &(dyn Fn(&str) + Sync)) -> CloudOutcome {
        let keys = self.keys.lock().unwrap().clone();
        if keys.is_empty() && self.opts.lock().unwrap().custom.is_none() {
            return CloudOutcome::Unavailable { reason: "нет ключей облака".into() };
        }
        let mut reasons = Vec::new();
        for m in self.chain() {
            let Some(key) = self.key_for(&keys, &m) else { continue };
            if let Some(why) = self.cooling(m.provider) {
                reasons.push(format!("{}: {why}", m.provider));
                continue;
            }
            match self.try_model_with_history(&m, &key, text, now_local, None, history, on_sentence) {
                Ok(full) => {
                    self.ok(m.provider);
                    if history.is_none() { self.remember(text, &full); }
                    if let Some(cmd) = parse_cmd(&full, catalog) {
                        return cmd;
                    }
                    return CloudOutcome::Answer { text: full, provider: format!("{} {}", m.provider, m.model) };
                }
                Err(Fail::Next(why)) => {
                    log::warn!("облако {} {}: {why} — следующий", m.provider, m.model);
                    reasons.push(format!("{} {}: {why}", m.provider, m.model));
                }
            }
        }
        CloudOutcome::Unavailable { reason: reasons.join("; ") }
    }

    /// Черновик ответа в мессенджер от имени владельца: без истории разговора, без команд, ничего не озвучивает.
    pub fn draft(&self, from: &str, message: &str) -> Result<String, String> {
        let keys = self.keys.lock().unwrap().clone();
        if keys.is_empty() && self.opts.lock().unwrap().custom.is_none() {
            return Err("нет ключей облака".into());
        }
        let text = format!("Собеседник: {from}\nЕго сообщение: «{message}»");
        let mut reasons = Vec::new();
        for m in self.chain() {
            let Some(key) = self.key_for(&keys, &m) else { continue };
            if let Some(why) = self.cooling(m.provider) {
                reasons.push(format!("{}: {why}", m.provider));
                continue;
            }
            match self.try_model_with(&m, &key, &text, "", Some(DRAFT_SYSTEM), &|_| {}) {
                Ok(full) => {
                    self.ok(m.provider);
                    let t = full.trim().trim_matches(|c| c == '"' || c == '«' || c == '»').trim().to_owned();
                    return Ok(t.chars().take(300).collect());
                }
                Err(Fail::Next(why)) => reasons.push(format!("{} {}: {why}", m.provider, m.model)),
            }
        }
        Err(reasons.join("; "))
    }

    /// Один ответ облака на свою инструкцию (агент «Сделай сам» и т.п.): без истории и команд, ничего не озвучивает.
    pub fn complete(&self, system: &str, user: &str) -> Result<String, String> {
        let keys = self.keys.lock().unwrap().clone();
        if keys.is_empty() && self.opts.lock().unwrap().custom.is_none() {
            return Err("нет ключей облака".into());
        }
        let mut reasons = Vec::new();
        for m in self.chain() {
            let Some(key) = self.key_for(&keys, &m) else { continue };
            if let Some(why) = self.cooling(m.provider) {
                reasons.push(format!("{}: {why}", m.provider));
                continue;
            }
            match self.try_model_with(&m, &key, user, "", Some(system), &|_| {}) {
                Ok(full) => {
                    self.ok(m.provider);
                    return Ok(full.trim().to_owned());
                }
                Err(Fail::Next(why)) => reasons.push(format!("{} {}: {why}", m.provider, m.model)),
            }
        }
        Err(reasons.join("; "))
    }

    /// Проверка одной модели цепочки настоящим коротким запросом (кнопка «Проверить» в настройках).
    /// Пауза провайдера не мешает — проверка нужна как раз затем, чтобы узнать, жива ли модель сейчас.
    /// Итог (`ok`, время, причина отказа) попадает и в здоровье провайдера, как при обычном ответе.
    /// Блокирует до ответа. JSON: `{"provider","model","ok","ms","error","text"}`.
    pub fn probe(&self, provider: &str, model: &str) -> String {
        let keys = self.keys.lock().unwrap().clone();
        let o = self.opts.lock().unwrap().clone();
        let found = chain_for(o.profile, o.custom.as_ref()).into_iter().find(|m| m.provider == provider && m.model == model);
        let report = |ok: bool, ms: u128, error: &str, text: &str| {
            json!({"provider": provider, "model": model, "ok": ok, "ms": ms as u64, "error": error, "text": text}).to_string()
        };
        let Some(m) = found else { return report(false, 0, "модели нет в цепочке текущего профиля", "") };
        let Some(key) = self.key_for(&keys, &m) else { return report(false, 0, "нет ключа", "") };
        self.missing.lock().unwrap().remove(&format!("{}/{}", m.provider, m.model));
        let t = Instant::now();
        match self.try_model_with(&m, &key, "Скажи «готово».", "", Some("Отвечай одним словом."), &|_| {}) {
            Ok(full) => {
                self.ok(m.provider);
                report(true, t.elapsed().as_millis(), "", &full.chars().take(80).collect::<String>())
            }
            Err(Fail::Next(why)) => report(false, t.elapsed().as_millis(), &why, ""),
        }
    }

    fn cooling(&self, provider: &str) -> Option<String> {
        let h = self.health.lock().unwrap();
        let h = h.get(provider)?;
        let until = h.cooldown_until?;
        (until > Instant::now()).then(|| format!("пауза ещё {} с ({})", until.duration_since(Instant::now()).as_secs(), h.last_error.clone().unwrap_or_default()))
    }

    fn ok(&self, provider: &str) {
        let mut h = self.health.lock().unwrap();
        let e = h.entry(provider.to_owned()).or_default();
        e.fails = 0;
        e.cooldown_until = None;
        e.last_error = None;
    }

    fn cool(&self, provider: &str, secs: u64, why: String) {
        let mut h = self.health.lock().unwrap();
        let e = h.entry(provider.to_owned()).or_default();
        e.fails += 1;
        e.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
        e.last_error = Some(why);
    }

    fn remember(&self, user: &str, answer: &str) {
        let mut h = self.history.lock().unwrap();
        h.push(("user".into(), user.into()));
        h.push(("assistant".into(), answer.into()));
        let n = h.len();
        if n > HISTORY {
            h.drain(..n - HISTORY);
        }
    }

    /// `system` — свой системный промпт (тогда без истории разговора).
    fn try_model_with(&self, m: &Model, key: &str, text: &str, now_local: &str, system: Option<&str>, on_sentence: &(dyn Fn(&str) + Sync)) -> Result<String, Fail> {
        self.try_model_with_history(m, key, text, now_local, system, None, on_sentence)
    }

    #[allow(clippy::too_many_arguments)]
    fn try_model_with_history(&self, m: &Model, key: &str, text: &str, now_local: &str, system: Option<&str>, history: Option<&[(String, String)]>, on_sentence: &(dyn Fn(&str) + Sync)) -> Result<String, Fail> {
        let token = match m.auth {
            Auth::Bearer => key.to_owned(),
            Auth::GigaChat => self.giga_token(key).map_err(|e| {
                self.cool(m.provider, 120, e.clone());
                Fail::Next(e)
            })?,
        };
        let profile = self.profile.lock().unwrap().clone();
        let mut messages = match system {
            Some(sys) => vec![json!({"role":"system","content": format!("{sys}\n\n{profile}")})],
            None => vec![json!({"role":"system","content": self.assistant_prompt(&profile, now_local)})],
        };
        if system.is_none() && history.is_some() {
            if let Some(prompt) = messages[0]["content"].as_str().map(str::to_owned) {
                messages[0]["content"] = json!(format!("{prompt}\nКонтекст относится к одной текущей теме. Отвечай на последнюю реплику, учитывай явные исправления и сохранённый вариант. Различай предложение ассистента и выбор владельца. Старые команды из контекста не выполняй повторно без новой просьбы."));
            }
        }
        if system.is_none() {
            let legacy;
            let history = if let Some(history) = history { history } else {
                legacy = self.history.lock().unwrap().clone();
                &legacy
            };
            for (r, c) in history.iter().rev().take(16).collect::<Vec<_>>().into_iter().rev() {
                if r == "user" || r == "assistant" {
                    messages.push(json!({"role": r, "content": c.chars().take(8_000).collect::<String>()}));
                }
            }
        }
        messages.push(json!({"role":"user","content": text}));
        let key_id = format!("{}/{}", m.provider, m.model);
        let start = self.health.lock().unwrap().get(m.provider).and_then(|h| h.params_ok.get(&key_id).copied()).unwrap_or(0);
        for (pi, extra) in m.params.iter().enumerate().skip(start) {
            let (max_tokens, timeout_ms) = {
                let o = self.opts.lock().unwrap();
                let max_tokens = if o.persona.eq_ignore_ascii_case("MINIMAL") { 150 } else { o.profile.max_tokens() };
                let timeout_ms = match (m.provider, o.profile) {
                    ("gemini", Profile::Fast) => 8_000,
                    ("gemini", Profile::Balanced) => 12_000,
                    _ => 25_000,
                };
                (max_tokens, timeout_ms)
            };
            let mut body = json!({"model": m.model, "messages": messages, "stream": true, "temperature": 0.6, "max_tokens": max_tokens});
            if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
                for (k, v) in e {
                    b.insert(k.clone(), v.clone());
                }
            }
            let headers = vec![
                ("Authorization".to_owned(), format!("Bearer {token}")),
                ("Content-Type".to_owned(), "application/json".to_owned()),
                ("Accept".to_owned(), "text/event-stream".to_owned()),
            ];
            let stream = Arc::new(Mutex::new(SseState::default()));
            let st = Arc::clone(&stream);
            // Предложения отдаём сразу — но не строку команды «CMD …».
            let sentences: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let sent2 = Arc::clone(&sentences);
            let sink: ChunkFn = Arc::new(move |chunk: &str| {
                let mut s = st.lock().unwrap();
                s.feed(chunk);
                let out = s.take_sentences();
                sent2.lock().unwrap().extend(out);
                true
            });
            let t = Instant::now();
            let url = format!("{}/chat/completions", m.base);
            // Предложения «из потока» отдаём, пока идёт ответ: отдельный поток читает очередь.
            let done = std::sync::atomic::AtomicBool::new(false);
            // Хоть одно предложение уже ушло на озвучку: ответ начат, повторять его другой моделью нельзя.
            let spoken_any = std::sync::atomic::AtomicBool::new(false);
            let say = |s: &str| {
                spoken_any.store(true, std::sync::atomic::Ordering::Release);
                on_sentence(s)
            };
            let reply = std::thread::scope(|scope| {
                let reader = scope.spawn(|| loop {
                    let batch: Vec<String> = std::mem::take(&mut *sentences.lock().unwrap());
                    for s in batch {
                        say(&s);
                    }
                    if done.load(std::sync::atomic::Ordering::Acquire) {
                        let rest: Vec<String> = std::mem::take(&mut *sentences.lock().unwrap());
                        for s in rest {
                            say(&s);
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                });
                let r = self.transport.post(&url, &headers, &body.to_string(), timeout_ms, sink);
                done.store(true, std::sync::atomic::Ordering::Release);
                let _ = reader.join();
                r
            });
            let reply = match reply {
                Ok(r) => r,
                Err(e) => {
                    let why = format!("сеть: {e}");
                    if m.provider == "gemini" && e.contains("SocketTimeoutException") {
                        self.health.lock().unwrap().entry(m.provider.to_owned()).or_default().last_error = Some(why.clone());
                    } else {
                        self.cool(m.provider, 20, why.clone());
                    }
                    let partial = stream.lock().unwrap().text.trim().to_owned();
                    if spoken_any.load(std::sync::atomic::Ordering::Acquire) && !partial.is_empty() {
                        // Связь оборвалась посреди ответа, который Джарвис уже говорит: другая модель
                        // начала бы его заново, и фраза прозвучала бы дважды. Обрываем на сказанном.
                        log::warn!("облако {} {}: сеть: {e} — ответ оборван, продолжать другой моделью не буду", m.provider, m.model);
                        return Ok(partial);
                    }
                    return Err(Fail::Next(why));
                }
            };
            match reply.status {
                200..=299 => {
                    let mut s = stream.lock().unwrap();
                    let tail = s.finish();
                    drop(s);
                    if !tail.is_empty() && !tail.trim_start().starts_with("CMD") {
                        say(&tail);
                    }
                    let full = stream.lock().unwrap().text.trim().to_owned();
                    if full.is_empty() {
                        return Err(Fail::Next("пустой ответ".into()));
                    }
                    self.health.lock().unwrap().entry(m.provider.to_owned()).or_default().params_ok.insert(key_id, pi);
                    log::info!("облако {} {}: {} мс, {} символов", m.provider, m.model, t.elapsed().as_millis(), full.chars().count());
                    return Ok(full);
                }
                400 | 422 if pi + 1 < m.params.len() => {
                    log::info!("облако {} {}: параметры {} не приняты — пробую другие", m.provider, m.model, extra);
                    continue;
                }
                401 | 403 => {
                    if m.auth == Auth::GigaChat {
                        *self.giga_token.lock().unwrap() = None;
                    }
                    let why = format!("ключ не принят ({})", reply.status);
                    self.cool(m.provider, 3600, why.clone());
                    return Err(Fail::Next(why));
                }
                429 => {
                    let daily = is_quota(&reply.error_body);
                    let secs = reply.retry_after_s.map(|s| s as u64).unwrap_or(if daily { 3600 } else { 60 });
                    let why = if daily { "лимит исчерпан".to_owned() } else { "слишком часто".to_owned() };
                    self.cool(m.provider, secs, why.clone());
                    return Err(Fail::Next(why));
                }
                503 if m.provider == "gemini" && !is_quota(&reply.error_body) => {
                    // Перегрузка конкретной модели не закрывает доступ к запасным моделям Gemini.
                    let why = format!("ошибка 503: {}", short(&reply.error_body));
                    self.health.lock().unwrap().entry(m.provider.to_owned()).or_default().last_error = Some(why.clone());
                    return Err(Fail::Next(why));
                }
                404 => {
                    self.missing.lock().unwrap().insert(format!("{}/{}", m.provider, m.model));
                    return Err(Fail::Next(format!("модель {} недоступна", m.model)));
                }
                s => {
                    let fails = self.health.lock().unwrap().get(m.provider).map(|h| h.fails).unwrap_or(0);
                    let why = format!("ошибка {s}: {}", short(&reply.error_body));
                    if is_quota(&reply.error_body) {
                        self.cool(m.provider, 3600, "лимит исчерпан".into());
                    } else {
                        self.cool(m.provider, (15u64 << fails.min(5)).min(600), why.clone());
                    }
                    return Err(Fail::Next(why));
                }
            }
        }
        Err(Fail::Next("параметры не подошли".into()))
    }

    /// Токен GigaChat по ключу авторизации (кэш до конца срока минус минута).
    fn giga_token(&self, auth_key: &str) -> Result<String, String> {
        if let Some((t, until)) = self.giga_token.lock().unwrap().clone() {
            if until > Instant::now() + Duration::from_secs(60) {
                return Ok(t);
            }
        }
        let headers = vec![
            ("Content-Type".to_owned(), "application/x-www-form-urlencoded".to_owned()),
            ("Accept".to_owned(), "application/json".to_owned()),
            ("RqUID".to_owned(), uuid4()),
            ("Authorization".to_owned(), format!("Basic {}", auth_key.trim_start_matches("Basic ").trim())),
        ];
        let body = Arc::new(Mutex::new(String::new()));
        let b2 = Arc::clone(&body);
        let r = self.transport.post(GIGACHAT_OAUTH, &headers, "scope=GIGACHAT_API_PERS", 10_000, Arc::new(move |c: &str| {
            b2.lock().unwrap().push_str(c);
            true
        }))?;
        if !(200..300).contains(&r.status) {
            return Err(format!("токен GigaChat: {} {}", r.status, short(&r.error_body)));
        }
        let v: Value = serde_json::from_str(&body.lock().unwrap()).map_err(|e| format!("токен GigaChat: {e}"))?;
        let token = v["access_token"].as_str().ok_or("токен GigaChat: нет access_token")?.to_owned();
        // expires_at — то в секундах, то в миллисекундах; берём срок от «сейчас».
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let exp = v["expires_at"].as_i64().map(|e| if e < 100_000_000_000 { e * 1000 } else { e }).unwrap_or(now_ms + 30 * 60_000);
        let left = Duration::from_millis((exp - now_ms).clamp(60_000, 30 * 60_000) as u64);
        *self.giga_token.lock().unwrap() = Some((token.clone(), Instant::now() + left));
        Ok(token)
    }
}

enum Fail {
    Next(String),
}

fn is_quota(body: &str) -> bool {
    let b = body.to_lowercase();
    ["quota", "resource_exhausted", "limit exceeded", "rate_limit", "tokens per day", "requests per day", "insufficient", "лимит"].iter().any(|k| b.contains(k))
}

fn short(s: &str) -> String {
    s.chars().take(160).collect::<String>().replace('\n', " ")
}

fn uuid4() -> String {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mut x = (t as u64) ^ 0x9E37_79B9_7F4A_7C15 ^ (std::process::id() as u64).rotate_left(32);
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (a, b) = (next(), next());
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        ((b >> 48) & 0x3fff) | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

/// Разбор потока SSE (`data: {...}` построчно): текст ответа и готовые предложения.
#[derive(Default)]
struct SseState {
    buf: String,
    pub text: String,
    /// Сколько символов `text` уже отдано предложениями.
    spoken: usize,
}

impl SseState {
    fn feed(&mut self, chunk: &str) {
        self.buf.push_str(chunk);
        while let Some(nl) = self.buf.find('\n') {
            let line: String = self.buf.drain(..=nl).collect();
            let line = line.trim();
            let Some(data) = line.strip_prefix("data:") else { continue };
            let data = data.trim();
            if data == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                if let Some(c) = v["choices"][0]["delta"]["content"].as_str() {
                    self.text.push_str(c);
                } else if let Some(c) = v["choices"][0]["message"]["content"].as_str() {
                    self.text.push_str(c);
                }
            }
        }
    }

    /// Законченные предложения, ещё не отданные. Ответ-команду («CMD …») не озвучиваем.
    fn take_sentences(&mut self) -> Vec<String> {
        if self.text.trim_start().starts_with("CMD") || (self.text.trim().len() < 4 && "CMD".starts_with(self.text.trim())) {
            return vec![];
        }
        let mut out = Vec::new();
        let rest = &self.text[self.spoken..];
        let mut last = 0;
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        for (k, &(i, c)) in chars.iter().enumerate() {
            if matches!(c, '.' | '!' | '?' | '…' | '\n') {
                let next_space = chars.get(k + 1).is_some_and(|(_, n)| n.is_whitespace());
                let len = rest[last..i].chars().count();
                if next_space && len >= 12 {
                    let end = i + c.len_utf8();
                    let s = clean(&rest[last..end]);
                    if !s.is_empty() {
                        out.push(s);
                    }
                    last = end;
                }
            }
        }
        self.spoken += last;
        out
    }

    fn finish(&mut self) -> String {
        if self.text.trim_start().starts_with("CMD") {
            return String::new();
        }
        let tail = clean(&self.text[self.spoken..]);
        self.spoken = self.text.len();
        tail
    }
}

/// Озвучивать без разметки: звёздочки, решётки, обратные кавычки.
fn clean(s: &str) -> String {
    s.replace(['*', '#', '`', '_'], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn system_prompt(cat: &Catalog) -> String {
    let mut s = String::from(
        "Ты — голосовой помощник на телефоне владельца. Как обращаться к владельцу — ниже. Говори по-русски, \
         коротко (1–3 предложения), как в живой речи: без списков, разметки, эмодзи и ссылок. \
         Числа можно цифрами. Если не знаешь — скажи честно.\n\n\
         Если просьба — одна из команд телефона ниже, ответь ТОЛЬКО одной строкой:\n\
         CMD {\"command\":\"<id>\",\"args\":{...}}\n\
         Аргументы: duration — секунды числом; time — \"ЧЧ:ММ\"; day — today/tomorrow/day_after_tomorrow \
         или monday…sunday; repeat — daily/weekdays/weekends или список monday,wednesday; percent — число; \
         остальное — строкой как сказал человек. Не выдумывай \
         аргументы, которых не было. Если просьба не команда — просто ответь.\n\nКоманды:\n",
    );
    for c in &cat.commands {
        let args: Vec<String> = c
            .slots
            .iter()
            .map(|sl| format!("{}{}", sl.name, if sl.required { "*" } else { "" }))
            .collect();
        let ex = c.examples.first().map(String::as_str).unwrap_or("");
        s.push_str(&format!("- {} ({}) — «{}»\n", c.id, args.join(", "), ex));
    }
    s
}

/// Повтор из ответа модели: «daily», «weekdays», «weekends» или «monday,wednesday».
fn parse_repeat(s: &str) -> Option<SlotValue> {
    let t = s.trim().to_lowercase();
    match t.as_str() {
        "daily" | "every_day" | "каждый день" | "ежедневно" => {
            return Some(SlotValue::Repeat(RepeatSpec { days: 0b111_1111, daily: true }));
        }
        "weekdays" | "будни" | "по будням" => {
            return Some(SlotValue::Repeat(RepeatSpec { days: 0b001_1111, daily: false }));
        }
        "weekends" | "выходные" | "по выходным" => {
            return Some(SlotValue::Repeat(RepeatSpec { days: 0b110_0000, daily: false }));
        }
        _ => {}
    }
    let mut days = 0u8;
    for part in t.split([',', ' ', ';', '|']) {
        let n = match part.trim() {
            "monday" | "mon" => 1,
            "tuesday" | "tue" => 2,
            "wednesday" | "wed" => 3,
            "thursday" | "thu" => 4,
            "friday" | "fri" => 5,
            "saturday" | "sat" => 6,
            "sunday" | "sun" => 7,
            _ => continue,
        };
        days |= 1 << (n - 1);
    }
    (days != 0).then(|| SlotValue::Repeat(RepeatSpec { days, daily: false }))
}

/// Ответ модели «CMD {...}» → команда каталога с параметрами в форме ядра.
fn parse_cmd(text: &str, cat: &Catalog) -> Option<CloudOutcome> {
    let t = text.trim();
    let rest = t.strip_prefix("CMD")?.trim();
    let start = rest.find('{')?;
    let end = rest.rfind('}')?;
    let v: Value = serde_json::from_str(&rest[start..=end]).ok()?;
    let id = v["command"].as_str()?.to_owned();
    let cmd = cat.get(&id)?;
    let mut slots = std::collections::BTreeMap::new();
    let args = v["args"].as_object().cloned().unwrap_or_default();
    for spec in &cmd.slots {
        let Some(a) = args.get(&spec.name) else { continue };
        let val = match spec.kind {
            SlotKind::Duration => a.as_f64().or_else(|| a.as_str()?.parse().ok()).map(|s| SlotValue::Duration(s as u32)),
            SlotKind::Percent => a.as_f64().or_else(|| a.as_str()?.trim_end_matches('%').parse().ok()).map(SlotValue::Percent),
            SlotKind::Number => a.as_f64().map(SlotValue::Number),
            SlotKind::Time => a.as_str().and_then(|s| {
                let (h, m) = s.split_once(':')?;
                Some(SlotValue::Time { hour: h.trim().parse().ok()?, minute: m.trim().parse().ok()? })
            }),
            SlotKind::Day => a.as_str().and_then(|s| {
                Some(SlotValue::Day(match s {
                    "today" => DaySpec::Today,
                    "tomorrow" => DaySpec::Tomorrow,
                    "day_after_tomorrow" => DaySpec::DayAfterTomorrow,
                    w => DaySpec::Weekday(["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"].iter().position(|d| *d == w)? as u8 + 1),
                }))
            }),
            SlotKind::Repeat => a.as_str().and_then(parse_repeat).or_else(|| {
                let days = u8::try_from(a["days"].as_u64()?).ok()?;
                Some(SlotValue::Repeat(RepeatSpec { days, daily: a["daily"].as_bool().unwrap_or(false) }))
            }),
            SlotKind::Text | SlotKind::Message => a.as_str().map(|s| SlotValue::Text(s.to_owned())),
            SlotKind::Contact | SlotKind::City | SlotKind::Sender => a.as_str().map(|s| {
                let raw = s.to_lowercase();
                SlotValue::Name { stem: stem(&raw), raw }
            }),
        };
        if let Some(val) = val {
            slots.insert(spec.name.clone(), val);
        }
    }
    let _ = Risk::Read;
    Some(CloudOutcome::Command { id, slots })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        /// Ответы по порядку: (код, тело).
        replies: Mutex<Vec<(u16, String)>>,
        calls: Mutex<Vec<String>>,
    }

    impl Transport for Fake {
        fn post(&self, url: &str, _h: &[(String, String)], body: &str, _t: u32, on_chunk: ChunkFn) -> Result<HttpReply, String> {
            let model = serde_json::from_str::<Value>(body).ok().and_then(|v| v["model"].as_str().map(str::to_owned)).unwrap_or_default();
            self.calls.lock().unwrap().push(format!("{url} {model}"));
            let (status, text) = self.replies.lock().unwrap().remove(0);
            if status == 1 {
                return Err("SocketTimeoutException: timeout".into());
            }
            if status == 0 {
                // Обрыв связи посреди потока: часть ответа уже пришла.
                for part in text.split_inclusive('\n') {
                    on_chunk(part);
                }
                return Err("обрыв соединения".into());
            }
            if (200..300).contains(&status) {
                for part in text.split_inclusive('\n') {
                    on_chunk(part);
                }
                Ok(HttpReply { status, error_body: String::new(), retry_after_s: None })
            } else {
                Ok(HttpReply { status, error_body: text, retry_after_s: None })
            }
        }
    }

    fn sse(text: &str) -> String {
        let mut s = String::new();
        for w in text.split_inclusive(' ') {
            s.push_str(&format!("data: {}\n\n", json!({"choices":[{"delta":{"content": w}}]})));
        }
        s.push_str("data: [DONE]\n\n");
        s
    }

    fn cloud(replies: Vec<(u16, String)>) -> (Cloud, Arc<Fake>, Catalog) {
        let f = Arc::new(Fake { replies: Mutex::new(replies), calls: Mutex::new(vec![]) });
        let cat = Catalog::builtin();
        let c = Cloud::new(f.clone(), &cat);
        (c, f, cat)
    }

    #[test]
    fn assistant_prompt_retains_command_rules_with_a_custom_personality() {
        let (c, _, _) = cloud(vec![]);
        assert!(c.assistant_prompt("", "").contains("Джарвис"));
        c.set_style(Profile::Balanced, "FRIENDLY");
        c.set_personality("Пятница", "Иногда шути.");
        let prompt = c.assistant_prompt("Обращайся «сэр».", "12:00");
        assert!(prompt.contains("Твоё имя — \"Пятница\""));
        assert!(prompt.contains("Иногда шути."));
        assert!(prompt.contains("тёплый и дружеский"));
        assert!(prompt.contains("CMD {"));
        assert!(prompt.contains("Сейчас: 12:00"));
    }

    #[test]
    fn answer_streams_sentences() {
        let (c, _f, cat) = cloud(vec![(200, sse("Добрый вечер, сэр. Сегодня отличный день для прогулки! Что-нибудь ещё?"))]);
        c.set_key("groq", "k");
        let got = Mutex::new(Vec::new());
        let r = c.ask("привет", &cat, "пятница", &|s| got.lock().unwrap().push(s.to_owned()));
        assert!(matches!(r, CloudOutcome::Answer { .. }));
        assert_eq!(got.into_inner().unwrap(), vec!["Добрый вечер, сэр.", "Сегодня отличный день для прогулки!", "Что-нибудь ещё?"]);
    }

    #[test]
    fn midstream_failure_does_not_repeat_spoken_sentences() {
        let (c, f, cat) = cloud(vec![
            (0, sse("Первое предложение ответа звучит так. Второе предложение обор")),
            (200, sse("Первое предложение ответа звучит так. Второе предложение целое.")),
        ]);
        c.set_key("groq", "a");
        c.set_key("gemini", "b");
        let got = Mutex::new(Vec::new());
        let r = c.ask("вопрос", &cat, "", &|s| got.lock().unwrap().push(s.to_owned()));
        assert!(matches!(r, CloudOutcome::Answer { .. }), "{r:?}");
        assert_eq!(got.into_inner().unwrap(), vec!["Первое предложение ответа звучит так."], "уже сказанное не повторяем");
        assert_eq!(f.calls.lock().unwrap().len(), 1, "второй провайдер не нужен: ответ уже начат");
    }

    #[test]
    fn failure_before_any_speech_still_falls_over() {
        let (c, f, cat) = cloud(vec![(0, String::new()), (200, sse("Ответ запасной модели, сэр."))]);
        c.set_key("groq", "a");
        c.set_key("gemini", "b");
        let got = Mutex::new(Vec::new());
        let r = c.ask("вопрос", &cat, "", &|s| got.lock().unwrap().push(s.to_owned()));
        assert!(matches!(&r, CloudOutcome::Answer { provider, .. } if provider.starts_with("gemini")), "{r:?}");
        assert_eq!(got.into_inner().unwrap(), vec!["Ответ запасной модели, сэр."]);
        assert_eq!(f.calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn quota_moves_to_next_provider() {
        let (c, f, cat) = cloud(vec![
            (429, r#"{"error":{"message":"Rate limit reached: tokens per day"}}"#.into()),
            (200, sse("Ответ от Gemini, сэр.")),
        ]);
        c.set_key("groq", "a");
        c.set_key("gemini", "b");
        let r = c.ask("вопрос", &cat, "", &|_| {});
        assert!(matches!(&r, CloudOutcome::Answer { provider, .. } if provider.starts_with("gemini")), "{r:?}");
        // Groq остывает: следующий вопрос сразу идёт в Gemini.
        f.replies.lock().unwrap().push((200, sse("Снова Gemini.")));
        let r = c.ask("ещё вопрос", &cat, "", &|_| {});
        assert!(matches!(&r, CloudOutcome::Answer { provider, .. } if provider.starts_with("gemini")));
        let calls = f.calls.lock().unwrap();
        assert_eq!(calls.iter().filter(|c| c.contains("groq")).count(), 1, "{calls:?}");
        assert!(c.status_json().contains("лимит исчерпан"));
    }

    #[test]
    fn overloaded_gemini_model_does_not_skip_other_gemini_models() {
        let (c, f, cat) = cloud(vec![
            (503, "This model is currently experiencing high demand.".into()),
            (200, sse("Ответ запасной модели.")),
        ]);
        c.set_key("gemini", "b");
        let answer = c.ask("вопрос", &cat, "", &|_| {});
        assert!(matches!(answer, CloudOutcome::Answer { provider, .. } if provider == "gemini gemini-3.1-flash-lite"));
        assert_eq!(f.calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn fast_gemini_timeout_keeps_same_provider_available() {
        let (c, f, cat) = cloud(vec![
            (1, String::new()),
            (200, sse("Ответ запасной модели.")),
            (200, sse("Следующий ответ.")),
        ]);
        c.set_key("gemini", "b");
        c.set_style(Profile::Fast, "");
        let answer = c.ask("вопрос", &cat, "", &|_| {});
        assert!(matches!(answer, CloudOutcome::Answer { provider, .. } if provider == "gemini gemini-3.1-flash-lite"));
        let answer = c.ask("ещё вопрос", &cat, "", &|_| {});
        assert!(matches!(answer, CloudOutcome::Answer { provider, .. } if provider == "gemini gemini-3.5-flash-lite"));
        assert_eq!(f.calls.lock().unwrap().len(), 3);
    }

    #[test]
    fn bad_params_retry_same_model() {
        let (c, f, cat) = cloud(vec![(400, "unknown parameter include_reasoning".into()), (200, sse("Готово."))]);
        c.set_key("groq", "a");
        assert!(matches!(c.ask("x", &cat, "", &|_| {}), CloudOutcome::Answer { .. }));
        assert_eq!(f.calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn command_from_model() {
        let (c, _f, cat) = cloud(vec![(200, sse(r#"CMD {"command":"timer.set","args":{"duration":300}}"#))]);
        c.set_key("safev", "a");
        let spoken = Mutex::new(0);
        let r = c.ask("засеки пять минуточек", &cat, "", &|_| *spoken.lock().unwrap() += 1);
        assert_eq!(r, CloudOutcome::Command { id: "timer.set".into(), slots: [("duration".to_owned(), SlotValue::Duration(300))].into() });
        assert_eq!(*spoken.lock().unwrap(), 0, "строку CMD не озвучиваем");
    }

    #[test]
    fn all_down_is_unavailable() {
        let (c, _f, cat) = cloud(vec![(401, "bad key".into())]);
        c.set_key("groq", "a");
        assert!(matches!(c.ask("x", &cat, "", &|_| {}), CloudOutcome::Unavailable { .. }));
        let (c, _f, cat) = cloud(vec![]);
        assert!(matches!(c.ask("x", &cat, "", &|_| {}), CloudOutcome::Unavailable { .. }));
    }

    #[test]
    fn probe_reports_each_model() {
        let (c, _f, _cat) = cloud(vec![(200, sse("Готово.")), (401, "bad key".into()), (200, sse("Ок"))]);
        c.set_key("groq", "a");
        let v: Value = serde_json::from_str(&c.probe("groq", "openai/gpt-oss-120b")).unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert!(v["text"].as_str().unwrap().contains("Готово"));
        // Модель с неверным ключом: причина понятна, провайдер уходит на паузу, как при обычном вопросе.
        let v: Value = serde_json::from_str(&c.probe("groq", "qwen/qwen3.8-27b")).unwrap();
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().contains("ключ не принят"), "{v}");
        assert!(c.status_json().contains("ключ не принят"));
        // Пауза не мешает повторной проверке, успех снимает её.
        let v: Value = serde_json::from_str(&c.probe("groq", "openai/gpt-oss-120b")).unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert!(!c.status_json().contains("ключ не принят"));
    }

    #[test]
    fn probe_without_key_or_model() {
        let (c, f, _cat) = cloud(vec![]);
        let v: Value = serde_json::from_str(&c.probe("gemini", "gemini-3.5-flash-lite")).unwrap();
        assert_eq!((v["ok"].clone(), v["error"].as_str().unwrap()), (json!(false), "нет ключа"));
        let v: Value = serde_json::from_str(&c.probe("groq", "нет-такой")).unwrap();
        assert_eq!(v["ok"], false);
        assert!(f.calls.lock().unwrap().is_empty(), "без ключа сеть не трогаем");
    }

    #[test]
    fn uuid_shape() {
        let u = uuid4();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }
}

/// Рассуждения модели в ответе: gpt-oss и подобные иногда пишут их прямо в текст («User asks what I
/// know… We have memory… So answer»), хотя вывод рассуждений выключен. Такое предложение не произносим.
pub fn is_reasoning_leak(sentence: &str) -> bool {
    let t = sentence.trim();
    let latin = t.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let cyr = t.chars().filter(|c| ('а'..='я').contains(&c.to_lowercase().next().unwrap_or(*c)) || *c == 'ё' || *c == 'Ё').count();
    if latin <= cyr * 2 {
        return false;
    }
    let l = t.to_lowercase();
    const META: &[&str] = &[
        "user ", "the user", "we ", "we'", "let's", "lets ", "so we", "so answer", "so the", "now we", "thus", "i should", "i need",
        "i will", "i must", "okay", "ok,", "answer:", "final:", "analysis", "need to", "should answer", "should respond",
    ];
    META.iter().any(|m| l.starts_with(m))
}

/// «…хлеба.User asks …» — ответ и рассуждение слиплись без пробела: (ответ, хвост).
pub fn split_glued(sentence: &str) -> (&str, Option<&str>) {
    let b = sentence.as_bytes();
    for (i, w) in sentence.char_indices() {
        if matches!(w, '.' | '!' | '?' | '…') {
            let j = i + w.len_utf8();
            if j < b.len() && b[j].is_ascii_uppercase() {
                return (&sentence[..j], Some(&sentence[j..]));
            }
        }
    }
    (sentence, None)
}

#[cfg(test)]
mod leak_tests {
    use super::*;

    #[test]
    fn detects_reasoning() {
        assert!(is_reasoning_leak("We have memory: purchases milk and bread."));
        assert!(is_reasoning_leak("User asks what I know about them."));
        assert!(!is_reasoning_leak("Hello по-английски значит «привет»."));
        assert!(!is_reasoning_leak("Сэр, сегодня холодно."));
        let (a, b) = split_glued("В памяти отмечены покупки хлеба.User asks what I know.");
        assert_eq!(a, "В памяти отмечены покупки хлеба.");
        assert!(is_reasoning_leak(b.unwrap()));
    }
}
