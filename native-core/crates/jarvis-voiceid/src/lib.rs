//! Голос владельца: «отпечаток голоса» (вектор 192 числа) по CAM++ из 3D-Speaker и сравнение
//! с записанным образцом.
//!
//! Признаки — log-mel fbank 80 полос ровно как в Kaldi с настройками sherpa-onnx (окно Пови,
//! предыскажение 0,97, БПФ 512, полосы 20…7600 Гц, без обрезки краёв — snip_edges=false),
//! затем вычитание среднего по времени. Модель — на tract. Сверено с sherpa-onnx: косинус 1,0.

use std::path::Path;
use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};
use tract_onnx::prelude::*;

pub const SAMPLE_RATE: usize = 16_000;
const FRAME_LEN: usize = 400; // 25 мс
const FRAME_SHIFT: usize = 160; // 10 мс
const FFT: usize = 512;
const BINS: usize = 80;

/// Kaldi fbank (80 полос) для звука в диапазоне −1…1. Возвращает кадры × 80.
pub struct Fbank {
    window: Vec<f32>,
    mel: Vec<(usize, Vec<f32>)>, // для каждой полосы: первый номер бина и веса
    fft: Arc<dyn RealToComplex<f32>>,
}

impl Default for Fbank {
    fn default() -> Self {
        Self::new()
    }
}

impl Fbank {
    pub fn new() -> Self {
        let window = (0..FRAME_LEN)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * i as f64 / (FRAME_LEN - 1) as f64;
                (0.5 - 0.5 * a.cos()).powf(0.85) as f32
            })
            .collect();
        let mel_of = |f: f64| 1127.0 * (1.0 + f / 700.0).ln();
        // high_freq = −400 в sherpa-onnx: Найквист − 400 Гц.
        let (lo, hi) = (mel_of(20.0), mel_of(SAMPLE_RATE as f64 / 2.0 - 400.0));
        let delta = (hi - lo) / (BINS + 1) as f64;
        let bin_w = SAMPLE_RATE as f64 / FFT as f64;
        let mel = (0..BINS)
            .map(|b| {
                let (l, c, r) = (lo + b as f64 * delta, lo + (b + 1) as f64 * delta, lo + (b + 2) as f64 * delta);
                let mut first = None;
                let mut w = Vec::new();
                for i in 0..FFT / 2 {
                    let m = mel_of(bin_w * i as f64);
                    if m > l && m < r {
                        let v = if m <= c { (m - l) / (c - l) } else { (r - m) / (r - c) };
                        first.get_or_insert(i);
                        w.push(v as f32);
                    } else if first.is_some() {
                        break;
                    }
                }
                (first.unwrap_or(0), w)
            })
            .collect();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
        Self { window, mel, fft }
    }

    pub fn compute(&self, x: &[f32]) -> Vec<[f32; BINS]> {
        // snip_edges = false: кадров столько, сколько шагов помещается (с округлением), кадр i
        // центрирован на i·10 мс + 5 мс, выход за края — зеркальное отражение (как в Kaldi).
        let len = x.len();
        if len == 0 {
            return Vec::new();
        }
        let n = (len + FRAME_SHIFT / 2) / FRAME_SHIFT;
        let at = |i: isize| -> f32 {
            let mut k = i;
            loop {
                if k < 0 {
                    k = -k - 1;
                } else if k >= len as isize {
                    k = 2 * len as isize - 1 - k;
                } else {
                    return x[k as usize];
                }
            }
        };
        let mut out = Vec::with_capacity(n);
        let mut buf = self.fft.make_input_vec();
        let mut spec = self.fft.make_output_vec();
        let mut frame = [0f32; FRAME_LEN];
        for f in 0..n {
            let start = (f * FRAME_SHIFT + FRAME_SHIFT / 2) as isize - (FRAME_LEN / 2) as isize;
            if start >= 0 && start as usize + FRAME_LEN <= len {
                frame.copy_from_slice(&x[start as usize..start as usize + FRAME_LEN]);
            } else {
                for (k, v) in frame.iter_mut().enumerate() {
                    *v = at(start + k as isize);
                }
            }
            let mean = frame.iter().sum::<f32>() / FRAME_LEN as f32;
            frame.iter_mut().for_each(|v| *v -= mean);
            for i in (1..FRAME_LEN).rev() {
                frame[i] -= 0.97 * frame[i - 1];
            }
            frame[0] -= 0.97 * frame[0];
            buf.iter_mut().for_each(|v| *v = 0.0);
            for i in 0..FRAME_LEN {
                buf[i] = frame[i] * self.window[i];
            }
            self.fft.process(&mut buf, &mut spec).expect("fft");
            let mut row = [0f32; BINS];
            for (b, (first, w)) in self.mel.iter().enumerate() {
                let e: f32 = w.iter().enumerate().map(|(k, wk)| wk * spec[first + k].norm_sqr()).sum();
                row[b] = e.max(f32::EPSILON).ln();
            }
            out.push(row);
        }
        out
    }
}

