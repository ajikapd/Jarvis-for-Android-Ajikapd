//! Ядро Джарвиса. Ничего не знает об Android: платформа подключается через [`Listener`].

mod state;
pub mod hearing;
mod ear;
mod voice_trace;
pub mod custom_wake;
mod commands;
mod routines;
pub mod personal;
mod screen_commands;
mod speech;
#[cfg(feature = "strict-gigaam")]
mod spoken_text;
mod conversation;
mod commitments;

pub use jarvis_brain::Voice;

pub use state::AssistantState;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use hearing::{HearingEngines, HearingModels};

/// Версия ядра — показывается в интерфейсе и в журнале.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Куда ядро сообщает о происходящем (в Android — Kotlin-слой).
pub trait Listener: Send + Sync {
    fn on_state(&self, state: AssistantState);
    /// Событие в формате JSON: `{"t":"wake"|"utterance"|"partial"|..., ...}`.
    fn on_event(&self, json: String);
}

/// Что включать. По умолчанию — всё, модели в `<data_dir>/models`.
#[derive(Debug, Clone)]
pub struct CoreOptions {
    pub hearing: bool,
    pub models_dir: Option<PathBuf>,
    /// Выполнять команды ядра (каталог, облако, сценарии — Pro). false — «только слух» (Free):
    /// ядро слышит «Джарвис», конец фразы и распознаёт её, а текст отдаёт платформе событием `request`.
    pub commands: bool,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self { hearing: true, models_dir: None, commands: true }
    }
}

struct Inner {
    state: AssistantState,
    /// Растёт при каждом включении/выключении: запоздавший запуск не перетрёт новое состояние.
    generation: u64,
    ear: Option<ear::Ear>,
    /// Чувствительность слова из настроек (0…2); передаётся слуху при каждом запуске.
    wake_sensitivity: u8,
    /// Персональная адаптация wake разрешена только для Pro и выключена явно из Pro API.
    #[cfg(feature = "pro-adaptive-wake")]
    wake_learning_mode: String,
    mic_route: jarvis_audio::MicRoute,
}

pub struct Core {
    inner: Mutex<Inner>,
    listener: Arc<dyn Listener>,
    data_dir: String,
    opts: CoreOptions,
    /// Модели слуха грузятся один раз на процесс: повторное включение — мгновенное.
    engines: OnceLock<Arc<HearingEngines>>,
    voice: OnceLock<Option<Arc<jarvis_voiceid::VoiceModel>>>,
    asr: Mutex<Option<Arc<jarvis_asr::AsrModels>>>,
    /// Голос Джарвиса (загружается в фоне при старте).
    speech: OnceLock<Option<Arc<speech::Speech>>>,
    april_voice: OnceLock<Option<Arc<speech::Speech>>>,
    sova_voice: OnceLock<Option<Arc<speech::Speech>>>,
    commands: commands::Commands,
    /// Ссылка на себя (для фоновых потоков облака).
    me: std::sync::Weak<Core>,
    /// Only Pro owns a conversation journal. Free does not even construct it.
    conversation: Option<Mutex<conversation::Conversation>>,
    commitments: Option<Mutex<commitments::Commitments>>,
    /// Фразу уже разобрала платформа (личные команды Pro) — ядру её выполнять не нужно.
    suppressed: std::sync::atomic::AtomicBool,
    /// Android's public recording inventory gates the hardware capture, independently of TTS mute.
    capture_gate: std::sync::atomic::AtomicU64,
}

impl Core {
    pub fn new(data_dir: String, listener: Arc<dyn Listener>) -> Arc<Self> {
        Self::with_options(data_dir, listener, CoreOptions::default())
    }

