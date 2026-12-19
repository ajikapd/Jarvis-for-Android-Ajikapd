//! The current Pro conversation. Android displays this journal; cloud context is a
//! bounded projection of it. Nothing is loaded or written until Pro enables storage.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) const FILE: &str = "pro_conversation_v1.json";
const MAX_TURNS: usize = 60;
const MAX_TEXT: usize = 8_000;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const RETENTION_MS: u64 = 30 * 24 * 3_600_000;

#[derive(Clone, Serialize, Deserialize)]
struct Turn {
    id: u64,
    at_ms: u64,
    user: String,
    assistant: String,
    control: bool,
    question: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Draft {
    text: String,
    source: String,
    at_ms: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Topic {
    version: u32,
    id: String,
    title: String,
    next_turn: u64,
    turns: Vec<Turn>,
    drafts: Vec<Draft>,
}

impl Topic {
    fn new(title: &str) -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        Self {
            version: 1, id: format!("topic-{stamp}-{}", std::process::id()),
            title: title.chars().take(80).collect(), next_turn: 1,
            turns: Vec::new(), drafts: Vec::new(),
        }
    }

    fn prune(&mut self, now: u64) {
        let had_content = !self.turns.is_empty() || !self.drafts.is_empty();
        self.turns.retain(|t| now.saturating_sub(t.at_ms) <= RETENTION_MS);
        self.drafts.retain(|d| now.saturating_sub(d.at_ms) <= RETENTION_MS);
        let remove = self.turns.len().saturating_sub(MAX_TURNS);
        self.turns.drain(..remove);
        let remove = self.drafts.len().saturating_sub(10);
        self.drafts.drain(..remove);
        for t in &mut self.turns {
            t.user = bounded(&t.user);
            t.assistant = bounded(&t.assistant);
        }
        for d in &mut self.drafts { d.text = bounded(&d.text); }
        if had_content && self.turns.is_empty() && self.drafts.is_empty() { self.title.clear(); }
    }
}

#[derive(Clone)]
pub(crate) struct Conversation {
    path: Option<PathBuf>,
    enabled: bool,
    configured: bool,
    generation: u64,
    current_turn: Option<u64>,
    topic: Topic,
}

impl Conversation {
    pub(crate) fn new(data_dir: &str) -> Self {
        Self {
            path: (!data_dir.is_empty()).then(|| PathBuf::from(data_dir).join(FILE)),
            enabled: false, configured: false, generation: 0, current_turn: None, topic: Topic::new(""),
        }
    }

