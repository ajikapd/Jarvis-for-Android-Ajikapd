//! Речь или тишина (Silero VAD v5, ветка 16 кГц, на tract) и конец фразы после «Джарвис».
//!
//! [`Vad`] — вероятность речи на каждые 32 мс (512 сэмплов + 64 сэмпла контекста, как в оригинале).
//! [`Endpointer`] — решает по этим вероятностям, когда человек начал и закончил команду.

use std::path::Path;
use std::sync::Arc;

use tract_onnx::prelude::*;

pub const SAMPLE_RATE: usize = 16_000;
/// Шаг VAD: 32 мс.
pub const FRAME: usize = 512;
const CONTEXT: usize = 64;
pub const FRAME_MS: u32 = (FRAME * 1000 / SAMPLE_RATE) as u32;

/// Загруженная модель Silero; одна на процесс, состояние — в каждом [`Vad`].
pub struct VadModel {
    plan: Arc<TypedRunnableModel>,
}

impl VadModel {
    /// `path` — `silero_vad_16k.onnx` (ветка 16 кГц без оператора If, см. training/tools/silero_16k.py).
    pub fn load(path: &Path) -> TractResult<Arc<Self>> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)?
            .with_input_fact(0, f32::fact([1, CONTEXT + FRAME]).into())?
            .with_input_fact(1, f32::fact([2, 1, 128]).into())?
            .into_optimized()?
            .into_runnable()?;
        Ok(Arc::new(Self { plan }))
    }
}

/// Потоковый VAD.
pub struct Vad {
    model: Arc<VadModel>,
    state: Tensor,
    context: [f32; CONTEXT],
    pending: Vec<f32>,
    next_frame_sample: u64,
}

impl Vad {
    pub fn new(model: Arc<VadModel>) -> Self {
        Self {
            model,
            state: Tensor::zero::<f32>(&[2, 1, 128]).expect("state"),
            context: [0.0; CONTEXT],
            pending: Vec::with_capacity(FRAME),
            next_frame_sample: 0,
        }
    }

    pub fn reset(&mut self) {
        self.state = Tensor::zero::<f32>(&[2, 1, 128]).expect("state");
        self.context = [0.0; CONTEXT];
        self.pending.clear();
        self.next_frame_sample = 0;
    }

    pub fn set_sample_origin(&mut self, sample: u64) {
        self.next_frame_sample = sample;
    }

    /// Принять звук (int16) и вызвать `on_prob` для каждого готового шага 32 мс.
    pub fn push(&mut self, pcm: &[i16], mut on_prob: impl FnMut(f32)) -> TractResult<()> {
        self.push_with_frames(pcm, |p, _| on_prob(p))
    }

    /// Вариант `push`, сообщающий абсолютный индекс каждого VAD-кадра.
    pub fn push_with_frames(&mut self, pcm: &[i16], mut on_prob: impl FnMut(f32, u64)) -> TractResult<()> {
        for &s in pcm {
            self.pending.push(s as f32 / 32768.0);
            if self.pending.len() == FRAME {
                let p = self.frame()?;
                on_prob(p, self.next_frame_sample);
                self.next_frame_sample += FRAME as u64;
            }
        }
        Ok(())
    }

    fn frame(&mut self) -> TractResult<f32> {
        let mut input = Vec::with_capacity(CONTEXT + FRAME);
        input.extend_from_slice(&self.context);
        input.extend_from_slice(&self.pending);
        self.context.copy_from_slice(&self.pending[FRAME - CONTEXT..]);
        self.pending.clear();
        let x = tract_ndarray::Array2::from_shape_vec((1, CONTEXT + FRAME), input)?.into_tensor();
        let out = self.model.plan.run(tvec!(x.into(), self.state.clone().into()))?;
        let prob = out[0].to_plain_array_view::<f32>()?.iter().next().copied().unwrap_or(0.0);
        self.state = out[1].clone().into_tensor();
        Ok(prob)
    }
}

