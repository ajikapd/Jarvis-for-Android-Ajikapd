//! Детектор слова активации на **libvosk** (grammar / ограниченный словарь).
//!
//! Контракт совпадает с OWW: [`push`] → [`Option<WakeHit { score, end_sample }>`],
//! те же [`WakeConfig`] (threshold / patience / refractory / silence_gate).
//! Kotlin Free/Pro видят только `{"t":"wake",…}` из Hearing.
//!
//! Latency (beta.14): шаг 80 мс; clean partial ≥ порога (не ждём final); короткий endpointer;
//! без word-timestamps в JSON.

mod ffi;

use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use jarvis_wake::{WakeConfig, WakeEngine, WakeHit, CHUNK, SAMPLE_RATE};

/// Фразы по умолчанию («Джарвис» в нижнем регистре — так отдаёт small-ru).
pub const DEFAULT_PHRASES: &[&str] = &["джарвис"];

/// Слова-«отдушины» в grammar: иначе Vosk с `["джарвис","[unk]"]` слишком часто
/// подсовывает «джарвис» на обычную речь (FA на телефоне, score=0.78).
const GRAMMAR_FILLERS: &[&str] = &[
    "да", "нет", "что", "как", "сейчас", "это", "там", "вот", "ну", "а", "и", "в", "на",
    "я", "ты", "он", "мы", "вы", "они", "не", "же", "ли", "бы", "уже", "ещё", "еще",
    "можно", "надо", "хорошо", "ладно", "привет", "пока", "спасибо", "пожалуйста",
];

/// Шаг подачи в Vosk = OWW CHUNK (80 мс) — раньше было 160 мс.
const STEP: usize = CHUNK;

/// RMS (шкала int16), ниже которого шаг считается тихим для silence gate.
const GATE_MIN_RMS: f32 = 60.0;
/// Сколько тихих шагов подряд — не кормить Vosk (~0,5 с при 80 мс).
const GATE_QUIET_STEPS: u32 = 6;

/// Exact partial ниже порога: только копит streak (1…FIRE_STREAK−1).
const PARTIAL_SCORE_ARM: f32 = 0.45;
/// После FIRE_STREAK подряд громких exact partial — срабатывание без final.
const PARTIAL_SCORE_FIRE: f32 = 0.78;
/// Сколько подряд exact+loud partial нужно для fire (~160 мс при 80 мс шаге).
/// 3 было слишком туго на телефоне (лог: blocked onset / «нет речи»); FA держит grammar+fillers.
const PARTIAL_FIRE_STREAK: u32 = 2;
/// История RMS для onset-паузы / энергии слова.
const RMS_HIST: usize = 12; // ~960 мс
/// В окне [−10; −3] шагов — пауза перед словом; последние шаги — речь.
const ONSET_LOOKBACK_FROM: usize = 10;
const ONSET_LOOKBACK_TO: usize = 3;
/// Мин. RMS слова (шкала int16): ниже — тишина/шум, partial игнорируем.
/// 180 было туго на тихом «Джарвис» с дивана (лог: weak energy / no onset).
const WORD_MIN_RMS: f32 = 140.0;

/// Общая модель Vosk (потокобезопасна на чтение; recognizer — нет).
pub struct VoskModels {
    model: *mut ffi::VoskModel,
    path: PathBuf,
}

unsafe impl Send for VoskModels {}
unsafe impl Sync for VoskModels {}

impl Drop for VoskModels {
    fn drop(&mut self) {
        unsafe {
            if !self.model.is_null() {
                let _ = ffi::api().map(|a| (a.model_free)(self.model));
                self.model = ptr::null_mut();
            }
        }
    }
}