    pub(crate) fn configure(&mut self, enabled: bool) -> io::Result<()> {
        if self.configured && self.enabled == enabled { return Ok(()); }
        let mut next = self.clone();
        if enabled && !self.configured {
            if let Some(path) = &self.path {
                match File::open(path) {
                    Ok(file) => {
                        let mut bytes = Vec::new();
                        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
                        if bytes.len() as u64 > MAX_BYTES {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "conversation too large"));
                        }
                        let mut topic: Topic = serde_json::from_slice(&bytes)?;
                        if topic.version != 1 {
                            return Err(io::Error::new(io::ErrorKind::InvalidData, "unsupported conversation version"));
                        }
                        topic.prune(now_ms());
                        topic.title = topic.title.chars().take(80).collect();
                        topic.next_turn = topic.next_turn.max(topic.turns.iter().map(|t| t.id).max().unwrap_or(0).saturating_add(1));
                        next.topic = topic;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if !enabled { next.remove_file()?; }
        next.enabled = enabled;
        next.configured = true;
        // Persist pruning, including expiry, without waiting for a new utterance.
        // Storage preferences do not cancel the active conversational turn.
        next.save()?;
        *self = next;
        Ok(())
    }

    pub(crate) fn generation(&self) -> u64 { self.generation }

    pub(crate) fn begin(&mut self, text: &str, control: bool) -> io::Result<u64> {
        self.generation += 1;
        self.topic.prune(now_ms());
        if !control && self.topic.title.is_empty() {
            self.topic.title = text.chars().take(80).collect();
        }
        if !control {
            if let Some(last) = self.topic.turns.iter_mut().rev().find(|t| !t.control) { last.question = false; }
        }
        self.topic.turns.push(Turn {
            id: self.topic.next_turn, at_ms: now_ms(), user: bounded(text),
            assistant: String::new(), control, question: false,
        });
        self.current_turn = Some(self.topic.next_turn);
        self.topic.next_turn += 1;
        self.topic.prune(now_ms());
        self.save()?;
        Ok(self.generation)
    }

    pub(crate) fn reply(&mut self, generation: u64, text: &str, listen: bool) -> io::Result<Option<String>> {
        if generation != self.generation { return Ok(None); }
        let Some(last) = self.topic.turns.iter_mut().find(|t| Some(t.id) == self.current_turn) else { return Ok(Some(text.to_owned())); };
        if !last.assistant.is_empty() { last.assistant.push(' '); }
        last.assistant.push_str(text);
        last.assistant = bounded(&last.assistant);
        last.question = listen || last.assistant.trim_end().ends_with('?');
        let full = last.assistant.clone();
        self.save()?;
        Ok(Some(full))
    }

    pub(crate) fn reset(&mut self, title: &str, forget: bool) -> io::Result<()> {
        if forget { self.remove_file()?; }
        let old = std::mem::replace(&mut self.topic, Topic::new(title));
        self.generation += 1;
        if !forget {
            if let Err(error) = self.save() {
                self.topic = old;
                self.generation -= 1;
                return Err(error);
            }
        }
        self.current_turn = None;
        Ok(())
    }

    pub(crate) fn save_draft(&mut self, text: &str, source: &str) -> io::Result<()> {
        if text.trim().is_empty() || text.chars().count() > MAX_TEXT {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty or long draft"));
        }
        let previous = self.topic.clone();
        self.topic.drafts.push(Draft { text: text.trim().to_owned(), source: source.into(), at_ms: now_ms() });
        self.topic.prune(now_ms());
        if let Err(error) = self.save() {
            self.topic = previous;
            return Err(error);
        }
        Ok(())
    }

    pub(crate) fn previous_draft(&mut self) -> io::Result<bool> {
        if self.topic.drafts.len() < 2 { return Ok(false); }
        let previous = self.topic.drafts.pop().unwrap();
        if let Err(error) = self.save() {
            self.topic.drafts.push(previous);
            return Err(error);
        }
        Ok(true)
    }

    pub(crate) fn last_variant(&self) -> Option<String> {
        self.topic.drafts.last().map(|d| d.text.clone())
    }

    pub(crate) fn replace_variant(&mut self, from: &str, to: &str) -> io::Result<bool> {
        let Some(current) = self.last_variant() else { return Ok(false); };
        if from.is_empty() || to.is_empty() || current.matches(from).count() != 1 { return Ok(false); }
        self.save_draft(&current.replacen(from, to, 1), "user_correction")?;
        Ok(true)
    }

    pub(crate) fn last_answer(&self) -> Option<String> {
        self.topic.turns.iter().rev().find(|t| !t.control && !t.assistant.is_empty()).map(|t| t.assistant.clone())
    }

    fn announce(&mut self, text: &str) -> io::Result<()> {
        self.topic.turns.push(Turn {
            id: self.topic.next_turn, at_ms: now_ms(), user: String::new(),
            assistant: bounded(text), control: true, question: false,
        });
        self.topic.next_turn += 1;
        self.topic.prune(now_ms());
        self.save()
    }

    pub(crate) fn resume(&self) -> String {
        let mut parts = Vec::new();
        if let Some(draft) = self.last_variant() {
            parts.push(format!("Последний сохранённый вариант: «{draft}»."));
        }
        if let Some(turn) = self.topic.turns.iter().rev().find(|t| !t.control) {
            parts.push(format!("Вы остановились на: «{}».", turn.user));
            if turn.question { parts.push(format!("Остался вопрос: {}", turn.assistant)); }
        }
        if parts.is_empty() { "В этой теме пока нет сохранённого разговора.".into() } else { parts.join(" ") }
    }

    pub(crate) fn context(&self) -> Vec<(String, String)> {
        let mut turns: Vec<_> = self.topic.turns.iter().filter(|t| !t.control).collect();
        // The current user utterance is passed separately to the model.
        if turns.last().is_some_and(|t| t.assistant.is_empty()) { turns.pop(); }
        let mut out = Vec::new();
        if let Some(draft) = self.topic.drafts.last() {
            let source = match draft.source.as_str() {
                "assistant_selected_by_user" => "Предложен ассистентом и явно выбран владельцем",
                "user_correction" => "Последняя правка сделана по явной просьбе владельца",
                _ => "Продиктован или написан владельцем",
            };
            out.push(("user".into(), format!("Текущий сохранённый вариант этой темы: «{}». {source}. Последние явные исправления важнее прежних вариантов; остальные части сохраняй.", draft.text)));
        }
        for t in turns.into_iter().rev().take(6).collect::<Vec<_>>().into_iter().rev() {
            out.push(("user".into(), t.user.clone()));
            if !t.assistant.is_empty() { out.push(("assistant".into(), t.assistant.clone())); }
        }
        out
    }

    pub(crate) fn history(&self) -> Value {
        let mut out = Vec::new();
        for t in &self.topic.turns {
            for (me, text) in [(true, &t.user), (false, &t.assistant)] {
                if !text.is_empty() {
                    out.push(json!({"me":me,"text":text,"at_ms":t.at_ms,"turn_id":t.id,"topic_id":self.topic.id}));
                }
            }
        }
        json!(out)
    }

    pub(crate) fn state(&self) -> Value {
        let last = self.topic.turns.iter().rev().find(|t| !t.control);
        json!({"enabled": self.enabled,"topic_id":self.topic.id,"title":self.topic.title,
            "generation_id":self.generation,"turns":self.topic.turns.len(),"retention_days":30,
            "last_user":last.map(|t| &t.user),"last_answer":last.map(|t| &t.assistant),
            "open_question":last.filter(|t| t.question).map(|t| &t.assistant),
            "last_variant":self.last_variant(),"variant_source":self.topic.drafts.last().map(|d| &d.source),"variant_revision":self.topic.drafts.len()})
    }

    fn remove_file(&self) -> io::Result<()> {
        if let Some(path) = &self.path {
            for p in [path.with_extension("tmp"), path.clone()] {
                match fs::remove_file(p) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    result => result?,
                }
            }
        }
        Ok(())
    }

    fn save(&self) -> io::Result<()> {
        if !self.enabled { return Ok(()); }
        let Some(path) = &self.path else { return Ok(()); };
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let tmp = path.with_extension("tmp");
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let bytes = serde_json::to_vec(&self.topic)?;
        if bytes.len() as u64 > MAX_BYTES { return Err(io::Error::new(io::ErrorKind::InvalidInput, "conversation too large")); }
        let mut file = options.open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(tmp, path)?;
        File::open(parent)?.sync_all()
    }
}

fn bounded(text: &str) -> String { text.chars().take(MAX_TEXT).collect() }
fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

pub(crate) enum Control<'a> {
    Resume, New(&'a str), Forget, Save(&'a str), SaveAnswer, Previous, Read, Replace(&'a str, &'a str),
}

pub(crate) fn control(text: &str) -> Option<Control<'_>> {
    let lower = text.to_lowercase();
    for prefix in ["исправь в варианте ", "замени в варианте "] {
        if lower.starts_with(prefix) {
            let (from, to) = text[prefix.len()..].split_once(" на ")?;
            fn clean(s: &str) -> &str { s.trim().trim_matches(['«', '»', '"']) }
            return Some(Control::Replace(clean(from), clean(to.trim_end_matches(['.', '!', '?']))));
        }
    }
    let normalized = jarvis_brain::text::normalize(text);
    match normalized.as_str() {
        "где остановились" | "где мы остановились" | "на чем мы остановились" => Some(Control::Resume),
        "начнем заново" | "начни заново" | "новая тема" => Some(Control::New("")),
        "забудь эту беседу" | "удали эту беседу" => Some(Control::Forget),
        "сохрани этот вариант" | "оставь этот вариант" => Some(Control::SaveAnswer),
        "верни предыдущий вариант" | "оставь как было" => Some(Control::Previous),
        "прочитай последний вариант" | "покажи последний вариант" => Some(Control::Read),
        _ => {
            if let Some((head, tail)) = text.split_once(':') {
                match jarvis_brain::text::normalize(head).as_str() {
                    "новая тема" => return Some(Control::New(tail.trim())),
                    "сохрани вариант" => return Some(Control::Save(tail.trim())),
                    _ => {},
                }
            }
            if lower.starts_with("новая тема ") { return Some(Control::New(text["новая тема ".len()..].trim())); }
            if lower.starts_with("сохрани вариант ") { return Some(Control::Save(text["сохрани вариант ".len()..].trim())); }
            None
        }
    }
}

