//! Replay the same five enrollment recordings and a fresh command through Free's real models.
//! Run with JARVIS_WAKE_FIXTURES pointing to the existing device fixture directory.
use std::{path::Path, sync::{Arc, Mutex}};
use jarvis_core::{Core, CoreOptions, Listener, AssistantState};
use jarvis_core::hearing::{self, Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels};

struct Events(Mutex<Vec<String>>);
impl Listener for Events {
    fn on_state(&self, _: AssistantState) {}
    fn on_event(&self, event: String) { self.0.lock().unwrap().push(event); }
}

fn read(path: &Path) -> Vec<i16> {
    let mut wav = hound::WavReader::open(path).expect("fixture WAV");
    assert_eq!(wav.spec().sample_rate, 16_000);
    assert_eq!(wav.spec().channels, 1);
    wav.samples::<i16>().map(Result::unwrap).collect()
}

fn feed(hearing: &mut Hearing, pcm: &[i16]) -> Vec<HearingEvent> {
    let mut events = Vec::new();
    for chunk in pcm.chunks(160) { hearing.push(chunk, 0, |event| events.push(event)).unwrap(); }
    events
}

#[test]
fn free_records_restores_and_recognizes_custom_word_with_its_own_models() {
    let Some(fixtures) = std::env::var_os("JARVIS_WAKE_FIXTURES") else { return };
    let fixtures = Path::new(&fixtures);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let models = HearingModels::for_free(&root.join("models"));
    assert!(models.wake_classifier.ends_with("djarvis_v2.onnx"));
    let engines = HearingEngines::load(&models).unwrap();
    let asr = hearing::load_asr(&models).unwrap().expect("real ASR");
    let mut recording = Hearing::new(&engines, HearingConfig::default()).unwrap();
    recording.set_asr_model(Some(asr.clone()));
    assert!(recording.start_word_enroll("Пятница", 5));
    let events = feed(&mut recording, &read(&fixtures.join("device-piper-enroll.wav")));
    let word = events.iter().find_map(|event| match event {
        HearingEvent::WordEnrolled(word) => Some(word.clone()), _ => None,
    }).unwrap_or_else(|| panic!("five recordings must enroll a word; events: {events:?}"));
    assert_eq!(word.recordings, 5);
    assert_eq!(word.text, "Пятница");

    let dir = std::env::temp_dir().join(format!("jarvis-free-custom-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("custom_wake.bin"), word.to_bytes()).unwrap();
    let core = Core::with_options(dir.to_string_lossy().into_owned(), Arc::new(Events(Mutex::new(Vec::new()))),
        CoreOptions { commands: false, hearing: false, models_dir: None });
    assert_eq!(core.wake_word().as_deref(), Some("Пятница"));
    let restored = Arc::new(jarvis_wake::CustomWord::from_bytes(&std::fs::read(dir.join("custom_wake.bin")).unwrap()).unwrap());
    let mut hearing = Hearing::new(&engines, HearingConfig::default()).unwrap();
    hearing.set_asr_model(Some(asr));
    hearing.set_custom_word(Some(restored));
    let silence = feed(&mut hearing, &vec![0; 16_000 * 3]);
    assert!(!silence.iter().any(|event| matches!(event, HearingEvent::Wake { .. })));
    let events = feed(&mut hearing, &read(&fixtures.join("device-piper-command.wav")));
    assert!(events.iter().any(|event| matches!(event, HearingEvent::Wake { .. })), "fresh custom-word command must wake Free: {events:?}");
    core.clear_wake_word();
    assert!(core.wake_word().is_none());
    assert!(!dir.join("custom_wake.bin").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
