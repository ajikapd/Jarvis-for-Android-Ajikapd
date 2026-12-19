//! Граница Rust ↔ Kotlin. Только перевод типов; вся логика — в `jarvis-core`.

use std::sync::{Arc, Once};

uniffi::setup_scaffolding!();

/// Типизированные личные команды Free. Не запускает Android-действия и не загружает слух.
#[uniffi::export]
pub fn free_commands(data_dir: String, request: String) -> String {
    jarvis_core::personal::request(&data_dir, &request)
}

/// Состояние для Kotlin — строкой, как его ждут экраны Pro.
#[uniffi::export(with_foreign)]
pub trait CoreListener: Send + Sync {
    fn on_state(&self, state: String);
    fn on_event(&self, json: String);
}

/// Куда отдавать звук голоса Джарвиса (Android: AudioTrack). false — хватит (прервали).
#[uniffi::export(with_foreign)]
pub trait AudioSink: Send + Sync {
    fn pcm(&self, samples: Vec<i16>) -> bool;
}

/// Заголовок HTTP.
#[derive(uniffi::Record)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

/// Итог запроса: код, тело ошибки (при успехе тело уже отдано в [StreamSink]), Retry-After.
/// `network_error` — запрос не дошёл (нет сети, таймаут, TLS).
#[derive(uniffi::Record)]
pub struct HttpResult {
    pub status: u16,
    pub error_body: String,
    pub retry_after_s: Option<u32>,
    pub network_error: Option<String>,
}

/// Куда платформа отдаёт тело успешного ответа кусками (поток SSE). `push` → false: прервать.
#[derive(uniffi::Object)]
pub struct StreamSink(jarvis_brain::cloud::ChunkFn);

#[uniffi::export]
impl StreamSink {
    pub fn push(&self, chunk: String) -> bool {
        (self.0)(&chunk)
    }
}

/// HTTP платформы (Android: системные сертификаты + корень Минцифры для GigaChat).
/// Блокирующий вызов из потока ядра.
#[uniffi::export(with_foreign)]
pub trait HttpTransport: Send + Sync {
    fn post(&self, url: String, headers: Vec<HttpHeader>, body: String, timeout_ms: u32, sink: Arc<StreamSink>) -> HttpResult;
}

struct HttpBridge(Arc<dyn HttpTransport>);

impl jarvis_brain::cloud::Transport for HttpBridge {
    fn post(&self, url: &str, headers: &[(String, String)], body: &str, timeout_ms: u32, on_chunk: jarvis_brain::cloud::ChunkFn) -> Result<jarvis_brain::cloud::HttpReply, String> {
        let h = headers.iter().map(|(n, v)| HttpHeader { name: n.clone(), value: v.clone() }).collect();
        let r = self.0.post(url.to_owned(), h, body.to_owned(), timeout_ms, Arc::new(StreamSink(on_chunk)));
        if let Some(e) = r.network_error {
            return Err(e);
        }
        Ok(jarvis_brain::cloud::HttpReply { status: r.status, error_body: r.error_body, retry_after_s: r.retry_after_s })
    }
}

struct Bridge(Arc<dyn CoreListener>);

impl jarvis_core::Listener for Bridge {
    fn on_state(&self, state: jarvis_core::AssistantState) {
        self.0.on_state(state.as_str().to_owned());
    }
    fn on_event(&self, json: String) {
        self.0.on_event(json);
    }
}

#[derive(uniffi::Object)]
pub struct JarvisCore {
    core: Arc<jarvis_core::Core>,
}

#[uniffi::export]
impl JarvisCore {
    /// `data_dir` — папка приложения для моделей, базы и журналов.
    #[uniffi::constructor]
    pub fn new(data_dir: String, listener: Arc<dyn CoreListener>) -> Arc<Self> {
        init_logging();
        Arc::new(Self { core: jarvis_core::Core::new(data_dir, Arc::new(Bridge(listener))) })
    }

    /// «Только слух» (Free): «Джарвис», конец фразы, распознавание и голос владельца — из ядра;
    /// фразу (событие `request`) выполняет само приложение. Команды и облако ядра не используются.
    #[uniffi::constructor]
    pub fn hearing_only(data_dir: String, listener: Arc<dyn CoreListener>) -> Arc<Self> {
        init_logging();
        let opts = jarvis_core::CoreOptions { hearing: true, models_dir: None, commands: false };
        Arc::new(Self { core: jarvis_core::Core::with_options(data_dir, Arc::new(Bridge(listener)), opts) })
    }