impl crate::Core {
    pub fn conversation_announce(&self, text: &str) {
        let Some(journal) = &self.conversation else { return; };
        let result = journal.lock().unwrap_or_else(|p| p.into_inner()).announce(text);
        if let Err(error) = result { self.conversation_error(error); }
        self.conversation_changed();
    }
    /// Pro only. Disabling removes the on-disk transcript; the open topic stays in RAM.
    pub fn set_conversation_memory(&self, enabled: bool) -> bool {
        let Some(journal) = &self.conversation else { return false; };
        // A durable reminder must not outlive the draft after the owner disables
        // conversation storage. Plain-text promises remain independent.
        if !enabled {
            if let Some(store) = &self.commitments {
                if let Err(error) = store.lock().unwrap_or_else(|p| p.into_inner()).forget_drafts() {
                    self.conversation_error(error);
                    return false;
                }
            }
        }
        let result = journal.lock().unwrap_or_else(|p| p.into_inner()).configure(enabled);
        if let Err(error) = result { self.conversation_error(error); return false; }
        if !enabled { self.event(json!({"t":"commitments_changed"}).to_string()); }
        self.conversation_changed();
        true
    }

    pub fn conversation_state(&self) -> String {
        self.conversation.as_ref().map(|j| j.lock().unwrap_or_else(|p| p.into_inner()).state())
            .unwrap_or_else(|| json!({"available":false})).to_string()
    }

