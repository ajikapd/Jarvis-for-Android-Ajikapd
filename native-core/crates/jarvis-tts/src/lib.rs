//! Синтез речи голосом Джарвиса: Piper (VITS), разрезанный на две модели (training/tools/piper_split.py),
//! обе на tract. Между ними — на Rust: округление длительностей фонем, растяжка по кадрам и шум.
//!
//! Вход — фонемы (символы IPA, как их даёт espeak-ng; своё русское произношение — модуль `ru`).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tract_onnx::prelude::*;

pub mod ru;

pub const SAMPLE_RATE: u32 = 22_050;
const HOP: usize = 256;
const CHANNELS: usize = 192;
/// Окно декодера (кадров) и контекст с каждой стороны: с контекстом 16 кадров расхождение
/// с цельным прогоном ≤ 0,004 (неслышно), с 32 — ноль; 16 — меньше лишней работы на стыках.
/// Проверка: examples/chunkcheck.rs.
const DEC_WINDOW: usize = 224;
/// Окно поменьше для коротких фраз («Слушаю, сэр»): меньше лишней работы на нулевом хвосте.
const DEC_SHORT: usize = 96;
const DEC_CTX: usize = 16;
/// Во сколько раз короче паузы на знаках препинания.
const PAUSE_SCALE: f32 = 0.5;
/// Длины фонем, под которые собирается encoder (длина входа у tract должна быть известна).
const BUCKETS: [usize; 5] = [32, 64, 128, 256, 512];

type Plan = Arc<TypedRunnableModel>;

/// Параметры голоса.
#[derive(Debug, Clone, Copy)]
pub struct Voice {
    /// Разнообразие интонации (шум латентов).
    pub noise_scale: f32,
    /// Темп: > 1 — медленнее.
    pub length_scale: f32,
    /// Разнообразие длительностей.
    pub noise_w: f32,
}

impl Default for Voice {
    fn default() -> Self {
        Self { noise_scale: 0.667, length_scale: 1.0, noise_w: 0.8 }
    }
}

pub struct Piper {
    enc_path: std::path::PathBuf,
    encoders: Mutex<HashMap<usize, Plan>>,
    /// Декодер с переменной длиной — для коротких фраз (короче окна).
    dec: Plan,
    /// Декодер на окно фиксированной длины — быстрее; длинные фразы идут окнами.
    dec_win: Plan,
    dec_short: Plan,
    half: bool,
    pool: tract_linalg::multithread::Executor,
    ids: HashMap<char, i64>,
    /// Знаки препинания (паузы) — см. [PAUSE_SCALE].
    pause_ids: std::collections::HashSet<i64>,
    /// Знак ударения, пробел и гласные — для [Piper::fix_stress].
    stress: Option<i64>,
    space: Option<i64>,
    vowels: std::collections::HashSet<i64>,
    pad: i64,
    bos: i64,
    eos: i64,
}

fn load(path: &Path, facts: &[(DatumType, Vec<TDim>)]) -> TractResult<Plan> {
    load_half(path, facts, false)
}

/// `half` — перевести модель в f16 (на ARMv8.2+ почти вдвое быстрее, чуть менее точно).
fn load_half(path: &Path, facts: &[(DatumType, Vec<TDim>)], half: bool) -> TractResult<Plan> {
    let mut m = tract_onnx::onnx().model_for_path(path)?;
    for (i, (dt, shape)) in facts.iter().enumerate() {
        m.set_input_fact(i, InferenceFact::dt_shape(*dt, shape.clone()))?;
    }
    for i in 0..m.output_outlets()?.len() {
        m.set_output_fact(i, InferenceFact::default())?;
    }
    let mut typed = m.into_typed()?.into_decluttered()?;
    if half {
        typed = tract_onnx::tract_core::transform::get_transform("f32_to_f16")?
            .ok_or_else(|| anyhow::anyhow!("нет преобразования f32_to_f16"))?
            .transform_into(typed)?;
    }
    typed.into_optimized()?.into_runnable()
}