    pub fn with_options(data_dir: String, listener: Arc<dyn Listener>, opts: CoreOptions) -> Arc<Self> {
        log::info!("jarvis-core {VERSION} data_dir={data_dir} hearing={}", opts.hearing);
        let commands = commands::Commands::new(&data_dir);
        let conversation = opts.commands.then(|| Mutex::new(conversation::Conversation::new(&data_dir)));
        let commitments = opts.commands.then(|| Mutex::new(commitments::Commitments::new(&data_dir)));
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            inner: Mutex::new(Inner {
                state: AssistantState::Offline,
                generation: 0,
                ear: None,
                wake_sensitivity: 1,
                #[cfg(feature = "pro-adaptive-wake")]
                wake_learning_mode: if opts.commands { "shadow".into() } else { "off".into() },
                mic_route: Default::default(),
            }),
            listener,
            data_dir,
            opts,
            engines: OnceLock::new(),
            voice: OnceLock::new(),
            asr: Mutex::new(None),
            speech: OnceLock::new(),
            april_voice: OnceLock::new(),
            sova_voice: OnceLock::new(),
            commands,
            conversation,
            commitments,
            suppressed: std::sync::atomic::AtomicBool::new(false),
            capture_gate: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Загрузить голос в фоне (1–3 с): первая фраза потом без задержки.
    pub fn load_speech(&self) {
        let Some(me) = self.me.upgrade() else { return };
        std::thread::Builder::new()
            .name("jarvis-speech-load".into())
            .spawn(move || {
                let cache = PathBuf::from(&me.data_dir).join("voice_cache");
                let sp = me.speech.get_or_init(|| match speech::Speech::load(&me.models_dir(), Some(cache)) {
                    Ok(s) => Some(Arc::new(s)),
                    Err(e) => {
                        log::warn!("голос не загружен: {e}");
                        None
                    }
                });
                if let Some(s) = sp.clone() {
                    s.prerender();
                }
            })
            .ok();
    }

    /// Голос готов (иначе платформа говорит системным синтезом).
    pub fn speech_ready(&self) -> bool {
        matches!(self.speech.get(), Some(Some(_)))
    }

    /// Озвучить текст: звук 22 050 Гц 16 бит кусками в `out` (false — прекратить). Блокирует.
    /// false — голоса нет или фразу прервали.
    pub fn speak(&self, text: &str, out: &mut dyn FnMut(&[i16]) -> bool) -> bool {
        match self.speech.get() {
            Some(Some(s)) => s.speak(text, out),
            _ => false,
        }
    }

    pub fn speak_april(&self, text: &str, out: &mut dyn FnMut(&[i16]) -> bool) -> bool {
        self.speak_voice(&self.april_voice, "tts-april", "voice_cache_april", text, out)
    }

    pub fn speak_sova(&self, text: &str, out: &mut dyn FnMut(&[i16]) -> bool) -> bool {
        self.speak_voice(&self.sova_voice, "tts-sova", "voice_cache_sova", text, out)
    }

    fn speak_voice(
        &self,
        voice: &OnceLock<Option<Arc<speech::Speech>>>,
        directory: &str,
        cache_name: &str,
        text: &str,
        out: &mut dyn FnMut(&[i16]) -> bool,
    ) -> bool {
        let voice = voice.get_or_init(|| {
            let cache = PathBuf::from(&self.data_dir).join(cache_name);
            match speech::Speech::load_voice(&self.models_dir(), directory, Some(cache)) {
                Ok(voice) => Some(Arc::new(voice)),
                Err(error) => {
                    log::warn!("голос {directory} не загружен: {error}");
                    None
                }
            }
        });
        voice.as_ref().is_some_and(|voice| voice.speak(text, out))
    }

    pub fn normalize_speech_text(&self, text: &str) -> String {
        jarvis_tts::ru::normalize::normalize(text)
    }

    pub fn stop_speech(&self) {
        if let Some(Some(s)) = self.speech.get() {
            s.stop();
        }
        for voice in [&self.april_voice, &self.sova_voice] {
            if let Some(Some(s)) = voice.get() {
                s.stop();
            }
        }
    }

    /// Фонемы фразы по предложениям — проверка ударений.
    pub fn phonemes(&self, text: &str) -> Vec<String> {
        match self.speech.get() {
            Some(Some(s)) => s.phonemes(text),
            _ => Vec::new(),
        }
    }

    pub fn state(&self) -> AssistantState {
        self.lock().state
    }

    /// Ответ платформы на синхронное событие personal_request, в текущей беседе.
    pub fn complete_personal(&self, text: &str, listen: bool) {
        self.suppressed.store(true, std::sync::atomic::Ordering::SeqCst);
        self.say(text, listen);
    }

    pub fn data_dir(&self) -> &str {
        &self.data_dir
    }

    fn models_dir(&self) -> PathBuf {
        self.opts.models_dir.clone().unwrap_or_else(|| PathBuf::from(&self.data_dir).join("models"))
    }

    /// Включение: OFFLINE → STARTING → READY (загрузка движков — в фоне, вызов не блокирует).
    /// Выключение: сразу OFFLINE, микрофон освобождается.
    pub fn power(self: &Arc<Self>, on: bool) {
        if !on {
            let (changed, ear) = {
                let mut g = self.lock();
                g.generation += 1;
                let changed = g.state != AssistantState::Offline;
                g.state = AssistantState::Offline;
                (changed, g.ear.take())
            };
            drop(ear); // останавливает поток слуха и микрофон
            if changed {
                self.listener.on_state(AssistantState::Offline);
            }
            return;
        }
        let gen = {
            let mut g = self.lock();
            if g.state != AssistantState::Offline && g.state != AssistantState::Error {
                return; // уже включается или работает
            }
            g.generation += 1;
            g.state = AssistantState::Starting;
            g.generation
        };
        self.listener.on_state(AssistantState::Starting);
        let me = Arc::clone(self);
        thread::Builder::new()
            .name("jarvis-start".into())
            .spawn(move || {
                let r = me.start_engines(gen);
                me.finish_start(gen, r);
            })
            .expect("spawn jarvis-start");
    }

    pub(crate) fn pro_wake_enabled(&self) -> bool {
        self.opts.commands
    }

    fn hearing_models(&self) -> HearingModels {
        let dir = self.models_dir();
        if self.pro_wake_enabled() {
            HearingModels::for_pro(&dir)
        } else {
            HearingModels::for_free(&dir)
        }
    }

    fn start_engines(self: &Arc<Self>, gen: u64) -> Result<(), String> {
        if !self.opts.hearing {
            return Ok(());
        }
        let models = self.hearing_models();
        // ASR must be available before accepting a wake/command. Prioritize it over
        // speaker identification and avoid compiling the same model on rapid restarts.
        let asr = {
            let mut cached = self.asr.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(a) = cached.as_ref() {
                Arc::clone(a)
            } else {
                let t = std::time::Instant::now();
                let a = hearing::load_asr(&models)?.ok_or_else(|| "модель распознавания недоступна".to_string())?;
                *cached = Some(Arc::clone(&a));
                drop(cached);
                log::info!("распознавание загружено за {} мс", t.elapsed().as_millis());
                self.event(format!(r#"{{"t":"engines","asr_load_ms":{}}}"#, t.elapsed().as_millis()));
                a
            }
        };
        let engines = match self.engines.get() {
            Some(e) => Arc::clone(e),
            None => {
                // OWW is the default in both apps. Free stays on V2; Pro uses the
                // trained V3 classifier. Vosk is explicit via wake_backend / env.
                let want = hearing::resolve_wake_backend(
                    Some(Path::new(&self.data_dir)),
                    false,
                    &models.vosk_dir,
                );
                let (e, backend) = match HearingEngines::load_backend(&models, want) {
                    Ok(e) => (e, want),
                    Err(err) if want == jarvis_wake::WakeBackendKind::Vosk => {
                        log::warn!("Vosk wake недоступен ({err}) — fallback на OWW");
                        let e = HearingEngines::load_backend(&models, jarvis_wake::WakeBackendKind::Oww)?;
                        (e, jarvis_wake::WakeBackendKind::Oww)
                    }
                    Err(err) => return Err(err),
                };
                match backend {
                    jarvis_wake::WakeBackendKind::Oww => {
                        log::info!("бэкенд слова: oww ({})", models.wake_classifier.display());
                    }
                    jarvis_wake::WakeBackendKind::Vosk => {
                        log::info!("бэкенд слова: vosk ({})", models.vosk_dir.display());
                    }
                }
                log::info!("модели слуха загружены за {} мс", e.load_ms);
                self.event(format!(
                    r#"{{"t":"engines","hearing_load_ms":{},"wake_backend":"{}"}}"#,
                    e.load_ms,
                    backend.as_str()
                ));
                Arc::clone(self.engines.get_or_init(|| e))
            }
        };
        if self.lock().generation != gen { return Ok(()); }
        #[cfg(feature = "pro-adaptive-wake")]
        let wake_learning_mode = {
            let inner = self.lock();
            inner.wake_learning_mode.clone()
        };
        #[cfg(not(feature = "pro-adaptive-wake"))]
        let wake_learning_mode = "off".to_owned();
        let pro = self.pro_wake_enabled();
        let ear = ear::Ear::start(Arc::clone(self), gen, engines, asr, self.voice.get().cloned().flatten(), pro, wake_learning_mode)?;
        {
            let mut g = self.lock();
            if g.generation == gen {
                #[cfg(feature = "pro-adaptive-wake")]
                if pro {
                    // Settings may change while the microphone is opening.
                    ear.send(ear::Cmd::AdaptiveMode(g.wake_learning_mode.clone()));
                }
                g.ear = Some(ear);
            }
        }
        self.push_voice_lock();
        let level = self.lock().wake_sensitivity;
        self.send_ear(ear::Cmd::WakeSensitivity(level));
        // Модель голоса — в фоне: слух уже работает, проверка голоса включится через несколько секунд.
        let me = Arc::clone(self);
        let models = self.hearing_models();
        thread::Builder::new()
            .name("jarvis-voice-load".into())
            .spawn(move || {
                let voice = match me.voice.get() {
                    Some(v) => Ok(v.clone()),
                    None => {
                        let t = std::time::Instant::now();
                        hearing::load_voice(&models).map(|v| {
                            log::info!("модель голоса загружена за {} мс", t.elapsed().as_millis());
                            me.event(format!(r#"{{"t":"engines","voice_load_ms":{}}}"#, t.elapsed().as_millis()));
                            me.voice.get_or_init(|| v).clone()
                        })
                    }
                };
                match voice {
                    Ok(v) => {
                        if let Some(ear) = &me.lock().ear {
                            ear.send(ear::Cmd::VoiceModel(v));
                        }
                    }
                    Err(e) => log::error!("{e}"),
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_mic_route(&self, device: i32, phone: i32, bluetooth: bool) {
        self.lock().mic_route = jarvis_audio::MicRoute { device: device.max(0), phone: phone.max(0), bluetooth };
    }

    pub(crate) fn mic_route(&self) -> jarvis_audio::MicRoute {
        self.lock().mic_route
    }

    /// Stops actual AAudio capture on the ear thread. Retains models/settings and the user's
    /// power intent; a resumed ear starts at the wake word, never at a queued command.
    pub fn set_capture_suspended(&self, suspended: bool) {
        use std::sync::atomic::Ordering;
        // State and epoch must change atomically: ASR results from before even a very short
        // interruption must not slip through between two independent atomic reads.
        let _ = self.capture_gate.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |old| {
            ((old & 1 != 0) != suspended).then(|| ((old & !1).wrapping_add(2)) | u64::from(suspended))
        });
    }

    pub(crate) fn capture_gate(&self) -> (bool, u64) {
        use std::sync::atomic::Ordering;
        let gate = self.capture_gate.load(Ordering::SeqCst);
        (gate & 1 != 0, gate >> 1)
    }

    fn finish_start(&self, gen: u64, result: Result<(), String>) {
        let next = match &result {
            Ok(()) => AssistantState::Ready,
            Err(_) => AssistantState::Error,
        };
        {
            let mut g = self.lock();
            if g.generation != gen || g.state != AssistantState::Starting {
                return; // за время запуска Джарвиса выключили — не воскрешаем
            }
            g.state = next;
        }
        if let Err(e) = result {
            log::error!("start failed: {e}");
            self.event(format!(r#"{{"t":"error","text":{}}}"#, json_str(&e)));
        }
        self.listener.on_state(next);
    }

    /// Кнопка микрофона: слушать команду прямо сейчас, без слова «Джарвис».
    /// Перестать ждать фразу (кнопка «отмена») и вернуться к ожиданию «Джарвис».
    pub fn cancel_listen(&self) {
        if let Some(ear) = &self.lock().ear {
            ear.send(ear::Cmd::Cancel);
        }
    }

    pub fn listen_now(&self) {
        if self.capture_gate().0 { return; }
        if let Some(ear) = &self.lock().ear {
            ear.send(ear::Cmd::ListenNow);
        }
    }

    /// Чувствительность слова «Джарвис» (0 — низкая, 1 — средняя, 2 — высокая). Запоминается до перезапуска слуха.
    pub fn set_wake_sensitivity(&self, level: u8) {
        self.lock().wake_sensitivity = level.min(2);
        self.send_ear(ear::Cmd::WakeSensitivity(level.min(2)));
    }

    /// Compatibility switch: enable collection in shadow mode. Applying the
    /// profile requires an explicit `set_wake_learning_mode("on")` call.
    #[cfg(feature = "pro-adaptive-wake")]
    pub fn set_wake_learning(&self, enabled: bool) -> bool {
        self.set_wake_learning_mode(if enabled { "shadow" } else { "off" })
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn set_wake_learning_mode(&self, mode: &str) -> bool {
        if !self.pro_wake_enabled() {
            return false;
        }
        if jarvis_wake::AdaptiveMode::parse(mode).is_none() { return false; }
        let mut inner = self.lock();
        inner.wake_learning_mode = mode.to_owned();
        if let Some(ear) = &inner.ear {
            ear.send(ear::Cmd::AdaptiveMode(mode.to_owned()));
        }
        true
    }

    /// Статус локального wake-профиля: [positive, negative, revision]. Только Pro.
    #[cfg(feature = "pro-adaptive-wake")]
    pub fn wake_learning_state(&self) -> Option<(u32, u32, u64, String)> {
        if !self.pro_wake_enabled() {
            return None;
        }
        let dir = PathBuf::from(&self.data_dir).join(ear::ADAPTIVE_WAKE);
        let backup = dir.with_extension("bin.bak");
        let profile = ear::load_adaptive(&dir, &backup);
        let (positive, negative, revision) = profile.map(|p| (p.positive_count() as u32, p.negative_count() as u32, p.revision())).unwrap_or((0, 0, 0));
        Some((positive, negative, revision, self.lock().wake_learning_mode.clone()))
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn wake_learning_backend(&self) -> &'static str {
        self.engines.get().map(|e| e.backend()).unwrap_or_else(|| {
            hearing::resolve_wake_backend(Some(Path::new(&self.data_dir)), false, &self.hearing_models().vosk_dir)
        }).as_str()
    }

    /// Явная метка последнего wake: true — подтверждённый, false — ложное срабатывание.
    #[cfg(feature = "pro-adaptive-wake")]
    pub fn wake_feedback(&self, accepted: bool) -> bool {
        if !self.pro_wake_enabled() {
            return false;
        }
        let (reply, result) = std::sync::mpsc::channel();
        {
            let inner = self.lock();
            if inner.wake_learning_mode == "off" { return false; }
            let Some(ear) = &inner.ear else { return false };
            ear.send(ear::Cmd::WakeFeedback(accepted, reply));
        }
        result.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(false)
    }

    /// Удаляет персональные примеры и профиль-файл. Только Pro.
    #[cfg(feature = "pro-adaptive-wake")]
    pub fn clear_wake_learning(&self) -> bool {
        if !self.pro_wake_enabled() {
            return false;
        }
        let (reply, result) = std::sync::mpsc::channel();
        {
            let inner = self.lock();
            if let Some(ear) = &inner.ear {
                ear.send(ear::Cmd::ClearAdaptive(reply));
            } else {
                // A starting ear may already have loaded the old file without
                // publishing its command queue yet. Let the caller retry when ready.
                if inner.state == AssistantState::Starting { return false; }
                let path = PathBuf::from(&self.data_dir).join(ear::ADAPTIVE_WAKE);
                let backup = path.with_extension("bin.bak");
                return ear::remove_adaptive_files(&path, &backup).is_ok();
            }
        }
        result.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(false)
    }

    /// Слушать без «Джарвис», но только владельца (продолжение разговора, Live).
    pub fn listen_verified(&self) {
        if self.capture_gate().0 { return; }
        if let Some(ear) = &self.lock().ear {
            ear.send(ear::Cmd::ListenVerified);
        }
    }

    pub fn listen_window(&self, ms: u32) {
        if !self.capture_gate().0 { self.send_ear(ear::Cmd::ListenWindow(ms)); }
    }

    pub(crate) fn send_ear(&self, c: ear::Cmd) {
        if let Some(ear) = &self.lock().ear {
            ear.send(c);
        }
    }

    /// Платформа начала (true) / закончила (false) говорить ответ — слух не принимает его за команду.
    pub fn set_speaking(&self, on: bool) {
        if let Some(ear) = &self.lock().ear {
            ear.send(ear::Cmd::Speaking(on));
        }
        if !on && self.state() == AssistantState::Speaking {
            self.set_state(AssistantState::Ready);
        }
    }

    /// Записать образец голоса владельца: следующие `n` раз «Джарвис». Работает при включённом слухе.
    pub fn enroll_voice(&self, n: u32) -> bool {
        match &self.lock().ear {
            Some(ear) => {
                ear.send(ear::Cmd::Enroll(n as usize));
                true
            }
            None => false,
        }
    }

    /// Записать своё слово-активатор: человек произносит его `n` раз (не меньше 3), по одному, с паузой.
    /// Прогресс — события `word_enroll_progress` / `word_enroll_rejected` / `word_enrolled` / `word_enroll_timeout`.
    /// Слово сохраняется в папке данных (`custom_wake.bin`) и дальше заменяет «Джарвис». Работает при включённом слухе.
    pub fn enroll_wake_word(&self, text: String, n: u32) -> bool {
        if !hearing::valid_word_enrollment(&text, n as usize) {
            return false;
        }
        match &self.lock().ear {
            Some(ear) => {
                ear.send(ear::Cmd::EnrollWord(text, n as usize));
                true
            }
            None => false,
        }
    }

    pub fn cancel_wake_word_enrollment(&self) {
        self.send_ear(ear::Cmd::CancelWordEnroll);
    }

    /// Забыть своё слово — снова отзывается на «Джарвис».
    pub fn clear_wake_word(&self) {
        let inner = self.lock();
        if let Some(ear) = &inner.ear {
            ear.send(ear::Cmd::ClearWord);
        } else if let Err(e) = ear::remove_custom_wake(&PathBuf::from(&self.data_dir).join(ear::CUSTOM_WAKE)) {
            log::error!("не удалось удалить своё слово: {e}");
        }
    }

    /// Своё слово-активатор, если записано (как его ввёл человек).
    pub fn wake_word(&self) -> Option<String> {
        let b = std::fs::read(PathBuf::from(&self.data_dir).join(ear::CUSTOM_WAKE)).ok()?;
        jarvis_wake::CustomWord::from_bytes(&b).map(|w| w.text)
    }

    /// Забыть образец голоса (проверка голоса выключается до новой записи).
    pub fn clear_voice(&self) {
        let _ = std::fs::remove_file(PathBuf::from(&self.data_dir).join("voiceprint.bin"));
        if let Some(ear) = &self.lock().ear {
            ear.send(ear::Cmd::ClearVoice);
        }
    }

    /// Сменить состояние, если включение всё то же (поток слуха не должен оживить выключенного Джарвиса).
    pub(crate) fn set_state_if(&self, gen: u64, st: AssistantState) {
        {
            let mut g = self.lock();
            if g.generation != gen || g.state == st || g.state == AssistantState::Offline {
                return;
            }
            g.state = st;
        }
        self.listener.on_state(st);
    }

    pub(crate) fn self_arc(&self) -> Arc<Core> {
        self.me.upgrade().expect("ядро живо")
    }

    /// Сменить состояние (если Джарвис включён).
    pub(crate) fn set_state(&self, st: AssistantState) {
        {
            let mut g = self.lock();
            if g.state == st || g.state == AssistantState::Offline {
                return;
            }
            g.state = st;
        }
        self.listener.on_state(st);
    }

    pub(crate) fn event(&self, json: String) {
        self.listener.on_event(json);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Отравленный мьютекс после паники в другом потоке — не повод падать: состояние простое.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Строка в JSON (кавычки и экранирование).
pub(crate) fn json_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    struct Chan(Mutex<mpsc::Sender<AssistantState>>);
    impl Listener for Chan {
        fn on_state(&self, s: AssistantState) {
            let _ = self.0.lock().unwrap().send(s);
        }
        fn on_event(&self, _json: String) {}
    }

    #[test]
    fn hearing_only_supports_custom_words_and_keeps_pro_adaptation_isolated() {
        let dir = std::env::temp_dir().join(format!("jarvis-wake-isolation-{}", std::process::id()));
        let oww = dir.join("models/openwakeword");
        std::fs::create_dir_all(&oww).unwrap();
        std::fs::write(oww.join("djarvis_v3.onnx"), []).unwrap();
        let template = dir.join(ear::CUSTOM_WAKE);
        let word = jarvis_wake::CustomWord::phrase_only("Пятница", &["пятница".into()], 5);
        std::fs::write(&template, word.to_bytes()).unwrap();
        let (tx, _) = mpsc::channel();
        let data_dir = dir.to_string_lossy().into_owned();
        let core = Core::with_options(
            data_dir.clone(),
            Arc::new(Chan(Mutex::new(tx))),
            CoreOptions { hearing: true, models_dir: None, commands: false },
        );
        assert!(core.hearing_models().wake_classifier.ends_with("djarvis_v2.onnx"));
        assert_eq!(core.wake_word().as_deref(), Some("Пятница"));
        assert!(!core.enroll_wake_word("Пятница".into(), 5));
        assert!(!core.enroll_wake_word("123".into(), 5));
        core.clear_wake_word();
        assert!(core.wake_word().is_none());
        assert!(!template.exists());

        #[cfg(feature = "pro-adaptive-wake")]
        {
            let profile = dir.join(ear::ADAPTIVE_WAKE);
            let backup = profile.with_extension("bin.bak");
            std::fs::write(&profile, b"private-pro-profile").unwrap();
            std::fs::write(&backup, b"private-pro-backup").unwrap();
            assert!(!core.set_wake_learning(true));
            assert!(!core.set_wake_learning_mode("on"));
            assert!(core.wake_learning_state().is_none());
            assert!(!core.wake_feedback(false));
            assert!(!core.clear_wake_learning());
            assert_eq!(std::fs::read(&profile).unwrap(), b"private-pro-profile");
            assert_eq!(std::fs::read(&backup).unwrap(), b"private-pro-backup");
        }

        let (tx, _) = mpsc::channel();
        let pro = Core::new(data_dir, Arc::new(Chan(Mutex::new(tx))));
        assert!(pro.hearing_models().wake_classifier.ends_with("djarvis_v3.onnx"));
        std::fs::write(&template, word.to_bytes()).unwrap();
        assert_eq!(pro.wake_word().as_deref(), Some("Пятница"));
        pro.clear_wake_word();
        assert!(!template.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn core() -> (Arc<Core>, mpsc::Receiver<AssistantState>) {
        let (tx, rx) = mpsc::channel();
        let opts = CoreOptions { hearing: false, models_dir: None, commands: true };
        (Core::with_options("/tmp".into(), Arc::new(Chan(Mutex::new(tx))), opts), rx)
    }

    #[cfg(feature = "pro-adaptive-wake")]
    #[test]
    fn pro_learning_defaults_to_shadow_and_requires_explicit_application() {
        let (c, _) = core();
        assert_eq!(c.wake_learning_state().unwrap().3, "shadow");
        assert!(!c.set_wake_learning_mode("invalid"));
        assert_eq!(c.wake_learning_state().unwrap().3, "shadow");
        assert!(c.set_wake_learning_mode("on"));
        assert_eq!(c.wake_learning_state().unwrap().3, "on");
        assert!(c.set_wake_learning(true));
        assert_eq!(c.wake_learning_state().unwrap().3, "shadow");
        assert!(c.set_wake_learning(false));
        assert_eq!(c.wake_learning_state().unwrap().3, "off");
        assert!(!c.wake_feedback(true), "no ear/candidate cannot report saved feedback");
    }

    #[test]
    fn power_on_goes_starting_then_ready() {
        let (c, rx) = core();
        assert_eq!(c.state(), AssistantState::Offline);
        c.power(true);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), AssistantState::Starting);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), AssistantState::Ready);
        assert_eq!(c.state(), AssistantState::Ready);
    }

    #[test]
    fn power_on_twice_is_ignored() {
        let (c, rx) = core();
        c.power(true);
        c.power(true);
        let got: Vec<_> = rx.iter().take(2).collect();
        assert_eq!(got, vec![AssistantState::Starting, AssistantState::Ready]);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn power_off_during_start_wins() {
        let (c, _rx) = core();
        c.power(true);
        c.power(false);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(c.state(), AssistantState::Offline);
    }

    #[test]
    fn missing_models_give_error_state() {
        let (tx, rx) = mpsc::channel();
        let c = Core::with_options("/nonexistent".into(), Arc::new(Chan(Mutex::new(tx))), CoreOptions::default());
        c.power(true);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), AssistantState::Starting);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), AssistantState::Error);
    }

    #[test]
    fn state_names_match_ui() {
        assert_eq!(AssistantState::Ready.as_str(), "READY");
        assert_eq!(AssistantState::Speaking.as_str(), "SPEAKING");
    }

    #[test]
    fn mic_route_survives_power_cycle_and_defaults_to_phone() {
        let (c, _) = core();
        c.set_mic_route(14, 2, true);
        assert_eq!(c.mic_route(), jarvis_audio::MicRoute { device: 14, phone: 2, bluetooth: true });
        c.power(false);
        assert_eq!(c.mic_route().device, 14);
        c.set_mic_route(2, 2, false);
        assert_eq!(c.mic_route(), jarvis_audio::MicRoute { device: 2, phone: 2, bluetooth: false });
    }

    #[test]
    fn brief_capture_interruption_invalidates_old_results_without_repowering() {
        let (c, _) = core();
        let initial = c.capture_gate();
        c.set_capture_suspended(true);
        let paused = c.capture_gate();
        assert!(paused.0);
        c.set_capture_suspended(true);
        assert_eq!(c.capture_gate(), paused);
        c.set_capture_suspended(false);
        assert!(!c.capture_gate().0);
        assert_ne!(c.capture_gate().1, initial.1);
        c.power(false);
        c.set_capture_suspended(false);
        assert_eq!(c.state(), AssistantState::Offline);
    }

    struct Events(Mutex<Vec<String>>);
    impl Listener for Events {
        fn on_state(&self, _s: AssistantState) {}
        fn on_event(&self, json: String) {
            self.0.lock().unwrap().push(json);
        }
    }

    #[test]
    fn pro_personality_names_the_assistant_offline_and_styles_the_time() {
        let ev = Arc::new(Events(Mutex::new(Vec::new())));
        let options = CoreOptions { hearing: false, models_dir: None, commands: true };
        let c = Core::with_options(String::new(), ev.clone(), options.clone());
        assert!(c.set_personality("  Пятница  ", "Отвечай спокойно."));
        assert!(!c.set_personality("123", ""));
        c.set_ai("LOCAL", false, "BALANCED", "minimal");
        c.handle_text("Пятница, как тебя зовут?", Voice::Owner);
        assert!(ev.0.lock().unwrap().iter().any(|e| e.contains(r#""text":"Пятница.""#)));
        assert!(c.wake_word().is_none());

        c.handle_text("который час", Voice::Owner);
        c.action_result(1, true, r#"{"time":"14:05"}"#);
        assert!(ev.0.lock().unwrap().iter().any(|e| e.contains(r#""text":"14:05.""#)));

        let free = Core::with_options(String::new(), ev, CoreOptions { commands: false, ..options });
        assert!(!free.set_personality("Пятница", ""));
    }

    #[test]
    fn command_cycle() {
        let ev = Arc::new(Events(Mutex::new(Vec::new())));
        let c = Core::with_options("/tmp".into(), ev.clone(), CoreOptions { hearing: false, models_dir: None, commands: true });
        c.handle_text("который час", Voice::Owner);
        let action = ev.0.lock().unwrap().iter().find(|e| e.contains(r#""t":"action""#)).cloned().expect("action");
        assert!(action.contains(r#""command":"time.now""#), "{action}");
        let id: u64 = action.split(r#""id":"#).nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
        c.action_result(id, true, r#"{"time":"14:05"}"#);
        let say = ev.0.lock().unwrap().last().cloned().unwrap();
        assert!(say.contains("14:05"), "{say}");
        // Вопрос — сразу слушать ответ.
        c.handle_text("поставь таймер", Voice::Owner);
        let say = ev.0.lock().unwrap().iter().rev().find(|e| e.contains(r#""t":"say""#)).cloned().unwrap();
        assert!(say.contains("На сколько") && say.contains(r#""listen":true"#), "{say}");
        c.handle_text("на пять минут", Voice::Owner);
        assert!(ev.0.lock().unwrap().iter().any(|e| e.contains(r#""command":"timer.set""#) && e.contains("300")));
    }

    #[test]
    fn agent_routine_saves_and_runs() {
        let dir = std::env::temp_dir().join(format!("jc-agent-routine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ev = Arc::new(Events(Mutex::new(Vec::new())));
        let c = Core::with_options(dir.to_string_lossy().into(), ev.clone(), CoreOptions { hearing: false, models_dir: None, commands: true });
        assert_eq!(c.routine_save("", "мой вечерний ритуал", "сделай сам: включи тёмную тему в ютубе"), "");
        let json = c.routines_json();
        assert!(json.contains("сделай сам: включи тёмную тему в ютубе"), "{json}");
        c.handle_text("мой вечерний ритуал", Voice::Owner);
        let evs = ev.0.lock().unwrap();
        assert!(evs.iter().any(|e| e.contains(r#""command":"agent.do""#) && e.contains("тему в ютубе")), "{evs:?}");
    }

    #[test]
    fn routine_cycle() {
        let dir = std::env::temp_dir().join(format!("jc-routine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ev = Arc::new(Events(Mutex::new(Vec::new())));
        let c = Core::with_options(dir.to_string_lossy().into(), ev.clone(), CoreOptions { hearing: false, models_dir: None, commands: true });
        c.handle_text("Джарвис, доброе утро", Voice::Owner);
        let ids: Vec<(u64, String)> = ev.0.lock().unwrap().iter().filter(|e| e.contains(r#""t":"action""#)).map(|a| {
            let id = a.split(r#""id":"#).nth(1).unwrap().split(',').next().unwrap().parse().unwrap();
            (id, a.clone())
        }).collect();
        // Смена режима + яркость + погода.
        assert_eq!(ids.len(), 3, "{:?}", ev.0.lock().unwrap());
        assert!(ids[0].1.contains(r#""command":"mode.set""#) && ids[0].1.contains("normal"), "{}", ids[0].1);
        // Шаги молчат; в конце — погода (report) и итоговая фраза; невыполненный шаг назван.
        for (id, a) in &ids {
            if a.contains("weather.get") {
                c.action_result(*id, true, r#"{"weather":"Сейчас +3 градуса."}"#);
            } else if a.contains("brightness.set") {
                c.action_result(*id, false, r#"{"error":"Нет доступа к яркости, сэр."}"#);
            } else {
                c.action_result(*id, true, "{}");
            }
        }
        let says: Vec<String> = ev.0.lock().unwrap().iter().filter(|e| e.contains(r#""t":"say""#)).cloned().collect();
        assert_eq!(says.len(), 1, "{says:?}");
        assert!(says[0].contains("+3") && says[0].contains("Нет доступа к яркости") && says[0].contains("Доброе утро"), "{}", says[0]);
        // Своя команда голосом и запуск по ней.
        c.handle_text("когда я говорю поехали, включи музыку и выключи фонарик", Voice::Owner);
        assert!(ev.0.lock().unwrap().last().unwrap().contains("Запомнил"));
        c.handle_text("поехали", Voice::Owner);
        assert!(ev.0.lock().unwrap().iter().any(|e| e.contains(r#""command":"music.play""#)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json_str("a\"b\\c\n"), r#""a\"b\\c\n""#);
    }
}