    pub fn conversation_history(&self) -> String {
        self.conversation.as_ref().map(|j| j.lock().unwrap_or_else(|p| p.into_inner()).history())
            .unwrap_or_else(|| json!([])).to_string()
    }

    /// A fresh topic has a new ID. Forgetting removes its transcript and derived context.
    pub fn reset_conversation(&self, forget: bool) -> bool {
        self.change_conversation("", forget)
    }

    fn change_conversation(&self, title: &str, forget: bool) -> bool {
        let Some(journal) = &self.conversation else { return false; };
        if forget {
            let topic = journal.lock().unwrap_or_else(|p| p.into_inner()).topic.id.clone();
            if let Some(store) = &self.commitments {
                if let Err(error) = store.lock().unwrap_or_else(|p| p.into_inner()).forget_topic(&topic) {
                    self.conversation_error(error);
                    return false;
                }
            }
        }
        let result = journal.lock().unwrap_or_else(|p| p.into_inner()).reset(title, forget);
        if let Err(error) = result { self.conversation_error(error); return false; }
        self.forget_conversation_context();
        self.stop_speech();
        self.event(json!({"t":"conversation_reset","generation_id":self.conversation_generation()}).to_string());
        self.conversation_changed();
        self.set_state(crate::AssistantState::Ready);
        true
    }

    pub(crate) fn conversation_generation(&self) -> u64 {
        self.conversation.as_ref().map(|j| j.lock().unwrap_or_else(|p| p.into_inner()).generation()).unwrap_or(0)
    }

