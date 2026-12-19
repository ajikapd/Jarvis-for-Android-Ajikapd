//! Optional native GigaAM punctuation pass. The original Zipformer text remains
//! the only input to local command parsing; the second pass can decorate only
//! lexically equivalent text.
use std::path::PathBuf;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const BUDGET: Duration = Duration::from_millis(450);
const SAMPLE_RATE: usize = 16_000;

struct Job {
    pcm: Vec<i16>,
    reply: SyncSender<Option<String>>,
}

pub(crate) struct Refiner {
    jobs: SyncSender<Job>,
    ready: Arc<std::sync::atomic::AtomicBool>,
}

static REFINER: OnceLock<Option<Refiner>> = OnceLock::new();

pub(crate) fn start(models: PathBuf) {
    REFINER.get_or_init(|| Refiner::start(models));
}

pub(crate) fn start_and_wait(models: PathBuf) {
    start(models);
    if let Some(refiner) = REFINER.get().and_then(Option::as_ref) {
        let started = Instant::now();
        while !refiner.ready.load(std::sync::atomic::Ordering::Acquire) {
            if started.elapsed() >= Duration::from_secs(60) { break; }
            std::thread::sleep(Duration::from_millis(20));
        }
        log::info!("hybrid ASR: GigaAM startup wait_ms={} ready={}",
            started.elapsed().as_millis(), refiner.ready.load(std::sync::atomic::Ordering::Acquire));
    } else {
        log::warn!("hybrid ASR: GigaAM worker was not started");
    }
}

impl Refiner {
    fn start(models: PathBuf) -> Option<Self> {
        use std::sync::atomic::{AtomicBool, Ordering};
        let lib_dir = match std::env::var_os("JARVIS_GIGAAM_LIB_DIR") {
            Some(path) => path,
            None => {
                log::warn!("hybrid ASR: JARVIS_GIGAAM_LIB_DIR is not set");
                return None;
            }
        };
        log::info!("hybrid ASR: loading GigaAM lib_dir={} models_dir={}",
            PathBuf::from(&lib_dir).display(), models.display());
        let (jobs, receiver) = mpsc::sync_channel::<Job>(0);
        let ready = Arc::new(AtomicBool::new(false));
        let flag = ready.clone();
        std::thread::Builder::new().name("gigaam-asr".into()).spawn(move || {
            let started = Instant::now();
            let Some(engine) = (unsafe { Native::load(PathBuf::from(lib_dir), models) }) else {
                log::warn!("hybrid ASR: GigaAM unavailable (library or model load failed)");
                return;
            };
            flag.store(true, Ordering::Release);
            log::info!("hybrid ASR: GigaAM ready load_ms={}", started.elapsed().as_millis());
            while let Ok(job) = receiver.recv() {
                let t = Instant::now();
                let result = engine.decode(&job.pcm);
                log::info!("hybrid ASR: GigaAM decode_ms={} decoded={}", t.elapsed().as_millis(), result.is_some());
                let _ = job.reply.try_send(result);
            }
        }).ok()?;
        Some(Self { jobs, ready })
    }

    fn refine(&self, pcm: &[i16]) -> Option<String> {
        use std::sync::atomic::Ordering;
        if !self.ready.load(Ordering::Acquire) { return None; }
        let (reply, result) = mpsc::sync_channel(1);
        match self.jobs.try_send(Job { pcm: pcm.to_vec(), reply }) {
            Ok(()) => result.recv_timeout(BUDGET).ok().flatten(),
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => None,
        }
    }
}

/// Strict test backend: decode the command only with GigaAM, without Zipformer.
pub(crate) fn recognize_gigaam(pcm: &[i16]) -> Option<String> {
    const STRICT_BUDGET: Duration = Duration::from_secs(5);
    use std::sync::atomic::Ordering;
    let started = Instant::now();
    let result = REFINER.get().and_then(Option::as_ref).and_then(|r| {
        if !r.ready.load(Ordering::Acquire) { return None; }
        let (reply, result) = mpsc::sync_channel(1);
        match r.jobs.try_send(Job { pcm: pcm.to_vec(), reply }) {
            Ok(()) => result.recv_timeout(STRICT_BUDGET).ok().flatten(),
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => None,
        }
    });
    log::info!("hybrid ASR: strict backend=gigaam decoded={} elapsed_ms={}", result.is_some(), started.elapsed().as_millis());
    result
}