impl VoskModels {
    /// `dir` — папка `vosk-model-small-ru-*` **или** её родитель `models/vosk/`.
    pub fn load(dir: &Path) -> Result<Arc<Self>, String> {
        let path = resolve_model_dir(dir)?;
        let c = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "путь модели Vosk содержит NUL".to_string())?;
        let api = ffi::api()?;
        unsafe {
            (api.set_log_level)(-1);
            let model = (api.model_new)(c.as_ptr());
            if model.is_null() {
                return Err(format!("не удалось загрузить модель Vosk ({})", path.display()));
            }
            Ok(Arc::new(Self { model, path }))
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_word(&self, word: &str) -> bool {
        let Ok(c) = CString::new(word) else { return false };
        ffi::api()
            .ok()
            .map(|a| unsafe { (a.model_find_word)(self.model, c.as_ptr()) >= 0 })
            .unwrap_or(false)
    }
}

fn resolve_model_dir(dir: &Path) -> Result<PathBuf, String> {
    if dir.join("am").is_dir() || dir.join("conf").is_dir() || dir.join("graph").is_dir() {
        return Ok(dir.to_path_buf());
    }
    let preferred = dir.join("vosk-model-small-ru-0.22");
    if preferred.is_dir() {
        return Ok(preferred);
    }
    let mut found = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name.starts_with("vosk-model") {
                    found.push(p);
                }
            }
        }
    }
    found.sort();
    found
        .into_iter()
        .next()
        .ok_or_else(|| format!("нет vosk-model-* в {}", dir.display()))
}

/// Потоковый детектор Vosk. Один на поток звука.
pub struct VoskWakeDetector {
    models: Arc<VoskModels>,
    rec: *mut ffi::VoskRecognizer,
    cfg: WakeConfig,
    phrases: Vec<String>,
    pending: Vec<i16>,
    samples_seen: u64,
    above: u32,
    quiet_until: u64,
    last_score: f32,
    noise_floor: f32,
    quiet_steps: u32,
    /// Подряд идущие шаги с clean partial (для подтверждения без final).
    partial_streak: u32,
    /// Последние RMS шагов (шкала int16) — для проверки паузы перед словом.
    rms_hist: VecDeque<f32>,
    pub gated_steps: u64,
    pub total_steps: u64,
}

unsafe impl Send for VoskWakeDetector {}

impl Drop for VoskWakeDetector {
    fn drop(&mut self) {
        if !self.rec.is_null() {
            if let Ok(api) = ffi::api() {
                unsafe { (api.recognizer_free)(self.rec) };
            }
            self.rec = ptr::null_mut();
        }
    }
}

impl VoskWakeDetector {
    pub fn new(models: Arc<VoskModels>, cfg: WakeConfig) -> Result<Self, String> {
        let phrases: Vec<String> = DEFAULT_PHRASES.iter().map(|s| (*s).to_string()).collect();
        let rec = make_recognizer(&models, &phrases)?;
        Ok(Self {
            models,
            rec,
            cfg,
            phrases,
            pending: Vec::with_capacity(STEP),
            samples_seen: 0,
            above: 0,
            quiet_until: 0,
            last_score: 0.0,
            noise_floor: 1000.0,
            quiet_steps: 0,
            partial_streak: 0,
            rms_hist: VecDeque::with_capacity(RMS_HIST),
            gated_steps: 0,
            total_steps: 0,
        })
    }

    pub fn config(&self) -> WakeConfig {
        self.cfg
    }

    pub fn set_config(&mut self, cfg: WakeConfig) {
        self.cfg = cfg;
    }

    pub fn last_score(&self) -> f32 {
        self.last_score
    }

    pub fn samples_seen(&self) -> u64 {
        self.samples_seen
    }

    pub fn mute_until(&mut self, sample: u64) {
        self.quiet_until = self.quiet_until.max(sample);
        self.above = 0;
        self.partial_streak = 0;
    }

    pub fn set_phrases(&mut self, phrases: Option<Vec<String>>) -> Result<(), String> {
        let phrases: Vec<String> = match phrases {
            Some(p) if !p.is_empty() => p
                .into_iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            _ => DEFAULT_PHRASES.iter().map(|s| (*s).to_string()).collect(),
        };
        if phrases == self.phrases {
            return Ok(());
        }
        let rec = make_recognizer(&self.models, &phrases)?;
        if !self.rec.is_null() {
            if let Ok(api) = ffi::api() {
                unsafe { (api.recognizer_free)(self.rec) };
            }
        }
        self.rec = rec;
        self.phrases = phrases;
        self.above = 0;
        self.partial_streak = 0;
        self.pending.clear();
        Ok(())
    }

    pub fn phrases(&self) -> &[String] {
        &self.phrases
    }

    /// Принять PCM int16 16 кГц mono.
    pub fn push(&mut self, pcm: &[i16]) -> Result<Option<WakeHit>, String> {
        let mut hit = None;
        for &s in pcm {
            self.pending.push(s);
            if self.pending.len() >= STEP {
                let chunk: Vec<i16> = self.pending.drain(..STEP).collect();
                self.samples_seen += chunk.len() as u64;
                if let Some(h) = self.step(&chunk)? {
                    hit = Some(h);
                }
            }
        }
        Ok(hit)
    }