    pub(crate) fn conversation_current(&self, generation: u64) -> bool {
        self.conversation_generation() == generation
    }

    pub(crate) fn conversation_context(&self) -> Option<Vec<(String, String)>> {
        self.conversation.as_ref().map(|j| j.lock().unwrap_or_else(|p| p.into_inner()).context())
    }

    pub(crate) fn begin_conversation(&self, text: &str) {
        let Some(journal) = &self.conversation else { return; };
        let result = journal.lock().unwrap_or_else(|p| p.into_inner()).begin(text, false);
        if let Err(error) = result { self.conversation_error(error); }
        self.event(json!({"t":"conversation_turn","generation_id":self.conversation_generation()}).to_string());
        self.conversation_changed();
    }

    pub(crate) fn conversation_control(&self, text: &str, voice: crate::Voice) -> bool {
        let Some(journal) = &self.conversation else { return false; };
        let Some(control) = control(text) else { return false; };
        if matches!(voice, crate::Voice::Stranger | crate::Voice::Unsure) {
            // Do not disclose a private checkpoint to an unverified speaker.
            self.event(json!({"t":"say","text":"Продолжать и менять беседу может только владелец.","listen":false}).to_string());
            self.set_state(crate::AssistantState::Ready);
            return true;
        }
        if let Control::New(title) = control {
            if !self.change_conversation(title, false) { return true; }
        } else if matches!(control, Control::Forget) {
            if self.change_conversation("", true) {
                self.say("Беседу и обещания прочитать её варианты удалил. Отдельные заметки и напоминания сохранены.", false);
                self.set_state(crate::AssistantState::Ready);
            }
            return true;
        }
        let result = (|| -> io::Result<String> {
            let mut j = journal.lock().unwrap_or_else(|p| p.into_inner());
            let reply = match control {
                Control::Resume => j.resume(),
                Control::New(_) => "Начали новую тему.".into(),
                Control::Save(text) => { j.save_draft(text, "user")?; "Вариант сохранил в этой теме.".into() }
                Control::SaveAnswer => {
                    if let Some(answer) = j.last_answer() {
                        j.save_draft(&answer, "assistant_selected_by_user")?;
                        "Этот вариант сохранил в теме.".into()
                    } else { "В этой теме ещё нет варианта ответа. Можно сказать «сохрани вариант:» и продиктовать текст.".into() }
                }
                Control::Previous => {
                    if j.previous_draft()? { format!("Вернул предыдущий вариант: {}", j.last_variant().unwrap()) }
                    else { "Предыдущего сохранённого варианта в этой теме нет.".into() }
                }
                Control::Read => j.last_variant().unwrap_or_else(|| "В этой теме пока нет сохранённого варианта.".into()),
                Control::Replace(from, to) => {
                    if j.replace_variant(from, to)? { format!("Исправил фрагмент. Текущий вариант: {}", j.last_variant().unwrap()) }
                    else { "Нужен один точный фрагмент сохранённого варианта. Скажите: «замени в варианте», старый текст, «на» и новый текст.".into() }
                }
                Control::Forget => unreachable!(),
            };
            j.begin(text, true)?;
            Ok(reply)
        })();
        self.event(json!({"t":"conversation_turn","generation_id":self.conversation_generation()}).to_string());
        match result {
            Ok(reply) => self.say(&reply, false),
            Err(error) => self.conversation_error(error),
        }
        self.conversation_changed();
        self.set_state(crate::AssistantState::Ready);
        true
    }

    pub(crate) fn conversation_changed(&self) {
        if self.conversation.is_some() {
            self.event(format!(r#"{{"t":"conversation","state":{}}}"#, self.conversation_state()));
        }
    }

    pub(crate) fn conversation_error(&self, error: io::Error) {
        log::warn!("conversation storage: {:?}", error.kind());
        self.event(json!({"t":"conversation_error","text":"Не удалось сохранить или удалить беседу. Проверьте свободное место и повторите."}).to_string());
    }
}