impl Piper {
    /// `dir`: piper_enc.onnx, piper_dec.onnx, tokens.txt.
    pub fn load(dir: &Path) -> TractResult<Arc<Self>> {
        let dec = {
            // Символ длины T должен принадлежать той же модели, что и входы.
            let mut m = tract_onnx::onnx().model_for_path(dir.join("piper_dec.onnx"))?;
            let t: TDim = m.symbols.sym("T").into();
            m.set_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), vec![1.into(), CHANNELS.into(), t.clone()]))?;
            m.set_input_fact(1, InferenceFact::dt_shape(f32::datum_type(), vec![1.into(), 1.into(), t]))?;
            for i in 0..m.output_outlets()?.len() {
                m.set_output_fact(i, InferenceFact::default())?;
            }
            m.into_optimized()?.into_runnable()?
        };
        // f16 по умолчанию на ARM64 (на слух не отличается, на SD865 в 1,4 раза быстрее);
        // на x86 f16 эмулируется и медленнее. PIPER_F16=0/1 — принудительно.
        let half = match std::env::var("PIPER_F16") {
            Ok(v) => v != "0",
            Err(_) => cfg!(target_arch = "aarch64"),
        };
        let dec_win = load_half(
            &dir.join("piper_dec.onnx"),
            &[
                (f32::datum_type(), vec![1.into(), CHANNELS.into(), DEC_WINDOW.into()]),
                (f32::datum_type(), vec![1.into(), 1.into(), DEC_WINDOW.into()]),
            ],
            half,
        )?;
        let dec_short = load_half(
            &dir.join("piper_dec.onnx"),
            &[
                (f32::datum_type(), vec![1.into(), CHANNELS.into(), DEC_SHORT.into()]),
                (f32::datum_type(), vec![1.into(), 1.into(), DEC_SHORT.into()]),
            ],
            half,
        )?;
        let threads = std::env::var("PIPER_THREADS").ok().and_then(|v| v.parse().ok())
            // На Android лишние потоки tract только мешают (замер на SD865: 1 поток быстрее всего).
            .unwrap_or_else(|| if cfg!(target_os = "android") { 1 } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 4) });
        let mut ids = HashMap::new();
        for line in std::fs::read_to_string(dir.join("tokens.txt"))?.lines() {
            // «символ id»; символ может быть пробелом.
            if let Some((sym, id)) = line.rsplit_once(' ') {
                let mut chars = sym.chars();
                let c = chars.next().unwrap_or(' ');
                if chars.next().is_none() {
                    ids.insert(c, id.parse().unwrap_or(0));
                }
            }
        }
        let get = |c: char| ids.get(&c).copied().unwrap_or(0);
        Ok(Arc::new(Self {
            enc_path: dir.join("piper_enc.onnx"),
            encoders: Mutex::new(HashMap::new()),
            dec,
            dec_win,
            dec_short,
            half,
            pool: tract_linalg::multithread::Executor::multithread_with_name(threads, "jarvis-tts"),
            stress: ids.get(&'ˈ').copied(),
            space: ids.get(&' ').copied(),
            vowels: "aeiouyɑʌɪɛɨæɐəʊɔɵʉ".chars().filter_map(|c| ids.get(&c).copied()).collect(),
            pause_ids: [',', '.', ';', ':', '!', '?', '—', '…'].iter().filter_map(|c| ids.get(c).copied()).collect(),
            pad: get('_'),
            bos: get('^'),
            eos: get('$'),
            ids,
        }))
    }

    /// Собрать encoder под длину `bucket` (долго — делается один раз, можно заранее).
    pub fn warm(&self, bucket: usize) -> TractResult<()> {
        self.encoder(bucket).map(|_| ())
    }

    fn encoder(&self, bucket: usize) -> TractResult<Plan> {
        if let Some(p) = self.encoders.lock().unwrap().get(&bucket) {
            return Ok(p.clone());
        }
        let p = load(
            &self.enc_path,
            &[
                (i64::datum_type(), vec![1.into(), bucket.into()]),
                (i64::datum_type(), vec![1.into()]),
                (f32::datum_type(), vec![3.into()]),
            ],
        )?;
        self.encoders.lock().unwrap().insert(bucket, p.clone());
        Ok(p)
    }

    /// Фонемы (IPA) → номера для модели: ^ _ ф _ ф _ … $ (Piper вставляет «_» между всеми).
    pub fn phoneme_ids(&self, phonemes: &str) -> Vec<i64> {
        let mut v = vec![self.bos, self.pad];
        for c in phonemes.chars() {
            if let Some(&id) = self.ids.get(&c) {
                v.push(id);
                v.push(self.pad);
            }
        }
        v.push(self.eos);
        v
    }

    /// Синтез: номера фонем → звук 22 050 Гц (−1…1). `seed` — для повторяемого шума.
    pub fn synth(&self, ids: &[i64], voice: Voice, seed: u64) -> TractResult<Vec<f32>> {
        let mut all = Vec::new();
        self.synth_stream(ids, voice, seed, |chunk| all.extend_from_slice(chunk))?;
        Ok(all)
    }

    /// Синтез с выдачей звука по кускам (первый кусок — раньше, чем готова вся фраза).
    pub fn synth_stream(&self, ids: &[i64], voice: Voice, seed: u64, mut out: impl FnMut(&[f32])) -> TractResult<()> {
        tract_linalg::multithread::multithread_tract_scope(self.pool.clone(), || self.synth_inner(ids, voice, seed, &mut out))
    }

    fn synth_inner(&self, ids: &[i64], voice: Voice, seed: u64, out: &mut dyn FnMut(&[f32])) -> TractResult<()> {
        let n = ids.len();
        let bucket = *BUCKETS.iter().find(|&&b| b >= n).ok_or_else(|| anyhow::anyhow!("фраза слишком длинная: {n} фонем"))?;
        let enc = self.encoder(bucket)?;
        let mut padded = ids.to_vec();
        padded.resize(bucket, self.pad);
        let res = enc.run(tvec!(
            tract_ndarray::Array2::from_shape_vec((1, bucket), padded)?.into_tensor().into(),
            tract_ndarray::arr1(&[n as i64]).into_tensor().into(),
            tract_ndarray::arr1(&[voice.noise_scale, voice.length_scale, voice.noise_w]).into_tensor().into()
        ))?;
        let w = res[0].to_plain_array_view::<f32>()?; // [1,1,bucket]
        let m_p = res[1].to_plain_array_view::<f32>()?; // [1,192,bucket]
        let logs_p = res[2].to_plain_array_view::<f32>()?;
        // Длительности в кадрах (как в VITS: ceil), только для настоящих фонем.
        // Паузы на знаках препинания (сам знак и пустышка после него) — короче: модель тянет их дольше,
        // чем звучит живая речь; темп самих слов не меняется.
        let dur: Vec<usize> = (0..n)
            .map(|i| {
                let d = w[[0, 0, i]];
                let pause = self.pause_ids.contains(&ids[i]) || (i > 0 && ids[i] == self.pad && self.pause_ids.contains(&ids[i - 1]));
                (if pause { d * PAUSE_SCALE } else { d }).ceil().max(0.0) as usize
            })
            .collect();
        let dur = self.cap_consonants(ids, dur);
        let dur = self.cap_final_stretch(ids, dur);
        let dur = self.fix_stress(ids, dur);
        if std::env::var("PIPER_DUR_DEBUG").is_ok() {
            let inv: HashMap<i64, char> = self.ids.iter().map(|(c, i)| (*i, *c)).collect();
            let s: Vec<String> = (0..n).map(|i| format!("{}{}", if ids[i] == self.pad { '_' } else { inv.get(&ids[i]).copied().unwrap_or('?') }, dur[i])).collect();
            eprintln!("DUR {}", s.join(" "));
        }
        let frames: usize = dur.iter().sum::<usize>().max(1);
        let mut rng = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
        // z хранится по кадрам: z[f][c].
        let mut z = vec![0f32; frames * CHANNELS];
        let mut f = 0;
        for (i, &d) in dur.iter().enumerate() {
            for _ in 0..d {
                for c in 0..CHANNELS {
                    z[f * CHANNELS + c] = m_p[[0, c, i]] + rng.normal() * logs_p[[0, c, i]].exp() * voice.noise_scale;
                }
                f += 1;
            }
        }
        let window = |from: usize, len: usize| -> TractResult<TVec<TValue>> {
            let mut zz = vec![0f32; CHANNELS * len];
            for k in 0..len {
                for c in 0..CHANNELS {
                    zz[c * len + k] = z[(from + k) * CHANNELS + c];
                }
            }
            Ok(tvec!(
                tract_ndarray::Array3::from_shape_vec((1, CHANNELS, len), zz)?.into_tensor().into(),
                tract_ndarray::Array3::<f32>::ones((1, 1, len)).into_tensor().into()
            ))
        };
        if frames <= DEC_WINDOW && std::env::var("PIPER_EXACT").is_ok() {
            let audio = self.dec.run(window(0, frames)?)?;
            let a = audio[0].to_plain_array_view::<f32>()?;
            out(&a.iter().copied().take(frames * HOP).collect::<Vec<_>>());
            return Ok(());
        }
        if frames <= DEC_WINDOW {
            // Короткая фраза: окно фиксированной длины, хвост — нули с маской 0 (быстрее переменной длины
            // почти вдвое; отличие от точного прогона — только в последней 0,1 с, где у фразы тишина).
            let (len, plan) = if frames <= DEC_SHORT { (DEC_SHORT, &self.dec_short) } else { (DEC_WINDOW, &self.dec_win) };
            let mut zz = vec![0f32; CHANNELS * len];
            for k in 0..frames {
                for c in 0..CHANNELS {
                    zz[c * len + k] = z[k * CHANNELS + c];
                }
            }
            let mask: Vec<f32> = (0..len).map(|k| if k < frames { 1.0 } else { 0.0 }).collect();
            let audio = self.run_win(
                plan,
                tract_ndarray::Array3::from_shape_vec((1, CHANNELS, len), zz)?.into_tensor(),
                tract_ndarray::Array3::from_shape_vec((1, 1, len), mask)?.into_tensor(),
            )?;
            out(&audio[..frames * HOP]);
            return Ok(());
        }
        // Окна внутри фразы (без выхода за края): у каждого куска есть контекст, края — настоящие.
        let step = DEC_WINDOW - 2 * DEC_CTX;
        let mut s = 0;
        while s < frames {
            let ws = s.saturating_sub(DEC_CTX).min(frames - DEC_WINDOW);
            let keep = step.min(frames - s);
            let mut w = window(ws, DEC_WINDOW)?;
            let mask = w.pop().expect("mask").into_tensor();
            let zt = w.pop().expect("z").into_tensor();
            let a = self.run_win(&self.dec_win, zt, mask)?;
            let off = (s - ws) * HOP;
            out(&a[off..off + keep * HOP]);
            s += keep;
        }
        Ok(())
    }
}