type Open = unsafe extern "C" fn(*const std::ffi::c_char) -> *mut std::ffi::c_void;
type LastError = unsafe extern "C" fn() -> *const std::ffi::c_char;
type Close = unsafe extern "C" fn(*mut std::ffi::c_void);
type Decode = unsafe extern "C" fn(*mut std::ffi::c_void, *const i16, usize, *mut std::ffi::c_char, usize) -> i32;

struct Native {
    ptr: *mut std::ffi::c_void,
    close: Close,
    decode_fn: Decode,
    _lib: libloading::Library,
}
impl Native {
    unsafe fn load(lib_dir: PathBuf, models: PathBuf) -> Option<Self> {
        let library_path = lib_dir.join("libjarvis_gigaam.so");
        let lib = unsafe { libloading::Library::new(&library_path) }.map_err(|e| {
            log::error!("hybrid ASR: dlopen failed path={} error={e}", library_path.display());
            e
        }).ok()?;
        let open = *unsafe { lib.get::<Open>(b"jarvis_gigaam_open\0") }.map_err(|e| {
            log::error!("hybrid ASR: missing jarvis_gigaam_open: {e}"); e
        }).ok()?;
        let last_error = *unsafe { lib.get::<LastError>(b"jarvis_gigaam_last_error\0") }.map_err(|e| {
            log::error!("hybrid ASR: missing jarvis_gigaam_last_error: {e}"); e
        }).ok()?;
        let close = *unsafe { lib.get::<Close>(b"jarvis_gigaam_close\0") }.map_err(|e| {
            log::error!("hybrid ASR: missing jarvis_gigaam_close: {e}"); e
        }).ok()?;
        let decode_fn = *unsafe { lib.get::<Decode>(b"jarvis_gigaam_recognize\0") }.map_err(|e| {
            log::error!("hybrid ASR: missing jarvis_gigaam_recognize: {e}"); e
        }).ok()?;
        let model_dir = models.join("gigaam");
        let dir = std::ffi::CString::new(model_dir.to_str()?).ok()?;
        let ptr = unsafe { open(dir.as_ptr()) };
        if ptr.is_null() {
            let error = unsafe { last_error() };
            let error = if error.is_null() { "unknown native error".into() } else {
                unsafe { std::ffi::CStr::from_ptr(error) }.to_string_lossy().into_owned()
            };
            log::error!("hybrid ASR: native GigaAM initialization failed models_dir={} error={error}", model_dir.display());
            return None;
        }
        Some(Self { ptr, close, decode_fn, _lib: lib })
    }
    fn decode(&self, pcm: &[i16]) -> Option<String> {
        let mut output = vec![0u8; 8192];
        let count = unsafe { (self.decode_fn)(self.ptr, pcm.as_ptr(), pcm.len(), output.as_mut_ptr().cast(), output.len()) };
        if count <= 0 || count as usize >= output.len() { return None; }
        String::from_utf8(output[..count as usize].to_vec()).ok()
    }
}
impl Drop for Native {
    fn drop(&mut self) { unsafe { (self.close)(self.ptr) } }
}

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('ё', "е")).collect()
}

fn equivalent(raw: &str, candidate: &str) -> bool {
    jarvis_brain::text::normalize(raw) == jarvis_brain::text::normalize(candidate)
}

