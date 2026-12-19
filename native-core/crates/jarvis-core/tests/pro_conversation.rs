//! Behavioural checks for Pro's persisted topic, using an in-memory cloud transport.
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use jarvis_brain::cloud::{ChunkFn, HttpReply, Transport};
use jarvis_core::{AssistantState, Core, CoreOptions, Listener, Voice};
use serde_json::{json, Value};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let path = std::env::temp_dir().join("opencode").join(format!("jarvis-pro-conversation-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn file(&self) -> PathBuf { self.0.join("pro_conversation_v1.json") }
}
impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

#[derive(Default)]
struct Events { values: Mutex<Vec<Value>>, changed: Condvar }
impl Listener for Events {
    fn on_state(&self, _: AssistantState) {}
    fn on_event(&self, text: String) {
        self.values.lock().unwrap().push(serde_json::from_str(&text).unwrap());
        self.changed.notify_all();
    }
}
impl Events {
    fn wait_cloud(&self, count: usize) {
        let until = Instant::now() + Duration::from_secs(5);
        let mut events = self.values.lock().unwrap();
        while events.iter().filter(|e| e["t"] == "cloud").count() < count {
            let remaining = until.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "cloud completion did not arrive: {events:?}");
            events = self.changed.wait_timeout(events, remaining).unwrap().0;
        }
    }
}

fn core(dir: &Dir, commands: bool) -> (Arc<Core>, Arc<Events>) {
    let events = Arc::new(Events::default());
    let core = Core::with_options(dir.0.to_string_lossy().into(), events.clone(), CoreOptions { hearing: false, models_dir: None, commands });
    (core, events)
}
fn state(c: &Core) -> Value { serde_json::from_str(&c.conversation_state()).unwrap() }
fn history(c: &Core) -> Value { serde_json::from_str(&c.conversation_history()).unwrap() }

struct Fake {
    bodies: Mutex<Vec<Value>>,
    replies: Mutex<VecDeque<String>>,
}
impl Fake {
    fn new(replies: &[&str]) -> Arc<Self> {
        Arc::new(Self { bodies: Mutex::new(Vec::new()), replies: Mutex::new(replies.iter().map(|s| s.to_string()).collect()) })
    }
}
fn emit(text: &str, sink: ChunkFn) -> Result<HttpReply, String> {
    sink(&format!("data: {}\n\n", json!({"choices":[{"delta":{"content":text}}]})));
    sink("data: [DONE]\n\n");
    Ok(HttpReply { status: 200, error_body: String::new(), retry_after_s: None })
}
impl Transport for Fake {
    fn post(&self, _: &str, _: &[(String, String)], body: &str, _: u32, sink: ChunkFn) -> Result<HttpReply, String> {
        self.bodies.lock().unwrap().push(serde_json::from_str(body).unwrap());
        let reply = self.replies.lock().unwrap().pop_front().ok_or("no fake reply")?;
        emit(&reply, sink)
    }
}
fn cloud(c: &Core, fake: Arc<dyn Transport>) {
    c.set_cloud_transport(fake);
    c.set_custom_server("http://local.invalid/v1", "fixture");
}

#[test]
fn streamed_reply_keeps_audio_session_open_through_the_last_sentence() {
    let dir = Dir::new();
    let (c, ev) = core(&dir, true);
    cloud(&c, Fake::new(&["Начните с простого примера из повседневной жизни. Затем объясните, как этот пример связан с вашей идеей."]));
    c.handle_text("Хочу объяснить идею простыми словами", Voice::Owner);
    let until = Instant::now() + Duration::from_secs(5);
    let mut events = ev.values.lock().unwrap();
    while !events.iter().any(|e| e["t"] == "speech_stream" && e["open"] == false) {
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "speech stream was never closed: {events:?}");
        events = ev.changed.wait_timeout(events, remaining).unwrap().0;
    }
    let open = events.iter().position(|e| e["t"] == "speech_stream" && e["open"] == true).unwrap();
    let close = events.iter().rposition(|e| e["t"] == "speech_stream" && e["open"] == false).unwrap();
    let speech: Vec<_> = events.iter().enumerate().filter(|(_, e)| e["t"] == "say").collect();
    assert!(speech.len() >= 2, "fixture must exercise sentence streaming");
    assert!(speech.iter().all(|(i, e)| open < *i && *i < close && e["generation_id"] == events[open]["generation_id"]));
}

