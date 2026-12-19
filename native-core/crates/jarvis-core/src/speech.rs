//! Голос Джарвиса в ядре: текст → фонемы целых фраз ([jarvis_tts::ru::sentence]) → Piper → звук кусками.
//! Модели: `<models>/tts` (piper_enc.onnx, piper_dec.onnx, tokens.txt) и `<models>/g2p/accentor.bin`.
//! Пока обучается свой голос — фирменный голос Free (jarvis), скорость как во Free.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use jarvis_tts::ru::sentence::Phonemizer;
use jarvis_tts::ru::stress::Accentor;
use jarvis_tts::{Piper, Voice, SAMPLE_RATE};

pub(crate) struct Speech {
    piper: Arc<Piper>,
    accentor: Accentor,
    voice: Voice,
    pauses: Pauses,
    /// Поколение: `stop()` увеличивает — идущая фраза дальше не отдаёт звук.
    gen: AtomicU64,
    busy: AtomicBool,
    /// Готовые записи предложений: `<данные>/voice_cache/<ключ>.pcm` (16 бит). Повтор — без синтеза.
    cache: Option<PathBuf>,
    /// Ключ голоса: другая модель или настройки — другие записи.
    voice_key: u64,
}

/// Запоминать предложения не длиннее (короткие ответы — частые и чувствительны к задержке).
const CACHE_MAX_SEC: usize = 5;
/// Сколько записей держать (≈ 100 КБ каждая).
const CACHE_MAX_FILES: usize = 400;
/// Частые ответы — озвучить заранее, в фоне после загрузки голоса.
const COMMON: &[&str] = &[
    "Слушаю, сэр.", "Да, сэр.", "Готово, сэр.", "Хорошо, сэр.", "Выполняю, сэр.", "Выключил, сэр.",
    "Доброе утро, сэр.", "Добрый день, сэр.", "Добрый вечер, сэр.", "Доброй ночи, сэр.",
    "Фонарик включён, сэр.", "Фонарик выключен, сэр.", "Громче, сэр.", "Прибавил, сэр.", "Тише, сэр.", "Убавил, сэр.",
    "Звук выключен, сэр.", "Ярче, сэр.", "Темнее, сэр.", "Таймер отменён, сэр.", "Записал, сэр.", "Заметка сохранена, сэр.",
    "Включаю, сэр.", "Музыка, сэр.", "Пауза, сэр.", "Следующий, сэр.", "Предыдущий, сэр.", "Звоню, сэр.", "Отправил, сэр.",
    "Открываю, сэр.", "Отложил, сэр.", "Время вышло, сэр.", "Пора вставать, сэр.", "Сэр, вам звонят.",
    "Сэр, звонок с незнакомого номера.", "Таймер не запущен, сэр.", "Будильников нет, сэр.", "Новых уведомлений нет, сэр.",
    "Никто не ждёт ответа, сэр.", "Не удалось открыть, сэр.", "Сейчас ничего не звенит, сэр.", "Телефон полностью заряжен, сэр.",
    "Эту команду я пока не умею выполнять, сэр.", "Такого режима нет, сэр.", "Это я уже помню, сэр.",
    "Простите, сэр, не расслышал.", "Сэр, ещё?",
];

