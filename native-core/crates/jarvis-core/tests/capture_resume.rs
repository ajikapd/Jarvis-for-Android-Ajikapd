//! Production Hearing regression: cancelled PCM/ASR cannot survive a hardware capture boundary.
use std::path::Path;
use jarvis_core::hearing::{load_asr, Hearing, HearingConfig, HearingEngines, HearingEvent, HearingModels};

#[test]
#[ignore = "Requires local speech models and JARVIS_STAGE3_COMMAND_WAV; run explicitly with --ignored"]
fn three_capture_interruptions_discard_old_commands_and_restore_wake() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let wav = std::env::var("JARVIS_STAGE3_COMMAND_WAV").expect("set JARVIS_STAGE3_COMMAND_WAV to the stage 2 joined command fixture");
    let mut reader = hound::WavReader::open(wav).unwrap();
    let pcm: Vec<i16> = reader.samples::<i16>().map(Result::unwrap).collect();
    for pro in [false, true] {
        let models = if pro { HearingModels::for_pro(&root.join("models")) } else { HearingModels::for_free(&root.join("models")) };
        let engines = HearingEngines::load(&models).unwrap();
        let mut hearing = Hearing::new(&engines, HearingConfig::default()).unwrap();
        hearing.set_asr_model(Some(load_asr(&models).unwrap().unwrap()));
        for _ in 0..3 {
            // A user was already speaking a command at the moment another recorder started.
            hearing.listen_now();
            hearing.push(&pcm[..1600], 0, |_| {}).unwrap();
            hearing.reset_input().unwrap();
            assert!(!hearing.is_listening());
            let mut stale = Vec::new();
            for _ in 0..100 { hearing.push(&[0; 160], 0, |e| stale.push(e)).unwrap(); }
            assert!(!stale.iter().any(|e| matches!(e, HearingEvent::Utterance(_))));
            let mut commands = 0;
            for chunk in pcm.chunks(160) {
                hearing.push(chunk, 0, |e| {
                    if let HearingEvent::Utterance(u) = e {
                        assert_eq!(u.text.as_deref(), Some("включи фонарик"));
                        commands += 1;
                    }
                }).unwrap();
            }
            assert_eq!(commands, 1, "exactly one fresh command after capture reset, pro={pro}");
            hearing.reset_input().unwrap();
        }
    }
}