#[test]
fn topic_question_and_cloud_context_survive_restarting_the_core() {
    let dir = Dir::new();
    let (first, ev) = core(&dir, true);
    assert!(first.set_conversation_memory(true));
    cloud(&first, Fake::new(&["Кому объясняете идею?"]));
    first.handle_text("новая тема: Вступление", Voice::Owner);
    first.handle_text("Хочу объяснить идею простыми словами", Voice::Owner);
    ev.wait_cloud(1);
    let saved = state(&first);
    assert_eq!(saved["title"], "Вступление");
    assert_eq!(saved["open_question"], "Кому объясняете идею?");
    drop(first);

    let (second, ev) = core(&dir, true);
    assert!(second.set_conversation_memory(true));
    assert_eq!(state(&second)["topic_id"], saved["topic_id"]);
    assert_eq!(state(&second)["open_question"], saved["open_question"]);
    second.handle_text("Где мы остановились?", Voice::Owner);
    assert!(history(&second).to_string().contains("Хочу объяснить идею"));
    assert_eq!(state(&second)["open_question"], saved["open_question"], "a checkpoint query must not consume the pending question");
    let fake = Fake::new(&["Для одногруппников начните с одного примера."]);
    cloud(&second, fake.clone());
    second.handle_text("Одногруппникам", Voice::Owner);
    ev.wait_cloud(1);
    let body = fake.bodies.lock().unwrap()[0].clone();
    let messages = body["messages"].as_array().unwrap();
    assert!(messages.iter().any(|m| m["role"] == "user" && m["content"] == "Хочу объяснить идею простыми словами"));
    assert!(messages.iter().any(|m| m["role"] == "assistant" && m["content"] == "Кому объясняете идею?"));
    assert!(!messages.iter().any(|m| m["content"] == "Где мы остановились?"));
    assert_eq!(messages.last().unwrap()["content"], "Одногруппникам");
}

#[test]
fn explicit_correction_preserves_other_text_and_previous_version() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Первый пример про доставку. Второй пример про учёбу.", Voice::Owner);
    c.handle_text("замени в варианте «про доставку» на «про поездку»", Voice::Owner);
    assert_eq!(state(&c)["last_variant"], "Первый пример про поездку. Второй пример про учёбу.");
    assert_eq!(state(&c)["variant_revision"], 2);
    drop(c);
    let (restored, _) = core(&dir, true);
    assert!(restored.set_conversation_memory(true));
    restored.handle_text("оставь как было", Voice::Owner);
    assert_eq!(state(&restored)["last_variant"], "Первый пример про доставку. Второй пример про учёбу.");
    restored.handle_text("замени в варианте «пример» на «случай»", Voice::Owner);
    assert_eq!(state(&restored)["last_variant"], "Первый пример про доставку. Второй пример про учёбу.", "ambiguous fragment must not change the draft");
}

#[test]
fn disabling_persistence_keeps_only_the_open_topic_in_ram() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Личный черновик.", Voice::Owner);
    assert!(dir.file().exists());
    assert!(c.set_conversation_memory(false));
    assert!(!dir.file().exists());
    assert_eq!(state(&c)["last_variant"], "Личный черновик.");
    c.handle_text("сохрани вариант: Только в памяти процесса.", Voice::Owner);
    assert!(!dir.file().exists());
    drop(c);
    let (next, _) = core(&dir, true);
    assert!(next.set_conversation_memory(false));
    assert!(state(&next)["last_variant"].is_null());
    assert_eq!(history(&next), json!([]));
}

