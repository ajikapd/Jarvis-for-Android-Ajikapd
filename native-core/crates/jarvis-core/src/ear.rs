//! Поток слуха: микрофон → [`Hearing`] → состояние и события ядра.

use std::fs;
use std::path::PathBuf;
#[cfg(feature = "pro-adaptive-wake")]
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jarvis_audio::{drain, Capture, MicMode, MicRoute};

use crate::hearing::{Hearing, HearingConfig, HearingEngines, HearingEvent, SAMPLE_RATE};
use crate::voice_trace;
use serde_json::json;
#[cfg(feature = "pro-adaptive-wake")]
use crate::hearing::AdaptiveCandidate;
use crate::{AssistantState, Core};

pub(crate) enum Cmd {
    ListenNow,
    /// Слушать без слова, но принять фразу только от владельца (продолжение разговора, Live).
    ListenVerified,
    ListenWindow(u32),
    /// Чувствительность слова «Джарвис»: 0…2.
    WakeSensitivity(u8),
    /// Включить/выключить локальную персональную адаптацию (Pro).
    #[cfg(feature = "pro-adaptive-wake")]
    AdaptiveMode(String),
    /// Сбросить локальную память wake-адаптации (Pro).
    #[cfg(feature = "pro-adaptive-wake")]
    ClearAdaptive(mpsc::Sender<bool>),
    /// Явная пользовательская метка для последнего срабатывания (Pro).
    #[cfg(feature = "pro-adaptive-wake")]
    WakeFeedback(bool, mpsc::Sender<bool>),
    /// Записать образец голоса из следующих `n` «Джарвис».
    Enroll(usize),
    /// Записать своё слово-активатор: текст и сколько раз произнести.
    EnrollWord(String, usize),
    CancelWordEnroll,
    /// Вернуться к слову «Джарвис» (своё слово забыто).
    ClearWord,
    /// Забыть образец голоса.
    ClearVoice,
    /// Догружена модель голоса.
    VoiceModel(Option<std::sync::Arc<jarvis_voiceid::VoiceModel>>),
    /// Джарвис говорит (true) / договорил (false) — не слушать его собственный голос.
    Speaking(bool),
    /// «Отзываться только на владельца».
    VoiceLock(bool),
    /// Перестать ждать фразу.
    Cancel,
}

/// Сколько ещё не слушать после того, как Джарвис договорил (эхо, хвост динамика).
const SPEAK_TAIL: Duration = Duration::from_millis(700);

const VOICEPRINT: &str = "voiceprint.bin";
/// Своё слово-активатор (шаблон по записям владельца).
pub(crate) const CUSTOM_WAKE: &str = "custom_wake.bin";
/// Локальный бинарный профиль wake-адаптации, без исходных WAV.
#[cfg(feature = "pro-adaptive-wake")]
pub(crate) const ADAPTIVE_WAKE: &str = "adaptive_wake.bin";

