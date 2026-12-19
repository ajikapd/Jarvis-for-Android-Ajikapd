//! Микрофон. На Android — AAudio с обратным вызовом в потоке реального времени: там только
//! копирование в очередь без блокировок (rtrb), вся обработка — в потоке ядра.
//! На компьютере микрофона нет: звук подаётся из файла через ту же очередь (для тестов).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

pub use rtrb::Consumer;

pub const SAMPLE_RATE: i32 = 16_000;
/// Очередь на 4 с звука: ядро может ненадолго задуматься (загрузка модели), звук не потеряется.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const QUEUE: usize = SAMPLE_RATE as usize * 4;

/// Откуда брать звук.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicMode {
    /// Обычный микрофон (как во Free и как записан голосовой набор).
    Plain,
    /// С подавлением эха — когда Джарвис говорит и его надо уметь перебить.
    EchoCancel,
}

/// IDs supplied by the Android audio-device inventory, not Bluetooth addresses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MicRoute {
    pub device: i32,
    pub phone: i32,
    pub bluetooth: bool,
}

/// Счётчики для журнала и диагностики.
#[derive(Default)]
pub struct CaptureStats {
    pub samples: AtomicU64,
    /// Сэмплы, выброшенные из-за переполнения очереди (ядро не успевало).
    pub dropped: AtomicU64,
    /// Поток звука оборвался (отключили гарнитуру, система забрала микрофон…).
    pub broken: AtomicBool,
}

/// Открытый микрофон. Звук идёт, пока объект жив.
pub struct Capture {
    pub stats: Arc<CaptureStats>,
    #[cfg(target_os = "android")]
    stream: Option<ndk::audio::AudioStream>,
}

impl Capture {
    /// Открыть микрофон 16 кГц моно int16. Возвращает микрофон и конец очереди со звуком.
    ///
    /// Телефоны разных фирм по-разному принимают просьбу «16 кГц, низкая задержка»: часть
    /// отказывает или даёт 48 кГц (быстрый путь MMAP без пересчёта частоты). Поэтому пробуем
    /// по очереди: низкая задержка → обычный режим → пресет «распознавание речи».
    #[cfg(target_os = "android")]
    pub fn open(mode: MicMode) -> Result<(Self, Consumer<i16>), String> {
        Self::open_device(mode, 0)
    }

    #[cfg(target_os = "android")]
    pub fn open_device(mode: MicMode, device: i32) -> Result<(Self, Consumer<i16>), String> {
        use ndk::audio::*;
        let preset = match mode {
            MicMode::Plain => AudioInputPreset::Generic,
            MicMode::EchoCancel => AudioInputPreset::VoiceCommunication,
        };
        let attempts = [
            (preset, AudioPerformanceMode::LowLatency),
            (preset, AudioPerformanceMode::None),
            (AudioInputPreset::VoiceRecognition, AudioPerformanceMode::None),
        ];
        let mut last = String::new();
        for (i, (p, perf)) in attempts.into_iter().enumerate() {
            match Self::try_open(mode, p, perf, device) {
                Ok(ok) => {
                    if i > 0 {
                        log::info!("микрофон открыт с запасной попытки {}: {p:?}/{perf:?}", i + 1);
                    }
                    return Ok(ok);
                }
                Err(e) => {
                    log::warn!("микрофон: попытка {} ({p:?}/{perf:?}) не удалась: {e}", i + 1);
                    last = e;
                }
            }
        }
        Err(last)
    }

