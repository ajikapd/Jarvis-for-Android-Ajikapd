//! Потоковое распознавание русской речи: zipformer2-transducer (k2-fsa / sherpa-onnx, модель
//! «small-ru-vosk», та же, что во Free) — на tract, без ONNX Runtime.
//!
//! Конвейер: звук → fbank 80 (как в sherpa-onnx) → куски по 64 кадра (+13 кадров правого
//! контекста) → encoder с кэшами внимания/свёрток → жадный поиск transducer (decoder + joiner).
//! Состояния encoder передаются из куска в кусок — распознавание идёт по мере поступления речи.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use jarvis_voiceid::Fbank;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::Factoid;

pub const SAMPLE_RATE: usize = 16_000;
pub const BACKEND: &str = "local_zipformer2_small_ru_tract";
const BINS: usize = 80;
/// Кадров fbank на кусок (шаг) и всего на входе encoder (с правым контекстом).
const CHUNK: usize = 64;
const WINDOW: usize = 77;
const BLANK: i64 = 0;
const CONTEXT: usize = 2;
const LEAD_SILENCE: usize = SAMPLE_RATE * 3 / 10;

type Plan = Arc<TypedRunnableModel>;

fn load_fixed(path: &Path) -> TractResult<Plan> {
    let mut m = tract_onnx::onnx().model_for_path(path)?;
    for i in 0..m.input_outlets()?.len() {
        let f = m.input_fact(i)?.clone();
        let dims: Vec<usize> = f
            .shape
            .dims()
            .map(|d| d.concretize().and_then(|d| d.to_i64().ok()).map(|v| v as usize).unwrap_or(1))
            .collect();
        let dt = f.datum_type.concretize().unwrap_or(f32::datum_type());
        m.set_input_fact(i, InferenceFact::dt_shape(dt, dims))?;
    }
    for i in 0..m.output_outlets()?.len() {
        m.set_output_fact(i, InferenceFact::default())?;
    }
    m.into_optimized()?.into_runnable()
}

/// Модели распознавания (одни на процесс).
pub struct AsrModels {
    encoder: Plan,
    decoder: Plan,
    joiner: Plan,
    tokens: Vec<String>,
    /// Начальные (нулевые) состояния encoder в порядке входов 1…74.
    init_states: Vec<Tensor>,
    /// Для каждого входа-состояния — номер выхода с его новым значением.
    state_out: Vec<usize>,
    fbank: Fbank,
    pub load_ms: u128,
}

impl AsrModels {
    /// `dir`: encoder.onnx, decoder.onnx, joiner.onnx, tokens.txt (N = 1, формы свёрнуты —
    /// см. training/tools/asr_fix_batch.py и onnxsim).
    pub fn load(dir: &Path) -> TractResult<Arc<Self>> {
        let t = std::time::Instant::now();
        let encoder = load_fixed(&dir.join("encoder.onnx"))?;
        let decoder = load_fixed(&dir.join("decoder.onnx"))?;
        let joiner = load_fixed(&dir.join("joiner.onnx"))?;
        let tokens = std::fs::read_to_string(dir.join("tokens.txt"))?
            .lines()
            .map(|l| l.rsplit_once(' ').map(|(t, _)| t.to_owned()).unwrap_or_default())
            .collect();
        let model = encoder.model();
        let mut init_states = Vec::new();
        let mut state_out = Vec::new();
        let out_names: HashMap<String, usize> = model
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| (model.outlet_label(*o).map(|s| s.to_owned()).unwrap_or_else(|| model.node(o.node).name.clone()), i))
            .collect();
        for (i, inp) in model.inputs.iter().enumerate().skip(1) {
            let fact = model.outlet_fact(*inp)?;
            let shape: Vec<usize> = fact.shape.as_concrete().map(|s| s.to_vec()).unwrap_or_default();
            init_states.push(Tensor::zero_dt(fact.datum_type, &shape)?);
            let name = &model.node(inp.node).name;
            let o = out_names
                .get(&format!("new_{name}"))
                .copied()
                .ok_or_else(|| anyhow::anyhow!("нет выхода для состояния {name} (вход {i})"))?;
            state_out.push(o);
        }
        Ok(Arc::new(Self {
            encoder,
            decoder,
            joiner,
            tokens,
            init_states,
            state_out,
            fbank: Fbank::new(),
            load_ms: t.elapsed().as_millis(),
        }))
    }

    pub fn token(&self, id: i64) -> &str {
        self.tokens.get(id as usize).map(|s| s.as_str()).unwrap_or("")
    }
}