/// FNV-1a: ключ стабилен между сборками (в отличие от DefaultHasher).
fn fnv(data: &[u8], mut h: u64) -> u64 {
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Сколько тишины оставить на стыке предложений (модель сама добавляет ~0,2–0,3 с — режем).
const KEEP_TAIL_MS: u32 = 90;
const KEEP_HEAD_MS: u32 = 20;
const JARVIS_VOICE: Voice = Voice { noise_scale: 0.5, length_scale: 1.0, noise_w: 0.6 };

struct Pauses {
    head_ms: u32,
    between_ms: u32,
    end_ms: Option<u32>,
}

impl Pauses {
    fn for_voice(april: bool) -> Self {
        if april {
            Self { head_ms: 12, between_ms: 50, end_ms: Some(65) }
        } else {
            Self { head_ms: KEEP_HEAD_MS, between_ms: KEEP_TAIL_MS, end_ms: None }
        }
    }

    fn tail_ms(&self, is_end: bool) -> Option<u32> {
        if is_end { self.end_ms } else { Some(self.between_ms) }
    }
}

/// Тише этого — тишина.
const SILENCE: i16 = 300;
/// Фонем в одном куске для Piper (кодировщик — до 512).
const MAX_IDS: usize = 480;

impl Speech {
    pub fn load(models: &Path, cache: Option<PathBuf>) -> anyhow::Result<Self> {
        Self::load_voice(models, "tts", cache)
    }

    pub fn load_voice(models: &Path, directory: &str, cache: Option<PathBuf>) -> anyhow::Result<Self> {
        let model_dir = models.join(directory);
        let t = std::time::Instant::now();
        let piper = Piper::load(&model_dir).map_err(|e| anyhow::anyhow!("{e}"))?;
        let accentor = Accentor::load(&models.join("g2p").join("accentor.bin"))?;
        // Прогрев частых длин — первая фраза без задержки на сборку кодировщика.
        // 256 — длинные ответы (погода с советом, облако): без прогрева первая такая фраза ждала 5 с.
        for b in [64, 128, 256] {
            let _ = piper.warm(b);
        }
        log::info!("голос загружен за {} мс", t.elapsed().as_millis());
        let alternate = matches!(directory, "tts-april" | "tts-sova");
        // Та же фонемизация и параметры Piper. Для дополнительных голосов немного растягиваем слоги.
        let voice = Voice { length_scale: if alternate { 1.08 } else { JARVIS_VOICE.length_scale }, ..JARVIS_VOICE };
        let pauses = Pauses::for_voice(alternate);
        // Ключ голоса: размеры моделей + настройки + версия обработки (меняется — записи заново).
        let mut k = if directory == "tts" { 0xcbf2_9ce4_8422_2325u64 } else { fnv(directory.as_bytes(), 0xcbf2_9ce4_8422_2325u64) };
        for f in ["piper_enc.onnx", "piper_dec.onnx", "tokens.txt"] {
            let n = std::fs::metadata(model_dir.join(f)).map(|m| m.len()).unwrap_or(0);
            k = fnv(&n.to_le_bytes(), k);
        }
        k = fnv(format!("{:?}|{}|v2", (voice.noise_scale, voice.noise_w, voice.length_scale), pauses.head_ms).as_bytes(), k);
        if let Some(d) = &cache {
            let _ = std::fs::create_dir_all(d);
        }
        Ok(Self { piper, accentor, voice, pauses, gen: AtomicU64::new(0), busy: AtomicBool::new(false), cache, voice_key: k })
    }

    /// Фонемы фразы по предложениям (для проверки ударений).
    pub fn phonemes(&self, text: &str) -> Vec<String> {
        Phonemizer { accentor: &self.accentor }.sentences(text)
    }

    /// Озвучить: звук 22 050 Гц, 16 бит, кусками в `out` (false — хватит). Блокирует до конца фразы.
    pub fn speak(&self, text: &str, out: &mut dyn FnMut(&[i16]) -> bool) -> bool {
        let my = self.gen.load(Ordering::SeqCst);
        self.busy.store(true, Ordering::SeqCst);
        let t = std::time::Instant::now();
        let mut first = true;
        let mut alive = true;
        let keep_head = (SAMPLE_RATE * self.pauses.head_ms / 1000) as usize;
        let sents = self.phonemes(text);
        let n_sent = sents.len();
        for (si, sent) in sents.into_iter().enumerate() {
            if !alive || self.gen.load(Ordering::SeqCst) != my {
                break;
            }
            log::info!("голос: {} символов", sent.chars().count());
            let parts = split_long(&sent, &self.piper);
            let n_parts = parts.len();
            for (pi, part) in parts.into_iter().enumerate() {
                let ids = self.piper.phoneme_ids(&part);
                // Звук отдаём сразу; придерживаем только тишину в конце куска — если дальше снова звук,
                // она уходит перед ним, а в конце предложения обрезается до короткой паузы.
                let mut tail: Vec<i16> = Vec::new();
                let mut head = self.pauses.end_ms.is_some() || si > 0 || pi > 0;
                let mut handle = |chunk: &[f32]| {
                    if !alive || self.gen.load(Ordering::SeqCst) != my {
                        alive = false;
                        return;
                    }
                    let mut pcm: Vec<i16> = chunk.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
                    if head {
                        let lead = pcm.iter().position(|v| v.abs() > SILENCE).unwrap_or(pcm.len());
                        if lead == pcm.len() {
                            return; // весь кусок — тишина в начале
                        }
                        pcm.drain(..lead.saturating_sub(keep_head));
                        head = false;
                    }
                    let end = pcm.iter().rposition(|v| v.abs() > SILENCE).map(|p| p + 1);
                    let Some(end) = end else {
                        tail.extend_from_slice(&pcm); // тишина целиком — пока придержим
                        return;
                    };
                    let rest = pcm.split_off(end);
                    let mut send = std::mem::take(&mut tail);
                    send.extend_from_slice(&pcm);
                    tail = rest;
                    if first {
                        first = false;
                        log::info!("голос: первый звук через {} мс", t.elapsed().as_millis());
                    }
                    alive = out(&send);
                };
                let file = self.cache_file(&part);
                let cached = file.as_ref().and_then(|f| std::fs::read(f).ok()).filter(|b| b.len() >= 2);
                if let Some(bytes) = cached {
                    let pcm: Vec<f32> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).collect();
                    handle(&pcm);
                    log::info!("голос: готовая запись ({} мс от начала)", t.elapsed().as_millis());
                } else {
                    let mut rec: Vec<i16> = Vec::new();
                    let r = self.piper.synth_stream(&ids, self.voice, 1, |chunk| {
                        if rec.len() <= CACHE_MAX_SEC * SAMPLE_RATE as usize {
                            rec.extend(chunk.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
                        }
                        handle(chunk);
                    });
                    log::info!("голос: кусок {} фонем готов к {} мс от начала", ids.len(), t.elapsed().as_millis());
                    match r {
                        Err(e) => log::warn!("голос: {e}"),
                        Ok(()) if alive && rec.len() <= CACHE_MAX_SEC * SAMPLE_RATE as usize => self.store(file, &rec),
                        Ok(()) => {}
                    }
                }
                let is_end = si + 1 == n_sent && pi + 1 == n_parts;
                if let Some(ms) = self.pauses.tail_ms(is_end) {
                    tail.truncate((SAMPLE_RATE * ms / 1000) as usize);
                }
                if alive && !tail.is_empty() {
                    alive = out(&tail);
                }
            }
        }
        self.busy.store(false, Ordering::SeqCst);
        alive && self.gen.load(Ordering::SeqCst) == my
    }

    fn cache_file(&self, part: &str) -> Option<PathBuf> {
        let d = self.cache.as_ref()?;
        Some(d.join(format!("{:016x}.pcm", fnv(part.as_bytes(), self.voice_key))))
    }

    fn store(&self, file: Option<PathBuf>, pcm: &[i16]) {
        let (Some(file), Some(dir)) = (file, self.cache.as_ref()) else { return };
        if std::fs::read_dir(dir).map(|r| r.count()).unwrap_or(0) >= CACHE_MAX_FILES {
            return;
        }
        let bytes: Vec<u8> = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }

    /// Заранее озвучить частые ответы (в фоне, уступая живой речи). Записи старого голоса — удалить.
    pub fn prerender(&self) {
        let Some(dir) = self.cache.as_ref() else { return };
        let stamp = dir.join("voice.key");
        let key = format!("{:016x}", self.voice_key);
        if std::fs::read_to_string(&stamp).ok().as_deref() != Some(key.as_str()) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let _ = std::fs::remove_file(e.path());
                }
            }
            let _ = std::fs::write(&stamp, &key);
        }
        let t = std::time::Instant::now();
        let mut made = 0;
        for text in COMMON {
            for sent in self.phonemes(text) {
                for part in split_long(&sent, &self.piper) {
                    let file = self.cache_file(&part);
                    if file.as_ref().map(|f| f.exists()).unwrap_or(true) {
                        continue;
                    }
                    while self.busy.load(Ordering::SeqCst) {
                        std::thread::sleep(std::time::Duration::from_millis(300));
                    }
                    if let Ok(a) = self.piper.synth(&self.piper.phoneme_ids(&part), self.voice, 1) {
                        let pcm: Vec<i16> = a.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
                        if pcm.len() <= CACHE_MAX_SEC * SAMPLE_RATE as usize {
                            self.store(file, &pcm);
                            made += 1;
                        }
                    }
                }
            }
        }
        log::info!("голос: заранее озвучено {made} фраз за {} мс", t.elapsed().as_millis());
    }

    /// Прервать текущую фразу.
    pub fn stop(&self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
    }
}

/// Длинное предложение — по запятым/точкам с запятой, чтобы влезло в кодировщик.
fn split_long(sent: &str, piper: &Piper) -> Vec<String> {
    if piper.phoneme_ids(sent).len() <= MAX_IDS {
        return vec![sent.to_owned()];
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    for piece in sent.split_inclusive([',', ';', ':']) {
        if !cur.is_empty() && piper.phoneme_ids(&(cur.clone() + piece)).len() > MAX_IDS {
            out.push(std::mem::take(&mut cur).trim().to_owned());
        }
        cur.push_str(piece);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    // Совсем без знаков — режем по словам.
    out.into_iter()
        .flat_map(|p| {
            if piper.phoneme_ids(&p).len() <= MAX_IDS {
                return vec![p];
            }
            let ws: Vec<&str> = p.split(' ').collect();
            ws.chunks(40).map(|c| c.join(" ")).collect()
        })
        .collect()
}