/// Дольше этого согласный звучит не речью, а гудением (кадров по 11,6 мс).
const STOP_MAX_FRAMES: usize = 4;
const CONSONANT_MAX_FRAMES: usize = 6;

/// Срезать выбросы длительностей согласных. Предсказатель длительностей Piper иногда растягивает
/// согласный в 3–5 раз («секунду»: «д» 8–11 кадров при обычных 2); декодер заполняет такую длину
/// звонким гудением — слышно «мычание» в конце фразы. Взрывные не дольше [STOP_MAX_FRAMES] кадров,
/// остальные не дольше [CONSONANT_MAX_FRAMES]; гласные, паузы и пробелы не трогаем.
fn cap_consonant_frames(ids: &[i64], dur: &mut [usize], keep: &std::collections::HashSet<i64>, stops: &std::collections::HashSet<i64>) {
    for (i, d) in dur.iter_mut().enumerate() {
        let id = ids[i];
        if keep.contains(&id) {
            continue;
        }
        *d = (*d).min(if stops.contains(&id) { STOP_MAX_FRAMES } else { CONSONANT_MAX_FRAMES });
    }
}

/// Пустышка дольше этого — не тишина, а протянутый звук (кадров по 11,6 мс).
const PAD_MAX_FRAMES: usize = 5;
/// Пустышка перед паузой и перед концом фразы — короче.
const PRE_PAUSE_PAD_MAX_FRAMES: usize = 3;
/// Безударная гласная в конце слова перед паузой дольше этого — лишний слог в конце фразы.
const FINAL_UNSTRESSED_MAX_FRAMES: usize = 3;
/// Пустышка прямо перед таким гласным.
const FINAL_PAD_MAX_FRAMES: usize = 2;