    /// Понять фразу без выполнения (Free): JSON-массив решений
    /// ([{"decision":"execute","command":"timer.set","slots":{…}}, …]).
    pub fn understand(&self, text: String) -> String {
        self.core.understand_json(&text)
    }

    pub fn reset_understanding(&self) {
        self.core.reset_understanding();
    }

    /// Pro-only local text journal; hearing_only instances reject all mutations.
    pub fn set_conversation_memory(&self, enabled: bool) -> bool {
        self.core.set_conversation_memory(enabled)
    }

    pub fn conversation_state(&self) -> String {
        self.core.conversation_state()
    }

    pub fn conversation_history(&self) -> String {
        self.core.conversation_history()
    }

    pub fn conversation_announce(&self, text: String) {
        self.core.conversation_announce(&text);
    }

    pub fn reset_conversation(&self, forget: bool) -> bool {
        self.core.reset_conversation(forget)
    }

    pub fn commitments_json(&self) -> String { self.core.commitments_json() }
    pub fn commitment_update(&self, id: String, op: String) -> String { self.core.commitment_update(&id, &op) }
    pub fn companion_poll(&self, context: String) -> String { self.core.companion_poll(&context) }
    pub fn commitment_play(&self, id: String, context: String) -> String { self.core.commitment_play(&id, &context) }
    pub fn commitment_finish(&self, id: String, attempt: u64, complete: bool) -> String { self.core.commitment_finish(&id, attempt, complete) }
    pub fn commitment_valid(&self, id: String, attempt: u64, route: u32) -> bool { self.core.commitment_valid(&id, attempt, route) }

    /// Перестать ждать фразу и вернуться к ожиданию «Джарвис».
    pub fn cancel_listen(&self) {
        self.core.cancel_listen();
    }

    pub fn state(&self) -> String {
        self.core.state().as_str().to_owned()
    }

    pub fn power(&self, on: bool) {
        self.core.power(on);
    }

    /// Android inventory provides the selected input and explicit built-in fallback.
    pub fn set_mic_route(&self, device: i32, phone: i32, bluetooth: bool) {
        self.core.set_mic_route(device, phone, bluetooth);
    }

    pub fn set_capture_suspended(&self, suspended: bool) {
        self.core.set_capture_suspended(suspended);
    }

    /// Кнопка микрофона: слушать команду сразу, без слова «Джарвис».
    pub fn listen_now(&self) {
        self.core.listen_now();
    }

    /// Чувствительность слова «Джарвис» из настроек: 0 — низкая, 1 — средняя, 2 — высокая.
    pub fn set_wake_sensitivity(&self, level: u8) {
        self.core.set_wake_sensitivity(level);
    }

    /// Продолжение разговора и Live: слушать без «Джарвис», но принять фразу только от владельца
    /// (если записан образец голоса и включено «только мой голос»). Чужая речь — no_command.
    pub fn listen_verified(&self) {
        self.core.listen_verified();
    }

    pub fn listen_window(&self, ms: u32) { self.core.listen_window(ms); }

    /// Записать образец голоса: следующие `n` раз «Джарвис». false — слух выключен.
    pub fn enroll_voice(&self, n: u32) -> bool {
        self.core.enroll_voice(n)
    }

    pub fn enroll_wake_word(&self, text: String, n: u32) -> bool {
        self.core.enroll_wake_word(text, n)
    }

    pub fn cancel_wake_word_enrollment(&self) {
        self.core.cancel_wake_word_enrollment();
    }

    pub fn clear_wake_word(&self) {
        self.core.clear_wake_word();
    }

    pub fn wake_word(&self) -> Option<String> {
        self.core.wake_word()
    }

    pub fn clear_voice(&self) {
        self.core.clear_voice();
    }

    /// Команда текстом (поле ввода на экране, отладка): как если бы её сказал владелец.
    pub fn say_text(&self, text: String) {
        self.core.handle_text(&text, jarvis_core::Voice::Owner);
    }

    /// Завершить personal_request ответом платформы, сохранив его в текущем диалоге.
    pub fn complete_personal(&self, text: String, listen: bool) {
        self.core.complete_personal(&text, listen);
    }

    /// Результат действия `{"t":"action","id":N,…}`: `data` — JSON со значениями для ответа
    /// (`{"time":"14:05"}`), при `ok=false` — `{"error":"что сказать"}`.
    pub fn action_result(&self, id: u64, ok: bool, data: String) {
        self.core.action_result(id, ok, &data);
    }

