//! Своё слово-активатор по нескольким записям владельца (few-shot, без обучения на сервере).
//!
//! Идея: эмбеддинги openWakeWord (96 чисел на 80 мс) универсальны — одинаковые слова разных людей
//! и условий дают близкие траектории. Шаблон слова — среднее последних `TEMPLATE_STEPS` эмбеддингов у
//! конца слова по записям владельца, из которого вычтен «средний звук» (`BG_MEAN`, посчитан на русской
//! и английской речи, музыке, шуме). Оценка шага — косинус между последними `TEMPLATE_STEPS` эмбеддингами
//! потока и шаблоном. Те же mel- и embedding-модели, что у «Джарвис»; на оценку уходит одно скалярное
//! произведение 768 чисел на шаг — слух не тяжелее прежнего.
//!
//! Это первая ступень: она ловит слово с запасом (несколько ложных в час), а Hearing в `jarvis-core`
//! подтверждает кандидата распознаванием речи (текст похож на то, что услышали на записях) и голосом.

use std::collections::VecDeque;

use crate::{WakeModels, CHUNK, EMB_DIM};


mod bg_mean;
pub use bg_mean::BG_MEAN;

/// Сколько эмбеддингов (по 80 мс) у конца слова составляют шаблон.
pub const TEMPLATE_STEPS: usize = 8;
/// Минимум записей слова.
pub const ENROLL_MIN_RECORDINGS: usize = 3;
/// Шаблон берётся на шаге конца слова и на следующем (оценка не должна зависеть от того, как легли шаги).
const END_OFFSETS: [usize; 2] = [0, 1];
/// Запись не похожа на остальные, если косинус с шаблоном остальных ниже.
const MIN_SIMILARITY: f32 = 0.30;
/// Порог оценки не ниже этого значения: ниже косинуса случайной речи доверять нечему.
const THRESHOLD_FLOOR: f32 = 0.45;
const MAGIC: &[u8; 4] = b"JWC1";

#[derive(Debug, Clone, PartialEq)]
pub enum CustomWordError {
    /// Записей меньше `ENROLL_MIN_RECORDINGS`.
    TooFewRecordings { got: usize, need: usize },
    /// Запись слишком короткая: у конца слова нет `TEMPLATE_STEPS` шагов звука.
    TooShort { index: usize },
    /// Запись не похожа на остальные (другое слово, шум): повторить её.
    Inconsistent { index: usize, similarity: f32 },
    Model(String),
}

impl std::fmt::Display for CustomWordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooFewRecordings { got, need } => write!(f, "записей {got}, нужно не меньше {need}"),
            Self::TooShort { index } => write!(f, "запись {} слишком короткая", index + 1),
            Self::Inconsistent { index, similarity } => {
                write!(f, "запись {} не похожа на остальные (сходство {similarity:.2})", index + 1)
            }
            Self::Model(e) => write!(f, "модель: {e}"),
        }
    }
}

impl std::error::Error for CustomWordError {}

/// Запись слова: эмбеддинги звука и номер сэмпла, где слово кончилось.
#[derive(Debug, Clone)]
pub struct Recording {
    frames: Vec<[f32; EMB_DIM]>,
    word_end: usize,
}

impl Recording {
    /// `pcm` — запись (16 кГц, int16), `word_end` — сэмпл конца слова в ней.
    pub fn new(models: &WakeModels, pcm: &[i16], word_end: usize) -> Result<Self, CustomWordError> {
        let frames = models.embed_clip(pcm).map_err(|e| CustomWordError::Model(e.to_string()))?;
        Ok(Self { frames, word_end })
    }

    /// Окна у конца слова: на шаге конца слова и на следующем.
    fn windows(&self) -> Vec<Vec<f32>> {
        let first = self.word_end.div_ceil(CHUNK).saturating_sub(1);
        END_OFFSETS
            .iter()
            .map(|o| first + o)
            .filter(|&i| i + 1 >= TEMPLATE_STEPS && i < self.frames.len())
            .map(|i| window(&self.frames, i))
            .collect()
    }
}

/// Слово-активатор, заданное записями владельца.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomWord {
    /// Слово как его ввёл человек («Пятница»).
    pub text: String,
    /// Что услышало распознавание на записях (для подтверждения кандидата); без повторов.
    pub heard: Vec<String>,
    /// Порог оценки (косинус), подобранный по самим записям.
    pub threshold: f32,
    /// Разброс записей: среднее сходство записи с шаблоном остальных (0…1; ниже 0,5 — слово «плавает»).
    pub quality: f32,
    pub recordings: u8,
    /// Единичный вектор `TEMPLATE_STEPS * EMB_DIM`.
    template: Vec<f32>,
}