    fn step(&mut self, chunk: &[i16]) -> Result<Option<WakeHit>, String> {
        self.total_steps += 1;
        let rms = (chunk.iter().map(|&v| (v as f32) * (v as f32)).sum::<f32>() / chunk.len().max(1) as f32).sqrt();
        self.noise_floor = if rms < self.noise_floor { rms } else { self.noise_floor * 1.01 };
        let loud = rms > (self.noise_floor * 3.0).max(GATE_MIN_RMS);
        self.quiet_steps = if loud { 0 } else { self.quiet_steps.saturating_add(1) };
        self.rms_hist.push_back(rms);
        while self.rms_hist.len() > RMS_HIST {
            self.rms_hist.pop_front();
        }

        let gate = self.cfg.silence_gate && self.quiet_steps > GATE_QUIET_STEPS;
        let score = if gate {
            self.gated_steps += 1;
            self.partial_streak = 0;
            0.0
        } else {
            self.feed(chunk, loud)?
        };
        self.last_score = score;

        if self.samples_seen < self.quiet_until {
            self.above = 0;
            self.partial_streak = 0;
            return Ok(None);
        }
        if score >= self.cfg.threshold {
            self.above = self.above.saturating_add(1);
        } else {
            self.above = 0;
        }
        if self.above < self.cfg.patience {
            return Ok(None);
        }
        // Partial-fire: пауза перед словом + энергия самого слова (FA в ТВ/тишине).
        // Final (score ≥ 0.9) — endpoint уже отрезал фразу.
        if score < 0.9 {
            if !self.has_onset_pause() {
                log::info!(
                    "vosk wake blocked: no onset pause (score={score:.2} streak={})",
                    self.partial_streak
                );
                self.above = 0;
                return Ok(None);
            }
            if !self.word_energy_ok() {
                log::info!(
                    "vosk wake blocked: weak energy (score={score:.2} streak={})",
                    self.partial_streak
                );
                self.above = 0;
                return Ok(None);
            }
        }
        log::info!(
            "vosk wake hit score={score:.2} streak={} (partial/final path)",
            self.partial_streak
        );
        self.above = 0;
        self.partial_streak = 0;
        self.quiet_until =
            self.samples_seen + (self.cfg.refractory_ms as u64 * SAMPLE_RATE as u64 / 1000);
        let api = ffi::api()?;
        unsafe { (api.reset)(self.rec) };
        Ok(Some(WakeHit { score, end_sample: self.samples_seen }))
    }

    /// Пауза перед словом (≥2 тихих шага) и громкие последние шаги (само слово).
    fn has_onset_pause(&self) -> bool {
        let n = self.rms_hist.len();
        if n < ONSET_LOOKBACK_FROM {
            return true;
        }
        let quiet_thr = (self.noise_floor * 2.5).max(GATE_MIN_RMS);
        let loud_thr = (self.noise_floor * 3.5).max(WORD_MIN_RMS);
        let from = n.saturating_sub(ONSET_LOOKBACK_FROM);
        let to = n.saturating_sub(ONSET_LOOKBACK_TO);
        let quiet_steps = self
            .rms_hist
            .iter()
            .take(to)
            .skip(from)
            .filter(|&&r| r <= quiet_thr)
            .count();
        // Достаточно одной короткой паузы — иначе тихое «Джарвис» из другой комнаты не проходит.
        if quiet_steps < 1 {
            // Фоновое видео/музыка: тихой ступени может не быть вообще.
            // Разрешаем только более устойчивый partial (3 шага), чтобы не открыть ранние FA.
            if self.partial_streak >= PARTIAL_FIRE_STREAK + 1 {
                log::info!("vosk onset bypass by sustained streak={}", self.partial_streak);
                return true;
            }
            return false;
        }
        let recent_loud = self
            .rms_hist
            .iter()
            .rev()
            .take(3)
            .filter(|&&r| r >= loud_thr)
            .count();
        recent_loud >= 1
    }

    /// Средний RMS хвоста слова заметно выше пола шума.
    fn word_energy_ok(&self) -> bool {
        let n = self.rms_hist.len().min(4);
        if n == 0 {
            return false;
        }
        let sum: f32 = self.rms_hist.iter().rev().take(n).sum();
        let avg = sum / n as f32;
        avg >= (self.noise_floor * 3.2).max(WORD_MIN_RMS)
    }

