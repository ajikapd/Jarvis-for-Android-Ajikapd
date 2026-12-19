//! Слово «Джарвис» — порт openWakeWord v0.6 на tract (чистый Rust, без ONNX Runtime).
//!
//! Конвейер на каждые 80 мс звука (1280 сэмплов 16 кГц):
//! сырой звук → `melspectrogram.onnx` (8 кадров × 32) → окно 76 кадров →
//! `embedding_model.onnx` (96 чисел) → последние 16 векторов → классификатор слова → оценка 0…1.
//!
//! Все формы входов фиксированы, модели оптимизируются один раз при загрузке;
//! в рабочем цикле нет выделений памяти, кроме тензоров tract.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use tract_onnx::prelude::*;

mod custom;
mod engine;
#[cfg(feature = "adaptive-wake")]
mod adaptive;
pub use custom::{CustomWord, CustomWordError, Recording, BG_MEAN, ENROLL_MIN_RECORDINGS, TEMPLATE_STEPS};
pub use engine::{WakeBackendKind, WakeEngine};
#[cfg(feature = "adaptive-wake")]
pub use adaptive::{shared as shared_adaptive_wake, AdaptiveContext, AdaptiveMode, AdaptiveWakeProfile, SharedAdaptiveWake, MAX_PROFILE_BYTES};

#[cfg(feature = "adaptive-wake")]
#[derive(Debug, Clone, Copy)]
pub struct AdaptiveObservation {
    pub embedding: [f32; EMB_DIM],
    pub context: AdaptiveContext,
    pub base_score: f32,
    pub threshold: f32,
    pub proposed_score: f32,
    pub end_sample: u64,
}

pub const SAMPLE_RATE: usize = 16_000;
/// Шаг openWakeWord: 80 мс.
pub const CHUNK: usize = 1280;
/// Звук для mel берётся с запасом 3 кадра (как в openWakeWord).
const MEL_INPUT: usize = CHUNK + 160 * 3;
pub(crate) const MEL_BINS: usize = 32;
const MEL_WINDOW: usize = 76;
pub const EMB_DIM: usize = 96;
pub const FEATURE_FRAMES: usize = 16;
/// Шлюз тишины: столько тихих шагов подряд (80 мс) — и модель эмбеддингов отдыхает.
const GATE_QUIET_STEPS: u32 = 26;
/// Разогрев mel-окна (76 кадров ≈ 0,76 с) перед записью: дальше состояния нет, числа совпадают с потоком.
const CLIP_WARM_STEPS: usize = 15;
/// Ниже этого RMS (шкала int16) шаг всегда тихий.
const GATE_MIN_RMS: f32 = 60.0;

type Plan = Arc<TypedRunnableModel>;


/// Первая половина конвейера: звук → mel → эмбеддинг. Общая для потока и для разбора записей.
struct Front {
    /// Последние `MEL_INPUT` сэмплов (кольцо фиксированной длины).
    raw: VecDeque<f32>,
    mel: VecDeque<[f32; MEL_BINS]>,
}

impl Front {
    fn new() -> Self {
        Self {
            raw: VecDeque::from(vec![0.0; MEL_INPUT]),
            mel: VecDeque::from(vec![[1.0; MEL_BINS]; MEL_WINDOW]),
        }
    }

    /// Один шаг 80 мс (`chunk` — ровно `CHUNK` сэмплов в шкале int16). `gate` — звук не считаем:
    /// повторяем последний кадр mel («тишина ≈ тишина») и эмбеддинга нет.
    fn step(&mut self, models: &WakeModels, chunk: &[f32], gate: bool) -> TractResult<Option<[f32; EMB_DIM]>> {
        for &s in chunk {
            self.raw.pop_front();
            self.raw.push_back(s);
        }
        if gate {
            let last = *self.mel.back().expect("mel");
            for _ in 0..CHUNK / 160 {
                self.mel.push_back(last);
            }
        } else {
            let pcm: Vec<f32> = self.raw.iter().copied().collect();
            for row in models.mel(&pcm)? {
                self.mel.push_back(row);
            }
        }
        while self.mel.len() > MEL_WINDOW {
            self.mel.pop_front();
        }
        if gate {
            return Ok(None);
        }
        let window: Vec<[f32; MEL_BINS]> = self.mel.iter().copied().collect();
        Ok(Some(models.embed(&window)?))
    }