    /// Озвучка ответа началась / закончилась (слух не слушает голос самого Джарвиса).
    pub fn set_speaking(&self, on: bool) {
        self.core.set_speaking(on);
    }

    /// Владелец: имя (пусто — «сэр»/«мисс» по полу), пол, факты о нём, «отзываться только на владельца».
    pub fn set_owner(&self, name: String, female: bool, facts: Vec<String>, voice_lock: bool) {
        self.core.set_owner(&name, female, facts, voice_lock);
    }

    /// Ответ облака на свою инструкцию (агент «Сделай сам»): без озвучки и истории. None — облако недоступно. Блокирует.
    pub fn cloud_complete(&self, system: String, user: String) -> Option<String> {
        self.core.cloud_complete(&system, &user)
    }

    /// Черновик ответа в мессенджер от имени владельца (облако, без озвучки). None — облако недоступно.
    pub fn draft_reply(&self, from: String, message: String) -> Option<String> {
        self.core.draft_reply(&from, &message)
    }

    /// Сценарии для экранов: свои, встроенные, готовые шаги (JSON).
    pub fn routines_json(&self) -> String {
        self.core.routines_json()
    }

    /// Сохранить свою команду (фраза + шаги построчно). Пусто — сохранено, иначе — почему нет.
    pub fn routine_save(&self, old: String, name: String, body: String) -> String {
        self.core.routine_save(&old, &name, &body)
    }

    pub fn routine_delete(&self, name: String) -> bool {
        self.core.routine_delete(&name)
    }

    /// Сценарии по событиям телефона и список событий (JSON).
    pub fn events_json(&self) -> String {
        self.core.events_json()
    }

    /// `arg` — для APP_OPEN: приложение («ютуб»); для остальных пусто.
    pub fn event_save(&self, trigger: String, arg: String, body: String) -> String {
        self.core.event_save(&trigger, &arg, &body)
    }

    pub fn event_delete(&self, trigger: String, arg: String) -> bool {
        self.core.event_delete(&trigger, &arg)
    }

    /// Приложения из сценариев «когда открываю …» — следить за запуском, только если не пусто.
    pub fn watched_apps(&self) -> Vec<String> {
        self.core.watched_apps()
    }

    /// Настройки ИИ: «где думать» (HYBRID / LOCAL / CLOUD), свободный разговор,
    /// профиль модели (FAST / BALANCED / QUALITY), персона (CLASSIC / FRIENDLY / MINIMAL / DEVELOPER).
    pub fn set_personality(&self, name: String, description: String) -> bool {
        self.core.set_personality(&name, &description)
    }

    pub fn set_ai(&self, router: String, chat: bool, profile: String, persona: String) {
        self.core.set_ai(&router, chat, &profile, &persona);
    }

    /// Свой OpenAI-совместимый сервер (адрес и модель); пустой адрес — убрать.
    pub fn set_custom_server(&self, url: String, model: String) {
        self.core.set_custom_server(&url, &model);
    }

    /// Модели облака текущего профиля: порядок, ключ, пауза (JSON).
    pub fn cloud_models(&self) -> String {
        self.core.cloud_models()
    }

    /// Проверить одну модель цепочки живым запросом: `{"provider","model","ok","ms","error","text"}`. Блокирует.
    pub fn cloud_probe(&self, provider: String, model: String) -> String {
        self.core.cloud_probe(&provider, &model)
    }

    /// Режимы для редактора: стандартные шаги, фразы, свой вариант (JSON).
    pub fn modes_json(&self) -> String {
        self.core.modes_json()
    }

    /// Сохранить свой вариант режима (шаги построчно, итоговая фраза, значения редактора). Пусто — сохранено.
    pub fn mode_save(&self, id: String, body: String, closing: String, cfg: String) -> String {
        self.core.mode_save(&id, &body, &closing, &cfg)
    }

    pub fn mode_reset(&self, id: String) -> bool {
        self.core.mode_reset(&id)
    }

    /// Кнопка режима на вкладке «Режимы»: шаги режима молча (сам режим телефона платформа уже сменила).
    pub fn run_mode(&self, id: String) -> bool {
        self.core.run_mode(&id)
    }

    /// Произошло событие телефона: HEADPHONES_ON/OFF, CHARGER_ON/OFF, WIFI_ON/OFF, UNLOCK.
    /// `arg` — для APP_OPEN: название открытого приложения.
    pub fn trigger(&self, id: String, arg: String) {
        self.core.trigger(&id, &arg);
    }