/// Предсказатель длительностей кладёт «растяжение конца фразы» не в ударный слог, а в пустышку перед
/// последним безударным гласным и в сам этот гласный («секУнду»: ударное «у» 2–5 кадров, а последнее «у»
/// 8–10 и пустышка перед ним ещё 7–10). Слышно «секунду-по», «секунду-ой». Пустышки ограничены, а последний
/// безударный гласный перед паузой не длиннее [FINAL_UNSTRESSED_MAX_FRAMES].
fn cap_phrase_final_stretch(
    ids: &[i64],
    dur: &mut [usize],
    pad: i64,
    stops: &std::collections::HashSet<i64>,
    vowels: &std::collections::HashSet<i64>,
    stress: Option<i64>,
) {
    let n = ids.len();
    for i in 0..n {
        if ids[i] == pad {
            let before_pause = i + 1 < n && stops.contains(&ids[i + 1]);
            dur[i] = dur[i].min(if before_pause { PRE_PAUSE_PAD_MAX_FRAMES } else { PAD_MAX_FRAMES });
        }
    }
    let prev = |from: usize| (0..from).rev().find(|&k| ids[k] != pad);
    for p in 0..n {
        if !stops.contains(&ids[p]) {
            continue;
        }
        let Some(q) = prev(p) else { continue };
        if !vowels.contains(&ids[q]) {
            continue;
        }
        let stressed = stress.is_some() && prev(q).map(|k| Some(ids[k]) == stress).unwrap_or(false);
        if !stressed {
            dur[q] = dur[q].min(FINAL_UNSTRESSED_MAX_FRAMES);
            if q > 0 && ids[q - 1] == pad {
                dur[q - 1] = dur[q - 1].min(FINAL_PAD_MAX_FRAMES);
            }
        }
    }
}