    /// Как openWakeWord: начальные состояния — из шума ±1000, чтобы первые секунды не давали ложных оценок.
    fn noise_chunk(seed: &mut u32, out: &mut [f32]) {
        for v in out.iter_mut() {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            *v = (*seed % 2000) as f32 - 1000.0;
        }
    }
}

/// Три модели openWakeWord, загруженные и оптимизированные. Делятся между детекторами.
pub struct WakeModels {
    mel: Plan,
    emb: Plan,
    clf: Plan,
    #[cfg(feature = "adaptive-wake")]
    adaptive_key: u64,
}

impl WakeModels {
    /// `dir` — папка с `melspectrogram.onnx`, `embedding_model.onnx`; `classifier` — модель слова.
    pub fn load(dir: &Path, classifier: &Path) -> TractResult<Arc<Self>> {
        let fixed = |path: &Path, shape: &[usize]| -> TractResult<Plan> {
            tract_onnx::onnx()
                .model_for_path(path)?
                .with_input_fact(0, f32::fact(shape).into())?
                .into_optimized()?
                .into_runnable()
        };
        Ok(Arc::new(Self {
            mel: fixed(&dir.join("melspectrogram.onnx"), &[1, MEL_INPUT])?,
            emb: fixed(&dir.join("embedding_model.onnx"), &[1, MEL_WINDOW, MEL_BINS, 1])?,
            clf: fixed(classifier, &[1, FEATURE_FRAMES, EMB_DIM])?,
            #[cfg(feature = "adaptive-wake")]
            adaptive_key: {
                let mut key = adaptive::fingerprint(b"oww-centered-mean8-v1");
                for path in [dir.join("melspectrogram.onnx"), dir.join("embedding_model.onnx"), classifier.to_owned()] {
                    key = adaptive::fingerprint_extend(key, &std::fs::read(path)?);
                }
                key
            },
        }))
    }

    #[cfg(feature = "adaptive-wake")]
    pub fn adaptive_key(&self) -> u64 { self.adaptive_key }

    #[cfg(feature = "adaptive-wake")]
    pub fn adaptive_key_for(&self, word: Option<&CustomWord>) -> u64 {
        word.map(|word| adaptive::fingerprint_extend(self.adaptive_key, &word.to_bytes()))
            .unwrap_or(self.adaptive_key)
    }

    /// Mel-кадры для `MEL_INPUT` сэмплов в шкале int16, уже приведённые как в openWakeWord (x/10 + 2).
    fn mel(&self, pcm: &[f32]) -> TractResult<Vec<[f32; MEL_BINS]>> {
        let input = tract_ndarray::Array2::from_shape_vec((1, MEL_INPUT), pcm.to_vec())?;
        let out = self.mel.run(tvec!(input.into_tensor().into()))?;
        let v = out[0].to_plain_array_view::<f32>()?;
        let flat: Vec<f32> = v.iter().copied().collect();
        Ok(flat
            .chunks_exact(MEL_BINS)
            .map(|c| {
                let mut row = [0f32; MEL_BINS];
                for (d, s) in row.iter_mut().zip(c) {
                    *d = s / 10.0 + 2.0;
                }
                row
            })
            .collect())
    }

    fn embed(&self, window: &[[f32; MEL_BINS]]) -> TractResult<[f32; EMB_DIM]> {
        let flat: Vec<f32> = window.iter().flat_map(|r| r.iter().copied()).collect();
        let input = tract_ndarray::Array4::from_shape_vec((1, MEL_WINDOW, MEL_BINS, 1), flat)?;
        let out = self.emb.run(tvec!(input.into_tensor().into()))?;
        let v = out[0].to_plain_array_view::<f32>()?;
        let mut e = [0f32; EMB_DIM];
        for (d, s) in e.iter_mut().zip(v.iter()) {
            *d = *s;
        }
        Ok(e)
    }

    /// Эмбеддинги записи целиком — те же числа, что видит потоковый детектор (без шлюза тишины):
    /// по одному на шаг 80 мс, `i`-й заканчивается на `(i + 1) * 80` мс записи. Неполный хвост дополняется тишиной.
    pub fn embed_clip(&self, pcm: &[i16]) -> TractResult<Vec<[f32; EMB_DIM]>> {
        let mut front = Front::new();
        let mut seed: u32 = 0x2545_f491;
        let mut buf = vec![0f32; CHUNK];
        for _ in 0..CLIP_WARM_STEPS {
            Front::noise_chunk(&mut seed, &mut buf);
            front.step(self, &buf, false)?;
        }
        let mut out = Vec::with_capacity(pcm.len() / CHUNK + 1);
        for c in pcm.chunks(CHUNK) {
            buf.iter_mut().for_each(|v| *v = 0.0);
            for (d, s) in buf.iter_mut().zip(c) {
                *d = *s as f32;
            }
            if let Some(e) = front.step(self, &buf, false)? {
                out.push(e);
            }
        }
        Ok(out)
    }