pub(crate) fn remove_custom_wake(path: &std::path::Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Работающий слух. При уничтожении поток останавливается, микрофон освобождается.
pub(crate) struct Ear {
    stop: Arc<AtomicBool>,
    tx: mpsc::Sender<Cmd>,
    join: Option<JoinHandle<()>>,
}

impl Ear {
    pub(crate) fn start(core: Arc<Core>, gen: u64, engines: Arc<HearingEngines>, asr: Arc<jarvis_asr::AsrModels>, voice: Option<Arc<jarvis_voiceid::VoiceModel>>, pro: bool, wake_learning_mode: String) -> Result<Self, String> {
        let mut config = HearingConfig::default();
        // Require speech evidence for both apps and both available backends. Noise and silence
        // are not wake events; both backends use this same production confirmation gate.
        config.confirm.speech_gate = true;
        let mut hearing = Hearing::new(&engines, config)?;
        #[cfg(feature = "strict-gigaam")]
        {
            crate::spoken_text::start_and_wait(core.models_dir());
            log::info!("strict ASR backend=gigaam: command Zipformer отключён; wake-путь штатный");
        }
        hearing.set_asr_model(Some(asr));
        hearing.set_voice_model(voice);
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let s = Arc::clone(&stop);
        // Поток AAudio нельзя передавать между потоками — открываем микрофон в потоке слуха,
        // а результат (например, «нет разрешения») ждём здесь, чтобы он ушёл в состояние ERROR.
        let join = thread::Builder::new()
            .name("jarvis-ear".into())
            .spawn(move || {
                let route = core.mic_route();
                let opened = if core.capture_gate().0 {
                    let (_, queue) = Capture::from_samples(&[]);
                    Ok((None, queue, false))
                } else { open_route(route).map(|(capture, queue, fallback)| (Some(capture), queue, fallback)) };
                match opened {
                Ok((cap, rx_audio, fallback)) => {
                    let _ = ready_tx.send(Ok(()));
                    run(core, gen, cap, rx_audio, route, fallback, hearing, rx, s, pro, wake_learning_mode);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }})
            .map_err(|e| e.to_string())?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self { stop, tx, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(format!("микрофон: {e}"))
            }
            Err(_) => Err("поток слуха завершился при запуске".into()),
        }
    }

    pub(crate) fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

fn open_route(route: MicRoute) -> Result<(Capture, jarvis_audio::Consumer<i16>, bool), String> {
    let mode = if route.bluetooth { MicMode::EchoCancel } else { MicMode::Plain };
    let first = match Capture::open_device(mode, route.device) {
        Ok((c, q)) if route.device != route.phone && route.phone != 0 && c.device_id() == route.phone => {
            // Some HALs accept a Bluetooth device ID yet capture the built-in mic.
            // Reopen it explicitly as phone capture and retain retry/fallback state.
            drop(c);
            drop(q);
            log::warn!("requested input {} resolved to phone {}; fallback", route.device, route.phone);
            match Capture::open_device(MicMode::Plain, route.phone) {
                Ok((c, q)) => return Ok((c, q, true)),
                Err(e) => e,
            }
        }
        Ok((c, q)) => return Ok((c, q, false)),
        Err(e) if route.device != route.phone => {
            log::warn!("гарнитура {} недоступна: {e}; микрофон телефона {}", route.device, route.phone);
            match Capture::open_device(MicMode::Plain, route.phone) {
                Ok((c, q)) => return Ok((c, q, true)),
                Err(e) => e,
            }
        }
        Err(e) => e,
    };
    if route.device == 0 && route.phone == 0 {
        return Err(first);
    }
    // Выбранный порт не открылся — микрофон по умолчанию, как до выбора маршрута.
    log::warn!("микрофон {} не открылся: {first}; беру микрофон по умолчанию", route.device);
    // Без повторных попыток: каждая сбрасывает историю слова «Джарвис».
    Capture::open_device(MicMode::Plain, 0).map(|(c, q)| (c, q, true))
}

pub(crate) fn asr_backend() -> &'static str {
    if cfg!(feature = "strict-gigaam") {
        "gigaam"
    } else {
        "local_zipformer2_small_ru_tract"
    }
}

fn report_route(core: &Core, gen: u64, attempt_id: u64, route: MicRoute, actual: i32, fallback: bool, reason: &str) {
    let event = json!({"t": "mic_route", "generation": gen, "attempt_id": attempt_id,
        "mono_ms": voice_trace::monotonic_ms(), "requested": route.device, "phone": route.phone,
        "requested_kind": if route.bluetooth { "bluetooth" } else if route.device != 0 && route.device == route.phone { "phone" } else { "unknown" },
        // Only Android's source-port inventory can classify a nonzero external port.
        "actual_kind": if actual != 0 && actual == route.phone { "phone" } else { "unknown" },
        "actual": actual, "fallback": fallback, "reason": reason});
    log::info!(target: "jarvis.voice", "{event}");
    core.event(event.to_string());
}

#[cfg(target_os = "android")]
fn capture_session_id(capture: Option<&Capture>) -> i32 {
    capture.map_or(0, Capture::session_id)
}

#[cfg(not(target_os = "android"))]
fn capture_session_id(capture: Option<&Capture>) -> i32 {
    let _ = capture;
    0
}

fn report_capture(core: &Core, gen: u64, capture: Option<&Capture>) {
    let event = json!({"t":"capture_state", "generation":gen,
        "open":capture.is_some(), "session":capture_session_id(capture),
        "mono_ms":voice_trace::monotonic_ms()});
    log::info!(target: "jarvis.voice", "{event}");
    core.event(event.to_string());
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run(
    core: Arc<Core>,
    gen: u64,
    mut cap: Option<Capture>,
    mut q: jarvis_audio::Consumer<i16>,
    mut route: MicRoute,
    mut fallback: bool,
    mut hearing: Hearing,
    cmds: mpsc::Receiver<Cmd>,
    stop: Arc<AtomicBool>,
    #[cfg_attr(not(feature = "pro-adaptive-wake"), allow(unused_variables))]
    pro: bool,
    #[cfg_attr(not(feature = "pro-adaptive-wake"), allow(unused_variables, unused_mut))]
    mut wake_learning_mode: String,
) {
    let mut gate_epoch = core.capture_gate().1;
    let mut was_suspended = false;
    report_capture(&core, gen, cap.as_ref());
    let mut retry_at = Instant::now() + if cap.is_none() { Duration::ZERO } else { Duration::from_secs(if route.bluetooth { 1 } else { 3 }) };
    let mut last_pcm = Instant::now();
    let mut reported = None;
    let mut reported_attempt = 0;
    let vp_path = PathBuf::from(core.data_dir()).join(VOICEPRINT);
    if let Some(vp) = fs::read(&vp_path).ok().and_then(|b| jarvis_voiceid::VoicePrint::from_bytes(&b)) {
        log::info!("образец голоса загружен ({} записей)", vp.samples);
        hearing.set_voiceprint(Some(vp));
    }
    let word_path = PathBuf::from(core.data_dir()).join(CUSTOM_WAKE);
    if let Some(w) = fs::read(&word_path).ok().and_then(|b| jarvis_wake::CustomWord::from_bytes(&b)) {
        log::info!("своё слово «{}» загружено ({} записей, порог {:.2})", w.text, w.recordings, w.threshold);
        hearing.set_custom_word(Some(Arc::new(w)));
    }
    #[cfg(feature = "pro-adaptive-wake")]
    let adaptive_path = PathBuf::from(core.data_dir()).join(ADAPTIVE_WAKE);
    #[cfg(feature = "pro-adaptive-wake")]
    let adaptive_backup = adaptive_path.with_extension("bin.bak");
    // Free никогда не читает и не создаёт такой файл. Pro может работать и
    // без адаптации; профиль хранится отдельно от voiceprint/custom_wake.
    #[cfg(feature = "pro-adaptive-wake")]
    let adaptive_profile = if pro {
        let loaded = load_adaptive(&adaptive_path, &adaptive_backup);
        let profile = jarvis_wake::shared_adaptive_wake(loaded.unwrap_or_else(|| jarvis_wake::AdaptiveWakeProfile::new("Джарвис")));
        hearing.set_adaptive_profile(Some(Arc::clone(&profile)));
        if let Some(mode) = jarvis_wake::AdaptiveMode::parse(&wake_learning_mode) { hearing.set_adaptive_mode(mode); }
        // Reconcile the active word/model before the UI can read old statistics.
        if adaptive_path.exists() || adaptive_backup.exists() {
            if let Err(e) = persist_adaptive(&profile, &adaptive_path, &adaptive_backup) {
                log::warn!("не удалось обновить wake-профиль: {e}");
            }
        }
        Some(profile)
    } else {
        None
    };
    #[cfg(feature = "pro-adaptive-wake")]
    let mut feedback_candidate: Option<(AdaptiveCandidate, Instant)> = None;
    #[cfg(feature = "pro-adaptive-wake")]
    let mut pending_positive_candidate: Option<AdaptiveCandidate> = None;
    let mut buf: Vec<i16> = Vec::with_capacity(SAMPLE_RATE as usize);
    let mut busy = Duration::ZERO;
    let mut audio_samples: u64 = 0;
    let mut window_start = Instant::now();
    let mut wake_at: Option<Instant> = None;
    // Чей голос сказал «Джарвис» — для политики команд (чужому не выполняем).
    let mut last_voice: Option<jarvis_voiceid::Verdict> = None;
    let mut unmute_at: Option<Instant> = None;
    log::info!("слух запущен");
    while !stop.load(Ordering::Acquire) {
        let (suspended, epoch) = core.capture_gate();
        let input_interrupted = suspended || epoch != gate_epoch || was_suspended;
        if input_interrupted {
            if !was_suspended || epoch != gate_epoch {
                let listening = hearing.is_listening();
                hearing.finish_attempt("external_recording");
                // Close and destroy AAudio before acknowledging release to Android. Merely
                // muting Hearing would continue competing with other recording clients.
                drop(cap.take());
                report_capture(&core, gen, None);
                drain(&mut q, &mut buf);
                buf.clear();
                if let Err(e) = hearing.reset_input() { log::error!("сброс слуха: {e}"); }
                #[cfg(feature = "pro-adaptive-wake")]
                { pending_positive_candidate = None; feedback_candidate = None; }
                wake_at = None;
                last_voice = None;
                reported = None;
                if listening { core.event(r#"{"t":"no_command","reason":"external_recording"}"#.into()); }
                core.set_state_if(gen, AssistantState::Ready);
                gate_epoch = epoch;
            }
            was_suspended = suspended;
            // Configuration updates below still apply; command starts are discarded.
            retry_at = Instant::now();
        }
        if unmute_at.is_some_and(|t| Instant::now() >= t) {
            unmute_at = None;
            hearing.set_muted(false);
        }
        while let Ok(c) = cmds.try_recv() {
            match c {
                Cmd::ListenNow | Cmd::ListenVerified | Cmd::ListenWindow(_) if input_interrupted => {}
                Cmd::Cancel => {
                    hearing.cancel_command();
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; feedback_candidate = None; }
                    core.set_state_if(gen, AssistantState::Ready);
                }
                Cmd::ListenNow | Cmd::ListenVerified | Cmd::ListenWindow(_) if hearing.is_enrolling_word() => {}
                Cmd::ListenNow => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; feedback_candidate = None; }
                    last_voice = None;
                    hearing.listen_now();
                    wake_at = Some(Instant::now());
                    core.set_state_if(gen, AssistantState::Listening);
                }
                Cmd::WakeSensitivity(level) => hearing.set_wake_sensitivity(level),
                #[cfg(feature = "pro-adaptive-wake")]
                Cmd::AdaptiveMode(mode) if pro => {
                    if let Some(parsed) = jarvis_wake::AdaptiveMode::parse(&mode) {
                        wake_learning_mode = mode;
                        hearing.set_adaptive_mode(parsed);
                        pending_positive_candidate = None;
                        feedback_candidate = None;
                        core.event(format!(r#"{{"t":"wake_learning","mode":"{}"}}"#, parsed.as_str()));
                    }
                }
                #[cfg(feature = "pro-adaptive-wake")]
                Cmd::ClearAdaptive(reply) if pro => {
                    hearing.clear_adaptive_profile();
                    feedback_candidate = None;
                    pending_positive_candidate = None;
                    let removed = remove_adaptive_files(&adaptive_path, &adaptive_backup).is_ok();
                    let _ = reply.send(removed);
                    core.event(format!(r#"{{"t":"wake_learning_cleared","ok":{removed}}}"#));
                }
                #[cfg(feature = "pro-adaptive-wake")]
                Cmd::WakeFeedback(accepted, reply) if pro && wake_learning_mode != "off" => {
                    let candidate = feedback_candidate.take_if(|(_, at)| at.elapsed() <= Duration::from_secs(30));
                    if let (Some(profile), Some((candidate, _))) = (&adaptive_profile, candidate) {
                        // A later command must not relabel an explicitly rejected wake.
                        pending_positive_candidate = None;
                        let changed = learn(profile, &candidate, accepted, true);
                        let saved = !changed || persist_adaptive(profile, &adaptive_path, &adaptive_backup).is_ok();
                        let _ = reply.send(saved);
                        core.event(format!(r#"{{"t":"wake_feedback","accepted":{accepted},"learned":{changed},"saved":{saved}}}"#));
                    } else {
                        let _ = reply.send(false);
                        core.event(format!(r#"{{"t":"wake_feedback","accepted":{accepted},"learned":false,"saved":false}}"#));
                    }
                }
                Cmd::ListenVerified => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; }
                    last_voice = None;
                    hearing.listen_verified();
                    wake_at = Some(Instant::now());
                    core.set_state_if(gen, AssistantState::Listening);
                }
                Cmd::ListenWindow(ms) => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; }
                    last_voice = None;
                    hearing.listen_window(ms);
                    wake_at = Some(Instant::now());
                    core.set_state_if(gen, AssistantState::Listening);
                }
                Cmd::Enroll(n) => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; feedback_candidate = None; }
                    let ok = hearing.start_enroll(n);
                    log::info!("запись образца голоса: {n} раз «Джарвис» (модель голоса: {ok})");
                    core.event(format!(r#"{{"t":"enroll","need":{n},"ok":{ok}}}"#));
                }
                Cmd::EnrollWord(text, n) => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; feedback_candidate = None; }
                    let ok = hearing.start_word_enroll(&text, n);
                    if ok {
                        wake_at = None;
                        last_voice = None;
                        core.set_state_if(gen, AssistantState::Ready);
                    }
                    log::info!("запись своего слова «{text}»: {n} раз");
                    core.event(format!(r#"{{"t":"word_enroll","text":{},"need":{n},"ok":{ok}}}"#, crate::json_str(&text)));
                }
                Cmd::CancelWordEnroll => {
                    hearing.cancel_word_enroll();
                    core.event(r#"{"t":"word_enroll_cancelled"}"#.into());
                }
                Cmd::ClearWord => {
                    hearing.cancel_word_enroll();
                    if let Err(e) = remove_custom_wake(&word_path) {
                        log::error!("не удалось удалить своё слово: {e}");
                        core.event(r#"{"t":"word_clear_failed"}"#.into());
                        continue;
                    }
                    hearing.set_custom_word(None);
                    #[cfg(feature = "pro-adaptive-wake")]
                    if let Some(profile) = &adaptive_profile {
                        pending_positive_candidate = None;
                        feedback_candidate = None;
                        if let Err(e) = persist_adaptive(profile, &adaptive_path, &adaptive_backup) {
                            log::warn!("не удалось обновить wake-профиль: {e}");
                        }
                    }
                    log::info!("своё слово забыто — снова «Джарвис»");
                    core.event(r#"{"t":"word_cleared"}"#.into());
                }
                Cmd::VoiceModel(m) => {
                    log::info!("модель голоса подключена: {}", m.is_some());
                    hearing.set_voice_model(m);
                }
                Cmd::VoiceLock(on) => {
                    log::info!("отзываться только на владельца: {on}");
                    hearing.set_voice_lock(on);
                }
                Cmd::Speaking(on) => {
                    if on {
                        unmute_at = None;
                        let was = hearing.is_listening();
                        hearing.set_muted(true);
                        #[cfg(feature = "pro-adaptive-wake")]
                        { pending_positive_candidate = None; }
                        // Слушали команду, а Джарвис заговорил (ответ, напоминание) — это не команда.
                        if was {
                            core.set_state_if(gen, AssistantState::Speaking);
                        }
                    } else {
                        unmute_at = Some(Instant::now() + SPEAK_TAIL);
                    }
                }
                Cmd::ClearVoice => {
                    hearing.set_voiceprint(None);
                    let _ = fs::remove_file(&vp_path);
                    core.event(r#"{"t":"voice_cleared"}"#.into());
                }
                #[cfg(feature = "pro-adaptive-wake")]
                Cmd::AdaptiveMode(_) => {}
                #[cfg(feature = "pro-adaptive-wake")]
                Cmd::ClearAdaptive(reply) | Cmd::WakeFeedback(_, reply) => { let _ = reply.send(false); }
            }
        }
        if suspended || core.capture_gate().0 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let desired = core.mic_route();
        let now = Instant::now();
        let broken = cap.as_ref().is_some_and(|c| c.is_broken() || now.duration_since(last_pcm) > Duration::from_secs(3));
        if desired != route || broken ||
            ((cap.is_none() || (fallback && !hearing.is_listening())) && now >= retry_at) {
            let reason = if desired != route { "requested_input_changed" } else if broken { "capture_disconnected_or_stalled" } else { "fallback_retry" };
            voice_trace::record(hearing.attempt_id(), "input_switch", json!({"reason": reason,
                "previous_requested": route.device, "requested": desired.device}));
            hearing.finish_attempt(reason);
            route = desired;
            // Close the old stream before opening the new one (some HALs allow only one input).
            drop(cap.take());
            report_capture(&core, gen, None);
            if broken { thread::sleep(Duration::from_millis(250)); }
            if hearing.is_listening() {
                core.event(r#"{"t":"no_command"}"#.into());
                core.set_state_if(gen, AssistantState::Ready);
            }
            if let Err(e) = hearing.reset_input() { log::error!("сброс слуха: {e}"); }
            #[cfg(feature = "pro-adaptive-wake")]
            { pending_positive_candidate = None; feedback_candidate = None; }
            wake_at = None;
            last_voice = None;
            reported = None;
            retry_at = now + Duration::from_secs(3);
            match open_route(route) {
                Ok((c, nq, used_fallback)) => {
                    cap = Some(c);
                    report_capture(&core, gen, cap.as_ref());
                    q = nq;
                    fallback = used_fallback;
                    if fallback { retry_at = Instant::now() + Duration::from_secs(if route.bluetooth { 1 } else { 10 }); }
                    last_pcm = Instant::now();
                }
                Err(e) => {
                    log::error!("микрофон: {e}");
                }
            }
            continue;
        }
        let Some(capture) = cap.as_ref() else {
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let actual = capture.device_id();
        if hearing.attempt_id() != reported_attempt {
            reported_attempt = hearing.attempt_id();
            report_route(&core, gen, reported_attempt, route, actual, fallback, "attempt_snapshot");
        }
        if reported != Some(actual) {
            let reason = if reported.is_some() { "android_actual_input_changed" } else { "capture_opened" };
            if reported.is_some() {
                hearing.finish_attempt("android_actual_input_changed");
                if hearing.is_listening() {
                    core.event(r#"{"t":"no_command"}"#.into());
                    core.set_state_if(gen, AssistantState::Ready);
                }
                // Discard queued audio from the former source; don't join two devices.
                drain(&mut q, &mut buf);
                if let Err(e) = hearing.reset_input() { log::error!("сброс слуха: {e}"); }
            }
            reported = Some(actual);
            #[cfg(feature = "pro-adaptive-wake")]
            hearing.set_adaptive_route(actual);
            report_route(&core, gen, hearing.attempt_id(), route, actual, fallback, reason);
        }
        if drain(&mut q, &mut buf) == 0 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        last_pcm = Instant::now();
        let t = Instant::now();
        let backlog = q.slots();
        let mut events = Vec::new();
        // Сбой в разборе звука не должен ронять слух: сбрасываем команду и слушаем дальше.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hearing.push(&buf, backlog, |ev| events.push(ev))));
        match r {
            Ok(Err(e)) => {
                log::error!("слух: {e}");
                hearing.finish_attempt("processing_error");
                hearing.cancel_command();
                core.event(r#"{"t":"no_command"}"#.into());
                core.set_state_if(gen, AssistantState::Ready);
                #[cfg(feature = "pro-adaptive-wake")]
                {
                    pending_positive_candidate = None;
                    feedback_candidate = None;
                    let _ = hearing.take_adaptive_candidate();
                }
            }
            Ok(Ok(())) => {}
            Err(_) => {
                log::error!("слух: сбой при разборе звука — команда сброшена, слушаю дальше");
                hearing.finish_attempt("processing_panic");
                hearing.cancel_command();
                #[cfg(feature = "pro-adaptive-wake")]
                { pending_positive_candidate = None; feedback_candidate = None; }
                events.clear();
                core.event(r#"{"t":"no_command"}"#.into());
                core.set_state_if(gen, AssistantState::Ready);
            }
        }
        busy += t.elapsed();
        audio_samples += buf.len() as u64;
        // An Android callback can arrive while ASR is running. Discard those results even
        // when a quick start/stop has already reopened the gate.
        if core.capture_gate() != (false, gate_epoch) || stop.load(Ordering::Acquire) {
            continue;
        }
        if hearing.attempt_id() != reported_attempt {
            reported_attempt = hearing.attempt_id();
            report_route(&core, gen, reported_attempt, route, actual, fallback, "attempt_snapshot");
        }
        for ev in events {
            if core.capture_gate() != (false, gate_epoch) || stop.load(Ordering::Acquire) { break; }
            match ev {
                HearingEvent::Wake { score, voice, end_sample } => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { if pro && wake_learning_mode != "off" {
                        let candidate = hearing.take_adaptive_candidate();
                        pending_positive_candidate = candidate;
                        feedback_candidate = candidate.map(|candidate| (candidate, Instant::now()));
                    } }
                    let _ = end_sample;
                    wake_at = Some(Instant::now());
                    let (vs, verdict) = match voice {
                        Some((s, v)) => (format!("{s:.3}"), format!("\"{v:?}\"")),
                        None => ("null".into(), "null".into()),
                    };
                    log::info!("«Джарвис» score={score:.2} голос={vs} {verdict}");
                    last_voice = voice.map(|(_, v)| v);
                    core.set_state_if(gen, AssistantState::Listening);
                    core.event(format!(r#"{{"t":"wake","attempt_id":{},"mono_ms":{},"score":{score:.3},"voice":{vs},"verdict":{verdict}}}"#, hearing.attempt_id(), voice_trace::monotonic_ms()));
                }
                HearingEvent::WakeRejected { score, voice, end_sample } => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; feedback_candidate = None; }
                    let _ = end_sample;
                    log::info!("«Джарвис» score={score:.2}, но голос чужой ({voice:.3}) — не слушаю");
                    core.event(format!(r#"{{"t":"wake_rejected","score":{score:.3},"voice":{voice:.3}}}"#));
                }
                HearingEvent::EnrollProgress { got, need, end_sample } => {
                    let _ = end_sample;
                    log::info!("образец голоса: {got}/{need}");
                    core.event(format!(r#"{{"t":"enroll_progress","got":{got},"need":{need}}}"#));
                }
                HearingEvent::EnrollTimeout { got, need } => {
                    log::info!("образец голоса не набран ({got}/{need}) — запись отменена");
                    core.event(format!(r#"{{"t":"enroll_timeout","got":{got},"need":{need}}}"#));
                }
                HearingEvent::WordEnrollProgress { got, need, heard, similarity, matches } => {
                    log::info!("слово: запись {got}/{need}, сходство {similarity:.2}");
                    core.event(format!(
                        r#"{{"t":"word_enroll_progress","got":{got},"need":{need},"heard":{},"similarity":{similarity:.3},"matches":{matches}}}"#,
                        crate::json_str(&heard)
                    ));
                }
                HearingEvent::WordEnrollRejected { reason } => {
                    log::info!("слово: запись не принята");
                    core.event(format!(r#"{{"t":"word_enroll_rejected","reason":{}}}"#, crate::json_str(&reason)));
                }
                HearingEvent::WordEnrollTimeout { got, need } => {
                    log::info!("слово не записано ({got}/{need}) — отменено");
                    core.event(format!(r#"{{"t":"word_enroll_timeout","got":{got},"need":{need}}}"#));
                }
                HearingEvent::WordEnrolled(w) => {
                    let pending = word_path.with_extension("tmp");
                    let result = fs::write(&pending, w.to_bytes()).and_then(|()| fs::rename(&pending, &word_path));
                    let ok = result.is_ok();
                    if ok {
                        hearing.set_custom_word(Some(Arc::clone(&w)));
                        #[cfg(feature = "pro-adaptive-wake")]
                        if let Some(profile) = &adaptive_profile {
                            pending_positive_candidate = None;
                            feedback_candidate = None;
                            if let Err(e) = persist_adaptive(profile, &adaptive_path, &adaptive_backup) {
                                log::warn!("не удалось обновить wake-профиль: {e}");
                            }
                        }
                    } else if let Err(e) = result {
                        let _ = fs::remove_file(&pending);
                        log::error!("не удалось сохранить своё слово: {e}");
                    }
                    log::info!("слово «{}» записано ({} записей, качество {:.2}, порог {:.2}), сохранено: {ok}", w.text, w.recordings, w.quality, w.threshold);
                    core.event(format!(
                        r#"{{"t":"word_enrolled","text":{},"recordings":{},"quality":{:.3},"threshold":{:.3},"saved":{ok}}}"#,
                        crate::json_str(&w.text), w.recordings, w.quality, w.threshold
                    ));
                }
                HearingEvent::WakeDismissed { score, reason } => {
                    log::info!("слово {score:.2} отброшено: {reason}");
                    #[cfg(feature = "pro-adaptive-wake")]
                    { if pro && wake_learning_mode != "off" && reason == "нет речи" {
                        if let (Some(profile), Some(candidate)) = (&adaptive_profile, hearing.take_adaptive_candidate()) {
                            if learn(profile, &candidate, false, false) {
                                if let Err(e) = persist_adaptive(profile, &adaptive_path, &adaptive_backup) {
                                    log::warn!("не удалось сохранить wake-профиль: {e}");
                                }
                            }
                        }
                    } }
                    core.event(format!(r#"{{"t":"wake_dismissed","score":{score:.3},"reason":{}}}"#, crate::json_str(&reason)));
                }
                HearingEvent::Enrolled(vp) => {
                    let ok = fs::write(&vp_path, vp.to_bytes()).is_ok();
                    log::info!("образец голоса записан ({} записей), сохранён: {ok}", vp.samples);
                    core.event(format!(r#"{{"t":"enrolled","samples":{},"saved":{ok}}}"#, vp.samples));
                }
                HearingEvent::SpeechStarted => core.event(format!(r#"{{"t":"speech","attempt_id":{}}}"#, hearing.attempt_id())),
                HearingEvent::Partial(t) => core.event(format!(r#"{{"t":"partial","text":{}}}"#, crate::json_str(&t))),
                HearingEvent::NoCommand => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { pending_positive_candidate = None; }
                    log::info!("после «Джарвис» команды нет");
                    core.event(format!(r#"{{"t":"no_command","attempt_id":{}}}"#, hearing.attempt_id()));
                    core.set_state_if(gen, AssistantState::Ready);
                }
                HearingEvent::Utterance(u) => {
                    #[cfg(feature = "pro-adaptive-wake")]
                    { if pro && wake_learning_mode != "off" {
                        let candidate = pending_positive_candidate.take();
                        if u.text.as_deref().is_some_and(|text| !text.trim().is_empty()) {
                            if let (Some(profile), Some(candidate)) = (&adaptive_profile, candidate) {
                                let enough_margin = candidate.observation.base_score >= candidate.observation.threshold + 0.04;
                                let owner_ok = matches!(last_voice, None | Some(jarvis_voiceid::Verdict::Owner));
                                if enough_margin && owner_ok && learn(profile, &candidate, true, false) {
                                    if let Err(e) = persist_adaptive(profile, &adaptive_path, &adaptive_backup) {
                                        log::warn!("не удалось сохранить wake-профиль: {e}");
                                    }
                                }
                            }
                        }
                    } }
                    let since_wake = wake_at.map(|w| w.elapsed().as_millis()).unwrap_or(0);
                    log::info!(
                        "команда attempt_id={}: {} мс звука, речь {} мс, конец фразы +{} мс, дораспознавание {} мс, отставание {} мс, от слова {} мс",
                        hearing.attempt_id(),
                        u.pcm.len() as u64 * 1000 / SAMPLE_RATE,
                        u.speech_ms,
                        u.endpoint_ms,
                        u.asr_tail_ms,
                        u.lag_ms,
                        since_wake
                    );
                    core.event(format!(
                        r#"{{"t":"utterance","attempt_id":{},"asr":"{}","audio_ms":{},"speech_ms":{},"endpoint_ms":{},"asr_tail_ms":{},"lag_ms":{}}}"#,
                        hearing.attempt_id(), asr_backend(),
                        u.pcm.len() as u64 * 1000 / SAMPLE_RATE,
                        u.speech_ms,
                        u.endpoint_ms,
                        u.asr_tail_ms,
                        u.lag_ms
                    ));
                    match &u.text {
                        Some(t) if !t.trim().is_empty() => {
                            // Экраны Pro ждут «request» с текстом сказанного.
                            core.event(format!(r#"{{"t":"request","attempt_id":{},"asr":"{}","text":{}}}"#, hearing.attempt_id(), asr_backend(), crate::json_str(t)));
                            if core.capture_gate() != (false, gate_epoch) || stop.load(Ordering::Acquire) { break; }
                            if core.opts.commands {
                                core.handle_text(t, crate::commands::voice_of(last_voice));
                            } else {
                                // «Только слух» (Free): фразу выполняет платформа.
                                core.set_state_if(gen, AssistantState::Ready);
                            }
                        }
                        _ => {
                            // Речь была, но не разобрана: экраны должны выйти из «слушаю» (Free ждёт этого события).
                            core.event(r#"{"t":"no_command"}"#.into());
                            core.set_state_if(gen, AssistantState::Ready);
                        }
                    }
                }
            }
        }
        if window_start.elapsed() >= Duration::from_secs(60) {
            let audio_s = audio_samples as f64 / SAMPLE_RATE as f64;
            let dropped = capture.stats.dropped.load(Ordering::Relaxed);
            log::info!(
                "слух: за {:.0} с звука обработка {:.0} мс (RTF {:.3}), потеряно сэмплов {dropped}",
                audio_s,
                busy.as_secs_f64() * 1000.0,
                busy.as_secs_f64() / audio_s.max(0.001)
            );
            core.event(format!(
                r#"{{"t":"ear_stats","rtf":{:.4},"dropped":{dropped}}}"#,
                busy.as_secs_f64() / audio_s.max(0.001)
            ));
            busy = Duration::ZERO;
            audio_samples = 0;
            window_start = Instant::now();
        }
    }
    hearing.finish_attempt("hearing_stopped");
    drop(cap.take());
    report_capture(&core, gen, None);
    log::info!("слух остановлен");
}

#[cfg(feature = "pro-adaptive-wake")]
fn learn(profile: &jarvis_wake::SharedAdaptiveWake, candidate: &AdaptiveCandidate, accepted: bool, explicit: bool) -> bool {
    let Ok(mut profile) = profile.lock() else { return false };
    if profile.mode() == jarvis_wake::AdaptiveMode::Off { return false; }
    if accepted {
        if explicit {
            profile.correct_label(&candidate.observation.embedding, candidate.observation.context, true)
        } else {
            profile.add_positive(&candidate.observation.embedding, candidate.observation.context)
        }
    } else {
        if explicit {
            profile.correct_label(&candidate.observation.embedding, candidate.observation.context, false)
        } else {
            profile.add_negative(&candidate.observation.embedding, candidate.observation.context)
        }
    }
}

#[cfg(feature = "pro-adaptive-wake")]
pub(crate) fn load_adaptive(path: &Path, backup: &Path) -> Option<jarvis_wake::AdaptiveWakeProfile> {
    use std::io::Read;
    [path, backup].into_iter().find_map(|path| {
        let mut bytes = Vec::new();
        fs::File::open(path).ok()?.take(jarvis_wake::MAX_PROFILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes).ok()?;
        jarvis_wake::AdaptiveWakeProfile::from_bytes(&bytes)
    })
}

/// Сохраняет новый профиль атомарно и оставляет предыдущую валидную версию
/// для восстановления после прерывания/повреждения записи.
#[cfg(feature = "pro-adaptive-wake")]
fn persist_adaptive(
    profile: &jarvis_wake::SharedAdaptiveWake,
    path: &Path,
    backup: &Path,
) -> std::io::Result<()> {
    let bytes = profile
        .lock()
        .map_err(|_| std::io::Error::other("wake profile lock poisoned"))?
        .to_bytes();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    if let Ok(previous) = fs::read(path) {
        if jarvis_wake::AdaptiveWakeProfile::from_bytes(&previous).is_some() {
            let backup_tmp = backup.with_extension("bin.tmp");
            fs::write(&backup_tmp, previous)?;
            fs::rename(backup_tmp, backup)?;
        }
    }
    let tmp = path.with_extension("bin.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)
}

#[cfg(feature = "pro-adaptive-wake")]
pub(crate) fn remove_adaptive_files(path: &Path, backup: &Path) -> std::io::Result<()> {
    let mut error = None;
    for file in [path.to_path_buf(), backup.to_path_buf(), path.with_extension("bin.tmp"), backup.with_extension("bin.tmp")] {
        match fs::remove_file(file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => { error = Some(e); }
        }
    }
    error.map_or(Ok(()), Err)
}

#[cfg(all(test, feature = "pro-adaptive-wake"))]
mod adaptive_tests {
    use super::*;
    use jarvis_wake::{AdaptiveContext, AdaptiveMode, AdaptiveObservation, AdaptiveWakeProfile, EMB_DIM};

    fn candidate() -> AdaptiveCandidate {
        let mut embedding = [0.0; EMB_DIM];
        embedding[0] = 1.0;
        AdaptiveCandidate { observation: AdaptiveObservation {
            embedding, context: AdaptiveContext { rms: 800.0, noise_floor: 100.0, route: 7 },
            base_score: 0.8, threshold: 0.5, proposed_score: 0.8, end_sample: 16_000,
        } }
    }

    #[test]
    fn corrupt_primary_recovers_last_valid_profile_and_clear_removes_all_copies() {
        let dir = std::env::temp_dir().join(format!("jarvis-adaptive-io-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ADAPTIVE_WAKE);
        let backup = path.with_extension("bin.bak");
        let profile = jarvis_wake::shared_adaptive_wake(AdaptiveWakeProfile::new("Джарвис"));
        assert!(learn(&profile, &candidate(), true, false));
        persist_adaptive(&profile, &path, &backup).unwrap();
        assert!(learn(&profile, &candidate(), false, true));
        persist_adaptive(&profile, &path, &backup).unwrap();
        let latest = load_adaptive(&path, &backup).unwrap();
        assert_eq!((latest.positive_count(), latest.negative_count()), (0, 1));
        fs::write(&path, b"interrupted write").unwrap();
        let restored = load_adaptive(&path, &backup).unwrap();
        assert_eq!((restored.positive_count(), restored.negative_count()), (1, 0));
        fs::write(path.with_extension("bin.tmp"), b"pending").unwrap();
        fs::write(backup.with_extension("bin.tmp"), b"pending backup").unwrap();
        remove_adaptive_files(&path, &backup).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn off_cannot_learn_and_explicit_feedback_retracts_automatic_label() {
        let profile = jarvis_wake::shared_adaptive_wake(AdaptiveWakeProfile::new("Джарвис"));
        profile.lock().unwrap().set_mode(AdaptiveMode::Off);
        assert!(!learn(&profile, &candidate(), true, true));
        assert_eq!(profile.lock().unwrap().positive_count(), 0);
        profile.lock().unwrap().set_mode(AdaptiveMode::Shadow);
        assert!(learn(&profile, &candidate(), true, false));
        assert!(learn(&profile, &candidate(), false, true));
        assert!(!learn(&profile, &candidate(), true, false));
        let profile = profile.lock().unwrap();
        assert_eq!((profile.positive_count(), profile.negative_count()), (0, 1));
    }
}