#[test]
fn hearing_only_never_reads_writes_or_deletes_the_pro_journal() {
    let dir = Dir::new();
    let bytes = b"private pro journal sentinel";
    std::fs::write(dir.file(), bytes).unwrap();
    let (free, ev) = core(&dir, false);
    assert!(!free.set_conversation_memory(true));
    assert!(!free.set_conversation_memory(false));
    assert!(!free.reset_conversation(true));
    free.conversation_announce("test");
    free.handle_text("сохрани вариант: текст", Voice::Owner);
    assert_eq!(free.conversation_history(), "[]");
    assert_eq!(state(&free)["available"], false);
    assert_eq!(std::fs::read(dir.file()).unwrap(), bytes);
    assert!(!ev.values.lock().unwrap().iter().any(|e| e["t"].as_str().unwrap().starts_with("conversation")));
}

#[test]
fn reset_drops_pending_command_confirmation_and_changes_topic() {
    let dir = Dir::new();
    let (c, ev) = core(&dir, true);
    c.handle_text("поставь таймер", Voice::Owner);
    let old = state(&c)["topic_id"].clone();
    assert!(c.reset_conversation(false));
    assert_ne!(state(&c)["topic_id"], old);
    c.handle_text("да", Voice::Owner);
    assert!(!ev.values.lock().unwrap().iter().any(|e| e["t"] == "action"), "new topic cannot confirm an old command");
}

#[test]
fn broken_partial_write_and_unknown_schema_do_not_erase_saved_topic() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Целый текст.", Voice::Owner);
    let saved = std::fs::read(dir.file()).unwrap();
    std::fs::write(dir.file().with_extension("tmp"), b"{half").unwrap();
    drop(c);
    let (next, _) = core(&dir, true);
    assert!(next.set_conversation_memory(true));
    assert_eq!(state(&next)["last_variant"], "Целый текст.");
    drop(next);
    let mut future: Value = serde_json::from_slice(&saved).unwrap();
    future["version"] = json!(99);
    std::fs::write(dir.file(), future.to_string()).unwrap();
    let (next, _) = core(&dir, true);
    assert!(!next.set_conversation_memory(true));
    assert_eq!(std::fs::read_to_string(dir.file()).unwrap(), future.to_string());
}

#[test]
fn expired_turns_and_variants_are_removed_on_restore() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("новая тема: Личная старая тема", Voice::Owner);
    c.handle_text("сохрани вариант: Устаревший личный текст.", Voice::Owner);
    drop(c);
    let mut saved: Value = serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
    for turn in saved["turns"].as_array_mut().unwrap() { turn["at_ms"] = json!(0); }
    for draft in saved["drafts"].as_array_mut().unwrap() { draft["at_ms"] = json!(0); }
    std::fs::write(dir.file(), saved.to_string()).unwrap();
    let (next, _) = core(&dir, true);
    assert!(next.set_conversation_memory(true));
    assert_eq!(history(&next), json!([]));
    assert_eq!(state(&next)["title"], "");
    assert!(state(&next)["last_variant"].is_null());
    assert!(!std::fs::read_to_string(dir.file()).unwrap().contains("Устаревший"));
}

#[test]
fn failed_topic_replacement_keeps_the_previous_file_and_topic() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Сохранённый текст.", Voice::Owner);
    let before = state(&c);
    let bytes = std::fs::read(dir.file()).unwrap();
    // Simulate a filesystem error before rename, without depending on Unix uid/permissions.
    std::fs::create_dir(dir.file().with_extension("tmp")).unwrap();
    assert!(!c.reset_conversation(false));
    assert_eq!(state(&c)["topic_id"], before["topic_id"]);
    assert_eq!(state(&c)["last_variant"], before["last_variant"]);
    assert_eq!(std::fs::read(dir.file()).unwrap(), bytes);
}