    /// Замер: среднее время (мс) mel, эмбеддинга и классификатора за `n` прогонов.
    pub fn bench(&self, n: usize) -> TractResult<(f64, f64, f64)> {
        use std::time::Instant;
        let pcm: Vec<f32> = (0..MEL_INPUT).map(|i| ((i * 7919) % 2000) as f32 - 1000.0).collect();
        let win = vec![[1.0f32; MEL_BINS]; MEL_WINDOW];
        let feats: VecDeque<[f32; EMB_DIM]> = (0..FEATURE_FRAMES).map(|_| [0.1; EMB_DIM]).collect();
        let t = Instant::now();
        for _ in 0..n { self.mel(&pcm)?; }
        let a = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let t = Instant::now();
        for _ in 0..n { self.embed(&win)?; }
        let b = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let t = Instant::now();
        for _ in 0..n { self.classify(&feats)?; }
        let c = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        Ok((a, b, c))
    }

    fn classify(&self, feats: &VecDeque<[f32; EMB_DIM]>) -> TractResult<f32> {
        let flat: Vec<f32> = feats.iter().flat_map(|r| r.iter().copied()).collect();
        let input = tract_ndarray::Array3::from_shape_vec((1, FEATURE_FRAMES, EMB_DIM), flat)?;
        let out = self.clf.run(tvec!(input.into_tensor().into()))?;
        Ok(out[0].to_plain_array_view::<f32>()?.iter().next().copied().unwrap_or(0.0))
    }
}

/// Настройки срабатывания.
#[derive(Debug, Clone, Copy)]
pub struct WakeConfig {
    /// Порог оценки.
    pub threshold: f32,
    /// Сколько шагов подряд (по 80 мс) оценка должна быть выше порога.
    pub patience: u32,
    /// После срабатывания — сколько мс не срабатывать повторно.
    pub refractory_ms: u32,
    /// Шлюз тишины: если вокруг тихо дольше окна признаков, тяжёлую модель эмбеддингов не гоняем.
    pub silence_gate: bool,
}

impl Default for WakeConfig {
    fn default() -> Self {
        // Стартовые значения из Free; уточняются на голосовом наборе.
        Self { threshold: 0.05, patience: 1, refractory_ms: 900, silence_gate: true }
    }
}

/// Срабатывание слова.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WakeHit {
    pub score: f32,
    /// Номер сэмпла потока, на котором закончился шаг со срабатыванием.
    /// Это время решения детектора, а не гарантированная акустическая граница слова.
    pub end_sample: u64,
}

/// Потоковый детектор. Один на поток звука; не потокобезопасен (и не должен быть).
pub struct WakeDetector {
    models: Arc<WakeModels>,
    cfg: WakeConfig,
    front: Front,
    /// Сэмплы, ещё не набравшие шаг.
    pending: Vec<f32>,
    feats: VecDeque<[f32; EMB_DIM]>,
    /// Своё слово (по записям владельца): вместо классификатора «Джарвис» оценку даёт сравнение с шаблоном.
    custom: Option<Arc<CustomWord>>,
    samples_seen: u64,
    above: u32,
    quiet_until: u64,
    last_score: f32,
    /// Уровень фонового шума (RMS шага, шкала int16) — медленно следует за тишиной.
    noise_floor: f32,
    /// Сколько шагов подряд было тихо.
    quiet_steps: u32,
    /// Сколько шагов пропущено шлюзом (для замеров).
    pub gated_steps: u64,
    pub total_steps: u64,
    /// Последний embedding кандидата для локального адаптера Pro.
    #[cfg(feature = "adaptive-wake")]
    frame_embedding: Option<[f32; EMB_DIM]>,
    #[cfg(feature = "adaptive-wake")]
    frame_context: AdaptiveContext,
    #[cfg(feature = "adaptive-wake")]
    base_score: f32,
    #[cfg(feature = "adaptive-wake")]
    proposed_score: f32,
    #[cfg(feature = "adaptive-wake")]
    observation: Option<AdaptiveObservation>,
    #[cfg(feature = "adaptive-wake")]
    adaptive_route: i32,
    #[cfg(feature = "adaptive-wake")]
    adaptive: Option<SharedAdaptiveWake>,
}

