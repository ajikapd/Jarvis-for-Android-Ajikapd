//! «Ответь …»: имя отправителя берётся только из тех, кто ждёт ответа.
use jarvis_brain::slots::{set_senders, SlotValue};
use jarvis_brain::{Brain, Decision, Voice};

#[test]
fn reply_to_known_sender() {
    set_senders(&["Иван Петров".into()]);
    let mut b = Brain::builtin();
    let d = b.understand("ответь ивану что буду через час", Voice::Owner);
    match &d[0] {
        Decision::Confirm { command, slots, question } => {
            assert_eq!(command, "notif.reply");
            assert!(matches!(slots.get("sender"), Some(SlotValue::Name { stem, .. }) if stem == "Иван Петров"));
            assert!(matches!(slots.get("text"), Some(SlotValue::Text(t)) if t == "буду через час"), "{slots:?}");
            assert_eq!(question, "Ответить ивану: «буду через час»?");
        }
        other => panic!("{other:?}"),
    }
    let d = b.understand("ответь скоро буду", Voice::Owner);
    match &d[0] {
        Decision::Confirm { slots, question, .. } => {
            assert!(slots.get("sender").is_none());
            assert_eq!(question, "Ответить: «скоро буду»?");
        }
        other => panic!("{other:?}"),
    }
}