#[test]
fn failed_draft_changes_keep_the_saved_variant_and_revision() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Первый текст.", Voice::Owner);
    c.handle_text("сохрани вариант: Второй текст.", Voice::Owner);
    let before = state(&c);
    let bytes = std::fs::read(dir.file()).unwrap();
    std::fs::create_dir(dir.file().with_extension("tmp")).unwrap();

    for text in [
        "сохрани вариант: Третий текст.",
        "замени в варианте «Второй» на «Исправленный»",
        "верни предыдущий вариант",
    ] {
        c.handle_text(text, Voice::Owner);
        assert_eq!(state(&c)["last_variant"], before["last_variant"], "failed change: {text}");
        assert_eq!(state(&c)["variant_revision"], before["variant_revision"], "failed change: {text}");
        assert_eq!(std::fs::read(dir.file()).unwrap(), bytes);
    }
}

#[test]
fn failed_persistence_enable_can_be_retried_without_losing_the_topic() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(false));
    c.handle_text("сохрани вариант: Открытый черновик.", Voice::Owner);
    let before = state(&c);
    let tmp = dir.file().with_extension("tmp");
    std::fs::create_dir(&tmp).unwrap();

    assert!(!c.set_conversation_memory(true));
    assert_eq!(state(&c)["enabled"], false);
    assert_eq!(state(&c)["topic_id"], before["topic_id"]);
    assert_eq!(state(&c)["last_variant"], before["last_variant"]);

    std::fs::remove_dir(tmp).unwrap();
    assert!(c.set_conversation_memory(true));
    let saved: Value = serde_json::from_slice(&std::fs::read(dir.file()).unwrap()).unwrap();
    assert_eq!(saved["id"], before["topic_id"]);
    assert_eq!(saved["drafts"][0]["text"], "Открытый черновик.");
}

