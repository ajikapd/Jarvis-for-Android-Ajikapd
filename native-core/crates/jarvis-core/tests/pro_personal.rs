//! The Android personal adapter can reply synchronously without executing the command twice.
use std::sync::{Arc, Mutex, Weak};
use jarvis_core::{AssistantState, Core, CoreOptions, Listener, Voice};
use serde_json::Value;

#[derive(Default)]
struct Platform {
    core: Mutex<Weak<Core>>,
    events: Mutex<Vec<Value>>,
}
impl Listener for Platform {
    fn on_state(&self, _: AssistantState) {}
    fn on_event(&self, raw: String) {
        let event: Value = serde_json::from_str(&raw).unwrap();
        self.events.lock().unwrap().push(event.clone());
        if event["t"] == "personal_request" && event["text"] == "поставь таймер на пять минут" {
            let core = self.core.lock().unwrap().upgrade().unwrap();
            core.complete_personal("Личный таймер поставлен.", false);
        }
    }
}
fn core(commands: bool) -> (Arc<Core>, Arc<Platform>, std::path::PathBuf) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join("opencode").join(format!("jarvis-personal-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    let platform = Arc::new(Platform::default());
    let core = Core::with_options(dir.to_string_lossy().into(), platform.clone(), CoreOptions { hearing: false, models_dir: None, commands });
    *platform.core.lock().unwrap() = Arc::downgrade(&core);
    (core, platform, dir)
}

#[test]
fn platform_reply_is_in_history_and_only_the_current_command_is_consumed() {
    let (core, platform, dir) = core(true);
    core.set_owner("", false, vec![], true);
    core.handle_text("поставь таймер на пять минут", Voice::Owner);
    let history: Value = serde_json::from_str(&core.conversation_history()).unwrap();
    assert!(history.as_array().unwrap().iter().any(|r| r["me"] == true && r["text"] == "поставь таймер на пять минут"));
    assert!(history.as_array().unwrap().iter().any(|r| r["me"] == false && r["text"] == "Личный таймер поставлен."));
    assert!(!platform.events.lock().unwrap().iter().any(|e| e["t"] == "action"));
    core.handle_text("который час", Voice::Owner);
    assert!(platform.events.lock().unwrap().iter().any(|e| e["t"] == "action" && e["command"] == "time.now"));
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unverified_voice_never_reaches_the_personal_adapter() {
    let (core, platform, dir) = core(true);
    core.set_owner("", false, vec![], true);
    for voice in [Voice::Stranger, Voice::Unsure] {
        core.handle_text("поставь таймер на пять минут", voice);
    }
    assert!(!platform.events.lock().unwrap().iter().any(|e| e["t"] == "personal_request"));
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn free_hearing_keeps_its_existing_platform_path() {
    let (core, platform, dir) = core(false);
    core.handle_text("поставь таймер на пять минут", Voice::Owner);
    assert!(!platform.events.lock().unwrap().iter().any(|e| e["t"] == "personal_request"));
    assert_eq!(core.conversation_history(), "[]");
    drop(core);
    std::fs::remove_dir_all(dir).unwrap();
}
