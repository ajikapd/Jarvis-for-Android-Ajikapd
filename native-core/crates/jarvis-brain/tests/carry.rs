//! Перенос дня и города из прошлого вопроса — только в уточнение, не в новый полный вопрос.
use jarvis_brain::{Brain, Decision, Voice};

fn slots(b: &mut Brain, text: &str) -> Vec<String> {
    match &b.understand(text, Voice::Owner)[0] {
        Decision::Execute { command, slots, .. } => {
            assert_eq!(command, "weather.get", "{text}");
            slots.keys().cloned().collect()
        }
        other => panic!("{text}: {other:?}"),
    }
}

#[test]
fn new_question_starts_clean() {
    let mut b = Brain::builtin();
    assert_eq!(slots(&mut b, "что с погодой завтра"), ["day"]);
    // Свой город назван — «завтра» из прошлого вопроса не тянем.
    assert_eq!(slots(&mut b, "погода в москве"), ["city"]);
    // Главное слово команды — новый вопрос: ни города, ни дня.
    assert!(slots(&mut b, "какая погода").is_empty());
}

#[test]
fn follow_up_keeps_context() {
    let mut b = Brain::builtin();
    assert_eq!(slots(&mut b, "что завтра по погоде"), ["day"]);
    assert_eq!(slots(&mut b, "а в питере"), ["city", "day"]);
    assert_eq!(slots(&mut b, "так зонт нужен"), ["city", "day"]);
}

/// Вопрос Джарвиса не съедает новую команду: «две» из «напомни через две минуты» — не ответ про громкость.
#[test]
fn new_command_instead_of_answer() {
    let mut b = Brain::builtin();
    assert!(matches!(&b.understand("поставь громкость", Voice::Owner)[0], Decision::Ask { command, .. } if command == "volume.set"));
    match &b.understand("напомни через две минуты", Voice::Owner)[0] {
        Decision::Ask { command, .. } => assert_eq!(command, "reminder.create"),
        other => panic!("{other:?}"),
    }
    // А обычный ответ на вопрос по-прежнему принимается.
    assert!(matches!(&b.understand("поставь громкость", Voice::Owner)[0], Decision::Ask { .. }));
    assert!(matches!(&b.understand("сорок", Voice::Owner)[0], Decision::Execute { command, .. } if command == "volume.set"));
}