/// Одна сессия распознавания (одна фраза). Звук подаётся порциями, текст растёт по мере речи.
pub struct AsrStream {
    m: Arc<AsrModels>,
    states: Vec<Tensor>,
    /// Весь звук фразы (fbank пересчитывается по накопленному: кадры без обрезки краёв зависят от соседей).
    pcm: Vec<f32>,
    /// Сколько кадров уже отдано encoder.
    done_frames: usize,
    hyp: Vec<i64>,
    dec_out: Tensor,
    pub chunks: usize,
}

impl AsrStream {
    pub fn new(m: Arc<AsrModels>) -> TractResult<Self> {
        let dec_out = Self::run_decoder(&m, &[BLANK; CONTEXT])?;
        Ok(Self {
            states: m.init_states.clone(),
            m,
            // 0,3 с тишины в начале: без неё модель путает первое слово («открой её туб»).
            pcm: vec![0.0; LEAD_SILENCE],
            done_frames: 0,
            hyp: Vec::new(),
            dec_out,
            chunks: 0,
        })
    }

    fn run_decoder(m: &AsrModels, ctx: &[i64]) -> TractResult<Tensor> {
        let y = tract_ndarray::Array2::from_shape_vec((1, CONTEXT), ctx.to_vec())?.into_tensor();
        Ok(m.decoder.run(tvec!(y.into()))?.remove(0).into_tensor())
    }

    /// Добавить звук (int16) и распознать все готовые куски.
    pub fn accept(&mut self, pcm: &[i16]) -> TractResult<()> {
        self.pcm.extend(pcm.iter().map(|&s| s as f32 / 32768.0));
        self.decode_ready(false)
    }

    /// Звук кончился: дополнить тишиной и распознать хвост.
    pub fn finish(&mut self) -> TractResult<()> {
        // Правый контекст encoder + запас: 0,6 с тишины (как делает sherpa в конце потока).
        self.pcm.extend(std::iter::repeat_n(0.0, SAMPLE_RATE * 6 / 10));
        self.decode_ready(true)
    }

    fn decode_ready(&mut self, last: bool) -> TractResult<()> {
        let feats = self.m.fbank.compute(&self.pcm);
        // Последний кадр fbank без обрезки краёв ещё может измениться — не берём его, пока звук идёт.
        let usable = if last { feats.len() } else { feats.len().saturating_sub(2) };
        while self.done_frames + WINDOW <= usable {
            let win = &feats[self.done_frames..self.done_frames + WINDOW];
            self.run_chunk(win)?;
            self.done_frames += CHUNK;
        }
        Ok(())
    }

    fn run_chunk(&mut self, win: &[[f32; BINS]]) -> TractResult<()> {
        let flat: Vec<f32> = win.iter().flat_map(|r| r.iter().copied()).collect();
        let x = tract_ndarray::Array3::from_shape_vec((1, WINDOW, BINS), flat)?.into_tensor();
        let mut inputs: TVec<TValue> = tvec!(x.into());
        inputs.extend(self.states.drain(..).map(|t| t.into()));
        let mut out = self.m.encoder.run(inputs)?;
        self.states = self.m.state_out.iter().map(|&o| out[o].clone().into_tensor()).collect();
        let enc = out.swap_remove(0).into_tensor(); // [1, 16, 512]
        let enc = enc.to_plain_array_view::<f32>()?;
        let frames = enc.shape()[1];
        for t in 0..frames {
            let e: Vec<f32> = enc.slice(tract_ndarray::s![0, t, ..]).iter().copied().collect();
            let e = tract_ndarray::Array2::from_shape_vec((1, e.len()), e)?.into_tensor();
            let logits = self.m.joiner.run(tvec!(e.into(), self.dec_out.clone().into()))?;
            let l = logits[0].to_plain_array_view::<f32>()?;
            let (best, _) = l.iter().enumerate().fold((0usize, f32::MIN), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
            if best as i64 != BLANK {
                self.hyp.push(best as i64);
                let n = self.hyp.len();
                let ctx: Vec<i64> = (0..CONTEXT).map(|k| if n + k >= CONTEXT { self.hyp[n + k - CONTEXT] } else { BLANK }).collect();
                self.dec_out = Self::run_decoder(&self.m, &ctx)?;
            }
        }
        self.chunks += 1;
        Ok(())
    }

    /// Текущий текст (нижний регистр, как выдаёт модель).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for &id in &self.hyp {
            s.push_str(&self.m.token(id).replace('▁', " "));
        }
        s.trim().to_owned()
    }
}