impl Piper {
    fn cap_final_stretch(&self, ids: &[i64], mut dur: Vec<usize>) -> Vec<usize> {
        let mut stops = self.pause_ids.clone();
        stops.insert(self.eos);
        cap_phrase_final_stretch(ids, &mut dur, self.pad, &stops, &self.vowels, self.stress);
        dur
    }

    fn cap_consonants(&self, ids: &[i64], mut dur: Vec<usize>) -> Vec<usize> {
        // Не согласные: гласные, ударение, пробел, паузы-знаки, служебные.
        let mut keep: std::collections::HashSet<i64> = self.vowels.clone();
        keep.extend(self.pause_ids.iter().copied());
        keep.extend([self.pad, self.bos, self.eos]);
        keep.extend(self.stress.into_iter().chain(self.space));
        keep.extend(['ˌ', '"'].iter().filter_map(|c| self.ids.get(c).copied()));
        let stops: std::collections::HashSet<i64> = "pbtdkɡ".chars().filter_map(|c| self.ids.get(&c).copied()).collect();
        cap_consonant_frames(ids, &mut dur, &keep, &stops);
        dur
    }

    /// Ударный гласный — самый долгий в слове. Модель учили на записях, где частые слова звучали
    /// с чужим ударением («градУсов»), и она тянет не тот слог даже при верной разметке «грˈадусов».
    /// Длительность — главный признак ударения в русском: если дольше всех в слове оказался другой
    /// гласный, ударный и он меняются длительностями. Длина слова и темп не меняются. Последний гласный
    /// перед паузой не трогаем — он длиннее и в живой речи.
    fn fix_stress(&self, ids: &[i64], mut dur: Vec<usize>) -> Vec<usize> {
        let Some(mark) = self.stress else { return dur };
        let mut start = 0;
        for i in 0..=ids.len() {
            let end = i == ids.len() || self.space == Some(ids[i]) || self.pause_ids.contains(&ids[i]) || ids[i] == self.eos;
            if !end {
                continue;
            }
            let word = start..i;
            start = i + 1;
            let before_pause = i == ids.len() || ids[i] != self.space.unwrap_or(-1);
            let mut vowels: Vec<usize> = word.clone().filter(|&k| self.vowels.contains(&ids[k])).collect();
            let Some(m) = word.clone().find(|&k| ids[k] == mark) else { continue };
            let Some(&sv) = vowels.iter().find(|&&k| k > m) else { continue };
            if before_pause && vowels.last() != Some(&sv) {
                vowels.pop();
            }
            let Some(&long) = vowels.iter().filter(|&&k| k != sv).max_by_key(|&&k| dur[k]) else { continue };
            if dur[long] > dur[sv] {
                dur.swap(long, sv);
            }
        }
        dur
    }

