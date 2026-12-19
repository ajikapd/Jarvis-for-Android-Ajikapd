//! Cloud failure must leave the local command path usable without microphone models or a network.
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use jarvis_brain::cloud::{ChunkFn, HttpReply, Transport};
use jarvis_core::{AssistantState, Core, CoreOptions, Listener, Voice};
use serde_json::Value;

#[derive(Default)]
struct Events {
    values: Mutex<Vec<Value>>,
    changed: Condvar,
}
impl Listener for Events {
    fn on_state(&self, state: AssistantState) {
        self.values.lock().unwrap().push(serde_json::json!({"t":"test_state", "state":state.as_str()}));
        self.changed.notify_all();
    }
    fn on_event(&self, json: String) {
        self.values.lock().unwrap().push(serde_json::from_str(&json).unwrap());
        self.changed.notify_all();
    }
}
struct Offline;
impl Transport for Offline {
    fn post(&self, _: &str, _: &[(String, String)], _: &str, _: u32, _: ChunkFn) -> Result<HttpReply, String> {
        Err("ConnectException: no network (fixture)".into())
    }
}

#[test]
fn cloud_failure_finishes_cleanly_and_local_flashlight_still_works() {
    let events = Arc::new(Events::default());
    let core = Core::with_options(String::new(), events.clone(), CoreOptions { hearing: false, models_dir: None, commands: true });
    core.power(true);
    let until = Instant::now() + Duration::from_secs(5);
    let mut values = events.values.lock().unwrap();
    while !values.iter().any(|e| e["t"] == "test_state" && e["state"] == "READY") {
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "core did not start");
        values = events.changed.wait_timeout(values, remaining).unwrap().0;
    }
    drop(values);
    core.set_cloud_transport(Arc::new(Offline));
    core.set_custom_server("http://offline.invalid/v1", "fixture");
    core.set_ai("HYBRID", true, "BALANCED", "minimal");
    core.handle_text("Объясни принцип работы квантового компьютера", Voice::Owner);
    let until = Instant::now() + Duration::from_secs(5);
    let mut values = events.values.lock().unwrap();
    while !values.iter().any(|e| e["t"] == "speech_stream" && e["open"] == false) {
        let remaining = until.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "cloud failure did not finish");
        values = events.changed.wait_timeout(values, remaining).unwrap().0;
    }
    assert!(values.iter().any(|e| e["t"] == "cloud_error"));
    assert!(!values.iter().any(|e| e["t"] == "action"));
    drop(values);
    assert_eq!(core.state(), AssistantState::Ready);
    core.handle_text("включи фонарик", Voice::Owner);
    assert_eq!(events.values.lock().unwrap().iter().filter(|e| e["t"] == "action" && e["command"] == "flashlight.on").count(), 1);
}
