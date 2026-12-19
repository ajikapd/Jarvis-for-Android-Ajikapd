//! Своё слово-активатор: запись по образцам владельца (машина состояний над VAD) и текстовая проверка кандидата.
//!
//! Первую ступень (шаблон по эмбеддингам) даёт `jarvis_wake::CustomWord`. Здесь — то, что вокруг неё:
//! разбор потока на отдельные произнесения слова при записи и сверка распознавания с заданной фразой.

use std::sync::Arc;

use jarvis_vad::{Endpoint, EndpointConfig, Endpointer, Vad, VadModel};

use crate::hearing::SAMPLE_RATE;

/// Звук до начала речи и после её конца, который берём в запись слова (с).
const LEAD_S: f32 = 0.30;
const TAIL_S: f32 = 0.40;
/// Слово короче/длиннее — не слово (мс речи).
pub const MIN_WORD_MS: u32 = 200;
pub const MAX_WORD_MS: u32 = 2500;
/// Сколько ждать набора записей слова (с).
pub const ENROLL_WORD_TIMEOUT_S: u64 = 120;

/// Слово записи отсекается по тишине после него: короче «обычной» фразы, чтобы паузы не растягивались.
pub fn enroll_endpoint() -> EndpointConfig {
    EndpointConfig {
        speech_on: 0.5,
        speech_off: 0.35,
        min_speech_ms: 96,
        end_silence_ms: 450,
        short_speech_ms: 0,
        short_end_silence_ms: 450,
        no_speech_timeout_ms: 600_000,
        max_utterance_ms: 5000,
    }
}

/// Одно произнесение слова, найденное в потоке: границы в номерах сэмплов потока.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utter {
    /// Звук записи [from, to) с запасом тишины до и после.
    pub from: u64,
    pub to: u64,
    /// Конец речи (последний шаг VAD речи + шаг).
    pub speech_end: u64,
    pub speech_ms: u32,
}

/// Режет поток на произнесения по VAD. Каждый вызов `push` получает звук с `at`-го сэмпла потока.
pub struct Splitter {
    vad: Vad,
    ep: Endpointer,
    cfg: EndpointConfig,
    /// Номер сэмпла потока, с которого начат текущий разбор (кадры VAD отсчитываются от него).
    base: u64,
    frames: u64,
    speech_from: Option<u64>,
}

impl Splitter {
    pub fn new(model: Arc<VadModel>, at: u64) -> Self {
        let cfg = enroll_endpoint();
        Self { vad: Vad::new(model), ep: Endpointer::new(cfg), cfg, base: at, frames: 0, speech_from: None }
    }

    fn restart(&mut self, at: u64) {
        // VAD уже принял весь блок. Сохраняем его неполный кадр и состояние.
        self.ep = Endpointer::new(self.cfg);
        self.base = at;
        self.frames = 0;
        self.speech_from = None;
    }

    /// `pcm` — новый звук, `end` — номер сэмпла потока после него. Возвращает законченные произнесения.
    pub fn push(&mut self, pcm: &[i16], end: u64) -> Result<Vec<Utter>, String> {
        let mut probs = Vec::new();
        self.vad.push(pcm, |p| probs.push(p)).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for p in probs {
            let frame_start = self.base + self.frames * 512;
            self.frames += 1;
            match self.ep.step(p) {
                Endpoint::SpeechStarted { at_frame } => self.speech_from = Some(self.base + at_frame as u64 * 512),
                Endpoint::Done { last_speech_frame } => {
                    let speech_end = self.base + (last_speech_frame as u64 + 1) * 512;
                    let speech_from = self.speech_from.unwrap_or(frame_start);
                    let lead = (LEAD_S * SAMPLE_RATE as f32) as u64;
                    let tail = (TAIL_S * SAMPLE_RATE as f32) as u64;
                    out.push(Utter {
                        from: speech_from.saturating_sub(lead),
                        to: (speech_end + tail).min(end),
                        speech_end,
                        speech_ms: ((speech_end.saturating_sub(speech_from)) * 1000 / SAMPLE_RATE) as u32,
                    });
                    self.restart(self.base + self.frames * 512);
                }
                Endpoint::TooLong | Endpoint::NoSpeech => self.restart(self.base + self.frames * 512),
                Endpoint::Listening => {}
            }
        }
        Ok(out)
    }
}