    fn run_win(&self, plan: &Plan, z: Tensor, mask: Tensor) -> TractResult<Vec<f32>> {
        let (z, mask) = if self.half {
            (z.cast_to::<f16>()?.into_owned(), mask.cast_to::<f16>()?.into_owned())
        } else {
            (z, mask)
        };
        let out = plan.run(tvec!(z.into(), mask.into()))?;
        let a = out[0].clone().into_tensor().cast_to::<f32>()?.into_owned();
        Ok(a.to_plain_array_view::<f32>()?.iter().copied().collect())
    }
}

/// Простой генератор нормального шума (xorshift + Бокс — Мюллер), без лишних зависимостей.
struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 + 0.5) / (1u64 << 24) as f32
    }

    fn normal(&mut self) -> f32 {
        let (u, v) = (self.next_f32(), self.next_f32());
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f32::consts::PI * v).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn phrase_final_stretch_is_capped() {
        // 0 — пустышка, 1 — гласная, 2 — «.», 3 — конец фразы, 4 — «ˈ», 5 — согласная.
        let stops: HashSet<i64> = [2, 3].into();
        let vowels: HashSet<i64> = [1].into();
        // «секУнду»: ударное «у» короткое, пустышка и последнее безударное «у» растянуты.
        let ids = [5, 0, 4, 0, 1, 0, 5, 0, 5, 0, 1, 0, 2, 0, 3];
        let mut dur = vec![2, 4, 3, 5, 3, 3, 3, 5, 4, 10, 9, 14, 3, 2, 8];
        cap_phrase_final_stretch(&ids, &mut dur, 0, &stops, &vowels, Some(4));
        // Растяжение срезано; ударное «у» (idx 4) и пауза не тронуты.
        assert_eq!(dur, vec![2, 4, 3, 5, 3, 3, 3, 5, 4, FINAL_PAD_MAX_FRAMES, FINAL_UNSTRESSED_MAX_FRAMES, PRE_PAUSE_PAD_MAX_FRAMES, 3, 2, 8]);
        // Ударный гласный в конце слова («Да.») не укорачивается.
        let ids = [5, 0, 4, 0, 1, 0, 2, 0, 3];
        let mut dur = vec![2, 1, 2, 2, 9, 12, 3, 2, 8];
        cap_phrase_final_stretch(&ids, &mut dur, 0, &stops, &vowels, Some(4));
        assert_eq!(dur[4], 9);
        assert_eq!(dur[5], PRE_PAUSE_PAD_MAX_FRAMES);
    }

    #[test]
    fn long_consonants_are_capped_but_vowels_and_pauses_are_not() {
        // 1 — гласная, 2 — взрывной «д», 3 — фрикативный «с», 4 — пауза-запятая, 5 — пробел.
        let ids = [3, 1, 2, 1, 4, 5, 3];
        let mut dur = vec![9, 10, 11, 8, 14, 12, 7];
        let keep: HashSet<i64> = [1, 4, 5].into();
        let stops: HashSet<i64> = [2].into();
        cap_consonant_frames(&ids, &mut dur, &keep, &stops);
        assert_eq!(dur, vec![CONSONANT_MAX_FRAMES, 10, STOP_MAX_FRAMES, 8, 14, 12, CONSONANT_MAX_FRAMES]);
        // Обычные длительности не меняются.
        let mut dur = vec![2, 3, 2, 3, 1, 1, 3];
        cap_consonant_frames(&ids, &mut dur, &keep, &stops);
        assert_eq!(dur, vec![2, 3, 2, 3, 1, 1, 3]);
    }
}