impl WakeDetector {
    pub fn new(models: Arc<WakeModels>, cfg: WakeConfig) -> TractResult<Self> {
        let mut d = Self {
            models,
            cfg,
            front: Front::new(),
            pending: Vec::with_capacity(CHUNK),
            feats: VecDeque::with_capacity(FEATURE_FRAMES + 1),
            custom: None,
            samples_seen: 0,
            above: 0,
            quiet_until: 0,
            last_score: 0.0,
            noise_floor: 1000.0,
            quiet_steps: 0,
            gated_steps: 0,
            total_steps: 0,
            #[cfg(feature = "adaptive-wake")]
            frame_embedding: None,
            #[cfg(feature = "adaptive-wake")]
            frame_context: AdaptiveContext::default(),
            #[cfg(feature = "adaptive-wake")]
            base_score: 0.0,
            #[cfg(feature = "adaptive-wake")]
            proposed_score: 0.0,
            #[cfg(feature = "adaptive-wake")]
            observation: None,
            #[cfg(feature = "adaptive-wake")]
            adaptive_route: 0,
            #[cfg(feature = "adaptive-wake")]
            adaptive: None,
        };
        d.warm_up()?;
        Ok(d)
    }

    pub fn config(&self) -> WakeConfig {
        self.cfg
    }

    pub fn set_config(&mut self, cfg: WakeConfig) {
        self.cfg = cfg;
    }

    /// Включить своё слово (или вернуться к «Джарвис», если `None`). Буферы звука не сбрасываются.
    pub fn set_custom(&mut self, word: Option<Arc<CustomWord>>) {
        self.custom = word;
        self.above = 0;
    }

    pub fn custom(&self) -> Option<&Arc<CustomWord>> {
        self.custom.as_ref()
    }

    pub fn last_score(&self) -> f32 {
        self.last_score
    }

    /// Scores from the same frame for replay comparisons in shadow mode.
    #[cfg(feature = "adaptive-wake")]
    pub fn adaptive_scores(&self) -> (f32, f32) {
        (self.base_score, self.proposed_score)
    }

    /// Сколько сэмплов потока уже принято.
    pub fn samples_seen(&self) -> u64 {
        self.samples_seen
    }

    /// Принять звук (int16). Возвращает срабатывание, если слово найдено.
    pub fn push(&mut self, pcm: &[i16]) -> TractResult<Option<WakeHit>> {
        let mut hit = None;
        for &s in pcm {
            self.pending.push(s as f32);
            if self.pending.len() == CHUNK {
                self.samples_seen += CHUNK as u64;
                if let Some(h) = self.step()? {
                    hit = Some(h);
                }
            }
        }
        Ok(hit)
    }

    /// Не срабатывать до указанного сэмпла (например, пока Джарвис сам говорит).
    pub fn mute_until(&mut self, sample: u64) {
        self.quiet_until = self.quiet_until.max(sample);
        self.above = 0;
    }

    fn step(&mut self) -> TractResult<Option<WakeHit>> {
        let score = self.process_chunk()?;
        self.last_score = score;
        if self.samples_seen < self.quiet_until {
            self.above = 0;
            return Ok(None);
        }
        if score >= self.cfg.threshold {
            self.above += 1;
        } else {
            self.above = 0;
        }
        if self.above < self.cfg.patience {
            return Ok(None);
        }
        self.above = 0;
        self.quiet_until =
            self.samples_seen + (self.cfg.refractory_ms as u64 * SAMPLE_RATE as u64 / 1000);
        #[cfg(feature = "adaptive-wake")]
        {
            self.observation = self.frame_embedding.map(|embedding| AdaptiveObservation {
                embedding, context: self.frame_context, base_score: self.base_score,
                threshold: self.cfg.threshold, proposed_score: self.proposed_score,
                end_sample: self.samples_seen,
            });
        }
        Ok(Some(WakeHit { score, end_sample: self.samples_seen }))
    }

