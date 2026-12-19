//! Каталог команд (catalog/commands.toml): что Джарвис умеет, как это говорят, какие нужны параметры.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    /// Только читает (время, погода).
    Read,
    /// Делает что-то на телефоне (фонарик, громкость, таймер).
    Act,
    /// Сохраняет запись (напоминание, заметка) — только по явной формулировке.
    Write,
    /// Звонит или отправляет — всегда с подтверждением.
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Duration,
    Time,
    Day,
    /// Повтор будильника: дни недели или «каждый день».
    Repeat,
    Percent,
    Number,
    /// Свободный текст после слов `after`.
    Text,
    /// Имя контакта после `after` (одно-два слова).
    Contact,
    /// Текст сообщения (после имени контакта или «что»).
    Message,
    /// Город после «в/во».
    City,
    /// Кому ответить: только из тех, кто сейчас ждёт ответа ([crate::slots::set_senders]).
    /// Значение — Name { raw: как сказано, stem: имя отправителя как в уведомлении }.
    Sender,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SlotSpec {
    pub name: String,
    pub kind: SlotKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub ask: Option<String>,
    #[serde(default)]
    pub after: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Command {
    pub id: String,
    pub risk: Risk,
    #[serde(default)]
    pub all: Vec<Vec<String>>,
    #[serde(default)]
    pub none: Vec<String>,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default)]
    pub replies: Vec<String>,
    #[serde(default)]
    pub confirm: Option<String>,
    #[serde(default, rename = "slot")]
    pub slots: Vec<SlotSpec>,
    /// Нужен хотя бы один из этих параметров (напоминанию — «когда»: in, time или day).
    #[serde(default)]
    pub need_one_of: Vec<String>,
    #[serde(default)]
    pub ask_one_of: Option<String>,
    /// Параметры, которые переносятся из прошлого такого же запроса, если сейчас не названы
    /// («что завтра по погоде?» → «так зонт нужен?» — тоже про завтра).
    #[serde(default)]
    pub carry: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    #[serde(rename = "command")]
    pub commands: Vec<Command>,
}

/// Каталог, встроенный в ядро (можно подменить своим файлом через [`Catalog::parse`]).
pub const BUILTIN: &str = include_str!("../catalog/commands.toml");

impl Catalog {
    pub fn parse(toml_text: &str) -> Result<Self, String> {
        let c: Catalog = toml::from_str(toml_text).map_err(|e| e.to_string())?;
        let mut seen = std::collections::HashSet::new();
        for cmd in &c.commands {
            if !seen.insert(cmd.id.clone()) {
                return Err(format!("команда {} описана дважды", cmd.id));
            }
            for s in cmd.all.iter().flatten().chain(&cmd.none) {
                if s.contains('ё') || s != &s.to_lowercase() {
                    return Err(format!("{}: основа «{s}» — только строчные и «е» вместо «ё»", cmd.id));
                }
            }
        }
        Ok(c)
    }

    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("встроенный каталог команд")
    }

    pub fn get(&self, id: &str) -> Option<&Command> {
        self.commands.iter().find(|c| c.id == id)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn builtin_parses() {
        let c = super::Catalog::builtin();
        assert!(c.commands.len() >= 15);
        assert!(c.get("timer.set").unwrap().slots[0].required);
    }
}
