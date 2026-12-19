//! Контракт детектора слова активации (OWW и Vosk реализуют один и тот же контур).
//!
//! Hearing вызывает `push(pcm) → Option<WakeHit>`; событие наружу всегда
//! `HearingEvent::Wake` → JSON `{"t":"wake",…}` для FreeCore / CoreHub.

use crate::{WakeConfig, WakeHit};
#[cfg(feature = "adaptive-wake")]
use crate::{AdaptiveObservation, SharedAdaptiveWake};

/// Общий интерфейс потокового детектора (OWW / Vosk).
pub trait WakeEngine {
    fn push(&mut self, pcm: &[i16]) -> Result<Option<WakeHit>, String>;
    fn config(&self) -> WakeConfig;
    fn set_config(&mut self, cfg: WakeConfig);
    fn mute_until(&mut self, sample: u64);
    fn last_score(&self) -> f32;
    fn samples_seen(&self) -> u64;
    fn gated_steps(&self) -> u64;
    fn total_steps(&self) -> u64;
    /// Последний усреднённый embedding wake-кандидата, если бэкенд его имеет.
    #[cfg(feature = "adaptive-wake")]
    fn adaptive_observation(&self) -> Option<AdaptiveObservation> { None }
    #[cfg(feature = "adaptive-wake")]
    fn set_adaptive_profile(&mut self, _profile: Option<SharedAdaptiveWake>) {}
    #[cfg(feature = "adaptive-wake")]
    fn set_adaptive_route(&mut self, _route: i32) {}
}

/// Какой бэкенд грузить в Hearing. По умолчанию — openWakeWord (безопасно до зелёного чеклиста).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeBackendKind {
    Oww,
    Vosk,
}

impl WakeBackendKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "oww" | "openwakeword" | "open-wake-word" => Some(Self::Oww),
            "vosk" => Some(Self::Vosk),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Oww => "oww",
            Self::Vosk => "vosk",
        }
    }
}