    /// Один шаг 80 мс: mel → эмбеддинг → оценка. Забирает `pending`.
    fn process_chunk(&mut self) -> TractResult<f32> {
        let rms = (self.pending.iter().map(|v| v * v).sum::<f32>() / self.pending.len().max(1) as f32).sqrt();
        // Пол шума: сразу опускается до тишины, поднимается медленно (~1 % за шаг).
        self.noise_floor = if rms < self.noise_floor { rms } else { self.noise_floor * 1.01 };
        #[cfg(feature = "adaptive-wake")]
        {
            self.frame_context = AdaptiveContext { rms, noise_floor: self.noise_floor, route: self.adaptive_route };
            self.frame_embedding = None;
            self.base_score = 0.0;
            self.proposed_score = 0.0;
        }
        let loud = rms > (self.noise_floor * 3.0).max(GATE_MIN_RMS);
        self.quiet_steps = if loud { 0 } else { self.quiet_steps.saturating_add(1) };
        self.total_steps += 1;
        // Тихо дольше, чем видит классификатор (окно mel 0,76 с + 16 шагов 1,28 с): признаки тишины
        // почти не меняются — mel и эмбеддинги не считаем, повторяем последние.
        let gate = self.cfg.silence_gate && self.quiet_steps > GATE_QUIET_STEPS && self.feats.len() == FEATURE_FRAMES;
        let emb = self.front.step(&self.models, &self.pending, gate)?;
        self.pending.clear();
        let Some(emb) = emb else {
            let last = *self.feats.back().expect("feats");
            self.feats.pop_front();
            self.feats.push_back(last);
            self.gated_steps += 1;
            return Ok(0.0);
        };
        self.feats.push_back(emb);
        while self.feats.len() > FEATURE_FRAMES {
            self.feats.pop_front();
        }
        if self.feats.len() < FEATURE_FRAMES {
            return Ok(0.0);
        }
        let base = match &self.custom {
            Some(word) => Ok(word.score(&self.feats)),
            None => self.models.classify(&self.feats),
        }?;
        // Средний embedding последних кадров лучше описывает слово, чем один
        // кадр на границе. Он не влияет на базовую модель, только на Pro-профиль.
        #[cfg(feature = "adaptive-wake")]
        {
            self.base_score = base;
            self.proposed_score = base;
            let Some(profile) = &self.adaptive else { return Ok(base) };
            let Ok(profile) = profile.try_lock() else { return Ok(base) };
            if profile.mode() == AdaptiveMode::Off { return Ok(base); }
            let mut adaptive_embedding = [0.0f32; EMB_DIM];
            for feature in self.feats.iter().rev().take(8) {
                for ((out, value), background) in adaptive_embedding.iter_mut().zip(feature).zip(BG_MEAN) {
                    *out += value - background;
                }
            }
            self.frame_embedding = Some(adaptive_embedding);
            self.proposed_score = profile.adapt_score(base, &adaptive_embedding, self.frame_context);
            if profile.mode() == AdaptiveMode::On { return Ok(self.proposed_score); }
        }
        Ok(base)
    }

    /// Как openWakeWord: начальные признаки — из шума ±1000, чтобы первые секунды не давали ложных оценок.
    fn warm_up(&mut self) -> TractResult<()> {
        let mut seed: u32 = 0x2545_f491;
        for _ in 0..(SAMPLE_RATE * 4 / CHUNK) {
            self.pending.resize(CHUNK, 0.0);
            Front::noise_chunk(&mut seed, &mut self.pending);
            self.process_chunk()?;
        }
        self.pending.clear();
        self.gated_steps = 0;
        self.total_steps = 0;
        self.quiet_steps = 0;
        Ok(())
    }
}

impl WakeEngine for WakeDetector {
    fn push(&mut self, pcm: &[i16]) -> Result<Option<WakeHit>, String> {
        WakeDetector::push(self, pcm).map_err(|e| e.to_string())
    }
    fn config(&self) -> WakeConfig {
        WakeDetector::config(self)
    }
    fn set_config(&mut self, cfg: WakeConfig) {
        WakeDetector::set_config(self, cfg);
    }
    fn mute_until(&mut self, sample: u64) {
        WakeDetector::mute_until(self, sample);
    }
    fn last_score(&self) -> f32 {
        WakeDetector::last_score(self)
    }
    fn samples_seen(&self) -> u64 {
        WakeDetector::samples_seen(self)
    }
    fn gated_steps(&self) -> u64 {
        self.gated_steps
    }
    fn total_steps(&self) -> u64 {
        self.total_steps
    }

    #[cfg(feature = "adaptive-wake")]
    fn adaptive_observation(&self) -> Option<AdaptiveObservation> { self.observation }

    #[cfg(feature = "adaptive-wake")]
    fn set_adaptive_profile(&mut self, profile: Option<SharedAdaptiveWake>) {
        self.adaptive = profile;
        self.observation = None;
    }

    #[cfg(feature = "adaptive-wake")]
    fn set_adaptive_route(&mut self, route: i32) { self.adaptive_route = route.max(0); }
}
