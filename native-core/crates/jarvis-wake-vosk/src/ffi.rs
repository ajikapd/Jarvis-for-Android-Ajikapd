//! Runtime FFI to libvosk via `libloading` (optional at link time).

use std::os::raw::{c_char, c_float, c_int};
use std::path::Path;
use std::sync::OnceLock;

use libloading::Library;

#[repr(C)]
pub struct VoskModel {
    _private: [u8; 0],
}

#[repr(C)]
pub struct VoskRecognizer {
    _private: [u8; 0],
}

/// VoskEndpointerMode::VOSK_EP_ANSWER_SHORT
pub const EP_ANSWER_SHORT: c_int = 1;

pub struct VoskApi {
    _lib: Library,
    pub set_log_level: unsafe extern "C" fn(c_int),
    pub model_new: unsafe extern "C" fn(*const c_char) -> *mut VoskModel,
    pub model_free: unsafe extern "C" fn(*mut VoskModel),
    pub model_find_word: unsafe extern "C" fn(*mut VoskModel, *const c_char) -> c_int,
    pub recognizer_new: unsafe extern "C" fn(*mut VoskModel, c_float) -> *mut VoskRecognizer,
    pub recognizer_new_grm:
        unsafe extern "C" fn(*mut VoskModel, c_float, *const c_char) -> *mut VoskRecognizer,
    pub recognizer_free: unsafe extern "C" fn(*mut VoskRecognizer),
    pub accept_waveform: unsafe extern "C" fn(*mut VoskRecognizer, *const c_char, c_int) -> c_int,
    pub result: unsafe extern "C" fn(*mut VoskRecognizer) -> *const c_char,
    pub partial_result: unsafe extern "C" fn(*mut VoskRecognizer) -> *const c_char,
    pub reset: unsafe extern "C" fn(*mut VoskRecognizer),
    pub set_words: unsafe extern "C" fn(*mut VoskRecognizer, c_int),
    pub set_partial_words: unsafe extern "C" fn(*mut VoskRecognizer, c_int),
    pub set_endpointer_mode: Option<unsafe extern "C" fn(*mut VoskRecognizer, c_int)>,
    pub set_endpointer_delays: Option<unsafe extern "C" fn(*mut VoskRecognizer, c_float, c_float, c_float)>,
}

unsafe impl Send for VoskApi {}
unsafe impl Sync for VoskApi {}

static API: OnceLock<Result<VoskApi, String>> = OnceLock::new();

fn load_library() -> Result<Library, String> {
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("VOSK_LIB_DIR") {
        candidates.push(Path::new(&dir).join("libvosk.so"));
    }
    if let Ok(home) = std::env::var("HOME") {
        for py in ["3.14", "3.12", "3.11", "3.10"] {
            candidates.push(
                Path::new(&home).join(format!(".local/lib/python{py}/site-packages/vosk/libvosk.so")),
            );
        }
    }
    candidates.push(
        Path::new("/mnt/D/ANDROID_JARVIS(free+pro)/.build-tmp/vosk-native/linux-x86_64/libvosk.so").into(),
    );
    candidates.push(Path::new("libvosk.so").into());

    let mut errors = Vec::new();
    for path in &candidates {
        if path.as_os_str() != "libvosk.so" && !path.is_file() {
            continue;
        }
        match unsafe { Library::new(path) } {
            Ok(lib) => {
                log::info!("libvosk: {}", path.display());
                return Ok(lib);
            }
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    match unsafe { Library::new("libvosk.so") } {
        Ok(lib) => Ok(lib),
        Err(e) => Err(format!(
            "не удалось загрузить libvosk.so ({e}); пробовал: {}",
            errors.join("; ")
        )),
    }
}

fn build_api() -> Result<VoskApi, String> {
    unsafe {
        let lib = load_library()?;
        let set_endpointer_mode = lib
            .get::<unsafe extern "C" fn(*mut VoskRecognizer, c_int)>(b"vosk_recognizer_set_endpointer_mode\0")
            .ok()
            .map(|s| *s);
        let set_endpointer_delays = lib
            .get::<unsafe extern "C" fn(*mut VoskRecognizer, c_float, c_float, c_float)>(
                b"vosk_recognizer_set_endpointer_delays\0",
            )
            .ok()
            .map(|s| *s);
        Ok(VoskApi {
            set_log_level: *lib
                .get(b"vosk_set_log_level\0")
                .map_err(|e| format!("vosk_set_log_level: {e}"))?,
            model_new: *lib
                .get(b"vosk_model_new\0")
                .map_err(|e| format!("vosk_model_new: {e}"))?,
            model_free: *lib
                .get(b"vosk_model_free\0")
                .map_err(|e| format!("vosk_model_free: {e}"))?,
            model_find_word: *lib
                .get(b"vosk_model_find_word\0")
                .map_err(|e| format!("vosk_model_find_word: {e}"))?,
            recognizer_new: *lib
                .get(b"vosk_recognizer_new\0")
                .map_err(|e| format!("vosk_recognizer_new: {e}"))?,
            recognizer_new_grm: *lib
                .get(b"vosk_recognizer_new_grm\0")
                .map_err(|e| format!("vosk_recognizer_new_grm: {e}"))?,
            recognizer_free: *lib
                .get(b"vosk_recognizer_free\0")
                .map_err(|e| format!("vosk_recognizer_free: {e}"))?,
            accept_waveform: *lib
                .get(b"vosk_recognizer_accept_waveform\0")
                .map_err(|e| format!("vosk_recognizer_accept_waveform: {e}"))?,
            result: *lib
                .get(b"vosk_recognizer_result\0")
                .map_err(|e| format!("vosk_recognizer_result: {e}"))?,
            partial_result: *lib
                .get(b"vosk_recognizer_partial_result\0")
                .map_err(|e| format!("vosk_recognizer_partial_result: {e}"))?,
            reset: *lib
                .get(b"vosk_recognizer_reset\0")
                .map_err(|e| format!("vosk_recognizer_reset: {e}"))?,
            set_words: *lib
                .get(b"vosk_recognizer_set_words\0")
                .map_err(|e| format!("vosk_recognizer_set_words: {e}"))?,
            set_partial_words: *lib
                .get(b"vosk_recognizer_set_partial_words\0")
                .map_err(|e| format!("vosk_recognizer_set_partial_words: {e}"))?,
            set_endpointer_mode,
            set_endpointer_delays,
            _lib: lib,
        })
    }
}

pub fn api() -> Result<&'static VoskApi, String> {
    match API.get_or_init(build_api) {
        Ok(a) => Ok(a),
        Err(e) => Err(e.clone()),
    }
}