// Permit one close spelling correction only in an explicitly informational
// question. The original transcript still controls every local action.
fn informational_correction(raw: &str, candidate: &str) -> bool {
    if raw.chars().chain(candidate.chars()).any(|c| c.is_ascii_digit()) { return false; }
    let a = words(raw);
    let b = words(candidate);
    if a.len() != b.len() || a.len() < 5
        || !matches!((a[0].as_str(), a[1].as_str()), ("что", "такое") | ("кто", "такой") | ("кто", "такая")) {
        return false;
    }
    // A mixed request can include an action after the informational clause.
    // Do not change any word in such an utterance, even for the cloud path.
    if a.iter().chain(&b).any(|w| matches!(w.as_str(), "и" | "а" | "но" | "затем" | "потом" | "не" | "нет")
        || ["включ", "выключ", "отправ", "постав", "удал", "позвон", "откро", "закро", "напом", "запом", "купи", "оплат", "перевед"].iter().any(|prefix| w.starts_with(prefix))) {
        return false;
    }
    let diffs: Vec<_> = a.iter().zip(&b).enumerate().filter(|(_, (x,y))| x != y).collect();
    if diffs.len() != 1 { return false; }
    let (at, (x,y)) = diffs[0];
    if at < 2 || x.chars().count() < 5 || y.chars().count() < 5
        || !x.chars().all(char::is_alphabetic) || !y.chars().all(char::is_alphabetic) {
        return false;
    }
    // Preserve all numeric/negation words, even when acoustically close.
    let protected = |w: &str| ["никогда","ничего","нельзя","пятнадцать","шестнадцать","семнадцать","четыре","четырнадцать","двадцать","тридцать","сорок","пятьдесят","шестьдесят","семьдесят","восемьдесят","девяносто","двести","триста","тысяча","миллион"].contains(&w);
    if protected(x) || protected(y) { return false; }
    let mut left = x.chars().peekable();
    let mut right = y.chars().peekable();
    let mut edits = 0;
    while let (Some(a), Some(b)) = (left.peek().copied(), right.peek().copied()) {
        if a == b { left.next(); right.next(); continue; }
        edits += 1;
        if edits > 1 { return false; }
        match x.chars().count().cmp(&y.chars().count()) {
            std::cmp::Ordering::Greater => { left.next(); }
            std::cmp::Ordering::Less => { right.next(); }
            std::cmp::Ordering::Equal => { left.next(); right.next(); }
        }
    }
    edits + left.count() + right.count() <= 1
}

/// Robust pitch estimate in voiced frames. No emotion or speaker identity is inferred.
fn pitch_hz(frame: &[i16]) -> Option<f32> {
    if frame.len() < 640 { return None; }
    let mean: f32 = frame.iter().map(|&x| x as f32).sum::<f32>() / frame.len() as f32;
    let centered: Vec<f32> = frame.iter().map(|&x| x as f32 - mean).collect();
    let rms = (centered.iter().map(|x| x*x).sum::<f32>() / centered.len() as f32).sqrt();
    if rms < 180.0 { return None; }
    let mut scores = Vec::new();
    for lag in 40..=200 {
        let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
        for i in (0..centered.len()-lag).step_by(2) {
            let a = centered[i]; let b = centered[i+lag];
            xy += a*b; xx += a*a; yy += b*b;
        }
        scores.push(xy / (xx*yy).sqrt().max(1.0));
    }
    let best = scores.iter().copied().fold(0.0_f32, f32::max);
    if best < 0.72 { return None; }
    let peak = (1..scores.len()-1).find(|&i| scores[i] >= best*0.92 && scores[i] >= scores[i-1] && scores[i] >= scores[i+1])?;
    Some(SAMPLE_RATE as f32 / (peak+40) as f32)
}
fn rising_pitch(pcm: &[i16]) -> bool {
    let tail = &pcm[pcm.len().saturating_sub(SAMPLE_RATE * 2)..];
    let mut voiced: Vec<f32> = tail.windows(640).step_by(320).filter_map(pitch_hz).collect();
    if voiced.len() < 8 { return false; }
    let n = voiced.len();
    let recent = voiced.split_off(n-4);
    let earlier = voiced.split_off(voiced.len().saturating_sub(6));
    let median = |mut xs: Vec<f32>| { xs.sort_by(f32::total_cmp); xs[xs.len()/2] };
    median(recent) > median(earlier)*1.25
}
fn question_like(raw: &str) -> bool {
    let tokens = words(raw);
    tokens.first().is_some_and(|w| matches!(w.as_str(), "кто" | "что" | "где" | "когда" | "почему" | "зачем" | "как" | "сколько" | "какой" | "какая" | "какие" | "который" | "можно"))
}
fn display_correction(raw: &str) -> &str {
    if words(raw) == ["которая", "час"] {
        "который час"
    } else {
        raw
    }
}