    /// Кто сейчас ждёт ответа (имена из уведомлений мессенджеров) — для «ответь Ивану …».
    pub fn set_reply_senders(&self, names: Vec<String>) {
        jarvis_brain::slots::set_senders(&names);
    }

    /// Загрузить голос Джарвиса в фоне.
    pub fn load_speech(&self) {
        self.core.load_speech();
    }

    pub fn speech_ready(&self) -> bool {
        self.core.speech_ready()
    }

    /// Озвучить текст голосом ядра (22 050 Гц, моно, 16 бит) — блокирует до конца фразы.
    /// false — голоса нет (тогда говорить системным синтезом) или фразу прервали.
    pub fn speak(&self, text: String, sink: Arc<dyn AudioSink>) -> bool {
        self.core.speak(&text, &mut |pcm: &[i16]| sink.pcm(pcm.to_vec()))
    }

    pub fn speak_april(&self, text: String, sink: Arc<dyn AudioSink>) -> bool {
        self.core.speak_april(&text, &mut |pcm: &[i16]| sink.pcm(pcm.to_vec()))
    }

    pub fn speak_sova(&self, text: String, sink: Arc<dyn AudioSink>) -> bool {
        self.core.speak_sova(&text, &mut |pcm: &[i16]| sink.pcm(pcm.to_vec()))
    }

    pub fn normalize_speech_text(&self, text: String) -> String {
        self.core.normalize_speech_text(&text)
    }

    pub fn stop_speech(&self) {
        self.core.stop_speech();
    }

    /// Фонемы фразы по предложениям — проверка ударений.
    pub fn phonemes(&self, text: String) -> Vec<String> {
        self.core.phonemes(&text)
    }

    /// Подключить HTTP платформы — включает облако.
    pub fn set_http(&self, http: Arc<dyn HttpTransport>) {
        self.core.set_cloud_transport(Arc::new(HttpBridge(http)));
    }

    /// Ключ облака: provider = groq | gemini | gigachat | safev; пустой ключ — убрать.
    pub fn set_cloud_key(&self, provider: String, key: String) {
        self.core.set_cloud_key(&provider, &key);
    }

    /// Состояние облака для настроек: `[{"provider","key","cooldown_s","error"}]`.
    pub fn cloud_status(&self) -> String {
        self.core.cloud_status()
    }

    /// Смещение местного времени от UTC, минут.
    pub fn set_utc_offset(&self, minutes: i32) {
        self.core.set_utc_offset(minutes);
    }
}

/// Pro-only JNI surface. The entire exported impl is feature-gated so
/// hearing_only/Free binaries cannot expose these controls accidentally.
#[cfg(feature = "pro-adaptive-wake")]
#[uniffi::export]
impl JarvisCore {
    pub fn set_wake_learning(&self, enabled: bool) -> bool {
        self.core.set_wake_learning(enabled)
    }

    pub fn set_wake_learning_mode(&self, mode: String) -> bool {
        self.core.set_wake_learning_mode(&mode)
    }

    pub fn wake_learning_state(&self) -> String {
        self.core.wake_learning_state().map(|(positive, negative, revision, mode)| {
            let backend = self.core.wake_learning_backend();
            let supported = backend == "oww";
            format!(r#"{{"positive":{positive},"negative":{negative},"revision":{revision},"mode":"{mode}","backend":"{backend}","supported":{supported}}}"#)
        }).unwrap_or_default()
    }

    pub fn wake_feedback(&self, accepted: bool) -> bool {
        self.core.wake_feedback(accepted)
    }

    pub fn clear_wake_learning(&self) -> bool {
        self.core.clear_wake_learning()
    }
}

/// Провайдеры облака, ключи которых понимает ядро.
#[uniffi::export]
pub fn cloud_providers() -> Vec<String> {
    jarvis_brain::cloud::PROVIDERS.iter().map(|s| s.to_string()).collect()
}

/// Версия ядра (для экрана «О программе» и журнала).
#[uniffi::export]
pub fn core_version() -> String {
    jarvis_core::VERSION.to_owned()
}

fn init_logging() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        #[cfg(target_os = "android")]
        android_logger::init_once(
            android_logger::Config::default()
                // Info: на Debug tract пишет сотни строк при загрузке каждой модели.
                .with_max_level(log::LevelFilter::Info)
                .with_tag("Jarvis.Core"),
        );
        // Паника пишется в журнал до того, как uniffi превратит её в исключение Kotlin.
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!("panic: {info}");
            prev(info);
        }));
    });
}