fn window(frames: &[[f32; EMB_DIM]], end: usize) -> Vec<f32> {
    let mut w = Vec::with_capacity(TEMPLATE_STEPS * EMB_DIM);
    for f in &frames[end + 1 - TEMPLATE_STEPS..=end] {
        w.extend(f.iter().zip(BG_MEAN.iter()).map(|(a, b)| a - b));
    }
    w
}

fn cos(a: &[f32], b: &[f32]) -> f32 {
    let (mut d, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        d += x * y;
        na += x * x;
        nb += y * y;
    }
    d / ((na * nb).sqrt() + 1e-6)
}

fn unit(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    v.iter_mut().for_each(|x| *x /= n);
    v
}

impl CustomWord {
    /// Текст-only слово для Vosk grammar (без OWW-эмбеддингов).
    /// Сериализуется в тот же `custom_wake.bin`; на OWW-пути `score()` даст ~0 — нужен Vosk.
    pub fn phrase_only(text: &str, heard: &[String], recordings: u8) -> Self {
        let mut heard_unique: Vec<String> = Vec::new();
        for h in heard {
            let h = h.trim().to_lowercase();
            if !h.is_empty() && !heard_unique.contains(&h) {
                heard_unique.push(h);
            }
        }
        Self {
            text: text.trim().to_owned(),
            heard: heard_unique,
            threshold: 0.55,
            quality: 1.0,
            recordings: recordings.max(1),
            template: vec![0.0; TEMPLATE_STEPS * EMB_DIM],
        }
    }

    /// Оценка: косинус последних `TEMPLATE_STEPS` эмбеддингов потока с шаблоном (−1…1).
    pub fn score(&self, feats: &VecDeque<[f32; EMB_DIM]>) -> f32 {
        let n = feats.len();
        if n < TEMPLATE_STEPS {
            return 0.0;
        }
        let (mut d, mut nx) = (0f32, 0f32);
        for (k, f) in feats.range(n - TEMPLATE_STEPS..).enumerate() {
            let t = &self.template[k * EMB_DIM..(k + 1) * EMB_DIM];
            for ((x, m), t) in f.iter().zip(BG_MEAN.iter()).zip(t) {
                let v = x - m;
                d += v * t;
                nx += v * v;
            }
        }
        d / (nx.sqrt() + 1e-6)
    }