/// Привести слово к виду, в котором разные написания одного звучания совпадают: нижний регистр, ё→е,
/// только буквы, «дж» → «ж» (распознавание пишет «джарвис», «жарвис», «дарвис» вперемешку).
pub fn normalize(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        match c {
            'ё' => out.push('е'),
            'ъ' | 'ь' | '-' | '\'' => {}
            c if c.is_alphabetic() => out.push(c),
            _ => {}
        }
    }
    out.replace("дж", "ж").replace("тс", "ц").replace("дз", "з")
}

/// Пользовательская фраза должна совпасть с последовательностью целых слов.
pub(crate) fn matches_custom_phrase(text: &str, phrase: &str) -> bool {
    fn tokens(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphabetic())
            .filter(|word| !word.is_empty())
            .map(|word| word.to_lowercase().replace('ё', "е"))
            .collect()
    }
    let phrase = tokens(phrase);
    !phrase.is_empty() && tokens(text).windows(phrase.len()).any(|words| words == phrase)
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, &ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, &cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur.push(sub.min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Допустимое число правок: слово из 3–4 букв — 0–1, из 5–7 — 1, длиннее — 2.
fn allowed(len: usize) -> usize {
    match len {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Есть ли в распознанном тексте слово, похожее на одно из `targets` (написанное слово и то, что
/// распознавание услышало на записях). Склейка соседних слов тоже проверяется («дар вис»).
pub fn text_has_word(text: &str, targets: &[String]) -> bool {
    let words: Vec<String> = text.split_whitespace().map(normalize).filter(|w| !w.is_empty()).collect();
    let targets: Vec<Vec<char>> = targets.iter().map(|t| normalize(t).chars().collect()).filter(|t: &Vec<char>| !t.is_empty()).collect();
    let mut cands: Vec<Vec<char>> = words.iter().map(|w| w.chars().collect()).collect();
    for pair in words.windows(2) {
        cands.push(format!("{}{}", pair[0], pair[1]).chars().collect());
    }
    cands.iter().any(|c| targets.iter().any(|t| distance(c, t) <= allowed(t.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn custom_phrase_matches_whole_tokens() {
        assert!(matches_custom_phrase("Алёна, включи свет", "алена"));
        assert!(matches_custom_phrase("Привет, Красная луна!", "красная луна"));
        assert!(!matches_custom_phrase("включи пятницу", "пятница"));
        assert!(!matches_custom_phrase("красная яркая луна", "красная луна"));
        assert!(!matches_custom_phrase("", "луна"));
    }

    #[test]
    fn asr_variants_of_jarvis_match() {
        let targets = t(&["Джарвис"]);
        for text in ["джарвис", "жарвис включи свет", "ну привет джарвиз", "дарвис", "а ну ка жарвис", "джар вис"] {
            assert!(text_has_word(text, &targets), "{text}");
        }
    }

    #[test]
    fn other_words_do_not_match() {
        let targets = t(&["Джарвис"]);
        for text in ["который час", "привет мир", "марвин", "дарвин", "джаз", "вариант", ""] {
            assert!(!text_has_word(text, &targets), "{text}");
        }
    }

    #[test]
    fn heard_variants_extend_targets() {
        // Распознавание на записях слышит «пятницу» — этого достаточно, даже если слово написано иначе.
        assert!(text_has_word("включи пятницу", &t(&["Пятница", "пятницу"])));
        assert!(text_has_word("пятница включи свет", &t(&["Пятница"])));
        assert!(!text_has_word("суббота", &t(&["Пятница"])));
    }

    #[test]
    fn short_names_need_exact_match() {
        assert!(text_has_word("аля привет", &t(&["Аля"])));
        assert!(!text_has_word("аля привет", &t(&["Оля"])));
    }
}