    fn feed(&mut self, chunk: &[i16], loud: bool) -> Result<f32, String> {
        let api = ffi::api()?;
        let bytes = unsafe { std::slice::from_raw_parts(chunk.as_ptr() as *const u8, chunk.len() * 2) };
        let accepted = unsafe {
            (api.accept_waveform)(self.rec, bytes.as_ptr() as *const _, bytes.len() as i32)
        };
        if accepted < 0 {
            return Err("vosk accept_waveform failed".into());
        }
        if accepted == 1 {
            self.partial_streak = 0;
            let json = unsafe { cstr((api.result)(self.rec)) };
            let score = score_json(&json, &self.phrases, true, 0);
            if score > 0.0 {
                log::info!("vosk final hit-candidate score={score:.2}");
            }
            return Ok(score);
        }
        let json = unsafe { cstr((api.partial_result)(self.rec)) };
        // Streak только на громких шагах — тихий «джарвис» из шума не копится.
        if !loud {
            if self.partial_streak > 0 {
                self.partial_streak = 0;
            }
            return Ok(0.0);
        }
        let next = self.partial_streak.saturating_add(1);
        let score = score_json(&json, &self.phrases, false, next);
        if score >= PARTIAL_SCORE_ARM {
            self.partial_streak = next;
            if next >= PARTIAL_FIRE_STREAK {
                log::info!("vosk partial fire-ready streak={next}");
            }
            Ok(score)
        } else {
            self.partial_streak = 0;
            Ok(0.0)
        }
    }
}

fn make_recognizer(models: &VoskModels, phrases: &[String]) -> Result<*mut ffi::VoskRecognizer, String> {
    let api = ffi::api()?;
    let mut words: Vec<String> = phrases
        .iter()
        .flat_map(|p| p.split_whitespace().map(|w| w.to_string()))
        .filter(|w| models.has_word(w))
        .collect();
    let rec = if words.is_empty() {
        log::warn!("Vosk: фразы вне словаря {:?} — полный LM", phrases);
        let rec = unsafe { (api.recognizer_new)(models.model, SAMPLE_RATE as f32) };
        if rec.is_null() {
            return Err("vosk_recognizer_new failed".into());
        }
        rec
    } else {
        for f in GRAMMAR_FILLERS {
            if models.has_word(f) {
                words.push((*f).to_string());
            }
        }
        words.push("[unk]".into());
        words.sort();
        words.dedup();
        log::info!("vosk grammar words={}", words.len());
        let grammar = serde_json::to_string(&words).map_err(|e| e.to_string())?;
        let c = CString::new(grammar).map_err(|_| "grammar NUL".to_string())?;
        let rec = unsafe { (api.recognizer_new_grm)(models.model, SAMPLE_RATE as f32, c.as_ptr()) };
        if rec.is_null() {
            return Err("vosk_recognizer_new_grm failed".into());
        }
        rec
    };
    unsafe {
        // Без word-timestamps — меньше работы и короче JSON на каждом шаге.
        (api.set_words)(rec, 0);
        (api.set_partial_words)(rec, 0);
        // Быстрее закрывать utterance для final (backup, если partial не хватило).
        if let Some(f) = api.set_endpointer_mode {
            f(rec, ffi::EP_ANSWER_SHORT);
        }
        if let Some(f) = api.set_endpointer_delays {
            // t_start_max, t_end (после распознанного), t_max — секунды.
            f(rec, 2.0, 0.25, 8.0);
        }
    }
    Ok(rec)
}