#[test]
fn old_action_result_does_not_answer_in_the_new_topic() {
    let dir = Dir::new();
    let (c, ev) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("который час", Voice::Owner);
    let id = ev.values.lock().unwrap().iter().find(|e| e["t"] == "action").unwrap()["id"].as_u64().unwrap();
    assert!(c.reset_conversation(true));
    c.action_result(id, true, r#"{"time":"21:05"}"#);
    assert_eq!(history(&c), json!([]));
    assert!(!dir.file().exists());
    assert!(!ev.values.lock().unwrap().iter().any(|e| e["t"] == "say" && e["text"].as_str().unwrap().contains("21:05")));
}

fn safe_headphones_context() -> String {
    json!({
        "observed_at_ms": now_ms(), "headphones": true, "route_id": 17,
        "stable_ms": 2_000, "call_idle": true, "quiet": false,
        "unlocked": true, "available": true, "busy": false,
    }).to_string()
}

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

#[test]
fn headphone_promise_is_durable_single_shot_and_explicitly_completable() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Вступление доклада.", Voice::Owner);
    c.handle_text("когда подключу наушники, прочитай последний вариант", Voice::Owner);

    let first: Value = serde_json::from_str(&c.commitments_json()).unwrap();
    let item = &first["items"][0];
    assert_eq!(item["status"], "pending");
    assert_eq!(item["draft"], "Вступление доклада.");
    let id = item["id"].as_str().unwrap().to_owned();
    drop(c);

    let (restored, ev) = core(&dir, true);
    let restored_items = serde_json::from_str::<Value>(&restored.commitments_json()).unwrap();
    assert_eq!(restored_items["items"][0]["id"], id);

    let unsafe_context = json!({"observed_at_ms":now_ms(),"headphones":true,"route_id":17,"stable_ms":2_000,
        "call_idle":false,"quiet":false,"unlocked":true,"available":true,"busy":false}).to_string();
    let blocked: Value = serde_json::from_str(&restored.companion_poll(&unsafe_context)).unwrap();
    assert_eq!(blocked["delivery"]["channel"], "card");
    assert!(!blocked["delivery"]["text"].as_str().unwrap().contains("Вступление доклада"), "private draft must not leak to a notification card");

    let delivered: Value = serde_json::from_str(&restored.companion_poll(&safe_headphones_context())).unwrap();
    assert_eq!(delivered["delivery"]["channel"], "voice");
    let attempt = delivered["delivery"]["attempt_id"].as_u64().unwrap();
    assert!(restored.commitment_valid(&id, attempt, 17));

    // A second callback cannot create a second voice attempt.
    let duplicate: Value = serde_json::from_str(&restored.companion_poll(&safe_headphones_context())).unwrap();
    assert!(duplicate["delivery"].is_null());

    assert!(restored.commitment_finish(&id, attempt, true).contains("\"ok\":true"));
    let offered = serde_json::from_str::<Value>(&restored.commitments_json()).unwrap();
    assert_eq!(offered["items"][0]["status"], "offered");
    assert_eq!(offered["items"][0]["awaiting_confirmation"], true);
    restored.handle_text("да", Voice::Owner);
    assert!(ev.values.lock().unwrap().iter().any(|e| e["t"] == "commitment_play_request" && e["id"] == id));
    let reading_delivery: Value = serde_json::from_str(&restored.commitment_play(&id, &safe_headphones_context())).unwrap();
    assert_eq!(reading_delivery["channel"], "voice");
    let reading = serde_json::from_str::<Value>(&restored.commitments_json()).unwrap();
    assert_eq!(reading["items"][0]["status"], "reading");
    assert_eq!(reading["items"][0]["awaiting_confirmation"], false);

    // A crash during a confirmed private read leaves it resumable from the card,
    // but never starts a second voice attempt by itself.
    drop(restored);
    let (restored, _) = core(&dir, true);
    let interrupted = serde_json::from_str::<Value>(&restored.commitments_json()).unwrap();
    assert_eq!(interrupted["items"][0]["status"], "interrupted");
    assert_eq!(interrupted["items"][0]["awaiting_confirmation"], false);

    let read: Value = serde_json::from_str(&restored.commitment_play(&id, &safe_headphones_context())).unwrap();
    assert_eq!(read["channel"], "voice");
    assert_eq!(read["text"], "Вступление доклада.");
    let read_attempt = read["attempt_id"].as_u64().unwrap();
    assert!(restored.commitment_finish(&id, read_attempt, true).contains("\"ok\":true"));
    let done = serde_json::from_str::<Value>(&restored.commitments_json()).unwrap();
    assert_eq!(done["items"][0]["status"], "done");
    assert!(done["items"][0]["draft"].is_null());
}

#[test]
fn free_has_no_promise_store_and_forgetting_topic_removes_its_draft_promise() {
    let dir = Dir::new();
    let (free, _) = core(&dir, false);
    assert_eq!(serde_json::from_str::<Value>(&free.commitments_json()).unwrap()["available"], false);

    let (pro, _) = core(&dir, true);
    assert!(pro.set_conversation_memory(true));
    pro.handle_text("сохрани вариант: Черновик для чтения.", Voice::Owner);
    pro.handle_text("когда подключу наушники, прочитай последний вариант", Voice::Owner);
    assert_eq!(serde_json::from_str::<Value>(&pro.commitments_json()).unwrap()["items"].as_array().unwrap().len(), 1);
    assert!(pro.reset_conversation(true));
    assert_eq!(serde_json::from_str::<Value>(&pro.commitments_json()).unwrap()["items"].as_array().unwrap().len(), 0);
}

#[test]
fn headphone_offer_does_not_steal_confirmation_for_a_phone_action() {
    let dir = Dir::new();
    let (c, ev) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Конфиденциальный текст.", Voice::Owner);
    c.handle_text("когда подключу наушники, прочитай последний вариант", Voice::Owner);
    let offer: Value = serde_json::from_str(&c.companion_poll(&safe_headphones_context())).unwrap();
    let promise_id = offer["delivery"]["id"].as_str().unwrap();
    let attempt = offer["delivery"]["attempt_id"].as_u64().unwrap();
    assert!(c.commitment_finish(promise_id, attempt, true).contains("\"ok\":true"));

    c.handle_text("напиши маме что я опоздаю", Voice::Owner);
    c.handle_text("да", Voice::Owner);
    assert!(ev.values.lock().unwrap().iter().any(|e| e["t"] == "action" && e["command"] == "sms.send"));
    assert!(!ev.values.lock().unwrap().iter().any(|e| e["t"] == "commitment_play_request"));
    assert_eq!(serde_json::from_str::<Value>(&c.commitments_json()).unwrap()["items"][0]["awaiting_confirmation"], true);
}