/// Модель «отпечатка голоса».
pub struct VoiceModel {
    plan: Arc<TypedRunnableModel>,
    fbank: Fbank,
}

impl VoiceModel {
    /// CAM++ (вход [1, T, 80], выход [1, 192]); длина T — переменная.
    pub fn load(path: &Path) -> TractResult<Arc<Self>> {
        let mut model = tract_onnx::onnx().model_for_path(path)?;
        let t = model.symbols.sym("T");
        model.set_input_fact(0, f32::fact(&[TDim::from(1), TDim::from(t), TDim::from(BINS)]).into())?;
        let plan = model.into_optimized()?.into_runnable()?;
        Ok(Arc::new(Self { plan, fbank: Fbank::new() }))
    }

    /// Отпечаток голоса для звука int16 (нормирован на длину 1). `None` — слишком коротко (< 0,3 с).
    pub fn embed(&self, pcm: &[i16]) -> TractResult<Option<Vec<f32>>> {
        let x: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
        let mut feats = self.fbank.compute(&x);
        if feats.len() < 30 {
            return Ok(None);
        }
        // Вычитание среднего по времени (feature_normalize_type = global-mean).
        let mut mean = [0f32; BINS];
        for r in &feats {
            for (m, v) in mean.iter_mut().zip(r) {
                *m += v;
            }
        }
        mean.iter_mut().for_each(|m| *m /= feats.len() as f32);
        for r in feats.iter_mut() {
            for (v, m) in r.iter_mut().zip(&mean) {
                *v -= m;
            }
        }
        let t = feats.len();
        let flat: Vec<f32> = feats.into_iter().flatten().collect();
        let input = tract_ndarray::Array3::from_shape_vec((1, t, BINS), flat)?.into_tensor();
        let out = self.plan.run(tvec!(input.into()))?;
        let mut e: Vec<f32> = out[0].to_plain_array_view::<f32>()?.iter().copied().collect();
        let n = e.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        e.iter_mut().for_each(|v| *v /= n);
        Ok(Some(e))
    }
}

/// Сходство двух отпечатков (−1…1).
pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Образец голоса владельца: среднее нескольких записей «Джарвис».
#[derive(Debug, Clone, PartialEq)]
pub struct VoicePrint {
    pub mean: Vec<f32>,
    pub samples: usize,
}

impl VoicePrint {
    pub fn from_embeddings(embs: &[Vec<f32>]) -> Option<Self> {
        let first = embs.first()?;
        let mut m = vec![0f32; first.len()];
        for e in embs {
            for (a, b) in m.iter_mut().zip(e) {
                *a += b;
            }
        }
        let n = m.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        m.iter_mut().for_each(|v| *v /= n);
        Some(Self { mean: m, samples: embs.len() })
    }

    pub fn score(&self, e: &[f32]) -> f32 {
        cosine(&self.mean, e)
    }

    /// В байты: число записей (u32) + вектор f32, всё little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = (self.samples as u32).to_le_bytes().to_vec();
        for v in &self.mean {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 8 || (b.len() - 4) % 4 != 0 {
            return None;
        }
        let samples = u32::from_le_bytes(b[..4].try_into().ok()?) as usize;
        let mean = b[4..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        Some(Self { mean, samples })
    }
}

/// Решение мягкого режима.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Точно владелец.
    Owner,
    /// Не уверен: переспросить («Это вы?» / повторите), а не молчать.
    Unsure,
    /// Точно не владелец.
    Stranger,
}

/// Пороги мягкого режима.
#[derive(Debug, Clone, Copy)]
pub struct VerifyConfig {
    pub accept: f32,
    pub reject: f32,
}

impl Default for VerifyConfig {
    fn default() -> Self {
        // Подобраны по голосовому набору (CAM++): владелец ≥ 0,49, чужие ≤ 0,31.
        Self { accept: 0.45, reject: 0.30 }
    }
}

impl VerifyConfig {
    pub fn verdict(&self, score: f32) -> Verdict {
        if score >= self.accept {
            Verdict::Owner
        } else if score < self.reject {
            Verdict::Stranger
        } else {
            Verdict::Unsure
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fbank_shape_and_silence() {
        let fb = Fbank::new();
        let x = vec![0f32; 16000];
        let f = fb.compute(&x);
        assert_eq!(f.len(), 100);
        assert!(f[0].iter().all(|v| (*v - f32::EPSILON.ln()).abs() < 1e-3));
    }

    #[test]
    fn voiceprint_round_trip() {
        let vp = VoicePrint { mean: vec![0.5, -0.25, 1.0], samples: 5 };
        assert_eq!(VoicePrint::from_bytes(&vp.to_bytes()), Some(vp));
    }

    #[test]
    fn soft_mode_bands() {
        let c = VerifyConfig::default();
        assert_eq!(c.verdict(0.6), Verdict::Owner);
        assert_eq!(c.verdict(0.35), Verdict::Unsure);
        assert_eq!(c.verdict(0.1), Verdict::Stranger);
    }
}