unsafe fn cstr(p: *const std::os::raw::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// Оценка 0…1.
/// - final: conf слова или 1.0 при чистом тексте;
/// - partial: exact phrase → ARM (1-й шаг) / FIRE (со 2-го) — без ожидания endpoint.
fn score_json(json: &str, phrases: &[String], is_final: bool, partial_streak: u32) -> f32 {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return 0.0;
    };
    let text = if is_final {
        v.get("text").and_then(|t| t.as_str()).unwrap_or("")
    } else {
        v.get("partial").and_then(|t| t.as_str()).unwrap_or("")
    };
    let text_l = text.to_lowercase();
    let tokens: Vec<&str> = text_l
        .split_whitespace()
        .map(|s| s.trim_matches(|c: char| !c.is_alphabetic() && c != '[' && c != ']'))
        .map(|s| s.trim_matches(|c: char| c == '[' || c == ']'))
        .filter(|s| !s.is_empty() && *s != "unk")
        .collect();
    if tokens.is_empty() {
        return 0.0;
    }
    let matched_phrase = phrases.iter().find(|p| {
        let pw: Vec<&str> = p.split_whitespace().collect();
        tokens.windows(pw.len()).any(|w| w == pw.as_slice())
    });
    let Some(phrase) = matched_phrase else {
        return 0.0;
    };
    let phrase_words: Vec<&str> = phrase.split_whitespace().collect();
    let wake_tokens = tokens.iter().filter(|t| phrase_words.contains(t)).count();
    // Exact: только слова фразы (partial). Final допускает один лишний токен.
    let exact = wake_tokens >= phrase_words.len() && tokens.len() == phrase_words.len();
    let loose = wake_tokens >= phrase_words.len() && tokens.len() <= phrase_words.len() + 1;

    if is_final {
        if !loose {
            return 0.0;
        }
        if let Some(arr) = v.get("result").and_then(|r| r.as_array()) {
            let mut best = 0.0f32;
            for w in arr {
                let word = w.get("word").and_then(|x| x.as_str()).unwrap_or("").to_lowercase();
                if phrase_words.iter().any(|t| *t == word) {
                    let conf = w.get("conf").and_then(|c| c.as_f64()).unwrap_or(1.0) as f32;
                    best = best.max(conf);
                }
            }
            if best > 0.0 {
                return best;
            }
        }
        return 1.0;
    }
    if !exact {
        return 0.0;
    }
    if partial_streak >= PARTIAL_FIRE_STREAK {
        PARTIAL_SCORE_FIRE
    } else {
        PARTIAL_SCORE_ARM
    }
}

impl WakeEngine for VoskWakeDetector {
    fn push(&mut self, pcm: &[i16]) -> Result<Option<WakeHit>, String> {
        VoskWakeDetector::push(self, pcm)
    }
    fn config(&self) -> WakeConfig {
        VoskWakeDetector::config(self)
    }
    fn set_config(&mut self, cfg: WakeConfig) {
        VoskWakeDetector::set_config(self, cfg);
    }
    fn mute_until(&mut self, sample: u64) {
        VoskWakeDetector::mute_until(self, sample);
    }
    fn last_score(&self) -> f32 {
        VoskWakeDetector::last_score(self)
    }
    fn samples_seen(&self) -> u64 {
        VoskWakeDetector::samples_seen(self)
    }
    fn gated_steps(&self) -> u64 {
        self.gated_steps
    }
    fn total_steps(&self) -> u64 {
        self.total_steps
    }
}

#[cfg(test)]
fn text_has_phrase(text: &str, phrase: &str) -> bool {
    let phrase = phrase.trim();
    if phrase.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|s| !s.is_empty())
        .collect();
    let pw: Vec<&str> = phrase.split_whitespace().collect();
    tokens.windows(pw.len()).any(|w| w == pw.as_slice())
}

#[cfg(test)]
mod phrase_tests {
    use super::*;

    #[test]
    fn matches_jarvis() {
        assert!(text_has_phrase("джарвис", "джарвис"));
        assert!(text_has_phrase("эй джарвис привет", "джарвис"));
        assert!(!text_has_phrase("пятница", "джарвис"));
    }

    #[test]
    fn partial_needs_two_loud_steps_for_medium_threshold() {
        let j = r#"{"partial":"джарвис"}"#;
        let s1 = score_json(j, &["джарвис".into()], false, 1);
        assert!((s1 - PARTIAL_SCORE_ARM).abs() < 1e-3);
        assert!(s1 < 0.5);
        let s2 = score_json(j, &["джарвис".into()], false, 2);
        assert!((s2 - PARTIAL_SCORE_FIRE).abs() < 1e-3);
        assert!(s2 >= 0.5);
    }

    #[test]
    fn partial_junk_rejected() {
        let j = r#"{"partial":"джарвис привет"}"#;
        let s = score_json(j, &["джарвис".into()], false, 1);
        assert_eq!(s, 0.0);
    }

    #[test]
    fn score_final_without_words_array() {
        let j = r#"{"text":"джарвис"}"#;
        let s = score_json(j, &["джарвис".into()], true, 0);
        assert_eq!(s, 1.0);
    }
}
