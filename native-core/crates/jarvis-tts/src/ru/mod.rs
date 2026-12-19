//! Русское произношение: текст → фонемы IPA в стиле espeak-ng (на них обучены голоса Piper).
//!
//! Конвейер: нормализация (числа, сокращения) → ударения и «ё» ([`stress`]) → правила чтения.

pub mod stress;

pub mod rules;

pub mod normalize;
pub mod sentence;
