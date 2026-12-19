//! Слух: поток звука → «Джарвис» → команда → конец фразы.
//!
//! Главное отличие от Free: звук не теряется между словом и командой. Последние секунды звука
//! лежат в кольцевом буфере с абсолютными номерами сэмплов; срабатывание слова сообщает номер,
//! где слово кончилось, и команда берётся ровно с этого места — даже если человек сказал
//! «Джарвис, который час» без паузы.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use jarvis_asr::{AsrModels, AsrStream};
use jarvis_vad::{Endpoint, EndpointConfig, Endpointer, Vad, VadModel, FRAME_MS};
use jarvis_voiceid::{Verdict, VerifyConfig, VoiceModel, VoicePrint};
use jarvis_wake::{CustomWord, Recording, WakeBackendKind, WakeConfig, WakeDetector, WakeEngine, WakeModels};
#[cfg(feature = "pro-adaptive-wake")]
use jarvis_wake::{AdaptiveObservation, AdaptiveMode, SharedAdaptiveWake};
use jarvis_wake_vosk::{VoskModels, VoskWakeDetector};

use crate::custom_wake::{self, Splitter};

/// Сколько звука от начала команды «Джарвис» ещё считается обращением, а не частью фразы (2 с).
const REWAKE_WINDOW: u64 = 2 * SAMPLE_RATE as u64;
pub const SAMPLE_RATE: u64 = 16_000;
/// Сколько звука держим позади (на случай задержек обработки и для отладочных записей).
/// Сколько звука держим: с запасом больше самой длинной команды (4 с ожидания речи + до 12 с фразы).
/// Было 6 с — команда, начавшаяся раньше начала буфера, роняла слух (выход индекса за границу).
const KEEP_SAMPLES: usize = SAMPLE_RATE as usize * 20;
/// Звук слова для проверки голоса: последние 1,0 с до конца слова.
const WORD_SAMPLES: u64 = SAMPLE_RATE;
/// Vosk partial часто срабатывает на середине «Джарвис»: если сразу считать voiceid
/// по 1 с до end_sample, эмбеддинг обрезан и владелец уходит в Stranger (логи Free:
/// score wake 0.78/1.0 → voice 0.05–0.28 reject; score 0.45 позже → voice 0.4–0.55 ok).
/// Ждём ещё ~450 мс звука, затем проверяем голос по окну, заканчивающемуся позже.
const VOICE_SETTLE_SAMPLES: u64 = SAMPLE_RATE * 45 / 100;
/// Сколько ждать набора образца голоса.
const ENROLL_TIMEOUT: u64 = SAMPLE_RATE * 120;

/// Пути к моделям слуха.
#[derive(Debug, Clone)]
pub struct HearingModels {
    pub oww_dir: PathBuf,
    pub wake_classifier: PathBuf,
    /// Папка Vosk (`vosk-model-small-ru-*` или родитель `models/vosk/`).
    pub vosk_dir: PathBuf,
    pub vad: PathBuf,
    /// Модель голоса владельца; нет файла — проверки голоса нет.
    pub voice: PathBuf,
    /// Папка модели распознавания; нет — команда без текста.
    pub asr: PathBuf,
}

impl HearingModels {
    /// Standard layout. Prefer the trained Russian v3 wake classifier when packaged.
    /// `<dir>/silero/silero_vad_16k.onnx`, `<dir>/vosk/`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            oww_dir: dir.join("openwakeword"),
            wake_classifier: {
                let v3 = dir.join("openwakeword/djarvis_v3.onnx");
                if v3.is_file() { v3 } else { dir.join("openwakeword/djarvis_v2.onnx") }
            },
            vosk_dir: dir.join("vosk"),
            vad: dir.join("silero/silero_vad_16k.onnx"),
            voice: dir.join("voice/campplus_zh_en.onnx"),
            asr: dir.join("asr"),
        }
    }

    /// Free stays on the smaller, stable V2 classifier; V3 is enabled explicitly by Pro.
    pub fn for_free(dir: &Path) -> Self {
        let mut models = Self::in_dir(dir);
        models.wake_classifier = models.oww_dir.join("djarvis_v2.onnx");
        models
    }

    /// Pro prefers the latest packaged classifier; retain V2 when V3 isn't present.
    pub fn for_pro(dir: &Path) -> Self {
        Self::in_dir(dir)
    }
}

fn vosk_model_present(vosk_dir: &Path) -> bool {
    vosk_dir.join("am").is_dir()
        || vosk_dir.join("graph").is_dir()
        || vosk_dir.join("vosk-model-small-ru-0.22/am").is_dir()
        || vosk_dir.join("vosk-model-small-ru-0.22/graph").is_dir()
}

/// Resolves an engine without reading process environment or a data-directory override.
/// Exposed so builds can independently verify the packaged default and test it safely.
pub fn default_wake_backend(prefer_vosk: bool, vosk_dir: &Path) -> WakeBackendKind {
    if prefer_vosk && vosk_model_present(vosk_dir) {
        WakeBackendKind::Vosk
    } else {
        WakeBackendKind::Oww
    }
}

/// Выбор бэкенда слова: env `JARVIS_WAKE_BACKEND`, иначе файл `wake_backend` в `data_dir`,
/// иначе при `prefer_vosk` и наличии модели — Vosk, иначе OWW (безопасный default).
pub fn resolve_wake_backend(
    data_dir: Option<&Path>,
    prefer_vosk: bool,
    vosk_dir: &Path,
) -> WakeBackendKind {
    if let Ok(v) = std::env::var("JARVIS_WAKE_BACKEND") {
        if let Some(k) = WakeBackendKind::parse(&v) {
            return k;
        }
        log::warn!("JARVIS_WAKE_BACKEND={v:?} неизвестен — оставляю oww");
    }
    if let Some(dir) = data_dir {
        let p = dir.join("wake_backend");
        if let Ok(s) = std::fs::read_to_string(&p) {
            if let Some(k) = WakeBackendKind::parse(s.trim()) {
                return k;
            }
            log::warn!("{}: неизвестное значение — oww", p.display());
        }
    }
    default_wake_backend(prefer_vosk, vosk_dir)
}

/// Проверки кандидата в слово-активатор после детектора (детектор ловит с запасом, эти отсекают лишнее).
#[derive(Debug, Clone, Copy)]
pub struct WakeConfirm {
    /// Перед словом должна звучать речь (VAD): отсекает тишину, щелчки, шум.
    pub speech_gate: bool,
    /// Распознать звук перед кандидатом и найти в тексте слово «Джарвис» (нужна модель распознавания).
    pub asr_jarvis: bool,
    /// То же для своего слова (по умолчанию включено: первая ступень своего слова слабее).
    pub asr_custom: bool,
}