/// Настройки конца фразы.
#[derive(Debug, Clone, Copy)]
pub struct EndpointConfig {
    /// Вероятность, с которой шаг считается речью (начало).
    pub speech_on: f32,
    /// Ниже этого — тишина (гистерезис, чтобы не дёргалось на границе).
    pub speech_off: f32,
    /// Сколько речи нужно, чтобы считать, что команда началась.
    pub min_speech_ms: u32,
    /// Тишина после речи, после которой фраза закончена.
    pub end_silence_ms: u32,
    /// Если речи пока меньше этого — скорее всего, сказано начало фразы («переведи…»), ждём дольше.
    pub short_speech_ms: u32,
    /// Окно тишины для такой короткой речи.
    pub short_end_silence_ms: u32,
    /// Если речь так и не началась — «Джарвис» без команды.
    pub no_speech_timeout_ms: u32,
    /// Самая длинная команда.
    pub max_utterance_ms: u32,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            speech_on: 0.5,
            speech_off: 0.35,
            min_speech_ms: 96,
            end_silence_ms: 500,
            short_speech_ms: 550,
            short_end_silence_ms: 1500,
            no_speech_timeout_ms: 4000,
            max_utterance_ms: 12_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    /// Ещё слушаем.
    Listening,
    /// Команда началась (номер шага начала речи от старта).
    SpeechStarted { at_frame: u32 },
    /// Команда закончилась: последний шаг речи — `last_speech_frame`.
    Done { last_speech_frame: u32 },
    /// Речи так и не было.
    NoSpeech,
    /// Говорят слишком долго — обрываем.
    TooLong,
}

/// Конец фразы по вероятностям VAD. Один экземпляр на одну команду.
pub struct Endpointer {
    cfg: EndpointConfig,
    frame: u32,
    timeout_frames: u32,
    in_speech: bool,
    speech_run: u32,
    silence_run: u32,
    started: Option<u32>,
    last_speech: u32,
    /// Сколько шагов речи было с начала команды.
    speech_total: u32,
    finished: bool,
}

impl Endpointer {
    pub fn new(cfg: EndpointConfig) -> Self {
        Self { cfg, frame: 0, timeout_frames: 0, in_speech: false, speech_run: 0, silence_run: 0, started: None, last_speech: 0, speech_total: 0, finished: false }
    }

    fn ms(frames: u32) -> u32 {
        frames * FRAME_MS
    }


    /// Следующий шаг VAD. Возвращает событие; после `Done/NoSpeech/TooLong` дальше всегда `Listening`.
    pub fn step(&mut self, prob: f32) -> Endpoint {
        self.step_with_timeout(prob, true)
    }

    /// Обрабатывает кадр pre-roll, сохраняя ход VAD, но не расходуя timeout.
    pub fn step_preroll(&mut self, prob: f32) -> Endpoint {
        self.step_with_timeout(prob, false)
    }

