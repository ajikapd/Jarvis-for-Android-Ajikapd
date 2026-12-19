/// Состояние ассистента. Имена совпадают с тем, что ждут экраны Pro (`proState('READY')`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssistantState {
    Offline,
    Starting,
    Ready,
    Idle,
    Listening,
    Thinking,
    Executing,
    Speaking,
    Error,
}

impl AssistantState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "OFFLINE",
            Self::Starting => "STARTING",
            Self::Ready => "READY",
            Self::Idle => "IDLE",
            Self::Listening => "LISTENING",
            Self::Thinking => "THINKING",
            Self::Executing => "EXECUTING",
            Self::Speaking => "SPEAKING",
            Self::Error => "ERROR",
        }
    }
}