impl Default for WakeConfirm {
    fn default() -> Self {
        Self { speech_gate: true, asr_jarvis: false, asr_custom: true }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct HearingConfig {
    pub wake: WakeConfig,
    pub confirm: WakeConfirm,
    pub endpoint: EndpointConfig,
    pub verify: VerifyConfig,
}

impl Default for HearingConfig {
    fn default() -> Self {
        Self {
            wake: WakeConfig { threshold: 0.5, patience: 1, refractory_ms: 1500, silence_gate: true },
            confirm: WakeConfirm::default(),
            endpoint: EndpointConfig::default(),
            verify: VerifyConfig::default(),
        }
    }
}

pub(crate) fn valid_word_enrollment(text: &str, recordings: usize) -> bool {
    let text = text.trim();
    text.len() <= 120 && text.chars().any(char::is_alphabetic)
        && text.chars().all(|c| c.is_alphabetic() || c == ' ' || c == '-')
        && (jarvis_wake::ENROLL_MIN_RECORDINGS..=10).contains(&recordings)
}

/// Порог слова «Джарвис» для уровня чувствительности. Средний — прежний порог по умолчанию.
pub fn wake_threshold(level: u8) -> f32 {
    match level {
        0 => 0.7,
        1 => 0.5,
        _ => 0.35,
    }
}

/// Что услышали.
#[derive(Debug, Clone, PartialEq)]
pub enum HearingEvent {
    /// Слово «Джарвис»: оценка, номер сэмпла конца слова и проверка голоса (если есть образец).
    Wake { score: f32, end_sample: u64, voice: Option<(f32, Verdict)> },
    /// Слово сказал не владелец — команду не слушаем.
    WakeRejected { score: f32, voice: f32, end_sample: u64 },
    /// Запись образца голоса: принято `got` из `need` «Джарвис».
    EnrollProgress { got: usize, need: usize, end_sample: u64 },
    /// Образец голоса готов (сохраняет ядро).
    Enrolled(VoicePrint),
    /// За 2 минуты образец не набран — запись отменена.
    EnrollTimeout { got: usize, need: usize },
    /// Запись своего слова: принято `got` из `need`. `heard` — что услышало распознавание, `similarity` —
    /// сходство с предыдущими записями (0…1), `matches` — услышанное похоже на написанное слово.
    WordEnrollProgress { got: usize, need: usize, heard: String, similarity: f32, matches: bool },
    /// Произнесение не принято (слишком коротко, не похоже на предыдущие) — скажите ещё раз.
    WordEnrollRejected { reason: String },
    /// Слово готово (сохраняет ядро).
    WordEnrolled(Arc<CustomWord>),
    /// За 2 минуты записи не набраны — отменено.
    WordEnrollTimeout { got: usize, need: usize },
    /// Кандидат в слово отброшен проверкой (нет речи / распознавание услышало другое).
    WakeDismissed { score: f32, reason: String },
    /// Команда началась.
    SpeechStarted,
    /// Промежуточный текст команды (растёт, пока человек говорит).
    Partial(String),
    /// Команда закончилась. `pcm` — от конца слова до конца речи (+ небольшой хвост).
    Utterance(Utterance),
    /// После слова речи не было.
    NoCommand,
}

/// Кандидат для локального акустического адаптера Pro. В Vosk embedding нет,
/// поэтому такой кандидат создаётся только OWW-бэкендом.
#[cfg(feature = "pro-adaptive-wake")]
#[derive(Debug, Clone, Copy)]
pub(crate) struct AdaptiveCandidate {
    pub observation: AdaptiveObservation,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Utterance {
    pub address_name: Option<String>,
    pub address_at_end: bool,
    pub pcm: Vec<i16>,
    /// Длительность речи команды, мс.
    pub speech_ms: u32,
    /// Сколько прошло от конца речи до решения «фраза закончилась» (по звуку), мс.
    pub endpoint_ms: u32,
    /// Сколько звука ещё не было обработано в момент решения (отставание обработки), мс.
    pub lag_ms: u32,
    /// Распознанный текст (`None` — распознавание ещё не загружено).
    pub text: Option<String>,
    /// Сколько заняло дораспознавание хвоста после конца фразы, мс.
    pub asr_tail_ms: u32,
}

/// Загруженные модели (одни на процесс). OWW и/или Vosk — по флагу бэкенда.
pub struct HearingEngines {
    /// OWW-модели (нужны и для enroll своего слова на эмбеддингах, пока Vosk-enroll не заменил путь).
    wake: Option<Arc<WakeModels>>,
    vosk: Option<Arc<VoskModels>>,
    backend: WakeBackendKind,
    vad: Arc<VadModel>,
    voice: Option<Arc<VoiceModel>>,
    pub load_ms: u128,
}

impl HearingEngines {
    pub fn load(m: &HearingModels) -> Result<Arc<Self>, String> {
        Self::load_backend(m, WakeBackendKind::Oww)
    }

    pub fn load_backend(m: &HearingModels, backend: WakeBackendKind) -> Result<Arc<Self>, String> {
        let t = Instant::now();
        let (wake, vosk) = match backend {
            WakeBackendKind::Oww => {
                let wake = WakeModels::load(&m.oww_dir, &m.wake_classifier)
                    .map_err(|e| format!("модель слова: {e}"))?;
                (Some(wake), None)
            }
            WakeBackendKind::Vosk => {
                let vosk = VoskModels::load(&m.vosk_dir).map_err(|e| format!("модель Vosk: {e}"))?;
                // OWW всё ещё нужен для записи своего слова (эмбеддинги), если файлы на месте.
                let wake = WakeModels::load(&m.oww_dir, &m.wake_classifier).ok();
                if wake.is_none() {
                    log::warn!("OWW-модели нет — enroll своего слова на эмбеддингах недоступен");
                }
                (wake, Some(vosk))
            }
        };
        let vad = VadModel::load(&m.vad).map_err(|e| format!("VAD: {e}"))?;
        Ok(Arc::new(Self {
            wake,
            vosk,
            backend,
            vad,
            voice: None,
            load_ms: t.elapsed().as_millis(),
        }))
    }

    /// Всё сразу, включая модель голоса (для тестов на компьютере).
    pub fn load_with_voice(m: &HearingModels) -> Result<Arc<Self>, String> {
        let base = Self::load(m)?;
        let voice = load_voice(m)?;
        Ok(Arc::new(Self {
            wake: base.wake.clone(),
            vosk: base.vosk.clone(),
            backend: base.backend,
            vad: Arc::clone(&base.vad),
            voice,
            load_ms: base.load_ms,
        }))
    }

    pub fn load_backend_with_voice(m: &HearingModels, backend: WakeBackendKind) -> Result<Arc<Self>, String> {
        let base = Self::load_backend(m, backend)?;
        let voice = load_voice(m)?;
        Ok(Arc::new(Self {
            wake: base.wake.clone(),
            vosk: base.vosk.clone(),
            backend: base.backend,
            vad: Arc::clone(&base.vad),
            voice,
            load_ms: base.load_ms,
        }))
    }

    pub fn has_voice(&self) -> bool {
        self.voice.is_some()
    }

    pub fn backend(&self) -> WakeBackendKind {
        self.backend
    }
}

/// Активный детектор: OWW или Vosk за одним контрактом `push → WakeHit`.
enum WakeRuntime {
    Oww {
        det: WakeDetector,
        model: Arc<WakeModels>,
    },
    Vosk {
        det: VoskWakeDetector,
        model: Arc<VoskModels>,
    },
}

impl WakeRuntime {
    fn new(engines: &HearingEngines, cfg: WakeConfig) -> Result<Self, String> {
        match engines.backend {
            WakeBackendKind::Oww => {
                let model = engines
                    .wake
                    .as_ref()
                    .cloned()
                    .ok_or_else(|| "OWW-модель не загружена".to_string())?;
                let det = WakeDetector::new(Arc::clone(&model), cfg).map_err(|e| e.to_string())?;
                Ok(Self::Oww { det, model })
            }
            WakeBackendKind::Vosk => {
                let model = engines
                    .vosk
                    .as_ref()
                    .cloned()
                    .ok_or_else(|| "Vosk-модель не загружена".to_string())?;
                let det = VoskWakeDetector::new(Arc::clone(&model), cfg)?;
                Ok(Self::Vosk { det, model })
            }
        }
    }

    fn recreate(&self, cfg: WakeConfig) -> Result<Self, String> {
        match self {
            Self::Oww { model, .. } => {
                let det = WakeDetector::new(Arc::clone(model), cfg).map_err(|e| e.to_string())?;
                Ok(Self::Oww { det, model: Arc::clone(model) })
            }
            Self::Vosk { model, det, .. } => {
                let phrases = det.phrases().to_vec();
                let mut fresh = VoskWakeDetector::new(Arc::clone(model), cfg)?;
                fresh.set_phrases(Some(phrases))?;
                Ok(Self::Vosk { det: fresh, model: Arc::clone(model) })
            }
        }
    }

    fn as_engine(&mut self) -> &mut dyn WakeEngine {
        match self {
            Self::Oww { det, .. } => det,
            Self::Vosk { det, .. } => det,
        }
    }

    fn last_score(&self) -> f32 {
        match self {
            Self::Oww { det, .. } => det.last_score(),
            Self::Vosk { det, .. } => det.last_score(),
        }
    }

    fn gated_share(&self) -> f32 {
        let (g, t) = match self {
            Self::Oww { det, .. } => (det.gated_steps, det.total_steps),
            Self::Vosk { det, .. } => (det.gated_steps, det.total_steps),
        };
        g as f32 / t.max(1) as f32
    }

    #[cfg(feature = "pro-adaptive-wake")]
    fn adaptive_observation(&self) -> Option<AdaptiveObservation> {
        match self {
            Self::Oww { det, .. } => det.adaptive_observation(),
            Self::Vosk { det, .. } => det.adaptive_observation(),
        }
    }

    #[cfg(feature = "pro-adaptive-wake")]
    fn set_adaptive_profile(&mut self, profile: Option<SharedAdaptiveWake>) {
        self.as_engine().set_adaptive_profile(profile);
    }

    #[cfg(feature = "pro-adaptive-wake")]
    fn set_adaptive_route(&mut self, route: i32) {
        self.as_engine().set_adaptive_route(route);
    }

    #[cfg(feature = "pro-adaptive-wake")]
    fn adaptive_model_key(&self, word: Option<&CustomWord>) -> u64 {
        match self {
            Self::Oww { model, .. } => model.adaptive_key_for(word),
            Self::Vosk { .. } => 0,
        }
    }

    fn set_custom(&mut self, word: Option<Arc<CustomWord>>) -> Result<(), String> {
        match self {
            Self::Oww { det, .. } => {
                det.set_custom(word);
                Ok(())
            }
            Self::Vosk { det, .. } => {
                let phrases = word.map(|w| {
                    let mut p = Vec::new();
                    let t = w.text.trim().to_lowercase();
                    if !t.is_empty() {
                        p.push(t);
                    }
                    for h in &w.heard {
                        let h = h.trim().to_lowercase();
                        if !h.is_empty() && !p.iter().any(|x| x == &h) {
                            p.push(h);
                        }
                    }
                    p
                });
                if let Some(p) = &phrases {
                    log::info!("vosk custom grammar: {:?}", p);
                } else {
                    log::info!("vosk custom grammar: default (джарвис)");
                }
                det.set_phrases(phrases)
            }
        }
    }
}

/// Модель распознавания — тоже после запуска слуха.
pub fn load_asr(m: &HearingModels) -> Result<Option<Arc<AsrModels>>, String> {
    if !m.asr.join("encoder.onnx").exists() {
        log::warn!("модели распознавания нет ({}) — команды без текста", m.asr.display());
        return Ok(None);
    }
    AsrModels::load(&m.asr).map(Some).map_err(|e| format!("распознавание: {e}"))
}

/// Модель голоса грузится долго (на телефоне — секунды), поэтому отдельно и уже после запуска слуха.
pub fn load_voice(m: &HearingModels) -> Result<Option<Arc<VoiceModel>>, String> {
    if !m.voice.exists() {
        log::warn!("модели голоса нет ({}) — проверка голоса выключена", m.voice.display());
        return Ok(None);
    }
    VoiceModel::load(&m.voice).map(Some).map_err(|e| format!("модель голоса: {e}"))
}

/// Pre-wake speech can contain a complete command. Keep its endpoint
/// separate from the post-wake waiting timer, and probe only once.
#[derive(Default)]
struct PrefixProbe {
    last_speech: Option<u64>,
    quiet_frames: u32,
    attempted: bool,
    early_attempted: bool,
}
impl PrefixProbe {
    fn observe(&mut self, prob: f32, frame: u64, after_wake: bool, silence_ms: u32) -> bool {
        if prob >= 0.35 {
            self.last_speech = Some(frame);
            self.quiet_frames = 0;
        } else if after_wake {
            self.quiet_frames += 1;
        }
        if !self.attempted && self.last_speech.is_some()
            && self.quiet_frames * FRAME_MS >= silence_ms {
            self.attempted = true;
            return true;
        }
        false
    }

    fn early_ready(&mut self, silence_ms: u32, suffix_visible: bool) -> bool {
        if self.attempted || self.early_attempted || !suffix_visible || self.last_speech.is_none()
            || self.quiet_frames * FRAME_MS < silence_ms.min(320) {
            return false;
        }
        self.early_attempted = true;
        true
    }
}

enum Mode {
    Waiting,
    Command { start: u64, timeout_from: u64, ep: Endpointer, vad_pos: u64, speech_from: Option<u64>, prefix: PrefixProbe },
}

/// Слух для одного потока звука. Вызывайте [`Hearing::push`] со всем, что пришло с микрофона.
pub struct Hearing {
    cfg: HearingConfig,
    wake: WakeRuntime,
    /// OWW-модели для enroll своего слова (может отсутствовать при чистом Vosk без OWW assets).
    wake_model: Option<Arc<WakeModels>>,
    vad: Vad,
    vad_model: Arc<VadModel>,
    voice_model: Option<Arc<VoiceModel>>,
    voiceprint: Option<VoicePrint>,
    asr_model: Option<Arc<AsrModels>>,
    asr: Option<AsrStream>,
    last_partial: String,
    /// Идёт запись образца: собранные отпечатки, сколько нужно и до какого сэмпла ждём.
    enroll: Option<(Vec<Vec<f32>>, usize, u64)>,
    ring: VecDeque<i16>,
    /// Номер первого сэмпла в `ring`.
    ring_start: u64,
    total: u64,
    /// Идентификатор текущего цикла wake → command, используемый для диагностики.
    attempt: u64,
    mode: Mode,
    /// Джарвис сейчас говорит — не слушать «Джарвис» и команды.
    muted: bool,
    /// «Отзываться только на владельца»: чужой голос отсекается (выключено — слушаем всех).
    voice_lock: bool,
    /// Текущую команду слушаем без слова «Джарвис» (продолжение разговора, Live): фразу принимаем,
    /// только если её сказал владелец. Иначе ответ на реплику из видео или телевизора.
    verify_cmd: bool,
    addressed_turn: bool,
    addressed_turns_enabled: bool,
    /// Своё слово вместо «Джарвис» (и уровень чувствительности, от которого зависит порог).
    custom: Option<Arc<CustomWord>>,
    wake_level: u8,
    word_enroll: Option<WordEnroll>,
    /// Ждём добора звука после wake hit, прежде чем решать по голосу владельца.
    /// `(wake_score, hit_end_sample, resolve_at_sample)`.
    pending_voice: Option<(f32, u64, u64)>,
    /// Последний подтверждённый/отклонённый кандидат для обучения профиля.
    #[cfg(feature = "pro-adaptive-wake")]
    adaptive_candidate: Option<AdaptiveCandidate>,
    #[cfg(feature = "pro-adaptive-wake")]
    adaptive_profile: Option<SharedAdaptiveWake>,
}

/// Идёт запись своего слова.
struct WordEnroll {
    text: String,
    need: usize,
    splitter: Splitter,
    recs: Vec<Recording>,
    heard: Vec<String>,
    deadline: u64,
}

impl Hearing {
    pub fn new(engines: &HearingEngines, cfg: HearingConfig) -> Result<Self, String> {
        let wake = WakeRuntime::new(engines, cfg.wake)?;
        Ok(Self {
            cfg,
            wake_model: engines.wake.clone(),
            wake,
            vad: Vad::new(Arc::clone(&engines.vad)),
            vad_model: Arc::clone(&engines.vad),
            voice_model: engines.voice.clone(),
            voiceprint: None,
            asr_model: None,
            asr: None,
            last_partial: String::new(),
            enroll: None,
            ring: VecDeque::with_capacity(KEEP_SAMPLES + 4096),
            ring_start: 0,
            total: 0,
            attempt: 0,
            mode: Mode::Waiting,
            muted: false,
            voice_lock: true,
            verify_cmd: false,
            addressed_turn: false,
            addressed_turns_enabled: false,
            custom: None,
            wake_level: 1,
            word_enroll: None,
            pending_voice: None,
            #[cfg(feature = "pro-adaptive-wake")]
            adaptive_candidate: None,
            #[cfg(feature = "pro-adaptive-wake")]
            adaptive_profile: None,
        })
    }

    pub fn wake_backend(&self) -> WakeBackendKind {
        match &self.wake {
            WakeRuntime::Oww { .. } => WakeBackendKind::Oww,
            WakeRuntime::Vosk { .. } => WakeBackendKind::Vosk,
        }
    }

    /// Доля шагов, пропущенных шлюзом тишины (0…1).
    pub fn gated_share(&self) -> f32 {
        self.wake.gated_share()
    }

    pub fn set_silence_gate(&mut self, on: bool) {
        let eng = self.wake.as_engine();
        let mut c = eng.config();
        c.silence_gate = on;
        eng.set_config(c);
    }

    /// Подключить адаптацию wake-word. Ear вызывает этот метод только в Pro;
    /// Free не передаёт профиль и не создаёт его файл.
    #[cfg(feature = "pro-adaptive-wake")]
    pub fn set_adaptive_profile(&mut self, profile: Option<SharedAdaptiveWake>) {
        if let Some(profile) = &profile {
            if let Ok(mut profile) = profile.lock() {
                let key = self.wake.adaptive_model_key(self.custom.as_deref());
                if key != 0 { profile.set_model_key(key); }
                profile.set_target(self.custom.as_ref().map(|w| w.text.as_str()).unwrap_or("Джарвис"));
            }
        }
        self.wake.set_adaptive_profile(profile.clone());
        self.adaptive_profile = profile;
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn set_adaptive_mode(&mut self, mode: AdaptiveMode) {
        self.adaptive_candidate = None;
        if let Some(profile) = &self.adaptive_profile {
            if let Ok(mut profile) = profile.lock() {
                profile.set_mode(mode);
            }
        }
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn set_adaptive_route(&mut self, route: i32) {
        self.wake.set_adaptive_route(route);
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub(crate) fn take_adaptive_candidate(&mut self) -> Option<AdaptiveCandidate> {
        self.adaptive_candidate.take()
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn adaptive_state(&self) -> Option<(usize, usize, u64)> {
        self.adaptive_profile.as_ref().and_then(|profile| profile.lock().ok().map(|p| {
            (p.positive_count(), p.negative_count(), p.revision())
        }))
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn adaptive_candidate_threshold(&self) -> f32 {
        match &self.wake {
            WakeRuntime::Oww { det, .. } => det.config().threshold,
            WakeRuntime::Vosk { det, .. } => det.config().threshold,
        }
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn adaptive_mode(&self) -> AdaptiveMode {
        self.adaptive_profile.as_ref().and_then(|p| p.lock().ok().map(|p| p.mode())).unwrap_or(AdaptiveMode::Off)
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn voice_lock_enabled(&self) -> bool {
        self.voice_lock
    }

    #[cfg(feature = "pro-adaptive-wake")]
    pub fn clear_adaptive_profile(&mut self) {
        if let Some(profile) = &self.adaptive_profile {
            if let Ok(mut profile) = profile.lock() {
                profile.clear_samples();
            }
        }
        self.adaptive_candidate = None;
    }

    /// Override wake threshold, patience and refractory period as one validated profile.
    pub fn set_wake_config(&mut self, cfg: WakeConfig) {
        let mut cfg = cfg;
        cfg.threshold = if cfg.threshold.is_finite() { cfg.threshold.clamp(0.01, 0.99) } else { wake_threshold(self.wake_level) };
        cfg.patience = cfg.patience.clamp(1, 12);
        cfg.refractory_ms = cfg.refractory_ms.clamp(300, 5_000);
        self.wake.as_engine().set_config(cfg);
    }

    pub fn wake_score(&self) -> f32 {
        self.wake.last_score()
    }

    pub(crate) fn can_clap(&self) -> bool {
        !self.muted && !self.is_listening() && self.pending_voice.is_none()
            && self.enroll.is_none() && self.word_enroll.is_none()
    }

    pub fn is_listening(&self) -> bool {
        matches!(self.mode, Mode::Command { .. })
    }

    pub fn attempt_id(&self) -> u64 {
        self.attempt
    }

    pub(crate) fn finish_attempt(&mut self, outcome: &str) {
        if self.attempt != 0 {
            crate::voice_trace::record(self.attempt, "end", serde_json::json!({"outcome": outcome}));
            self.attempt = 0;
        }
        self.addressed_turn = false;
        self.cancel_command();
    }

    /// Звук `dur` сэмплов, кончающийся на `end` (то, что есть в буфере).
    /// Звук [start, end) из буфера; что уже выпало из буфера или ещё не пришло — обрезается (без паники).
    fn ring_slice(&self, start: u64, end: u64) -> Vec<i16> {
        let len = self.ring.len() as u64;
        let a = start.saturating_sub(self.ring_start).min(len) as usize;
        let b = end.saturating_sub(self.ring_start).min(len) as usize;
        if a >= b {
            return Vec::new();
        }
        self.ring.range(a..b).copied().collect()
    }

    /// Сбросить разбор команды (после сбоя или когда Джарвис заговорил сам).
    pub fn cancel_command(&mut self) {
        self.pending_voice = None;
        #[cfg(feature = "pro-adaptive-wake")]
        { self.adaptive_candidate = None; }
        if matches!(self.mode, Mode::Command { .. }) {
            self.mode = Mode::Waiting;
            self.asr = None;
        }
    }

    /// Never stitch PCM from two devices into a command or wake detector history.
    pub fn reset_input(&mut self) -> Result<(), String> {
        let cfg = self.wake.as_engine().config();
        let wake = self.wake.recreate(cfg)?;
        self.cancel_command();
        self.wake = wake;
        self.wake.set_custom(self.custom.clone())?;
        #[cfg(feature = "pro-adaptive-wake")]
        self.wake.set_adaptive_profile(self.adaptive_profile.clone());
        if let Some(we) = &mut self.word_enroll {
            we.splitter = Splitter::new(Arc::clone(&self.vad_model), 0);
            we.deadline = we.deadline.saturating_sub(self.total);
        }
        self.vad = Vad::new(Arc::clone(&self.vad_model));
        if let Some((_, _, deadline)) = &mut self.enroll {
            *deadline = deadline.saturating_sub(self.total);
        }
        self.ring.clear();
        self.ring_start = 0;
        self.total = 0;
        self.last_partial.clear();
        self.verify_cmd = false;
        self.pending_voice = None;
        #[cfg(feature = "pro-adaptive-wake")]
        { self.adaptive_candidate = None; }
        Ok(())
    }

    /// Пока Джарвис говорит (и чуть после): «Джарвис» не срабатывает, начатая команда отбрасывается —
    /// иначе микрофон слышит его собственный ответ и принимает за команду.
    pub fn set_muted(&mut self, muted: bool) {
        if self.muted && !muted {
            if let Some(enrollment) = &mut self.word_enroll {
                enrollment.splitter = Splitter::new(Arc::clone(&self.vad_model), self.total);
            }
        }
        self.muted = muted;
        if muted {
            self.pending_voice = None;
            self.cancel_command();
        }
    }

    pub fn set_voice_lock(&mut self, on: bool) {
        self.voice_lock = on;
    }

    /// Время ожидания начала речи после wake (1–30 секунд).
    pub fn set_no_speech_timeout(&mut self, ms: u32) {
        self.cfg.endpoint.no_speech_timeout_ms = ms.clamp(1_000, 30_000);
    }

    pub fn set_wake_sensitivity(&mut self, level: u8) {
        self.wake_level = level.min(2);
        self.apply_wake_threshold();
    }

    /// Порог слова: для «Джарвис» — по уровню; для своего слова — порог, подобранный по записям, ± уровень.
    fn apply_wake_threshold(&mut self) {
        let eng = self.wake.as_engine();
        let mut c = eng.config();
        c.threshold = match &self.custom {
            Some(w) => (w.threshold + [0.06, 0.0, -0.04][self.wake_level as usize]).clamp(0.40, 0.9),
            None => wake_threshold(self.wake_level),
        };
        eng.set_config(c);
    }

    /// Своё слово вместо «Джарвис» (`None` — вернуться к «Джарвис»).
    pub fn set_custom_word(&mut self, word: Option<Arc<CustomWord>>) {
        #[cfg(feature = "pro-adaptive-wake")]
        { self.adaptive_candidate = None; }
        self.custom = word.clone();
        if let Err(e) = self.wake.set_custom(word) {
            log::warn!("своё слово / Vosk grammar: {e}");
        }
        #[cfg(feature = "pro-adaptive-wake")]
        if let Some(profile) = &self.adaptive_profile {
            if let Ok(mut profile) = profile.lock() {
                let key = self.wake.adaptive_model_key(self.custom.as_deref());
                if key != 0 { profile.set_model_key(key); }
                profile.set_target(self.custom.as_ref().map(|w| w.text.as_str()).unwrap_or("Джарвис"));
            }
        }
        self.apply_wake_threshold();
    }

    pub fn custom_word(&self) -> Option<&Arc<CustomWord>> {
        self.custom.as_ref()
    }

    /// Записать своё слово: `n` раз подряд, по одному произнесению, с паузой между ними.
    /// Слово ждёт запись не дольше 2 минут; пока запись идёт, активатор молчит.
    pub fn start_word_enroll(&mut self, text: &str, n: usize) -> bool {
        if self.asr_model.is_none() || !valid_word_enrollment(text, n) {
            return false;
        }
        self.word_enroll = Some(WordEnroll {
            text: text.trim().to_owned(),
            need: n,
            splitter: Splitter::new(Arc::clone(&self.vad_model), self.total),
            recs: Vec::new(),
            heard: Vec::new(),
            deadline: self.total + custom_wake::ENROLL_WORD_TIMEOUT_S * SAMPLE_RATE,
        });
        self.enroll = None;
        self.cancel_command();
        true
    }

    pub fn cancel_word_enroll(&mut self) {
        self.word_enroll = None;
    }

    pub fn is_enrolling_word(&self) -> bool {
        self.word_enroll.is_some()
    }

    pub fn recent_audio(&self, end: u64, dur: u64) -> Vec<i16> {
        let end = end.min(self.total);
        self.ring_slice(end.saturating_sub(dur), end)
    }

    pub fn total_samples(&self) -> u64 {
        self.total
    }

    /// Подключить модель распознавания, догруженную после запуска.
    pub fn set_asr_model(&mut self, m: Option<Arc<AsrModels>>) {
        self.asr_model = m;
    }

    /// Подключить модель голоса, догруженную после запуска.
    pub fn set_voice_model(&mut self, m: Option<Arc<VoiceModel>>) {
        self.voice_model = m;
    }

    pub fn voiceprint(&self) -> Option<VoicePrint> {
        self.voiceprint.clone()
    }

    pub fn set_voiceprint(&mut self, vp: Option<VoicePrint>) {
        self.voiceprint = vp;
    }

    /// Записать образец голоса: следующие `n` «Джарвис» идут в образец (команду при этом не слушаем).
    /// Если модель голоса ещё грузится — запись начнётся, как только она будет готова.
    /// Запись ждёт не дольше 2 минут: оставленная «навсегда», она соберёт случайные срабатывания.
    pub fn start_enroll(&mut self, n: usize) -> bool {
        self.enroll = Some((Vec::new(), n.max(1), self.total + ENROLL_TIMEOUT));
        true
    }

    /// Отпечаток голоса для звука слова, кончившегося на `end`.
    fn word_embedding(&self, end: u64) -> Option<Vec<f32>> {
        let model = self.voice_model.as_ref()?;
        let end = end.min(self.total);
        let pcm: Vec<i16> = self.ring_slice(end.saturating_sub(WORD_SAMPLES), end);
        match model.embed(&pcm) {
            Ok(e) => e,
            Err(e) => {
                log::warn!("голос: {e}");
                None
            }
        }
    }

    /// Принудительно начать слушать команду с текущего места (кнопка микрофона).
    pub fn listen_now(&mut self) {
        let at = self.total;
        self.start_command(at, at);
    }

    /// Слушать фразу без слова «Джарвис» (продолжение разговора, Live), но принять её только от владельца.
    pub fn listen_verified(&mut self) {
        self.listen_now();
        self.verify_cmd = true;
    }

    /// Отдельное окно Free после ответа: timeout относится к началу речи, обычный wake не меняется.
    pub fn listen_window(&mut self, ms: u32) {
        let previous = self.cfg.endpoint;
        self.cfg.endpoint.no_speech_timeout_ms = ms.clamp(1_000, 30_000);
        self.listen_verified();
        self.cfg.endpoint = previous;
    }

    /// Фразу без слова сказал чужой голос (есть образец, «только мой голос» включён).
    fn stranger_phrase(&self, from: u64, to: u64) -> Option<f32> {
        if !self.verify_cmd || !self.voice_lock {
            return None;
        }
        let (vp, model) = (self.voiceprint.as_ref()?, self.voice_model.as_ref()?);
        // Последние до 4 с речи: дольше — дольше считать, а голос уже понятен.
        let from = from.max(to.saturating_sub(SAMPLE_RATE * 4));
        let pcm = self.ring_slice(from, to);
        if pcm.len() < (SAMPLE_RATE / 2) as usize {
            return None; // «да», «нет» — слишком коротко, чтобы судить, не отбрасываем
        }
        let e = model.embed(&pcm).ok().flatten()?;
        let s = vp.score(&e);
        (self.cfg.verify.verdict(s) == Verdict::Stranger).then_some(s)
    }

    /// Принять звук. `backlog` — сколько сэмплов ещё лежит в очереди микрофона (для замера отставания).
    pub fn push(&mut self, pcm: &[i16], backlog: usize, mut emit: impl FnMut(HearingEvent)) -> Result<(), String> {
        self.ring.extend(pcm.iter().copied());
        self.total += pcm.len() as u64;
        while self.ring.len() > KEEP_SAMPLES {
            self.ring.pop_front();
            self.ring_start += 1;
        }
        if let Some((v, need, deadline)) = &self.enroll {
            if self.total > *deadline {
                let got = v.len();
                let need = *need;
                self.enroll = None;
                emit(HearingEvent::EnrollTimeout { got, need });
            }
        }
        let recording_word = self.word_enroll.is_some();
        if recording_word && !self.muted {
            self.advance_word_enroll(pcm, &mut emit)?;
        }
        // Слово слушаем всегда (буферы детектора остаются непрерывными), но во время команды — не реагируем.
        self.resolve_pending_voice(&mut emit);
        if let Some(hit) = self.wake.as_engine().push(pcm)? {
            #[cfg(feature = "pro-adaptive-wake")]
            if !self.muted && !recording_word && self.enroll.is_none()
                && !self.is_listening() && self.pending_voice.is_none()
            {
                self.adaptive_candidate = self.wake.adaptive_observation().map(|observation| AdaptiveCandidate { observation });
            }
            if recording_word {
                // Идёт запись своего слова: активатор молчит.
            } else if !self.is_listening() && self.pending_voice.is_none() {
                if self.wake_confirmed(hit.score, hit.end_sample, &mut emit) {
                    self.on_wake(hit.score, hit.end_sample, &mut emit);
                }
            } else if let Mode::Command { start, .. } = self.mode {
                // Слушали без слова (продолжение разговора), а человек начал с «Джарвис, …» — это обращение,
                // а не команда: команда начинается после слова. Только в начале окна, чтобы «напиши Джарвису …»
                // посреди фразы не обрезалось.
                if !self.addressed_turn && hit.end_sample > start && hit.end_sample - start < REWAKE_WINDOW && !self.muted
                    && self.wake_confirmed(hit.score, hit.end_sample, &mut emit)
                {
                    log::info!("«Джарвис» {:.2} в начале фразы без слова — слушаю команду после него", hit.score);
                    self.start_command(hit.end_sample, hit.end_sample);
                }
            }
        }
        self.advance_command(backlog, &mut emit)
    }

    /// Перед словом звучала речь: фрагмент в 1,2 с до конца кандидата — не менее 3 кадров VAD (96 мс) с речью.
    pub fn word_has_speech(&self, end: u64) -> bool {
        let pcm = self.recent_audio(end, SAMPLE_RATE * 12 / 10);
        let mut vad = Vad::new(Arc::clone(&self.vad_model));
        let mut speech = 0;
        if vad.push(&pcm, |p| speech += usize::from(p >= 0.5)).is_err() {
            return true; // сбой проверки не должен глушить слово
        }
        speech >= 3
    }

    /// Текст, который слышит распознавание в звуке `[from, to)` потока (`None` — модели нет или сбой).
    fn recognize(&self, pcm: &[i16]) -> Option<String> {
        let model = self.asr_model.as_ref()?;
        let mut s = AsrStream::new(Arc::clone(model)).ok()?;
        s.accept(pcm).ok()?;
        s.finish().ok()?;
        Some(s.text())
    }

    fn recognize_command(&self, pcm: &[i16]) -> Option<String> {
        #[cfg(feature = "strict-gigaam")]
        {
            return crate::spoken_text::recognize_gigaam(pcm);
        }
        #[cfg(not(feature = "strict-gigaam"))]
        {
            self.recognize(pcm)
        }
    }

    /// Проверки кандидата после детектора: речь (VAD) и текст распознавания. `false` — кандидат отброшен.
    fn wake_confirmed(&mut self, score: f32, end: u64, emit: &mut impl FnMut(HearingEvent)) -> bool {
        let c = self.cfg.confirm;
        if c.speech_gate && !self.word_has_speech(end) {
            log::info!("кандидат в слово {score:.2}: перед ним нет речи — пропускаю");
            emit(HearingEvent::WakeDismissed { score, reason: "нет речи".into() });
            return false;
        }
        let by_text = if self.custom.is_some() { c.asr_custom } else { c.asr_jarvis };
        if by_text {
            let pcm = self.recent_audio(end, SAMPLE_RATE * 18 / 10);
            let heard = self.recognize(&pcm);
            let accepted = match &self.custom {
                Some(word) => heard.as_deref().is_some_and(|text| {
                    let mut targets = Vec::with_capacity(1 + word.heard.len());
                    targets.push(word.text.clone());
                    for h in &word.heard {
                        if !targets.iter().any(|t| t == h) {
                            targets.push(h.clone());
                        }
                    }
                    custom_wake::text_has_word(text, &targets)
                }),
                None => heard.as_deref().is_none_or(|text| custom_wake::text_has_word(text, &["Джарвис".to_owned()])),
            };
            if !accepted {
                let reason = match heard {
                    Some(text) => format!("услышано «{text}»"),
                    None => "распознавание недоступно".to_owned(),
                };
                log::info!("кандидат в слово {score:.2}: {reason} — пропускаю");
                emit(HearingEvent::WakeDismissed { score, reason });
                return false;
            }
        }
        true
    }

    /// Разобрать новый звук при записи слова: законченные произнесения → записи.
    fn advance_word_enroll(&mut self, pcm: &[i16], emit: &mut impl FnMut(HearingEvent)) -> Result<(), String> {
        let Some(mut we) = self.word_enroll.take() else { return Ok(()) };
        if self.total > we.deadline {
            emit(HearingEvent::WordEnrollTimeout { got: we.recs.len(), need: we.need });
            return Ok(());
        }
        let utts = we.splitter.push(pcm, self.total)?;
        for u in utts {
            if u.speech_ms < custom_wake::MIN_WORD_MS {
                emit(HearingEvent::WordEnrollRejected { reason: "слишком коротко — скажите слово целиком".into() });
                continue;
            }
            if u.speech_ms > custom_wake::MAX_WORD_MS {
                emit(HearingEvent::WordEnrollRejected { reason: "слишком длинно — скажите только слово".into() });
                continue;
            }
            let audio = self.ring_slice(u.from, u.to);
            let word_end = (u.speech_end.saturating_sub(u.from) as usize).min(audio.len());
            let heard = self.recognize(&audio).unwrap_or_default();
            if !custom_wake::matches_custom_phrase(&heard, &we.text) {
                let reason = if heard.is_empty() {
                    "слово не распознано — повторите".to_owned()
                } else {
                    format!("услышано «{heard}» — повторите указанное слово")
                };
                emit(HearingEvent::WordEnrollRejected { reason });
                continue;
            }
            // Vosk-путь: без OWW — только ASR-совпадения → phrase_only (grammar из текста).
            // OWW-путь: эмбеддинги + шаблон, как раньше.
            if let Some(oww) = self.wake_model.as_ref() {
                let rec = match Recording::new(oww, &audio, word_end) {
                    Ok(r) => r,
                    Err(e) => {
                        emit(HearingEvent::WordEnrollRejected { reason: e.to_string() });
                        continue;
                    }
                };
                let similarity = match CustomWord::similarity_to(&we.recs, &rec) {
                    Ok(s) => s,
                    Err(e) => {
                        emit(HearingEvent::WordEnrollRejected { reason: e.to_string() });
                        continue;
                    }
                };
                if we.recs.len() >= 2 && similarity < 0.30 {
                    emit(HearingEvent::WordEnrollRejected {
                        reason: format!("не похоже на предыдущие записи ({similarity:.2}) — повторите"),
                    });
                    continue;
                }
                we.recs.push(rec);
                we.heard.push(heard.clone());
                emit(HearingEvent::WordEnrollProgress {
                    got: we.recs.len(),
                    need: we.need,
                    heard,
                    similarity,
                    matches: true,
                });
                if we.recs.len() >= we.need {
                    match CustomWord::build(&we.text, &we.heard, &we.recs) {
                        Ok(w) => {
                            emit(HearingEvent::WordEnrolled(Arc::new(w)));
                            return Ok(());
                        }
                        Err(jarvis_wake::CustomWordError::Inconsistent { index, similarity }) => {
                            we.recs.remove(index);
                            we.heard.remove(index);
                            emit(HearingEvent::WordEnrollRejected {
                                reason: format!(
                                    "запись {} не похожа на остальные ({similarity:.2}) — скажите ещё раз",
                                    index + 1
                                ),
                            });
                        }
                        Err(e) => emit(HearingEvent::WordEnrollRejected { reason: e.to_string() }),
                    }
                }
            } else {
                we.heard.push(heard.clone());
                let got = we.heard.len();
                emit(HearingEvent::WordEnrollProgress {
                    got,
                    need: we.need,
                    heard,
                    similarity: 1.0,
                    matches: true,
                });
                if got >= we.need {
                    let w = CustomWord::phrase_only(&we.text, &we.heard, got as u8);
                    emit(HearingEvent::WordEnrolled(Arc::new(w)));
                    return Ok(());
                }
            }
        }
        self.word_enroll = Some(we);
        Ok(())
    }

    fn on_wake(&mut self, score: f32, end: u64, emit: &mut impl FnMut(HearingEvent)) {
        if self.muted {
            log::info!("«Джарвис» {score:.2} во время ответа Джарвиса — пропускаю (это может быть его собственный голос)");
            return;
        }
        if self.enroll.is_some() {
            if let Some(e) = self.word_embedding(end) {
                let (got, need) = {
                    let (v, need, _) = self.enroll.as_mut().expect("enroll");
                    v.push(e);
                    (v.len(), *need)
                };
                emit(HearingEvent::EnrollProgress { got, need, end_sample: end });
                if got >= need {
                    let (v, _, _) = self.enroll.take().expect("enroll");
                    if let Some(vp) = VoicePrint::from_embeddings(&v) {
                        self.voiceprint = Some(vp.clone());
                        emit(HearingEvent::Enrolled(vp));
                    }
                }
            }
            return;
        }
        // С включённым «только мой голос» и Vosk: не проверяем эмбеддинг в момент hit —
        // partial часто режет слово посередине (см. VOICE_SETTLE_SAMPLES).
        if self.voice_lock && self.voiceprint.is_some() && self.voice_model.is_some() {
            let resolve_at = self.total.saturating_add(VOICE_SETTLE_SAMPLES);
            log::info!(
                "«Джарвис» {score:.2}: жду +{} мс звука перед проверкой голоса",
                VOICE_SETTLE_SAMPLES * 1000 / SAMPLE_RATE
            );
            self.pending_voice = Some((score, end, resolve_at));
            return;
        }
        self.finish_wake(score, end, None, emit);
    }

    fn resolve_pending_voice(&mut self, emit: &mut impl FnMut(HearingEvent)) {
        let Some((score, hit_end, resolve_at)) = self.pending_voice else {
            return;
        };
        if self.muted {
            self.pending_voice = None;
            return;
        }
        if self.total < resolve_at {
            return;
        }
        self.pending_voice = None;
        // Голос считаем по окну, сдвинутому вперёд (целое слово); команду начинаем с hit_end.
        let embed_end = self.total.min(hit_end.saturating_add(VOICE_SETTLE_SAMPLES));
        self.finish_wake(score, hit_end, Some(embed_end), emit);
    }

    /// `voice_end` — куда смотреть эмбеддинг (если отложили); команда всегда с `hit_end`.
    fn finish_wake(
        &mut self,
        score: f32,
        hit_end: u64,
        voice_end: Option<u64>,
        emit: &mut impl FnMut(HearingEvent),
    ) {
        let embed_at = voice_end.unwrap_or(hit_end);
        let voice = match &self.voiceprint {
            Some(vp) => self.word_embedding(embed_at).map(|e| {
                let s = vp.score(&e);
                (s, self.cfg.verify.verdict(s))
            }),
            None => None,
        };
        if let (true, Some((s, Verdict::Stranger))) = (self.voice_lock, voice) {
            emit(HearingEvent::WakeRejected { score, voice: s, end_sample: embed_at });
            return;
        }
        emit(HearingEvent::Wake { score, end_sample: hit_end, voice });
        if self.asr_model.is_some() && self.addressed_turns_enabled {
            let from = self.addressed_turn_start(hit_end);
            self.start_command(from, hit_end);
            self.addressed_turn = true;
        } else {
            self.start_command(hit_end, hit_end);
        }
    }

    pub(crate) fn enable_addressed_turns(&mut self) {
        self.addressed_turns_enabled = true;
    }

    fn addressed_turn_start(&self, hit_end: u64) -> u64 {
        let start = hit_end.saturating_sub(5 * SAMPLE_RATE).max(self.ring_start);
        let mut vad = Vad::new(Arc::clone(&self.vad_model));
        let mut speech = Vec::new();
        if vad.push(&self.ring_slice(start, hit_end), |p| speech.push(p >= 0.5)).is_err() {
            return hit_end.saturating_sub(SAMPLE_RATE).max(start);
        }
        let Some(last) = speech.iter().rposition(|active| *active) else {
            return hit_end.saturating_sub(SAMPLE_RATE).max(start);
        };
        // Ищем начало последней реплики по паузе, оставляя небольшой запас перед речью.
        let boundary = speech[..=last].windows(10).rposition(|window| window.iter().all(|v| !v));
        start + boundary.map_or(0, |i| (i + 6) as u64 * 512)
    }

    fn start_command(&mut self, from: u64, timeout_from: u64) {
        self.addressed_turn = false;
        self.attempt = crate::voice_trace::next_attempt_id();
        crate::voice_trace::record(self.attempt, "begin", serde_json::json!({
            "source": "wake",
            "asr": crate::ear::asr_backend(),
        }));
        log::debug!(
            "command window start: from={from} timeout_from={timeout_from} configured_timeout_ms={}",
            self.cfg.endpoint.no_speech_timeout_ms
        );
        let from = from.max(self.ring_start);
        self.vad = Vad::new(Arc::clone(&self.vad_model));
        self.vad.set_sample_origin(from);
        self.last_partial.clear();
        #[cfg(not(feature = "strict-gigaam"))]
        {
            self.asr = self.asr_model.as_ref().and_then(|m| match AsrStream::new(Arc::clone(m)) {
                Ok(s) => Some(s),
                Err(e) => {
                    log::warn!("распознавание: {e}");
                    None
                }
            });
        }
        #[cfg(feature = "strict-gigaam")]
        {
            self.asr = None;
            log::info!("strict ASR backend=gigaam: Zipformer отключён для окна команды");
        }
        self.mode = Mode::Command { start: from, timeout_from, ep: Endpointer::new(self.cfg.endpoint), vad_pos: from, speech_from: None, prefix: PrefixProbe::default() };
        self.verify_cmd = false;
    }

    /// Прогнать VAD по ещё не просмотренному звуку команды (с места конца слова).
    fn advance_command(&mut self, backlog: usize, emit: &mut impl FnMut(HearingEvent)) -> Result<(), String> {
        let Mode::Command { start, timeout_from, ep, vad_pos, speech_from, prefix } = &mut self.mode else { return Ok(()) };
        let processing_start = Instant::now();
        let chunk: Vec<i16> = {
            let len = self.ring.len() as u64;
            let from = vad_pos.saturating_sub(self.ring_start).min(len) as usize;
            self.ring.range(from..).copied().collect()
        };
        *vad_pos = self.total;
        let mut probs = Vec::with_capacity(chunk.len() / 512 + 1);
        self.vad.push_with_frames(&chunk, |p, frame_start| probs.push((p, frame_start))).map_err(|e| e.to_string())?;
        // Распознаём по мере речи: к концу фразы почти весь текст уже готов.
        if let Some(asr) = self.asr.as_mut() {
            if let Err(e) = asr.accept(&chunk) {
                log::warn!("распознавание: {e}");
            }
            let t = asr.text();
            if t != self.last_partial {
                self.last_partial = t.clone();
                if !self.addressed_turn {
                    emit(HearingEvent::Partial(t));
                }
            }
        }
        let start = *start;
        let mut result = None;
        let mut timeout_frames = 0u32;
        let mut last_frame_start = None;
        let mut probe_last = None;
        let mut early_probe_last = None;
        let name = self.custom.as_ref().map_or("джарвис", |word| word.text.as_str());
        let suffix_visible = self.addressed_turn && addressed_suffix(&self.last_partial, name);
        for (p, frame_start) in probs {
            let count_timeout = frame_start + 512 >= *timeout_from;
            if count_timeout {
                timeout_frames += 1;
                last_frame_start = Some(frame_start);
            }
            if self.addressed_turn && speech_from.is_none() {
                if prefix.observe(p, frame_start, count_timeout, self.cfg.endpoint.end_silence_ms) {
                    probe_last = prefix.last_speech;
                } else if prefix.early_ready(self.cfg.endpoint.end_silence_ms, suffix_visible) {
                    early_probe_last = prefix.last_speech;
                }
            }
            let endpoint = ep.step_with_timeout(p, count_timeout);
            match endpoint {
                Endpoint::SpeechStarted { at_frame } => {
                    *speech_from = Some(start + at_frame as u64 * 512);
                    emit(HearingEvent::SpeechStarted);
                }
                Endpoint::Done { last_speech_frame } => {
                    result = Some(Some(last_speech_frame));
                    break;
                }
                Endpoint::TooLong => {
                    result = Some(Some(u32::MAX));
                    break;
                }
                Endpoint::NoSpeech => {
                    result = Some(None);
                    break;
                }
                Endpoint::Listening => {}
            }
        }
        let speech_from = *speech_from;
        let timeout_from = *timeout_from;
        // A complete phrase ending in the wake word has no post-wake
        // speech. Decode the buffered turn without consuming the ongoing
        // stream or resetting the configured waiting window on a bare name.
        let mut probe_text = None;
        let mut probe_decode_ms = 0;
        if result.is_none() && speech_from.is_none() {
            if let Some(last) = probe_last.or(early_probe_last) {
                let t = Instant::now();
                let normal_probe = probe_last.is_some();
                let name = self.custom.as_ref().map_or("джарвис", |word| word.text.as_str());
                #[cfg(not(feature = "strict-gigaam"))]
                let mut text = self.asr.as_ref().and_then(|stream| stream.preview_final().ok());
                #[cfg(feature = "strict-gigaam")]
                let text: Option<String> = None;
                let accepted = |text: &str| {
                    if normal_probe { addressed_command(text, name).is_some() }
                    else { addressed_suffix(text, name) }
                };
                // Keep the previous full decode as a fallback at the original deadline.
                #[cfg(not(feature = "strict-gigaam"))]
                if normal_probe && !text.as_deref().is_some_and(accepted) {
                    let end = (last + 512 + SAMPLE_RATE * 150 / 1000).min(self.total);
                    text = self.recognize(&self.ring_slice(start, end));
                }
                probe_decode_ms = t.elapsed().as_millis() as u32;
                if text.as_deref().is_some_and(accepted) {
                    probe_text = text;
                    result = Some(Some(((last - start) / 512) as u32));
                }
            }
        }
        match result {
            None => {}
            Some(None) => {
                log::warn!(
                    "no command: endpoint=no_speech timeout_ms={} counted_frames={} last_frame_start={:?} from={} timeout_from={} total_samples={}",
                    self.cfg.endpoint.no_speech_timeout_ms,
                    timeout_frames,
                    last_frame_start,
                    start,
                    timeout_from,
                    self.total
                );
                self.mode = Mode::Waiting;
                self.asr = None;
                emit(HearingEvent::NoCommand);
            }
            Some(Some(last)) => {
                let total = self.total;
                let speech_end = if last == u32::MAX { total } else { start + (last as u64 + 1) * 512 };
                // Хвост 150 мс после речи: распознаванию нужен кусочек тишины.
                let end = (speech_end + SAMPLE_RATE * 150 / 1000).min(total);
                let pcm: Vec<i16> = self.ring_slice(start, end);
                let speech_ms = speech_from.map(|f| ((speech_end.saturating_sub(f)) * 1000 / SAMPLE_RATE) as u32).unwrap_or(0);
                // Решение принято на последнем просмотренном шаге VAD; конец речи — раньше на окно тишины.
                let endpoint_ms = if last == u32::MAX { 0 } else { self.cfg.endpoint.end_silence_ms + FRAME_MS };
                let lag_ms = (backlog as u64 * 1000 / SAMPLE_RATE) as u32;
                self.mode = Mode::Waiting;
                if let Some(s) = self.stranger_phrase(speech_from.unwrap_or(start), speech_end) {
                    log::info!("фраза без слова — чужой голос ({s:.2}), не команда");
                    self.asr = None;
                    self.verify_cmd = false;
                    emit(HearingEvent::NoCommand);
                    return Ok(());
                }
                self.verify_cmd = false;
                let t0 = Instant::now();
                #[cfg(not(feature = "strict-gigaam"))]
                let stream = self.asr.take();
                #[cfg(feature = "strict-gigaam")]
                let _ = self.asr.take();
                let text = probe_text.or_else(|| {
                    #[cfg(feature = "strict-gigaam")]
                    {
                        self.recognize_command(&pcm)
                    }
                    #[cfg(not(feature = "strict-gigaam"))]
                    {
                        stream.map(|mut a| {
                            if let Err(e) = a.finish() {
                                log::warn!("распознавание: {e}");
                            }
                            a.text()
                        })
                    }
                });
                let asr_tail_ms = probe_decode_ms + t0.elapsed().as_millis() as u32;
                let address_at_end = self.addressed_turn && text.as_deref().is_some_and(|t|
                    addressed_suffix(t, self.custom.as_ref().map_or("джарвис", |w| w.text.as_str())));
                let text = if self.addressed_turn {
                    let name = self.custom.as_ref().map_or("джарвис", |word| word.text.as_str());
                    let command = text.as_deref().and_then(|text| addressed_command(text, name));
                    let audio_wait_ms = total.saturating_sub(speech_end) * 1000 / SAMPLE_RATE;
                    let processing_ms = processing_start.elapsed().as_millis();
                    let from_end_ms = u128::from(audio_wait_ms) + u128::from(lag_ms) + processing_ms;
                    log::info!("addressed_turn accepted={} decoded={} from_end_ms={from_end_ms} asr_tail_ms={asr_tail_ms} audio_wait_ms={audio_wait_ms} queue_ms={lag_ms} processing_ms={processing_ms}", command.is_some(), text.as_deref().is_some_and(|t| !t.trim().is_empty()));
                    let Some(command) = command else {
                        emit(HearingEvent::NoCommand);
                        return Ok(());
                    };
                    Some(command.to_owned())
                } else {
                    text
                };
                let address_name = self.addressed_turn.then(|| self.custom.as_ref().map_or("джарвис", |w| w.text.as_str()).to_owned());
                emit(HearingEvent::Utterance(Utterance { address_name, address_at_end, pcm, speech_ms, endpoint_ms, lag_ms, text, asr_tail_ms }));
            }
        }
        Ok(())
    }
}

/// В эксперименте принимаем имя только на границе реплики. Упоминание
/// внутри сообщения или имя без команды не должно доходить до маршрутизатора.
pub(crate) fn addressed_command<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    fn words(text: &str) -> Vec<(usize, usize, String)> {
        let mut start = None;
        let mut words = Vec::new();
        for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
            if c.is_alphanumeric() {
                start.get_or_insert(i);
            } else if let Some(from) = start.take() {
                words.push((from, i, text[from..i].to_lowercase().replace('ё', "е")));
            }
        }
        words
    }
    let text_words = words(text);
    let name = words(name);
    let n = name.len();
    if n == 0 || text_words.len() <= n {
        return None;
    }
    let friday_name = name.len() == 1 && name[0].2 == "пятница";
    let matches_name = |part: &[(usize, usize, String)]| {
        part.iter().zip(&name).all(|(word, expected)| {
            word.2 == expected.2
                || (expected.2 == "джарвис"
                    && matches!(word.2.as_str(), "джарвиз" | "жарвис" | "джервис"))
                || (friday_name
                    && matches!(word.2.as_str(), "пятницу" | "пятнице" | "пятницей"))
        })
    };
    let separators = |c: char| !c.is_alphanumeric();
    if matches_name(&text_words[..n]) {
        return Some(text[text_words[n - 1].1..].trim_start_matches(separators).trim_end());
    }
    let suffix = text_words.len() - n;
    if matches_name(&text_words[suffix..])
        && !text_words[..suffix].iter().any(|w| matches!(w.2.as_str(), "про" | "зовут" | "это" | "слышал" | "говорил"))
        && !(friday_name && suffix > 0 && matches!(text_words[suffix - 1].2.as_str(), "в" | "на" | "к" | "до" | "после"))
    {
        return Some(text[..text_words[suffix].0].trim_end_matches(separators).trim_start());
    }
    None
}

fn addressed_suffix(text: &str, name: &str) -> bool {
    addressed_command(text, name).is_some_and(|command| {
        text.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(command)
    })
}

#[cfg(test)]
#[test]
fn early_probe_only_for_complete_suffix_and_keeps_normal_deadline() {
    assert!(addressed_suffix("Который час, Джарвис?", "джарвис"));
    assert!(!addressed_suffix("Джарвис, который час?", "джарвис"));
    assert!(!addressed_suffix("Джарвис", "джарвис"));
    let mut p = PrefixProbe::default();
    p.observe(0.9, 0, false, 500);
    for f in 1..=10 { p.observe(0.0, f * 512, true, 500); }
    assert!(!p.early_ready(500, false));
    assert!(p.early_ready(500, true));
    assert!(!p.early_ready(500, true));
    for f in 11..16 { assert!(!p.observe(0.0, f * 512, true, 500)); }
    assert!(p.observe(0.0, 16 * 512, true, 500));
}

#[cfg(test)]
#[test]
fn prefix_probe_waits_for_post_wake_silence_and_runs_once() {
    let mut p = PrefixProbe::default();
    for frame in 0..50 {
        assert!(!p.observe(0.9, frame * 512, false, 500));
    }
    for frame in 50..65 {
        assert!(!p.observe(0.0, frame * 512, true, 500));
    }
    assert!(p.observe(0.0, 65 * 512, true, 500));
    assert_eq!(p.last_speech, Some(49 * 512));
    assert!(!p.observe(0.0, 66 * 512, true, 500));
}

#[cfg(test)]
#[test]
fn distinguishes_address_from_mention() {
    assert_eq!(addressed_command("Джарвис, какая завтра погода?", "Джарвис"), Some("какая завтра погода?"));
    assert_eq!(addressed_command("Какая завтра погода, Джарвис?", "Джарвис"), Some("Какая завтра погода"));
    assert_eq!(addressed_command("Я вчера спрашивал Джарвиса про погоду", "Джарвис"), None);
    assert_eq!(addressed_command("Я слышал про Джарвис", "Джарвис"), None);
    assert_eq!(addressed_command("Джарвис?", "Джарвис"), None);
    assert_eq!(addressed_command("Который час, Эй Джарвис?", "эй джарвис"), Some("Который час"));
    assert_eq!(addressed_command("Который час джарвиз", "Джарвис"), Some("Который час"));
    assert_eq!(addressed_command("Мне сказали что жарвис умеет показывать время", "Джарвис"), None);
}

#[cfg(test)]
#[test]
fn recognizes_friday_address_at_phrase_edges_without_weekday_mentions() {
    assert_eq!(addressed_command("Пятница, включи свет", "Пятница"), Some("включи свет"));
    assert_eq!(addressed_command("Включи свет, Пятница", "Пятница"), Some("Включи свет"));
    assert_eq!(addressed_command("Включи свет пятницу", "Пятница"), Some("Включи свет"));
    assert_eq!(addressed_command("В пятницу включи свет", "Пятница"), None);
    assert_eq!(addressed_command("Встреча назначена на пятницу", "Пятница"), None);
    assert_eq!(addressed_command("Я работаю в пятницу", "Пятница"), None);
    assert_eq!(addressed_command("Пятница?", "Пятница"), None);
}

#[cfg(test)]
mod sensitivity_tests {
    use super::*;

    #[test]
    fn levels_order_and_default() {
        // Выше чувствительность — ниже порог; средняя равна прежнему порогу по умолчанию.
        assert!(wake_threshold(0) > wake_threshold(1) && wake_threshold(1) > wake_threshold(2));
        assert_eq!(wake_threshold(1), HearingConfig::default().wake.threshold);
        assert_eq!(wake_threshold(9), wake_threshold(2));
    }

    #[test]
    fn production_default_is_oww_even_if_vosk_model_is_packaged() {
        let dir = std::env::temp_dir().join(format!("jarvis-wake-default-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("am")).unwrap();
        assert_eq!(default_wake_backend(false, &dir), WakeBackendKind::Oww);
        assert_eq!(default_wake_backend(true, &dir), WakeBackendKind::Vosk);
        assert_eq!(default_wake_backend(true, &dir.join("missing")), WakeBackendKind::Oww);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "pro-adaptive-wake")]
    #[test]
    fn shadow_replay_matches_base_and_profile_survives_input_reset() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let models = HearingModels::for_pro(&root.join("models"));
        let wav = root.join("corpus/wake_only.wav");
        if !models.wake_classifier.exists() || !models.vad.exists() || !wav.exists() { return; }
        let engines = HearingEngines::load(&models).unwrap();
        let mut baseline = Hearing::new(&engines, HearingConfig::default()).unwrap();
        let mut shadow = Hearing::new(&engines, HearingConfig::default()).unwrap();
        let mut profile = jarvis_wake::AdaptiveWakeProfile::new("старое имя");
        let mut embedding = [0.0; jarvis_wake::EMB_DIM];
        embedding[0] = 1.0;
        profile.add_positive(&embedding, jarvis_wake::AdaptiveContext::default());
        let profile = jarvis_wake::shared_adaptive_wake(profile);
        shadow.set_adaptive_profile(Some(profile.clone()));
        assert_eq!(profile.lock().unwrap().target(), "джарвис");
        assert_eq!(profile.lock().unwrap().positive_count(), 0, "old word must be forgotten on attach");
        profile.lock().unwrap().add_positive(&embedding, jarvis_wake::AdaptiveContext::default());
        shadow.set_adaptive_mode(AdaptiveMode::On);
        shadow.reset_input().unwrap();
        shadow.set_adaptive_route(7);
        match &shadow.wake {
            WakeRuntime::Oww { det, .. } => {
                // Reattaching a detector must retain the shared mode and samples.
                assert_eq!(shadow.adaptive_mode(), AdaptiveMode::On);
                assert!(det.adaptive_observation().is_none());
            }
            _ => panic!("test must use OWW"),
        }
        assert_eq!(profile.lock().unwrap().positive_count(), 1);
        shadow.set_adaptive_mode(AdaptiveMode::Shadow);
        let mut reader = hound::WavReader::open(wav).unwrap();
        let pcm: Vec<i16> = reader.samples::<i16>().map(Result::unwrap).take(6 * SAMPLE_RATE as usize).collect();
        let mut base_events = Vec::new();
        let mut shadow_events = Vec::new();
        for chunk in pcm.chunks(jarvis_wake::CHUNK) {
            baseline.push(chunk, 0, |e| base_events.push(e)).unwrap();
            shadow.push(chunk, 0, |e| shadow_events.push(e)).unwrap();
            assert_eq!(baseline.wake_score().to_bits(), shadow.wake_score().to_bits());
        }
        assert_eq!(base_events, shadow_events);
        assert!(base_events.iter().any(|e| matches!(e, HearingEvent::Wake { .. })), "fixture must exercise a real wake");
        let candidate = shadow.take_adaptive_candidate().expect("shadow observation after input reset");
        assert_eq!(candidate.observation.context.route, 7);
        {
            let mut profile = profile.lock().unwrap();
            profile.clear_samples();
            let mut anchor = candidate.observation.embedding;
            let norm = anchor.iter().map(|v| v * v).sum::<f32>().sqrt();
            for value in &mut anchor { *value /= norm; }
            for i in 0..10 {
                let mut sample = anchor;
                sample[i] += 0.04;
                assert!(profile.add_positive(&sample, candidate.observation.context));
            }
        }
        baseline.reset_input().unwrap();
        shadow.reset_input().unwrap();
        shadow.set_adaptive_route(7);
        let mut proposed_changed = false;
        for chunk in pcm.chunks(jarvis_wake::CHUNK) {
            baseline.push(chunk, 0, |_| {}).unwrap();
            shadow.push(chunk, 0, |_| {}).unwrap();
            assert_eq!(baseline.wake_score().to_bits(), shadow.wake_score().to_bits(), "a mature shadow profile still cannot change detection");
            if let WakeRuntime::Oww { det, .. } = &shadow.wake {
                let (base, proposed) = det.adaptive_scores();
                proposed_changed |= (proposed - base).abs() > 1e-6;
            }
        }
        assert!(proposed_changed, "fixture must exercise a profile that would alter active scores");
        shadow.set_custom_word(Some(Arc::new(CustomWord::phrase_only("Пятница", &[], 5))));
        assert_eq!(profile.lock().unwrap().positive_count(), 0);
        assert_eq!(profile.lock().unwrap().target(), "пятница");
        profile.lock().unwrap().add_positive(&embedding, jarvis_wake::AdaptiveContext::default());
        shadow.set_custom_word(Some(Arc::new(CustomWord::phrase_only("Пятница", &["пятница".into()], 5))));
        assert_eq!(profile.lock().unwrap().positive_count(), 0, "re-enrollment invalidates the old template even with the same name");
    }
}