    /// Обрабатывает кадр, не расходуя время ожидания речи, если он относится к pre-roll.
    pub fn step_with_timeout(&mut self, prob: f32, count_timeout: bool) -> Endpoint {
        if self.finished {
            return Endpoint::Listening;
        }
        let f = self.frame;
        self.frame += 1;
        if !count_timeout {
            return Endpoint::Listening;
        }
        self.timeout_frames += 1;
        let speech = if self.in_speech { prob >= self.cfg.speech_off } else { prob >= self.cfg.speech_on };
        if speech {
            self.speech_total += 1;
            self.speech_run += 1;
            self.silence_run = 0;
            self.last_speech = f;
        } else {
            self.silence_run += 1;
            self.speech_run = 0;
        }
        self.in_speech = speech;

        if self.started.is_none() {
            if self.speech_run >= 3 {
                let at = f + 1 - self.speech_run;
                if count_timeout {
                    self.started = Some(at);
                    return Endpoint::SpeechStarted { at_frame: at };
                }
            }
            if count_timeout && Self::ms(self.timeout_frames) >= self.cfg.no_speech_timeout_ms {
                self.finished = true;
                return Endpoint::NoSpeech;
            }
            return Endpoint::Listening;
        }
        if !count_timeout {
            return Endpoint::Listening;
        }
        let window = if Self::ms(self.speech_total) < self.cfg.short_speech_ms {
            self.cfg.short_end_silence_ms
        } else {
            self.cfg.end_silence_ms
        };
        if Self::ms(self.silence_run) >= window {
            self.finished = true;
            return Endpoint::Done { last_speech_frame: self.last_speech };
        }
        if Self::ms(self.frame - self.started.unwrap_or(0)) >= self.cfg.max_utterance_ms {
            self.finished = true;
            return Endpoint::TooLong;
        }
        Endpoint::Listening
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(probs: &[f32], cfg: EndpointConfig) -> Vec<(usize, Endpoint)> {
        let mut e = Endpointer::new(cfg);
        probs
            .iter()
            .enumerate()
            .map(|(i, &p)| (i, e.step(p)))
            .filter(|(_, r)| *r != Endpoint::Listening)
            .collect()
    }

    #[test]
    fn speech_then_silence_ends_after_silence_window() {
        let cfg = EndpointConfig::default();
        let mut p = vec![0.0; 5];
        p.extend(vec![0.9; 30]); // ~1 с речи
        p.extend(vec![0.0; 40]);
        let ev = run(&p, cfg);
        assert_eq!(ev[0].1, Endpoint::SpeechStarted { at_frame: 5 });
        // Конец: последний шаг речи 34, тишина 500 мс = 16 шагов (32 мс) → на шаге 34+16.
        assert_eq!(ev[1], (50, Endpoint::Done { last_speech_frame: 34 }));
    }

    #[test]
    fn short_pauses_inside_command_do_not_end_it() {
        let cfg = EndpointConfig::default();
        let mut p = vec![0.9; 20];
        p.extend(vec![0.1; 10]); // пауза 320 мс
        p.extend(vec![0.9; 20]);
        p.extend(vec![0.0; 30]);
        let ev = run(&p, cfg);
        assert!(matches!(ev[1].1, Endpoint::Done { last_speech_frame: 49 }));
    }

    #[test]
    fn hysteresis_keeps_speech_between_thresholds() {
        let cfg = EndpointConfig::default();
        let mut p = vec![0.9; 10];
        p.extend(vec![0.4; 40]); // между 0.35 и 0.5 — всё ещё речь
        p.extend(vec![0.0; 30]);
        let ev = run(&p, cfg);
        assert!(matches!(ev[1].1, Endpoint::Done { last_speech_frame: 49 }));
    }

    #[test]
    fn short_speech_waits_longer() {
        let cfg = EndpointConfig::default();
        let mut p = vec![0.9; 14]; // 448 мс — как «переведи»
        p.extend(vec![0.0; 25]); // пауза 800 мс — команда ещё не кончилась
        p.extend(vec![0.9; 40]);
        p.extend(vec![0.0; 30]);
        let ev = run(&p, cfg);
        assert!(matches!(ev[1].1, Endpoint::Done { last_speech_frame: 78 }), "{ev:?}");
    }

    #[test]
    fn preroll_does_not_consume_no_speech_timeout() {
        let mut cfg = EndpointConfig::default();
        cfg.no_speech_timeout_ms = 64;
        let mut ep = Endpointer::new(cfg);
        for _ in 0..8 {
            assert_eq!(ep.step_with_timeout(0.0, false), Endpoint::Listening);
        }
        assert_eq!(ep.step_with_timeout(0.0, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.0, true), Endpoint::NoSpeech);
    }

    #[test]
    fn preroll_preserves_speech_frame_indices() {
        let mut ep = Endpointer::new(EndpointConfig::default());
        for _ in 0..10 {
            assert_eq!(ep.step_preroll(0.0), Endpoint::Listening);
        }
        assert_eq!(ep.step_preroll(0.9), Endpoint::Listening);
        assert_eq!(ep.step_preroll(0.9), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::SpeechStarted { at_frame: 12 });
        assert_eq!(ep.step_with_timeout(0.0, true), Endpoint::Listening);
    }

    #[test]
    fn speech_in_preroll_does_not_start_command_or_timeout() {
        let mut cfg = EndpointConfig::default();
        cfg.no_speech_timeout_ms = 64;
        let mut ep = Endpointer::new(cfg);
        for _ in 0..200 {
            assert_eq!(ep.step_preroll(0.9), Endpoint::Listening);
        }
        assert_eq!(ep.step_with_timeout(0.0, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.0, true), Endpoint::NoSpeech);
    }

    #[test]
    fn prewake_speech_cannot_complete_min_speech_run() {
        let mut ep = Endpointer::new(EndpointConfig::default());
        for _ in 0..2 {
            assert_eq!(ep.step_preroll(0.9), Endpoint::Listening);
        }
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::Listening);
        assert_eq!(ep.step_with_timeout(0.9, true), Endpoint::SpeechStarted { at_frame: 2 });
    }

    #[test]
    fn no_speech_times_out() {
        let ev = run(&vec![0.1; 200], EndpointConfig::default());
        assert_eq!(ev, vec![(124, Endpoint::NoSpeech)]); // 4000 мс / 32 = 125 шагов
    }
}