#[test]
fn disabling_conversation_memory_forgets_private_draft_promises_only() {
    let dir = Dir::new();
    let (c, _) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.handle_text("сохрани вариант: Конфиденциальный черновик.", Voice::Owner);
    c.handle_text("когда подключу наушники, прочитай последний вариант", Voice::Owner);
    c.handle_text("когда подключу наушники, напомни забрать посылку", Voice::Owner);
    assert_eq!(serde_json::from_str::<Value>(&c.commitments_json()).unwrap()["items"].as_array().unwrap().len(), 2);

    assert!(c.set_conversation_memory(false));
    let after = serde_json::from_str::<Value>(&c.commitments_json()).unwrap();
    assert_eq!(after["items"].as_array().unwrap().len(), 1);
    assert_eq!(after["items"][0]["text"], "забрать посылку");
    assert!(after.to_string().contains("Конфиденциальный черновик") == false);
}

struct Blocked {
    entered: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}
impl Transport for Blocked {
    fn post(&self, _: &str, _: &[(String, String)], _: &str, _: u32, sink: ChunkFn) -> Result<HttpReply, String> {
        self.entered.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
        emit("Запоздалый ответ старой темы.", sink)
    }
}

#[test]
fn persistence_switch_does_not_discard_an_inflight_reply() {
    for enabled in [false, true] {
        let dir = Dir::new();
        let (c, ev) = core(&dir, true);
        assert!(c.set_conversation_memory(!enabled));
        let (entered, entering) = mpsc::channel();
        let (release, released) = mpsc::channel();
        cloud(&c, Arc::new(Blocked { entered, release: Mutex::new(released) }));
        c.handle_text("Давай придумаем вступление доклада", Voice::Owner);
        entering.recv_timeout(Duration::from_secs(5)).unwrap();
        let generation = state(&c)["generation_id"].clone();

        assert!(c.set_conversation_memory(enabled));
        assert_eq!(state(&c)["generation_id"], generation);
        release.send(()).unwrap();
        ev.wait_cloud(1);

        assert!(history(&c).to_string().contains("Запоздалый ответ старой темы."));
        assert_eq!(dir.file().exists(), enabled);
    }
}

#[test]
fn late_cloud_completion_cannot_resurrect_a_forgotten_topic() {
    let dir = Dir::new();
    let (c, ev) = core(&dir, true);
    assert!(c.set_conversation_memory(true));
    c.power(true);
    let ready_until = Instant::now() + Duration::from_secs(5);
    while c.state() != AssistantState::Ready {
        assert!(Instant::now() < ready_until, "text-only core did not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    let (entered, entering) = mpsc::channel();
    let (release, released) = mpsc::channel();
    cloud(&c, Arc::new(Blocked { entered, release: Mutex::new(released) }));
    c.handle_text("Давай придумаем вступление доклада", Voice::Owner);
    entering.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(c.state(), AssistantState::Thinking);
    assert!(c.reset_conversation(true));
    assert_eq!(c.state(), AssistantState::Ready, "reset must not leave the UI waiting for a discarded reply");
    assert!(!dir.file().exists());
    let weak = Arc::downgrade(&c);
    drop(c);
    release.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while weak.upgrade().is_some() {
        assert!(Instant::now() < until, "cloud task did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!dir.file().exists(), "late response recreated deleted storage");
    assert!(!ev.values.lock().unwrap().iter().any(|e| e["t"] == "say" && e["text"].as_str().unwrap().contains("Запоздалый")));
}