    #[cfg(target_os = "android")]
    fn try_open(
        mode: MicMode,
        preset: ndk::audio::AudioInputPreset,
        perf: ndk::audio::AudioPerformanceMode,
        device: i32,
    ) -> Result<(Self, Consumer<i16>), String> {
        use ndk::audio::*;
        let (mut tx, rx) = rtrb::RingBuffer::<i16>::new(QUEUE);
        let stats = Arc::new(CaptureStats::default());
        let s_data = Arc::clone(&stats);
        let s_err = Arc::clone(&stats);
        let stream = AudioStreamBuilder::new()
            .map_err(|e| format!("AAudio builder: {e}"))?
            .direction(AudioDirection::Input)
            .device_id(device)
            .sample_rate(SAMPLE_RATE)
            .channel_count(1)
            .format(AudioFormat::PCM_I16)
            .input_preset(preset)
            .performance_mode(perf)
            .sharing_mode(AudioSharingMode::Shared)
            // Allocate a public Android session ID so the platform observer can exclude only
            // this AAudio stream from the anonymized recording inventory.
            .session_id(None)
            .data_callback(Box::new(move |_s, data, frames| {
                // Поток реального времени: без выделений памяти, без блокировок, без журнала.
                let pcm = unsafe { std::slice::from_raw_parts(data as *const i16, frames as usize) };
                let n = pcm.len().min(tx.slots());
                if let Ok(chunk) = tx.write_chunk_uninit(n) {
                    chunk.fill_from_iter(pcm[..n].iter().copied());
                }
                s_data.samples.fetch_add(pcm.len() as u64, Ordering::Relaxed);
                if n < pcm.len() {
                    s_data.dropped.fetch_add((pcm.len() - n) as u64, Ordering::Relaxed);
                }
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(move |_s, e| {
                s_err.broken.store(true, Ordering::Release);
                log::warn!("AAudio: поток оборвался: {e:?}");
            }))
            .open_stream()
            .map_err(|e| format!("AAudio open: {e}"))?;
        if stream.sample_rate() != SAMPLE_RATE {
            return Err(format!("AAudio дал {} Гц вместо {SAMPLE_RATE}", stream.sample_rate()));
        }
        if stream.format() != AudioFormat::PCM_I16 || stream.channel_count() != 1 {
            return Err(format!("AAudio дал {:?} × {} кан.", stream.format(), stream.channel_count()));
        }
        stream.request_start().map_err(|e| format!("AAudio start: {e}"))?;
        let actual = stream.device_id();
        // Часть прошивок отдаёт поток с другим id (или переписывает id входа) — это всё ещё рабочий
        // микрофон; закрывать его нельзя, иначе слух глохнет на таких телефонах.
        if device != 0 && actual != 0 && actual != device {
            log::warn!("AAudio: запрошен микрофон {device}, система дала {actual}");
        }
        log::info!(
            "микрофон: {mode:?}, буфер {} кадров, режим {:?}",
            stream.buffer_size_in_frames(),
            stream.performance_mode()
        );
        Ok((Self { stats, stream: Some(stream) }, rx))
    }

    #[cfg(not(target_os = "android"))]
    pub fn open(_mode: MicMode) -> Result<(Self, Consumer<i16>), String> {
        Err("микрофон доступен только на Android; для тестов — Capture::from_samples".into())
    }

    #[cfg(not(target_os = "android"))]
    pub fn open_device(mode: MicMode, _device: i32) -> Result<(Self, Consumer<i16>), String> {
        Self::open(mode)
    }

    pub fn device_id(&self) -> i32 {
        #[cfg(target_os = "android")]
        if let Some(s) = &self.stream { return s.device_id(); }
        0
    }

    #[cfg(target_os = "android")]
    pub fn session_id(&self) -> i32 {
        if let Some(s) = &self.stream {
            if let ndk::audio::SessionId::Allocated(id) = s.session_id() { return id.get(); }
        }
        0
    }

    /// Звук из памяти (тесты на компьютере): очередь заполняется сразу целиком.
    pub fn from_samples(pcm: &[i16]) -> (Self, Consumer<i16>) {
        let (mut tx, rx) = rtrb::RingBuffer::<i16>::new(pcm.len().max(1));
        if let Ok(chunk) = tx.write_chunk_uninit(pcm.len()) {
            chunk.fill_from_iter(pcm.iter().copied());
        }
        let stats = Arc::new(CaptureStats::default());
        stats.samples.store(pcm.len() as u64, Ordering::Relaxed);
        (
            Self {
                stats,
                #[cfg(target_os = "android")]
                stream: None,
            },
            rx,
        )
    }

    pub fn is_broken(&self) -> bool {
        self.stats.broken.load(Ordering::Acquire)
    }
}

#[cfg(target_os = "android")]
impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(s) = &self.stream {
            let _ = s.request_stop();
        }
        // Dropping AudioStream calls AAudioStream_close, not just requestPause. The caller
        // publishes capture_released only after this synchronous close has returned.
        drop(self.stream.take());
    }
}

/// Забрать из очереди всё, что накопилось, в `buf` (без выделений, если ёмкости хватает).
pub fn drain(rx: &mut Consumer<i16>, buf: &mut Vec<i16>) -> usize {
    buf.clear();
    let n = rx.slots();
    if n == 0 {
        return 0;
    }
    if let Ok(chunk) = rx.read_chunk(n) {
        let (a, b) = chunk.as_slices();
        buf.extend_from_slice(a);
        buf.extend_from_slice(b);
        chunk.commit_all();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_samples_round_trips_through_queue() {
        let pcm: Vec<i16> = (0..1000).map(|i| i as i16).collect();
        let (_cap, mut rx) = Capture::from_samples(&pcm);
        let mut buf = Vec::new();
        assert_eq!(drain(&mut rx, &mut buf), 1000);
        assert_eq!(buf, pcm);
        assert_eq!(drain(&mut rx, &mut buf), 0);
    }
}