    /// Собрать слово из записей. `heard` — тексты, распознанные на записях (можно пустой список).
    pub fn build(text: &str, heard: &[String], recs: &[Recording]) -> Result<Self, CustomWordError> {
        if recs.len() < ENROLL_MIN_RECORDINGS {
            return Err(CustomWordError::TooFewRecordings { got: recs.len(), need: ENROLL_MIN_RECORDINGS });
        }
        let mut per_rec: Vec<Vec<Vec<f32>>> = Vec::with_capacity(recs.len());
        for (index, r) in recs.iter().enumerate() {
            let w = r.windows();
            if w.is_empty() {
                return Err(CustomWordError::TooShort { index });
            }
            per_rec.push(w);
        }
        let dim = TEMPLATE_STEPS * EMB_DIM;
        let mean_of = |skip: Option<usize>| -> Vec<f32> {
            let mut m = vec![0f32; dim];
            let mut n = 0f32;
            for (i, ws) in per_rec.iter().enumerate() {
                if Some(i) == skip {
                    continue;
                }
                for w in ws {
                    m.iter_mut().zip(w).for_each(|(a, b)| *a += b);
                    n += 1.0;
                }
            }
            m.iter_mut().for_each(|a| *a /= n.max(1.0));
            m
        };
        // Сходство каждой записи с шаблоном остальных (лучшее по сдвигам): отсекает чужое слово и шум.
        let mut sims = Vec::with_capacity(recs.len());
        for (i, ws) in per_rec.iter().enumerate() {
            let t = mean_of(Some(i));
            let s = ws.iter().map(|w| cos(w, &t)).fold(f32::MIN, f32::max);
            if s < MIN_SIMILARITY {
                return Err(CustomWordError::Inconsistent { index: i, similarity: s });
            }
            sims.push(s);
        }
        let quality = sims.iter().sum::<f32>() / sims.len() as f32;
        let min_sim = sims.iter().copied().fold(f32::MAX, f32::min);
        // Порог: между «чужим звуком» (косинус ≈ 0) и сходством записей. Подобрано на корпусе (RESULTS.md):
        // 0,70 · (среднее сходство записи с шаблоном остальных), но не выше худшей записи и не ниже пола.
        let threshold = (0.70 * quality).min(min_sim * 0.95).max(THRESHOLD_FLOOR);
        let mut heard_unique: Vec<String> = Vec::new();
        for h in heard {
            let h = h.trim().to_lowercase();
            if !h.is_empty() && !heard_unique.contains(&h) {
                heard_unique.push(h);
            }
        }
        Ok(Self {
            text: text.trim().to_owned(),
            heard: heard_unique,
            threshold,
            quality,
            recordings: recs.len().min(255) as u8,
            template: unit(mean_of(None)),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        fn put_str(b: &mut Vec<u8>, s: &str) {
            let bytes = s.as_bytes();
            let n = bytes.len().min(255);
            b.push(n as u8);
            b.extend_from_slice(&bytes[..n]);
        }
        let mut b = Vec::new();
        b.extend_from_slice(MAGIC);
        b.push(TEMPLATE_STEPS as u8);
        b.push(self.recordings);
        b.extend_from_slice(&self.threshold.to_le_bytes());
        b.extend_from_slice(&self.quality.to_le_bytes());
        put_str(&mut b, &self.text);
        b.push(self.heard.len().min(255) as u8);
        for h in self.heard.iter().take(255) {
            put_str(&mut b, h);
        }
        for v in &self.template {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let mut p = 0usize;
        let take = |p: &mut usize, n: usize| -> Option<&[u8]> {
            let s = b.get(*p..*p + n)?;
            *p += n;
            Some(s)
        };
        if take(&mut p, 4)? != MAGIC {
            return None;
        }
        let head = take(&mut p, 2)?;
        if head[0] as usize != TEMPLATE_STEPS {
            return None;
        }
        let recordings = head[1];
        let threshold = f32::from_le_bytes(take(&mut p, 4)?.try_into().ok()?);
        let quality = f32::from_le_bytes(take(&mut p, 4)?.try_into().ok()?);
        let n = take(&mut p, 1)?[0] as usize;
        let text = String::from_utf8(take(&mut p, n)?.to_vec()).ok()?;
        let count = take(&mut p, 1)?[0] as usize;
        let mut heard = Vec::with_capacity(count);
        for _ in 0..count {
            let n = take(&mut p, 1)?[0] as usize;
            heard.push(String::from_utf8(take(&mut p, n)?.to_vec()).ok()?);
        }
        let raw = take(&mut p, TEMPLATE_STEPS * EMB_DIM * 4)?;
        let template: Vec<f32> = raw.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        (p == b.len()).then_some(Self { text, heard, threshold, quality, recordings, template })
    }

    /// Сходство новой записи с набранными (0…1): подсказка «повторите» ещё до сборки слова.
    pub fn similarity_to(prev: &[Recording], rec: &Recording) -> Result<f32, CustomWordError> {
        let new = rec.windows();
        if new.is_empty() {
            return Err(CustomWordError::TooShort { index: prev.len() });
        }
        if prev.is_empty() {
            return Ok(1.0);
        }
        let mut t = vec![0f32; TEMPLATE_STEPS * EMB_DIM];
        for w in prev.iter().flat_map(|r| r.windows()) {
            t.iter_mut().zip(&w).for_each(|(a, b)| *a += b);
        }
        Ok(new.iter().map(|w| cos(w, &t)).fold(f32::MIN, f32::max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WakeConfig, WakeDetector, SAMPLE_RATE};
    use std::path::Path;
    use std::sync::Arc;

    fn models() -> Option<Arc<WakeModels>> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/openwakeword");
        let clf = dir.join("djarvis_v2.onnx");
        clf.exists().then(|| WakeModels::load(&dir, &clf).expect("модели"))
    }

    fn noise(n: usize, amp: f32, seed: &mut u32) -> Vec<i16> {
        (0..n)
            .map(|_| {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 17;
                *seed ^= *seed << 5;
                (((*seed % 2000) as f32 / 1000.0 - 1.0) * amp) as i16
            })
            .collect()
    }

    /// «Слово»: две гармоники с плавным уходом частоты и огибающей слога (0,6 с).
    fn synth_word(f0: f32, seed: &mut u32) -> Vec<i16> {
        let n = SAMPLE_RATE * 6 / 10;
        let n_f = n as f32;
        let mut phase = 0f32;
        let tone: Vec<i16> = (0..n)
            .map(|i| {
                let t = i as f32 / n_f;
                phase += 2.0 * std::f32::consts::PI * (f0 * (1.0 + 0.8 * t)) / SAMPLE_RATE as f32;
                let env = (std::f32::consts::PI * t).sin().powf(0.7) * (1.0 + 0.5 * (7.0 * std::f32::consts::PI * t).sin());
                ((phase.sin() + 0.5 * (2.0 * phase).sin()) * 6000.0 * env) as i16
            })
            .collect();
        let jitter = noise(n, 400.0, seed);
        tone.iter().zip(&jitter).map(|(a, b)| a.saturating_add(*b)).collect()
    }

    fn recording(m: &WakeModels, f0: f32, seed: &mut u32) -> Recording {
        let mut pcm = noise(SAMPLE_RATE / 2, 30.0, seed);
        pcm.extend(synth_word(f0, seed));
        let end = pcm.len();
        pcm.extend(noise(SAMPLE_RATE / 2, 30.0, seed));
        Recording::new(m, &pcm, end).expect("запись")
    }

    #[test]
    fn bytes_roundtrip_and_validation() {
        let Some(m) = models() else { return };
        let mut seed = 7u32;
        let recs: Vec<Recording> = [180.0, 190.0, 185.0, 182.0].iter().map(|f| recording(&m, *f, &mut seed)).collect();
        let w = CustomWord::build("Пятница", &["пятница".into(), "пятниц".into(), "пятница".into()], &recs).expect("слово");
        assert_eq!(w.heard, vec!["пятница".to_string(), "пятниц".to_string()]);
        assert_eq!(w.recordings, 4);
        let b = w.to_bytes();
        assert_eq!(CustomWord::from_bytes(&b).as_ref(), Some(&w));
        assert!(CustomWord::from_bytes(&b[..b.len() - 1]).is_none());
        let mut bad = b.clone();
        bad[0] = b'X';
        assert!(CustomWord::from_bytes(&bad).is_none());
    }

    #[test]
    fn needs_enough_consistent_recordings() {
        let Some(m) = models() else { return };
        let mut seed = 11u32;
        let recs: Vec<Recording> = (0..2).map(|_| recording(&m, 180.0, &mut seed)).collect();
        assert!(matches!(CustomWord::build("а", &[], &recs), Err(CustomWordError::TooFewRecordings { .. })));
        // Короткий звук: у конца слова нет TEMPLATE_STEPS шагов.
        let short = Recording::new(&m, &noise(SAMPLE_RATE / 4, 500.0, &mut seed), SAMPLE_RATE / 4).unwrap();
        assert!(CustomWord::build("а", &[], &[short.clone(), short.clone(), short]).is_err());
    }

    #[test]
    fn detects_enrolled_word_and_stays_quiet_on_noise() {
        let Some(m) = models() else { return };
        let mut seed = 3u32;
        let recs: Vec<Recording> = [180.0, 190.0, 185.0, 182.0, 188.0].iter().map(|f| recording(&m, *f, &mut seed)).collect();
        let w = Arc::new(CustomWord::build("тест", &[], &recs).expect("слово"));
        let cfg = WakeConfig { threshold: w.threshold, patience: 1, refractory_ms: 1500, silence_gate: true };
        let run = |pcm: &[i16]| -> Vec<f32> {
            let mut d = WakeDetector::new(m.clone(), cfg).unwrap();
            d.set_custom(Some(w.clone()));
            pcm.chunks(CHUNK).filter(|c| c.len() == CHUNK).filter_map(|c| d.push(c).unwrap()).map(|h| h.end_sample as f32 / SAMPLE_RATE as f32).collect()
        };
        // слово после 3 с тишины (шлюз тишины успевает закрыться) и ещё 2 с после
        let mut stream = noise(SAMPLE_RATE * 3, 30.0, &mut seed);
        stream.extend(synth_word(186.0, &mut seed));
        stream.extend(noise(SAMPLE_RATE * 2, 30.0, &mut seed));
        let hits = run(&stream);
        assert_eq!(hits.len(), 1, "слово должно сработать ровно один раз: {hits:?}");
        assert!(hits[0] > 3.4 && hits[0] < 4.4, "{hits:?}");
        assert!(run(&noise(SAMPLE_RATE * 8, 30.0, &mut seed)).is_empty(), "тихий шум");
        assert!(run(&noise(SAMPLE_RATE * 8, 3000.0, &mut seed)).is_empty(), "громкий шум");
    }
}
