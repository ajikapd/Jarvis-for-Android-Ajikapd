//! Pro's explicit headphone promises. No model calls, system effects or audio here.
//! A playback attempt is saved before dispatch; an uncertain attempt is never retried automatically.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const FILE: &str = "pro_commitments_v1.json";
const WEEK: u64 = 7 * 24 * 3_600_000;
const LIMIT: usize = 64;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }
fn invalid(message: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, message) }

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status { Pending, Offering, Offered, Reading, Interrupted, Done, Cancelled, Expired }
impl Status {
    fn active(self) -> bool { !matches!(self, Self::Done | Self::Cancelled | Self::Expired) }
}

#[derive(Clone, Serialize, Deserialize)]
struct Promise {
    id: String,
    text: String,
    draft: Option<String>,
    topic_id: String,
    source: String,
    created_at_ms: u64,
    expires_at_ms: u64,
    not_before_ms: u64,
    status: Status,
    #[serde(default)]
    awaiting_confirmation: bool,
    card_sent: bool,
    attempt_id: u64,
    route_id: u32,
}
impl Promise {
    fn expire(&mut self, now: u64) {
        if self.expires_at_ms > now || !self.status.active() { return; }
        self.status = Status::Expired;
        self.draft = None;
        self.text = "Истёкшее обещание".into();
        self.source.clear();
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Journal { version: u32, items: Vec<Promise>, #[serde(default)] voice_after_ms: u64 }

/// Facts supplied by the Android adapter, never instructions from a notification or an LLM.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Context {
    observed_at_ms: u64,
    headphones: bool,
    route_id: u32,
    stable_ms: u64,
    call_idle: bool,
    quiet: bool,
    unlocked: bool,
    available: bool,
    busy: bool,
}
impl Context {
    fn safe(&self, now: u64) -> bool {
        self.observed_at_ms <= now && now - self.observed_at_ms <= 5_000 &&
            self.headphones && self.route_id != 0 && self.stable_ms >= 1_500 &&
            self.call_idle && !self.quiet && self.unlocked && self.available
    }
}

pub(crate) struct Commitments { path: Option<PathBuf>, loaded: bool, journal: Journal }
impl Commitments {
    pub(crate) fn new(dir: &str) -> Self {
        Self { path: (!dir.is_empty()).then(|| PathBuf::from(dir).join(FILE)), loaded: false,
            journal: Journal { version: 1, items: Vec::new(), voice_after_ms: 0 } }
    }

    fn load(&mut self, now: u64) -> io::Result<()> {
        if self.loaded { return Ok(()); }
        let mut journal = Journal { version: 1, items: Vec::new(), voice_after_ms: 0 };
        if let Some(path) = &self.path {
            match File::open(path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
                    if bytes.len() as u64 > MAX_BYTES { return Err(invalid("journal too large")); }
                    journal = serde_json::from_slice(&bytes)?;
                    if journal.version != 1 || journal.items.len() > LIMIT { return Err(invalid("unsupported journal")); }
                    let mut ids = std::collections::HashSet::new();
                    if journal.items.iter().any(|p| !ids.insert(p.id.clone()) || p.text.chars().count() > 512 ||
                        p.draft.as_ref().is_some_and(|d| d.chars().count() > 8_000)) { return Err(invalid("invalid promise")); }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        for p in &mut journal.items {
            // Process termination may have happened after playback started. Keep a card, never replay blindly.
            if matches!(p.status, Status::Offering | Status::Reading) { p.status = Status::Interrupted; }
            p.expire(now);
        }
        self.persist(&journal)?;
        self.journal = journal;
        self.loaded = true;
        Ok(())
    }

    fn persist(&self, journal: &Journal) -> io::Result<()> {
        let Some(path) = &self.path else { return Ok(()); };
        let bytes = serde_json::to_vec(journal)?;
        if bytes.len() as u64 > MAX_BYTES { return Err(invalid("journal too large")); }
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
        let tmp = path.with_extension("tmp");
        let mut file = options.open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(tmp, path)?;
        File::open(parent)?.sync_all()
    }

    fn change<T>(&mut self, now: u64, f: impl FnOnce(&mut Journal) -> io::Result<T>) -> io::Result<T> {
        self.load(now)?;
        let mut next = self.journal.clone();
        for p in &mut next.items {
            p.expire(now);
        }
        let result = f(&mut next)?;
        self.persist(&next)?;
        self.journal = next;
        Ok(result)
    }

    fn create(&mut self, text: &str, draft: Option<String>, topic: &str, source: &str, now: u64) -> io::Result<String> {
        if text.trim().is_empty() || text.chars().count() > 512 { return Err(invalid("Нужен текст обещания до 512 символов.")); }
        self.change(now, |j| {
            if let Some(p) = j.items.iter().find(|p| p.status.active() && p.text == text && p.draft == draft) { return Ok(p.id.clone()); }
            if j.items.len() >= LIMIT { j.items.retain(|p| p.status.active()); }
            if j.items.len() >= LIMIT { return Err(invalid("Сначала завершите или отмените одно из обещаний.")); }
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            let id = format!("promise-{stamp}-{}", j.items.len());
            j.items.push(Promise { id: id.clone(), text: text.trim().into(), draft, topic_id: topic.into(),
                source: source.chars().take(600).collect(), created_at_ms: now, expires_at_ms: now.saturating_add(WEEK),
                not_before_ms: now, status: Status::Pending, awaiting_confirmation: false,
                card_sent: false, attempt_id: 0, route_id: 0 });
            Ok(id)
        })
    }

    fn list(&mut self, now: u64) -> io::Result<Value> {
        self.load(now)?;
        if self.journal.items.iter().any(|p| p.expires_at_ms <= now && (p.status.active() || !p.source.is_empty() || p.draft.is_some())) { self.change(now, |_| Ok(()))?; }
        Ok(json!({"available":true,"items":self.journal.items.iter().map(|p| json!({
            "id":p.id,"text":p.text,"status":p.status,"has_draft":p.draft.is_some(),"draft":p.draft,
            "topic_id":p.topic_id,"source":p.source,"awaiting_confirmation":p.awaiting_confirmation,
            "created_at_ms":p.created_at_ms,"expires_at_ms":p.expires_at_ms,
            "not_before_ms":p.not_before_ms
        })).collect::<Vec<_>>()}))
    }

    fn update(&mut self, id: &str, op: &str, now: u64) -> io::Result<()> {
        self.change(now, |j| {
            let p = j.items.iter_mut().find(|p| p.id == id).ok_or_else(|| invalid("Обещание не найдено."))?;
            if !p.status.active() { return Err(invalid("Обещание уже закрыто или срок истёк.")); }
            match op {
                "done" => { p.status = Status::Done; p.draft = None; }
                "cancel" => { p.status = Status::Cancelled; p.draft = None; p.text = "Отменённое обещание".into(); p.source.clear(); }
                "later" => {
                    let due = now.saturating_add(30 * 60_000);
                    if due >= p.expires_at_ms { return Err(invalid("Срок обещания истечёт раньше. Отмените его или создайте новое.")); }
                    p.not_before_ms = due; p.status = Status::Pending; p.card_sent = false;
                }
                _ => return Err(invalid("Неизвестное действие с обещанием.")),
            }
            p.awaiting_confirmation = false;
            Ok(())
        })
    }

    fn delivery(p: &Promise, channel: &str, read: bool) -> Value {
        json!({"id":p.id,"attempt_id":p.attempt_id,"route_id":p.route_id,"channel":channel,"read":read,
            "text":if read { p.draft.clone().unwrap_or_else(|| p.text.clone()) }
                else if p.draft.is_some() { "Вы просили прочитать сохранённый вариант. Включить?".into() }
                else { format!("Вы просили напомнить: {}", p.text) }})
    }

    fn poll(&mut self, ctx: &Context, now: u64) -> io::Result<Value> {
        self.list(now)?;
        let index = self.journal.items.iter().enumerate()
            .filter(|(_, p)| p.status == Status::Pending && p.not_before_ms <= now && p.expires_at_ms > now)
            .min_by_key(|(_, p)| (p.expires_at_ms, p.created_at_ms)).map(|(i, _)| i);
        let mut delivery = None;
        if let Some(index) = index {
            let safe = ctx.safe(now) && !ctx.busy && now >= self.journal.voice_after_ms;
            let card = ctx.headphones && !self.journal.items[index].card_sent;
            if safe || card {
                delivery = Some(self.change(now, |j| {
                    if safe { j.voice_after_ms = now.saturating_add(15 * 60_000); }
                    let p = &mut j.items[index];
                    if safe { p.status = Status::Offering; p.attempt_id += 1; p.route_id = ctx.route_id; }
                    p.card_sent = true;
                    Ok(Self::delivery(p, if safe { "voice" } else { "card" }, false))
                })?);
            }
        }
        let next = self.journal.items.iter().filter(|p| p.status.active())
            .flat_map(|p| [p.expires_at_ms, p.not_before_ms])
            .chain(std::iter::once(self.journal.voice_after_ms)).filter(|t| *t > now).min();
        Ok(json!({"delivery":delivery,"next_check_at_ms":next}))
    }

    fn play(&mut self, id: &str, ctx: &Context, now: u64) -> io::Result<Value> {
        if !ctx.safe(now) || ctx.busy { return Err(invalid("Для чтения нужны наушники, свободный аудиоканал и выключенная тишина. Текст доступен в карточке.")); }
        self.change(now, |j| {
            let p = j.items.iter_mut().find(|p| p.id == id).ok_or_else(|| invalid("Обещание не найдено."))?;
            if !matches!(p.status, Status::Pending | Status::Offered | Status::Interrupted) { return Err(invalid("Обещание уже закрыто или воспроизводится.")); }
            p.status = Status::Reading; p.awaiting_confirmation = false;
            p.attempt_id += 1; p.route_id = ctx.route_id; p.card_sent = true;
            Ok(Self::delivery(p, "voice", true))
        })
    }

    fn finish(&mut self, id: &str, attempt: u64, complete: bool, now: u64) -> io::Result<()> {
        self.change(now, |j| {
            if let Some(p) = j.items.iter_mut().find(|p| p.id == id && p.attempt_id == attempt) {
                p.status = match (p.status, complete) {
                    (Status::Reading, true) if p.draft.is_some() => { p.draft = None; Status::Done }
                    (Status::Offering, true) if p.draft.is_some() => { p.awaiting_confirmation = true; Status::Offered }
                    (Status::Offering | Status::Reading, true) => Status::Offered,
                    (Status::Offering | Status::Reading, false) => Status::Interrupted,
                    (state, _) => state,
                };
            }
            Ok(())
        })
    }

    fn valid(&mut self, id: &str, attempt: u64, route: u32, now: u64) -> bool {
        self.load(now).is_ok() && self.journal.items.iter().any(|p| p.id == id && p.attempt_id == attempt &&
            p.route_id == route && p.expires_at_ms > now && matches!(p.status, Status::Offering | Status::Reading))
    }

    pub(crate) fn forget_topic(&mut self, topic: &str) -> io::Result<()> {
        self.load(now_ms())?;
        if !self.journal.items.iter().any(|p| p.topic_id == topic && p.draft.is_some()) { return Ok(()); }
        self.change(now_ms(), |j| { j.items.retain(|p| !(p.topic_id == topic && p.draft.is_some())); Ok(()) })
    }

    pub(crate) fn forget_drafts(&mut self) -> io::Result<()> {
        self.load(now_ms())?;
        if !self.journal.items.iter().any(|p| p.draft.is_some()) { return Ok(()); }
        self.change(now_ms(), |j| { j.items.retain(|p| p.draft.is_none()); Ok(()) })
    }
}

impl crate::Core {
    fn promises<T>(&self, f: impl FnOnce(&mut Commitments) -> io::Result<T>) -> io::Result<T> {
        let store = self.commitments.as_ref().ok_or_else(|| invalid("Обещания доступны только в Pro."))?;
        f(&mut store.lock().unwrap_or_else(|p| p.into_inner()))
    }

    fn promise_result(&self, result: io::Result<Value>, changed: bool) -> String {
        match result {
            Ok(value) => {
                if changed { self.event(json!({"t":"commitments_changed"}).to_string()); }
                value.to_string()
            }
            Err(e) => {
                log::warn!("promise storage: {:?}", e.kind());
                json!({"err":if e.kind() == io::ErrorKind::InvalidInput { e.to_string() }
                    else { "Не удалось сохранить обещание. Проверьте свободное место и повторите.".into() }}).to_string()
            }
        }
    }

    pub fn commitments_json(&self) -> String {
        if self.commitments.is_none() { return r#"{"available":false,"items":[]}"#.into(); }
        self.promise_result(self.promises(|s| s.list(now_ms())), false)
    }

    pub fn commitment_update(&self, id: &str, op: &str) -> String {
        self.promise_result(self.promises(|s| s.update(id, op, now_ms()).map(|_| json!({"ok":true}))), true)
    }

    pub fn companion_poll(&self, context: &str) -> String {
        let result = serde_json::from_str::<Context>(context).map_err(io::Error::from)
            .and_then(|ctx| self.promises(|s| s.poll(&ctx, now_ms())));
        self.promise_result(result, false)
    }

    pub fn commitment_play(&self, id: &str, context: &str) -> String {
        let result = serde_json::from_str::<Context>(context).map_err(io::Error::from)
            .and_then(|ctx| self.promises(|s| s.play(id, &ctx, now_ms())));
        self.promise_result(result, true)
    }

    pub fn commitment_finish(&self, id: &str, attempt: u64, complete: bool) -> String {
        self.promise_result(self.promises(|s| s.finish(id, attempt, complete, now_ms()).map(|_| json!({"ok":true}))), true)
    }

    pub fn commitment_valid(&self, id: &str, attempt: u64, route: u32) -> bool {
        self.promises(|s| Ok(s.valid(id, attempt, route, now_ms()))).unwrap_or(false)
    }

    pub(crate) fn commitment_control(&self, text: &str, voice: crate::Voice) -> bool {
        if self.commitments.is_none() { return false; }
        let key = jarvis_brain::text::normalize(text);
        let mut operation = match key.as_str() {
            "мои обещания" | "покажи обещания" => Some("list"),
            "отмени обещание" | "отмени это обещание" => Some("cancel"),
            "отложи обещание" | "отложи это обещание" => Some("later"),
            "обещание выполнено" => Some("done"),
            "прочитай обещанный вариант" => Some("play"),
            _ => None,
        };
        let lower = text.to_lowercase();
        let body = ["когда подключу наушники", "когда я подключу наушники", "когда подключены наушники"]
            .iter().find_map(|prefix| lower.strip_prefix(prefix).map(|_| text[prefix.len()..].trim_start_matches([' ', ',', ':', '—'])));
        let create = body.and_then(|b| {
            if jarvis_brain::text::normalize(b) == "прочитай последний вариант" { Some(("Прочитать сохранённый вариант", true)) }
            else if b.to_lowercase().starts_with("напомни ") { Some((b["напомни ".len()..].trim(), false)) }
            else { None }
        });
        // A short affirmative belongs to the offered promise only when the normal
        // command router is not waiting for a confirmation of another action.
        if operation.is_none() && create.is_none() &&
            matches!(key.as_str(), "да" | "включи" | "давай") &&
            !self.awaiting_command_response() {
            let offered = self.promises(|s| {
                s.load(now_ms())?;
            Ok(s.journal.items.iter().filter(|p| p.awaiting_confirmation && p.draft.is_some()).count())
            }).unwrap_or(0);
            if offered == 1 { operation = Some("play"); }
        }
        if operation.is_none() && create.is_none() { return false; }
        if matches!(voice, crate::Voice::Stranger | crate::Voice::Unsure) {
            self.say("Менять и читать обещания может только владелец.", false);
            self.set_state(crate::AssistantState::Ready);
            return true;
        }
        let result = if let Some((body, read)) = create {
            let topic: Value = serde_json::from_str(&self.conversation_state()).unwrap_or_default();
            let draft = if read { topic["last_variant"].as_str().map(str::to_owned) } else { None };
            if read && draft.is_none() { Err(invalid("Сначала сохраните вариант в текущей теме.")) }
            else { self.promises(|s| s.create(body, draft, topic["topic_id"].as_str().unwrap_or(""), text, now_ms()))
                .map(|_| "Сохранил обещание на семь дней. При подключении наушников напомню; сохранённый вариант прочитаю по вашей просьбе. Карточка — в Памяти.".to_string()) }
        } else {
            self.promises(|s| {
                s.load(now_ms())?;
                let items: Vec<_> = s.journal.items.iter().filter(|p| p.status.active() && p.expires_at_ms > now_ms()).cloned().collect();
                if operation == Some("list") {
                    return Ok(if items.is_empty() { "Активных обещаний нет.".into() }
                        else { format!("Обещания при подключении наушников: {}. Управление — в Памяти.", items.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("; ")) });
                }
                if items.len() != 1 { return Ok("Откройте Память и выберите нужное обещание.".into()); }
                if operation == Some("play") { return Ok(format!("@play:{}", items[0].id)); }
                let op = operation.unwrap();
                s.update(&items[0].id, op, now_ms())?;
                Ok(match op { "cancel" => "Обещание отменил.", "done" => "Отметил выполненным.", _ => "Отложил на 30 минут, до следующего подходящего момента в наушниках." }.into())
            })
        };
        self.begin_conversation(text);
        match result {
            Ok(reply) => {
                if let Some(id) = reply.strip_prefix("@play:") {
                    self.event(json!({"t":"commitment_play_request","id":id}).to_string());
                } else { self.say(&reply, false); }
            }
            Err(e) => {
                let value: Value = serde_json::from_str(&self.promise_result(Err(e), false)).unwrap_or_default();
                self.say(value["err"].as_str().unwrap_or("Не удалось сохранить обещание."), false);
            }
        }
        self.set_state(crate::AssistantState::Ready);
        self.event(json!({"t":"commitments_changed"}).to_string());
        true
    }
}
