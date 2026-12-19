//! Numeric voice diagnostics. No microphone recordings or arbitrary transcripts.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use serde_json::{json, Value};

static NEXT_ATTEMPT: AtomicU64 = AtomicU64::new(1);
static CLOCK: OnceLock<Instant> = OnceLock::new();

pub(crate) fn monotonic_ms() -> u64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub(crate) fn next_attempt_id() -> u64 {
    NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn record(id: u64, stage: &str, mut fields: Value) {
    fields["t"] = json!("voice_trace");
    fields["attempt_id"] = json!(id);
    fields["stage"] = json!(stage);
    fields["mono_ms"] = json!(monotonic_ms());
    log::info!(target: "jarvis.voice", "{fields}");
}

#[derive(Default)]
pub(crate) struct VoiceTrace {
    pub id: u64,
    active: bool,
    started: Option<Instant>,
    activated: Option<Instant>,
    first_audio: bool,
    first_result: bool,
    samples: u64,
    asr_error: bool,
    asr_session: u32,
}

impl VoiceTrace {
    pub fn begin(&mut self, source: &str) {
        self.finish("superseded");
        *self = Self {
            id: NEXT_ATTEMPT.fetch_add(1, Ordering::Relaxed),
            active: true,
            started: Some(Instant::now()),
            activated: (source != "wake").then(Instant::now),
            ..Self::default()
        };
        self.event("begin", json!({"source": source, "asr": crate::ear::asr_backend()}));
    }

    pub fn event(&self, stage: &str, mut fields: Value) {
        fields["since_attempt_ms"] = json!(self.started.map(|t| t.elapsed().as_millis() as u64));
        fields["since_activation_ms"] = json!(self.activated.map(|t| t.elapsed().as_millis() as u64));
        fields["asr_session"] = json!(self.asr_session);
        record(self.id, stage, fields);
    }

    pub fn accepted(&mut self) { self.activated = Some(Instant::now()); }

    pub fn start_asr(&mut self) {
        self.asr_session += 1;
        self.first_audio = false;
        self.first_result = false;
        self.event("asr_session_start", json!({"asr": crate::ear::asr_backend()}));
    }

    pub fn audio(&mut self, from: u64, samples: usize, buffered_until: u64) {
        if samples == 0 { return; }
        if !self.first_audio {
            self.event("asr_first_audio", json!({
                "asr": crate::ear::asr_backend(), "from_sample": from,
                "samples": samples, "buffer_samples": buffered_until.saturating_sub(from).min(samples as u64),
                "buffer_ms": buffered_until.saturating_sub(from).min(samples as u64) * 1000 / 16_000,
            }));
            self.first_audio = true;
        }
        self.samples += samples as u64;
    }

    pub fn result(&mut self, kind: &str, nonempty: bool) {
        if !self.first_result && (nonempty || kind == "final") {
            self.event("asr_first_result", json!({"kind": kind, "nonempty": nonempty, "asr": crate::ear::asr_backend()}));
            self.first_result = true;
        }
    }

    pub fn error(&mut self) {
        self.asr_error = true;
        self.event("asr_error", json!({"asr": crate::ear::asr_backend()}));
    }

    pub fn finish(&mut self, outcome: &str) {
        if !self.active { return; }
        self.event("end", json!({"outcome": outcome, "asr": crate::ear::asr_backend(),
            "asr_samples": self.samples, "asr_error": self.asr_error,
            "first_result_available": self.first_result}));
        self.active = false;
    }
}

/// Debug-only, fixed test vocabulary. Never prints an unrecognized user transcript.
pub(crate) fn test_phrase(text: &str) -> Option<&'static str> {
    if !cfg!(debug_assertions) || std::env::var("JARVIS_VOICE_TEST").as_deref() != Ok("1") { return None; }
    match text.trim() {
        "включи фонарик" => Some("flashlight_on"),
        "который час" => Some("time"),
        "какая погода" => Some("weather"),
        _ => Some("no_fixed_phrase_match"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_survive_end_and_are_unique_across_attempts() {
        let mut trace = VoiceTrace::default();
        trace.begin("wake");
        let first = trace.id;
        trace.audio(100, 160, 200);
        trace.audio(260, 160, 200);
        trace.result("partial", true);
        trace.finish("recognized");
        assert_eq!(trace.id, first);
        assert_eq!(trace.samples, 320);
        assert!(!trace.active);
        trace.begin("button");
        assert!(trace.id > first);
        assert_eq!(trace.samples, 0);
        assert!(!trace.first_audio && !trace.first_result);
        trace.start_asr();
        trace.audio(420, 160, 420);
        trace.result("partial", true);
        trace.start_asr();
        assert_eq!(trace.asr_session, 2);
        assert!(!trace.first_audio && !trace.first_result);
    }
}