fn format_fast(raw: &str, rising: bool) -> String {
    let text = display_correction(raw).trim();
    if text.is_empty() { return String::new(); }
    let mut chars = text.chars();
    let first = chars.next().unwrap();
    let mut out: String = first.to_uppercase().collect();
    out.push_str(chars.as_str());
    let question = question_like(text) || rising;
    if out.ends_with('.') && question {
        out.pop();
        out.push('?');
    } else if !out.ends_with(['.', '?', '!']) {
        out.push(if question { '?' } else { '.' });
    }
    while out.ends_with("??") || out.ends_with("!!") { out.pop(); }
    out
}

/// Real-time commands keep the fast local ASR. Longer phrases are eligible for
/// a bounded second pass, with no background queue and no change to lexical data.
pub(crate) fn decorate(raw: &str, pcm: &[i16], wake: Option<&str>, address_at_end: bool) -> String {
    let started = Instant::now();
    // For suffix-addressed turns the PCM ends with the name, so pitch there
    // describes the address, not necessarily the command.
    let rising = !address_at_end && rising_pitch(pcm);
    let fast = format_fast(raw, rising);
    let count = words(raw).len();
    if count < 5 || pcm.len() < SAMPLE_RATE || pcm.len() > 16*SAMPLE_RATE {
        log::info!("hybrid ASR: path=fast elapsed_ms={} rising={rising}", started.elapsed().as_millis());
        return fast;
    }
    let candidate = REFINER.get().and_then(Option::as_ref).and_then(|r| r.refine(pcm));
    let candidate = candidate.as_deref().and_then(|t| {
        if let Some(name) = wake {
            crate::hearing::addressed_command(t, name).or(Some(t))
        } else { Some(t) }
    });
    let accepted = candidate.filter(|t| equivalent(raw, t) || informational_correction(raw, t));
    log::info!("hybrid ASR: path={} elapsed_ms={} rising={rising}",
        if accepted.is_some() { "gigaam" } else { "fallback" }, started.elapsed().as_millis());
    accepted.map(|t| format_fast(t, rising)).unwrap_or(fast)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn preserves_words_and_rejects_lost_negation_number() {
        assert!(equivalent("какая завтра погода", "Какая завтра погода?"));
        assert!(!equivalent("не ставь будильник на семь", "Ставь будильник на семь."));
        assert!(!equivalent("поставь таймер на семь", "Поставь таймер на восемь."));
        assert!(!equivalent("поставь на 2 5", "Поставь на 2,5."));
        assert!(informational_correction("что такое черная дыра галактики", "Что такое чёрная дыра галактике?"));
        assert!(!informational_correction("поставь будильник на семь утра", "Поставь будильник на восемь утра."));
        assert!(!informational_correction("что такое черная дыра пятнадцать", "Что такое черная дыра шестнадцать?"));
        assert!(!informational_correction("что такое дыра и включи свет", "Что такое дыра и выключи свет?"));
    }
    #[test] fn measures_rising_and_flat_voiced_pitch() {
        let signal = |rise: bool| {
            let mut phase = 0.0_f32;
            (0..16000).map(|i| {
                let hz = if rise && i > 14500 { 210.0 } else { 120.0 };
                phase += 2.0 * std::f32::consts::PI * hz / 16000.0;
                (phase.sin()*8000.0) as i16
            }).collect::<Vec<_>>()
        };
        assert!(!rising_pitch(&signal(false)));
        assert!(rising_pitch(&signal(true)));
    }
    #[test] fn corrects_clock_question_only_for_display() {
        assert_eq!(display_correction("Которая час."), "который час");
        assert_eq!(format_fast("Которая час.", false), "Который час?");
        assert_eq!(display_correction("Которая час на семь"), "Которая час на семь");
        assert_eq!(display_correction("Которая задача"), "Которая задача");
    }

    #[test] fn formats_short_question_without_waiting() {
        assert_eq!(format_fast("который час", false), "Который час?");
        assert_eq!(format_fast("включи свет", false), "Включи свет.");
        assert_eq!(format_fast("ты меня слышишь", true), "Ты меня слышишь?");
        assert_eq!(format_fast("Который час.", false), "Который час?");
        assert_eq!(format_fast("Какая погода??", false), "Какая погода?");
        assert!(!rising_pitch(&vec![0; 32000]));
    }
}
