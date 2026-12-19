//! Bounded local wake-word memory; compiled only into the Pro build.
//! The encoder/classifier stays immutable. Shadow mode learns without changing
//! detection. This is acoustic word adaptation, not speaker authentication.

use std::sync::{Arc, Mutex};

use crate::EMB_DIM;

const MAGIC: &[u8; 4] = b"JWA2";
const MAX_TARGET_BYTES: usize = 120;
pub const MAX_POSITIVE: usize = 48;
pub const MAX_NEGATIVE: usize = 96;
const ANCHORS: usize = 8;
const MIN_POSITIVE: usize = 10;
const MIN_NEGATIVE: usize = 20;
const TOP_K: usize = 3;
pub const MAX_PROFILE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AdaptiveMode {
    Off,
    #[default]
    Shadow,
    On,
}

impl AdaptiveMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "off" => Some(Self::Off),
            "shadow" => Some(Self::Shadow),
            "on" => Some(Self::On),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self { Self::Off => "off", Self::Shadow => "shadow", Self::On => "on" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveContext {
    pub rms: f32,
    pub noise_floor: f32,
    /// Input route identity; never transfer hard negatives between microphones.
    pub route: i32,
}

impl Default for AdaptiveContext {
    fn default() -> Self { Self { rms: 0.0, noise_floor: 1.0, route: 0 } }
}

impl AdaptiveContext {
    fn valid(self) -> bool {
        self.rms.is_finite() && self.noise_floor.is_finite()
            && (0.0..=32768.0).contains(&self.rms)
            && (0.0..=32768.0).contains(&self.noise_floor) && self.route >= 0
    }

    /// Energy contrast, not an SNR measurement (speech/noise are not separated).
    pub fn bucket(self) -> u8 {
        match self.rms / self.noise_floor.max(1.0) {
            r if r < 2.0 => 0,
            r if r < 4.0 => 1,
            r if r < 8.0 => 2,
            r if r < 16.0 => 3,
            _ => 4,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    embedding: [f32; EMB_DIM],
    context: AdaptiveContext,
}

pub type SharedAdaptiveWake = Arc<Mutex<AdaptiveWakeProfile>>;

#[derive(Debug, Clone)]
pub struct AdaptiveWakeProfile {
    target: String,
    model_key: u64,
    mode: AdaptiveMode,
    positive: Vec<Sample>,
    negative: Vec<Sample>,
    revision: u64,
}

impl AdaptiveWakeProfile {
    pub fn new(target: &str) -> Self {
        Self { target: clean_target(target), model_key: 0, mode: AdaptiveMode::Shadow,
            positive: Vec::new(), negative: Vec::new(), revision: 0 }
    }

    pub fn target(&self) -> &str { &self.target }
    pub fn model_key(&self) -> u64 { self.model_key }
    pub fn mode(&self) -> AdaptiveMode { self.mode }
    pub fn set_mode(&mut self, mode: AdaptiveMode) { self.mode = mode; }
    pub fn positive_count(&self) -> usize { self.positive.len() }
    pub fn negative_count(&self) -> usize { self.negative.len() }
    pub fn revision(&self) -> u64 { self.revision }

    pub fn set_target(&mut self, target: &str) -> bool {
        let target = clean_target(target);
        if self.target == target { return false; }
        self.target = target;
        self.reset();
        true
    }

    /// A new encoder/classifier must never reuse incompatible personal vectors.
    pub fn set_model_key(&mut self, key: u64) -> bool {
        if self.model_key == key { return false; }
        self.model_key = key;
        self.reset();
        true
    }

    fn reset(&mut self) {
        self.positive.clear();
        self.negative.clear();
        self.revision = self.revision.saturating_add(1);
    }

    pub fn clear_samples(&mut self) { self.reset(); }

    /// Proposed score; inference applies it only in `On` mode. No confidence
    /// calibration is claimed: these bounded deltas must be measured in replay.
    pub fn adapt_score(&self, base: f32, embedding: &[f32; EMB_DIM], context: AdaptiveContext) -> f32 {
        if !base.is_finite() || !context.valid() { return base; }
        let Some(e) = unit(*embedding) else { return base; };
        let pos = top_mean(&e, &self.positive, context, false, MIN_POSITIVE);
        let neg = top_mean(&e, &self.negative, context, true, MIN_NEGATIVE);
        let mut delta = 0.0f32;
        // Never turn an acoustically unrelated/near-zero score into a wake.
        if self.positive.len() >= MIN_POSITIVE && base >= 0.20 {
            if let Some(p) = pos {
                if p >= 0.65 && neg.is_none_or(|n| p > n + 0.08) {
                    delta = ((p - 0.65) * 0.18).clamp(0.0, 0.06);
                }
            }
        }
        // A negative may only suppress an event if it is clearly closer than
        // the positive anchors. Missing a familiar owner is worse than abstaining.
        if self.negative.len() >= MIN_NEGATIVE {
            if let (Some(n), Some(p)) = (neg, pos) {
                if n >= 0.75 && n > p + 0.10 {
                    delta = -((n - 0.75) * 0.48).clamp(0.0, 0.12);
                }
            }
        }
        (base + delta).clamp(0.0, 1.0)
    }

    pub fn add_positive(&mut self, embedding: &[f32; EMB_DIM], context: AdaptiveContext) -> bool {
        self.add(embedding, context, true, false)
    }

    /// Automatic labels must not contradict known positive anchors.
    pub fn add_negative(&mut self, embedding: &[f32; EMB_DIM], context: AdaptiveContext) -> bool {
        self.add(embedding, context, false, false)
    }

    /// Explicit feedback retracts the *same* previous automatic label, not other
    /// similar words. It is intentionally stronger than an inferred label.
    pub fn correct_label(&mut self, embedding: &[f32; EMB_DIM], context: AdaptiveContext, positive: bool) -> bool {
        self.add(embedding, context, positive, true)
    }

    fn add(&mut self, embedding: &[f32; EMB_DIM], context: AdaptiveContext, positive: bool, explicit: bool) -> bool {
        if !context.valid() { return false; }
        let Some(e) = unit(*embedding) else { return false; };
        let opposite = if positive { &mut self.negative } else { &mut self.positive };
        if !explicit && opposite.iter().any(|s| s.context.route == context.route && cosine(&s.embedding, &e) >= 0.85) {
            return false;
        }
        let old_len = opposite.len();
        if explicit {
            opposite.retain(|s| s.context.route != context.route || cosine(&s.embedding, &e) < 0.9999);
        }
        let retracted = opposite.len() != old_len;
        let list = if positive { &mut self.positive } else { &mut self.negative };
        if list.iter().any(|s| s.context.route == context.route && s.context.bucket() == context.bucket()
            && cosine(&s.embedding, &e) >= 0.9999) {
            if retracted { self.revision = self.revision.saturating_add(1); }
            return retracted;
        }
        list.push(Sample { embedding: e, context });
        if list.len() > if positive { MAX_POSITIVE } else { MAX_NEGATIVE } {
            // Preserve the earliest trusted positive anchors against gradual drift.
            list.remove(if positive { ANCHORS } else { 0 });
        }
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Versioned, bounded, checksummed binary file. Runtime mode is deliberately
    /// not restored: the host chooses off/shadow/on independently of the data.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.model_key.to_le_bytes());
        out.extend_from_slice(&self.revision.to_le_bytes());
        out.push(self.target.len() as u8);
        out.extend_from_slice(self.target.as_bytes());
        out.push(self.positive.len() as u8);
        out.push(self.negative.len() as u8);
        for sample in self.positive.iter().chain(&self.negative) {
            out.extend_from_slice(&sample.context.rms.to_le_bytes());
            out.extend_from_slice(&sample.context.noise_floor.to_le_bytes());
            out.extend_from_slice(&sample.context.route.to_le_bytes());
            for v in sample.embedding { out.extend_from_slice(&v.to_le_bytes()); }
        }
        out.extend_from_slice(&fingerprint(&out).to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 31 || bytes.len() > MAX_PROFILE_BYTES { return None; }
        let (data, checksum) = bytes.split_at(bytes.len() - 8);
        if fingerprint(data) != u64::from_le_bytes(checksum.try_into().ok()?) { return None; }
        let mut r = Reader { bytes: data, at: 0 };
        if r.take(4)? != MAGIC { return None; }
        let model_key = r.u64()?;
        let revision = r.u64()?;
        let target_len = r.u8()? as usize;
        if target_len > MAX_TARGET_BYTES { return None; }
        let target = String::from_utf8(r.take(target_len)?.to_vec()).ok()?;
        if clean_target(&target) != target { return None; }
        let np = r.u8()? as usize;
        let nn = r.u8()? as usize;
        if np > MAX_POSITIVE || nn > MAX_NEGATIVE { return None; }
        if data.len().checked_sub(r.at)? != (np + nn) * (12 + EMB_DIM * 4) { return None; }
        let mut positive = Vec::with_capacity(np);
        let mut negative = Vec::with_capacity(nn);
        for i in 0..np + nn {
            let context = AdaptiveContext { rms: r.f32()?, noise_floor: r.f32()?, route: i32::from_le_bytes(r.take(4)?.try_into().ok()?) };
            if !context.valid() { return None; }
            let mut embedding = [0.0; EMB_DIM];
            for v in &mut embedding { *v = r.f32()?; }
            // Reject malformed data, don't silently normalise NaN/zero to noise.
            let norm: f32 = embedding.iter().map(|v| v * v).sum();
            if !norm.is_finite() || (norm - 1.0).abs() > 0.01 { return None; }
            let sample = Sample { embedding, context };
            if i < np { positive.push(sample); } else { negative.push(sample); }
        }
        Some(Self { target, model_key, revision, mode: AdaptiveMode::Shadow, positive, negative })
    }
}

pub fn shared(profile: AdaptiveWakeProfile) -> SharedAdaptiveWake { Arc::new(Mutex::new(profile)) }

/// FNV-1a detects incompatible model contents and accidental file corruption.
/// This is not a signature or a security boundary; files stay app-private.
pub fn fingerprint(bytes: &[u8]) -> u64 { fingerprint_extend(0xcbf29ce484222325, bytes) }

pub(crate) fn fingerprint_extend(mut state: u64, bytes: &[u8]) -> u64 {
    for b in bytes { state = (state ^ *b as u64).wrapping_mul(0x100000001b3); }
    state
}

fn clean_target(target: &str) -> String {
    let mut out = target.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut end = out.len().min(MAX_TARGET_BYTES);
    while !out.is_char_boundary(end) { end -= 1; }
    out.truncate(end);
    out
}

fn unit(mut e: [f32; EMB_DIM]) -> Option<[f32; EMB_DIM]> {
    let norm = e.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !norm.is_finite() || norm < 1e-6 { return None; }
    for v in &mut e { *v /= norm; }
    Some(e)
}

fn cosine(a: &[f32; EMB_DIM], b: &[f32; EMB_DIM]) -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() }

/// Fixed top-k buffer: no sort/allocation on the realtime inference path.
fn top_mean(e: &[f32; EMB_DIM], samples: &[Sample], context: AdaptiveContext, same_noise: bool, minimum: usize) -> Option<f32> {
    let mut best = [f32::NEG_INFINITY; TOP_K];
    let mut count = 0;
    for sample in samples {
        if sample.context.route != context.route || (same_noise && sample.context.bucket().abs_diff(context.bucket()) > 1) { continue; }
        count += 1;
        let mut value = cosine(e, &sample.embedding);
        for item in &mut best { if value > *item { std::mem::swap(&mut value, item); } }
    }
    (count >= minimum.max(TOP_K)).then(|| best.iter().sum::<f32>() / TOP_K as f32)
}

struct Reader<'a> { bytes: &'a [u8], at: usize }
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let value = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(value)
    }
    fn u8(&mut self) -> Option<u8> { Some(self.take(1)?[0]) }
    fn u64(&mut self) -> Option<u64> { Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?)) }
    fn f32(&mut self) -> Option<f32> { Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(index: usize, main: usize) -> [f32; EMB_DIM] {
        let mut e = [0.0; EMB_DIM]; e[main] = 1.0; e[index + 2] = 0.15; e
    }
    fn ctx() -> AdaptiveContext { AdaptiveContext { rms: 800.0, noise_floor: 100.0, route: 0 } }

    #[test]
    fn roundtrip_checksum_version_and_unicode() {
        let mut p = AdaptiveWakeProfile::new(&"Я".repeat(100));
        p.set_model_key(123); p.revision = u32::MAX as u64 + 50;
        p.add_positive(&e(0, 0), ctx());
        let bytes = p.to_bytes();
        let restored = AdaptiveWakeProfile::from_bytes(&bytes).unwrap();
        assert_eq!(restored.to_bytes(), bytes);
        assert_eq!(restored.model_key(), 123);
        assert_eq!(restored.revision(), p.revision());
        let mut broken = bytes.clone(); broken[25] ^= 1;
        assert!(AdaptiveWakeProfile::from_bytes(&broken).is_none());
        assert!(AdaptiveWakeProfile::from_bytes(&bytes[..bytes.len()-1]).is_none());
        assert!(AdaptiveWakeProfile::from_bytes(&vec![0; MAX_PROFILE_BYTES + 1]).is_none());
    }

    #[test]
    fn invalid_vectors_context_and_duplicates_do_not_teach() {
        let mut p = AdaptiveWakeProfile::new("Джарвис");
        assert!(!p.add_positive(&[0.0; EMB_DIM], ctx()));
        assert!(!p.add_negative(&[f32::NAN; EMB_DIM], ctx()));
        assert!(!p.add_positive(&[f32::MAX; EMB_DIM], ctx()));
        assert!(!p.add_positive(&e(0, 0), AdaptiveContext { rms: f32::INFINITY, ..ctx() }));
        assert!(p.add_positive(&e(0, 0), ctx()));
        let revision = p.revision();
        assert!(!p.add_positive(&e(0, 0), ctx()));
        assert_eq!(p.revision(), revision);
    }

    #[test]
    fn cold_start_preserves_base_then_learns_positive_and_negative_margins() {
        let mut p = AdaptiveWakeProfile::new("Джарвис");
        assert_eq!(p.adapt_score(0.49, &e(0, 0), ctx()), 0.49);
        for i in 0..MIN_NEGATIVE { assert!(p.add_negative(&e(i, 1), ctx())); }
        assert_eq!(p.adapt_score(0.55, &e(20, 1), ctx()), 0.55, "negative memory cannot suppress before positive anchors exist");
        for i in 0..MIN_POSITIVE { assert!(p.add_positive(&e(i, 0), ctx())); }
        assert!(p.adapt_score(0.49, &e(20, 0), ctx()) > 0.50);
        assert_eq!(p.adapt_score(0.0, &e(20, 0), ctx()), 0.0);
        assert!(p.adapt_score(0.55, &e(20, 1), ctx()) < 0.50);
        assert!(p.adapt_score(0.49, &e(20, 0), ctx()) > 0.50, "negatives must not suppress owner anchors");
        assert_eq!(p.adapt_score(0.49, &e(20, 0), AdaptiveContext { route: 2, ..ctx() }), 0.49);
    }

    #[test]
    fn contradictory_automatic_labels_abstain_and_feedback_can_retract() {
        let mut p = AdaptiveWakeProfile::new("Джарвис");
        assert!(p.add_positive(&e(0, 0), ctx()));
        assert!(!p.add_negative(&e(0, 0), ctx()));
        assert!(p.correct_label(&e(0, 0), ctx(), false));
        assert_eq!((p.positive_count(), p.negative_count()), (0, 1));
        assert!(p.correct_label(&e(0, 0), ctx(), true));
        assert_eq!((p.positive_count(), p.negative_count()), (1, 0));
    }

    #[test]
    fn evidence_from_another_microphone_or_noise_context_cannot_unlock_suppression() {
        let mut p = AdaptiveWakeProfile::new("Джарвис");
        for i in 0..MIN_POSITIVE { p.add_positive(&e(i, 0), ctx()); }
        for i in 0..3 { p.add_positive(&e(i, 0), AdaptiveContext { route: 2, ..ctx() }); }
        assert_eq!(p.adapt_score(0.49, &e(20, 0), AdaptiveContext { route: 2, ..ctx() }), 0.49);
        for i in 0..MIN_NEGATIVE { p.add_negative(&e(i, 1), ctx()); }
        let other_noise = AdaptiveContext { rms: 100.0, ..ctx() };
        assert_eq!(p.adapt_score(0.55, &e(20, 1), other_noise), 0.55);
        assert!(p.adapt_score(0.55, &e(20, 1), ctx()) < 0.50);
    }

    #[test]
    fn bounded_memory_keeps_anchors_and_resets_for_new_word_or_model() {
        let mut p = AdaptiveWakeProfile::new("Джарвис");
        for i in 0..80 { p.add_positive(&e(i, 0), ctx()); }
        assert_eq!(p.positive_count(), MAX_POSITIVE);
        assert!(p.positive.iter().any(|s| cosine(&s.embedding, &unit(e(0, 0)).unwrap()) > 0.9999));
        assert!(!p.set_target("  ДЖАРВИС  "));
        assert!(p.set_target("Пятница")); assert_eq!(p.positive_count(), 0);
        p.add_negative(&e(0, 1), ctx());
        assert!(p.set_model_key(321)); assert_eq!(p.negative_count(), 0);
    }
}
