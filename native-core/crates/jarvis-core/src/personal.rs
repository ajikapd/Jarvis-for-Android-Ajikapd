//! Личные команды Free: черновик → проверка → постоянный ID. Платформа исполняет только next.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, sync::Mutex};

#[path = "personal_learning.rs"]
mod learning;
use learning::{Learning, RunLearning};

static CACHE: Mutex<Option<(String, Store)>> = Mutex::new(None);
const MAX_SECONDS: u32 = 86_400;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct App { pub package: String, pub label: String }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Timer { seconds: u32 },
    Tap { package: String, view_id: String, label: String, checked: Option<bool>, #[serde(default)] position: String },
    Open { #[serde(default)] app: Option<App>, #[serde(default)] query: String, #[serde(default)] binding: String },
    Maps { #[serde(default)] app: Option<App>, #[serde(default)] address: String, #[serde(default)] binding: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command { pub id: String, pub name: String, pub steps: Vec<Step>, pub active: bool, #[serde(default)] pub revision: u64 }

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RunStep { step: Step, status: String, detail: String, #[serde(default)] data: Value }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Run { id: String, command_id: String, name: String, steps: Vec<RunStep>, testing: bool, revision: u64, at: u64, #[serde(default)] learning: RunLearning }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Memo { text: String, at: u64, app: Option<App> }
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Later { id: String, text: String, at: u64 }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)] schema_version: u32,
    #[serde(default)] seq: u64,
    #[serde(default)] migrated: bool,
    #[serde(default)] commands: Vec<Command>,
    #[serde(default)] removed_builtins: Vec<String>,
    #[serde(default)] draft: Option<Command>,
    #[serde(default)] recording: bool,
    #[serde(default)] recording_at: u64,
    #[serde(default)] runs: Vec<Run>,
    #[serde(default)] memo: Option<Memo>,
    #[serde(default)] replacement: Option<Memo>,
    #[serde(default)] later: Vec<Later>,
    #[serde(default)] learning: Learning,
}

fn key(s: &str) -> String { crate::routines::key(s) }
fn text<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }
fn err(s: &str) -> String { s.to_owned() }
fn reply(s: &str) -> Value { json!({"handled":true,"reply":s}) }
fn app_valid(a: &App) -> bool { !a.package.is_empty() && a.package.len() <= 200 && a.package.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') && !a.label.trim().is_empty() && a.label.len() <= 240 }

pub fn validate(steps: &[Step], bound: bool) -> Result<(), String> {
    let guided = steps.iter().any(|step| matches!(step, Step::Tap { .. }));
    if steps.is_empty() || steps.len() > if guided { 12 } else { 3 } { return Err(err("Нужно от одного до трёх шагов.")); }
    let mut screen = 0;
    let mut opened_package = None;
    for (i, step) in steps.iter().enumerate() {
        match step {
            Step::Timer { seconds } => if *seconds == 0 || *seconds > MAX_SECONDS { return Err(err("Таймер: от секунды до 24 часов.")); },
            Step::Tap { package, view_id, label, position, .. } => {
                if opened_package != Some(package.as_str()) || view_id.len() > 250 || label.len() > 240 ||
                    position.len() > 250 || (view_id.is_empty() && label.trim().is_empty() && position.is_empty()) {
                    return Err(err("У нажатия должен быть распознаваемый элемент в открытом приложении."));
                }
            },
            Step::Open { app, query, binding } => {
                opened_package = app.as_ref().map(|app| app.package.as_str());
                screen += 1;
                if query.len() > 240 || !matches!(binding.as_str(), "" | "study" | "travel") || app.as_ref().is_some_and(|a| !app_valid(a)) { return Err(err("Некорректное приложение.")); }
                if bound && app.is_none() && binding.is_empty() { return Err(err("Выберите приложение для шага.")); }
            },
            Step::Maps { app, address, binding } => {
                opened_package = None;
                screen += 1;
                if address.len() > 2000 || !matches!(binding.as_str(), "" | "home") || app.as_ref().is_some_and(|a| !app_valid(a)) { return Err(err("Некорректный адрес или навигатор.")); }
                if bound && binding.is_empty() && (app.is_none() || address.trim().is_empty()) { return Err(err("Выберите свои карты и введите адрес.")); }
            },
        }
        if !guided && (screen > 1 || (screen == 1 && i + 1 != steps.len())) { return Err(err("Разрешён один шаг с открытием приложения или карт. Он должен быть последним.")); }
    }
    Ok(())
}

fn valid_scenario_name(name: &str, steps: &[Step]) -> bool {
    if steps.iter().any(|s| matches!(s, Step::Tap { .. })) {
        let name = key(name);
        if ["включи ", "выключи ", "открой "].iter().any(|prefix| name.starts_with(prefix)) {
            return phrase_valid_for_scenario(&name);
        }
    }
    valid_name(name)
}

fn phrase_valid_for_scenario(name: &str) -> bool {
    (2..=64).contains(&name.chars().count()) && name.split_whitespace().count() <= 8 &&
        name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-')
}

fn valid_name(name: &str) -> bool {
    let n = key(name);
    n.chars().count() >= 2 && n.chars().count() <= 64 && n.split_whitespace().count() <= 8 &&
        n.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-') &&
        !["да", "нет", "отмена", "готово", "стоп", "повтори", "еще раз", "сколько осталось", "я закончил", "на чем я остановился", "что я отложил", "учиться", "учеба", "в дорогу", "дорога", "громче", "тише", "пауза"].contains(&n.as_str()) &&
        crate::routines::Routines::default().find(&n).is_none() &&
        !["открой", "включи", "выключи", "запиши", "запомни", "назови", "поставь", "таймер", "отмени", "добавь", "нет", "позвони", "напиши", "отправь"].contains(&n.split_whitespace().next().unwrap_or(""))
}

/// Полная длительность, без игнорирования хвоста или отрицания.
fn duration(s: &str, bare_minutes: bool) -> Option<u32> {
    let ws = jarvis_brain::text::words(s);
    if ws.iter().any(|w| matches!(w.as_str(), "не" | "минус")) || s.contains('-') { return None; }
    if let Some(f) = jarvis_brain::slots::duration(&ws) {
        if f.start == 0 && f.len == ws.len() {
            if let jarvis_brain::slots::SlotValue::Duration(n) = f.value { return (1..=MAX_SECONDS).contains(&n).then_some(n); }
        }
    }
    if bare_minutes {
        if let Some((v, n)) = jarvis_brain::numbers::parse_at(&ws, 0) {
            if n == ws.len() && v.fract() == 0.0 && (1.0..=1440.0).contains(&v) { return Some(v as u32 * 60); }
        }
    }
    None
}

fn negative_number(s: &str) -> bool { let cs:Vec<char>=s.chars().collect(); cs.windows(2).any(|w| matches!(w[0],'-'|'−') && w[1].is_ascii_digit()) }

fn parse_step(s: &str) -> Result<Step, String> {
    let t = key(s);
    if t.starts_with("таймер ") || t.starts_with("поставь таймер ") || t.starts_with("запусти таймер ") {
        if negative_number(s) {return Err(err("Длительность должна быть положительной."));}
        let tail = t.split_once("таймер ").unwrap().1.strip_prefix("на ").unwrap_or(t.split_once("таймер ").unwrap().1);
        return duration(tail, false).map(|seconds| Step::Timer { seconds }).ok_or_else(|| err("Скажите: «таймер на двенадцать минут»."));
    }
    for prefix in ["открой адрес ", "маршрут ", "открой в картах "] {
        if let Some(address) = s.trim().strip_prefix(prefix).or_else(|| t.strip_prefix(prefix)) {
            if !address.trim().is_empty() { return Ok(Step::Maps { app: None, address: address.trim().into(), binding: String::new() }); }
        }
    }
    for prefix in ["открой ", "запусти "] {
        if let Some(query) = t.strip_prefix(prefix) {
            if !query.is_empty() && !query.contains(" и ") { return Ok(Step::Open { app: None, query: query.into(), binding: String::new() }); }
        }
    }
    Err(err("Один шаг за реплику: таймер, открыть приложение или открыть адрес в картах."))
}

fn keep_app_choices(steps: &mut [Step], run: &[RunStep]) {
    for (saved, executed) in steps.iter_mut().zip(run) {
        match (saved, &executed.step) {
            (Step::Open { app, .. }, Step::Open { app: chosen, .. }) |
            (Step::Maps { app, .. }, Step::Maps { app: chosen, .. }) => *app = chosen.clone(),
            _ => {}
        }
    }
}

impl Store {
    fn id(&mut self, prefix: &str) -> String { self.seq += 1; format!("{prefix}-{}", self.seq) }
    fn state(&self) -> Value { json!({"commands":self.commands,"draft":self.draft,"recording":self.recording,"runs":self.runs,"memo":self.memo,"replacement":self.replacement,"later":self.later,"learning":self.learning.state()}) }
    fn probe(&self, raw: &str) -> bool {
        if self.learning_accepts(raw) || self.recording { return true; }
        let t=key(raw);
        ["запиши команду ","запомни на чем я остановился","назови это ","удали команду ","добавь ","нет на "].iter().any(|p|t.starts_with(p)) ||
            ["мои команды","что я отложил","на чем я остановился","я закончил","отмена","стоп","не надо","сколько осталось","сколько осталось на таймере","отмени таймер","отмена таймера","отмени"].contains(&t.as_str()) ||
            ["я собираюсь учиться","собираюсь учиться","учиться","учеба","я собираюсь в дорогу","собираюсь в дорогу","в дорогу","дорога"].iter().any(|p|t==*p||t.starts_with(&format!("{p} на "))||t.starts_with(&format!("{p} давай на "))) ||
            self.commands.iter().any(|c|c.active&&(key(&c.name)==t||t.starts_with(&format!("{} на ",key(&c.name)))))
    }
    fn probe_result(&self, raw: &str) -> Value {
        json!({"handled":self.probe(raw),"pending_alias":self.pending_alias(),
            "exact_command":self.commands.iter().any(|c|c.active && key(&c.name)==key(raw))})
    }
    fn collision(&self, name: &str, id: &str) -> Option<&Command> { self.commands.iter().find(|c| key(&c.name) == key(name) && c.id != id) }
    fn new_draft(&mut self, name: &str, steps: Vec<Step>) -> Result<Value, String> {
        if !valid_scenario_name(name, &steps) { return Err(err("Выберите другое имя: от двух букв до восьми слов, без встроенной команды.")); }
        let id = self.id("cmd");
        self.draft = Some(Command { id, name: key(name), steps, active: false, revision: 1 });
        Ok(json!({"handled":true,"ui":"draft","reply":"Черновик команды. Нажмите «Проверить»: действия выполнятся только при проверке."}))
    }
    fn start(&mut self, id: &str, testing: bool, override_seconds: Option<u32>) -> Result<Value, String> {
        let command = if testing { self.draft.as_ref().filter(|d| d.id == id) } else { self.commands.iter().find(|c| c.id == id && c.active) }.cloned().ok_or_else(|| err("Команда удалена или ещё не проверена."))?;
        if testing && self.collision(&command.name, &command.id).is_some() { return Ok(json!({"handled":true,"ui":"draft","collision":true,"reply":"Имя уже занято. Выберите другое или явно замените команду в редакторе."})); }
        validate(&command.steps, true)?;
        let mut steps = command.steps.clone();
        let (preferred, reason) = if testing || override_seconds.is_some() { (None, String::new()) } else { self.learned_duration(&command.id)? };
        self.check_command_condition(&command.id)?;
        if let Some(seconds) = preferred {
            if steps.iter().filter(|s| matches!(s, Step::Timer { .. })).count() == 1 {
                for step in &mut steps { if let Step::Timer { seconds: n } = step { *n = seconds; } }
            }
        }
        if let Some(seconds) = override_seconds {
            if !(1..=MAX_SECONDS).contains(&seconds) || steps.iter().filter(|s| matches!(s, Step::Timer { .. })).count() != 1 { return Err(err("Разовое время доступно для команды с одним таймером.")); }
            for step in &mut steps { if let Step::Timer { seconds: n } = step { *n = seconds; } }
        }
        let run_id = self.id("run");
        let mut learning = self.run_learning(override_seconds.is_some(), reason);
        let times:Vec<_>=steps.iter().filter_map(|s|if let Step::Timer{seconds}=s{Some(format!("{} мин {} сек",seconds/60,seconds%60))}else{None}).collect();
        if !times.is_empty(){learning.reason=format!("Таймер: {}. {}",times.join(", "),learning.reason);}
        let run = Run { id: run_id.clone(), command_id: command.id, name: command.name, steps: steps.into_iter().map(|step| RunStep { step, status: "waiting".into(), detail: String::new(), data: Value::Null }).collect(), testing, revision: command.revision, at: now(), learning };
        self.runs.push(run);
        if self.runs.len() > 30 { self.runs.remove(0); }
        self.recording = false;
        Ok(json!({"handled":true,"run_id":run_id}))
    }
    fn voice(&mut self, raw: &str, context_app: Option<App>) -> Result<Value, String> {
        let t = key(raw);
        if let Some(command) = self.commands.iter().find(|c| c.active && key(&c.name) == t &&
            c.steps.iter().any(|step| matches!(step, Step::Tap { .. }))) {
            if self.learning.context.ambiguous {
                return Ok(reply("Фраза распознана неоднозначно. Повторите точное название сценария."));
            }
            return self.start(&command.id.clone(), false, None);
        }
        if let Some(result) = self.learning_voice(raw)? { return Ok(result); }
        if self.recording && now().saturating_sub(self.recording_at) > 300_000 { self.recording = false; }
        if self.recording {
            self.recording_at = now();
            if matches!(t.as_str(), "отмена" | "отмени" | "стоп") { self.draft = None; self.recording = false; return Ok(reply("Черновик отменён. Действия не выполнялись.")); }
            if t == "убери последний шаг" { if let Some(d) = &mut self.draft { d.steps.pop(); } return Ok(json!({"handled":true,"listen":true,"reply":"Убрал последний шаг. Продиктуйте следующий или скажите «Готово»."})); }
            if t == "готово" {
                if self.draft.as_ref().is_none_or(|d| d.steps.is_empty()) { return Ok(json!({"handled":true,"listen":true,"reply":"Сначала продиктуйте первый шаг."})); }
                self.recording = false;
                return Ok(json!({"handled":true,"ui":"draft","reply":"Черновик готов. Проверьте шаги и нажмите «Проверить»."}));
            }
            let step = match parse_step(raw) { Ok(s) => s, Err(e) => return Ok(json!({"handled":true,"listen":true,"reply":e})) };
            let d = self.draft.as_mut().ok_or_else(|| err("Черновик закрыт."))?;
            let mut steps = d.steps.clone(); steps.push(step);
            if let Err(e) = validate(&steps, false) { return Ok(json!({"handled":true,"listen":true,"reply":e})); }
            d.steps = steps;
            return Ok(json!({"handled":true,"listen":true,"reply":format!("Шаг {} записан. Следующий шаг или «Готово».",d.steps.len())}));
        }
        if let Some(name) = t.strip_prefix("запиши команду ") {
            let result = self.new_draft(name, vec![])?; self.recording = true; self.recording_at = now();
            return Ok(json!({"handled":true,"listen":true,"reply":"Записываю команду. Назовите первый шаг. До слова «Готово» ничего не выполняю.","draft":result}));
        }
        if t == "мои команды" || t == "что я отложил" { return Ok(json!({"handled":true,"ui":if t == "мои команды" {"commands"} else {"later"},"reply":if t == "мои команды" {"Открываю мои команды."} else {"Открываю отложенное."}})); }
        if let Some(body) = raw.to_lowercase().replace('ё',"е").find("на чем я остановился") .and_then(|_| {
            (t.starts_with("запомни ")).then(|| raw.split_once(':').map(|(_,s)|s.trim().to_string()).unwrap_or_else(|| t.strip_prefix("запомни на чем я остановился ").unwrap_or("").to_owned()))
        }) {
            if body.is_empty() || body.chars().count() > 2000 { return Err(err("Продиктуйте короткую запись после «запомни, на чём я остановился».")); }
            let memo = Memo { text: body, at: now(), app: context_app };
            if self.memo.is_some() { self.replacement = Some(memo); return Ok(json!({"handled":true,"ui":"memo","reply":"Уже есть незавершённое дело. Сравните старую и новую запись на экране перед заменой."})); }
            self.memo = Some(memo); return Ok(reply("Запомнил, на чём вы остановились."));
        }
        if t == "на чем я остановился" {
            return Ok(match &self.memo { Some(m) => json!({"handled":true,"ui":"memo","reply":m.text,"memo":m}), None => reply("Незавершённых дел нет.") });
        }
        if t == "я закончил" { self.memo = None; self.replacement = None; return Ok(reply("Текущее дело закрыто.")); }
        if matches!(t.as_str(), "отмена" | "стоп" | "не надо") { self.recording=false; return Ok(json!({"handled":true,"close_window":true,"reply":"Окно продолжения закрыто."})); }
        if t == "сколько осталось" || t == "сколько осталось на таймере" { return Ok(json!({"handled":true,"timer":{"action":"status"}})); }
        if matches!(t.as_str(), "отмени таймер" | "отмена таймера" | "отмени") { return Ok(json!({"handled":true,"timer":{"action":"cancel"},"close_window":true})); }
        if let Some(body) = t.strip_prefix("добавь ") {
            if negative_number(raw) {return Err(err("Длительность должна быть положительной."));}
            if let Some(seconds) = duration(body.strip_suffix(" к таймеру").unwrap_or(body), true) { return Ok(json!({"handled":true,"timer":{"action":"add","seconds":seconds}})); }
        }
        if let Some(body) = t.strip_prefix("нет на ") {
            if negative_number(raw) {return Err(err("Длительность должна быть положительной."));}
            return duration(body, true).map(|seconds| json!({"handled":true,"timer":{"action":"correct","seconds":seconds}})).ok_or_else(|| err("Укажите новую длительность таймера."));
        }
        if let Some(name) = t.strip_prefix("назови это ") {
            let run = self.runs.last().filter(|r| now().saturating_sub(r.at) <= 90_000 && r.steps.iter().all(|s|s.status=="success")).cloned().ok_or_else(||err("Сначала успешно запустите сценарий."))?;
            if !valid_name(name) { return Err(err("Это имя занято встроенной командой. Выберите другое.")); }
            if self.collision(name, "").is_some() {
                self.new_draft(name, run.steps.iter().map(|s|s.step.clone()).collect())?;
                return Ok(json!({"handled":true,"ui":"draft","collision":true,"reply":"Имя уже занято. Выберите другое или явно замените команду."}));
            }
            let id = self.id("cmd"); self.commands.push(Command { id, name: key(name), steps: run.steps.into_iter().map(|s|s.step).collect(), active:true, revision:1 });
            return Ok(reply("Запомнил."));
        }
        let (lookup, over) = if let Some((name, tail)) = t.rsplit_once(" на ") {
            if self.commands.iter().any(|c| c.active && key(&c.name)==name) { if negative_number(raw) {return Err(err("Длительность должна быть положительной."));} (name, Some(duration(tail, true).ok_or_else(||err("Укажите длительность от секунды до 24 часов."))?)) } else { (t.as_str(), None) }
        } else { (t.as_str(), None) };
        if let Some(c) = self.commands.iter().find(|c| c.active && key(&c.name)==lookup) { return self.start(&c.id.clone(), false, over); }
        // Ready-фразы оставлены точными: отложенные планы не выполняются сразу.
        let study = ["я собираюсь учиться", "собираюсь учиться", "учиться", "учеба"];
        for prefix in study {
            if t == prefix || t.starts_with(&format!("{prefix} на ")) || t.starts_with(&format!("{prefix} давай на ")) {
                if negative_number(raw) {return Err(err("Длительность должна быть положительной."));}
                let tail = t.strip_prefix(prefix).unwrap().trim().strip_prefix("давай ").unwrap_or(t.strip_prefix(prefix).unwrap().trim());
                let seconds = if tail.is_empty() { None } else { Some(duration(tail.strip_prefix("на ").unwrap_or(tail), true).ok_or_else(||err("Укажите время учёбы, например сорок минут."))?) };
                self.ensure_builtin("builtin.study", "Учёба", vec![Step::Timer{seconds:2400}, Step::Open{app:None,query:String::new(),binding:"study".into()}]);
                return self.start("builtin.study", false, seconds);
            }
        }
        if ["я собираюсь в дорогу", "собираюсь в дорогу", "в дорогу", "дорога"].contains(&t.as_str()) {
            self.ensure_builtin("builtin.travel", "В дорогу", vec![Step::Maps{app:None,address:String::new(),binding:"home".into()}]);
            return self.start("builtin.travel", false, None);
        }
        if let Some(name) = t.strip_prefix("удали команду ") {
            if let Some(id) = self.commands.iter().find(|c| key(&c.name)==name).map(|c| c.id.clone()) { self.remove_command(&id); return Ok(reply("Команда удалена.")); }
        }
        Ok(json!({"handled":false}))
    }
    fn ensure_builtin(&mut self, id: &str, name: &str, steps: Vec<Step>) {
        if !self.removed_builtins.iter().any(|removed| removed == id) && !self.commands.iter().any(|c| c.id==id) { self.commands.push(Command{id:id.into(),name:name.into(),steps,active:true,revision:1}); }
    }
    fn remove_command(&mut self, id: &str) {
        if id.starts_with("builtin.") && !self.removed_builtins.iter().any(|removed| removed == id) {
            self.removed_builtins.push(id.to_owned());
        }
        self.commands.retain(|c| c.id != id);
        if self.draft.as_ref().is_some_and(|d| d.id == id) { self.draft = None; self.recording = false; }
        for run in self.runs.iter_mut().filter(|r| r.command_id == id) {
            for step in run.steps.iter_mut().filter(|s| s.status != "success") {
                step.status = "skipped".into(); step.detail = "Сценарий удалён.".into();
            }
            run.learning.invalidate();
        }
        self.forget_command_learning(id);
    }
    fn apply(&mut self, v: Value) -> Result<Value, String> {
        self.learning.context.update(&v);
        if let Some(result) = self.learning_operation(&v)? { return Ok(result); }
        match text(&v,"op") {
            "state" => Ok(self.state()),
            "probe" => Ok(self.probe_result(text(&v,"text"))),
            "recover" => { for r in &mut self.runs {for s in &mut r.steps {if s.status=="running" {s.status="failed".into();s.detail="Выполнение прервано. Проверьте результат перед повтором.".into();}}} Ok(self.state()) },
            "voice" => self.voice(text(&v,"text"), serde_json::from_value(v["app"].clone()).ok()),
            "migrate" => {
                if !self.migrated {
                    let commands: Vec<Command> = serde_json::from_value(v["commands"].clone()).map_err(|_|err("Ошибка миграции команд."))?;
                    for c in &commands { validate(&c.steps,true)?; }
                    for c in commands { if !self.commands.iter().any(|x| key(&x.name)==key(&c.name)) { self.commands.push(c); } }
                    self.migrated = true;
                }
                self.ensure_builtin("builtin.study", "Учёба", vec![Step::Timer{seconds:2400},Step::Open{app:None,query:String::new(),binding:"study".into()}]);
                self.ensure_builtin("builtin.travel", "В дорогу", vec![Step::Maps{app:None,address:String::new(),binding:"home".into()}]);
                Ok(self.state())
            },
            "draft_new" => { self.recording=false; self.new_draft(text(&v,"name"), vec![]) },
            "draft_cancel" => { self.draft=None; self.recording=false; Ok(reply("Черновик отменён.")) },
            "draft_save" => {
                let steps: Vec<Step> = serde_json::from_value(v["steps"].clone()).map_err(|_|err("Неизвестные шаги или параметры."))?; validate(&steps,true)?;
                let name = key(text(&v,"name")); if !valid_scenario_name(&name, &steps) {return Err(err("Выберите другое имя."));}
                let mut d = self.draft.clone().ok_or_else(||err("Черновик закрыт."))?;
                if v["replace"].as_bool()==Some(true) {
                    if let Some(old)=self.collision(&name,&d.id) { if old.id.starts_with("builtin.") {return Err(err("Встроенный режим заменить нельзя."));} d.id=old.id.clone(); }
                }
                d.revision+=1; d.name=name; d.steps=steps; self.draft=Some(d); self.recording=false;
                let saved=self.commit_verified_demo();let mut state=self.state();state["saved_without_test"]=json!(saved);Ok(state)
            },
            "edit" => {
                let c=self.commands.iter().find(|c|c.id==text(&v,"id") && !c.id.starts_with("builtin.")).cloned().ok_or_else(||err("Команда не найдена."))?;
                self.draft=Some(c); self.recording=false; Ok(self.state())
            },
            "start" => {
                let id = text(&v, "id");
                if v["shortcut"].as_bool() == Some(true) && self.commands.iter().any(|c| c.id == id &&
                    c.steps.iter().any(|step| matches!(step, Step::Tap { .. }))) {
                    return Err(err("Подтвердите запуск сценария с нажатиями."));
                }
                self.start(id, v["testing"].as_bool().unwrap_or(false),
                    v["seconds"].as_u64().and_then(|n| u32::try_from(n).ok()))
            },
            "next" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                if run.steps.iter().any(|s|matches!(s.status.as_str(),"running"|"failed"|"select")) {return Ok(json!({"done":true}));}
                if let Some((i,s))=run.steps.iter_mut().enumerate().find(|(_,s)|s.status=="waiting") { s.status="running".into(); return Ok(json!({"index":i,"step":s.step})); }
                Ok(json!({"done":true}))
            },
            "pause_for_app" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                let s=run.steps.get_mut(v["index"].as_u64().unwrap_or(99) as usize).ok_or_else(||err("Шаг не найден."))?;
                if s.status!="waiting" || matches!(s.step,Step::Timer{..}|Step::Tap{..}) {return Err(err("Выбор приложения недоступен."));}
                s.status="select".into();s.detail="Выберите приложение. Действия ещё не выполнялись.".into();Ok(self.state())
            },
            "cancel_run" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                for step in run.steps.iter_mut().filter(|s| s.status != "success") {
                    step.status="skipped".into();step.detail="Выбор отменён. Шаг не выполнен.".into();
                }
                run.learning.invalidate();
                Ok(json!({"handled":true,"close_window":true,"reply":"Выбор отменён. Успешные шаги сохранены."}))
            },
            "select" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                let s=run.steps.get_mut(v["index"].as_u64().unwrap_or(99) as usize).ok_or_else(||err("Шаг не найден."))?;
                if s.status!="select" {return Err(err("Выбор уже завершён."));}
                let app:App=serde_json::from_value(v["app"].clone()).map_err(|_|err("Выберите приложение."))?;if !app_valid(&app){return Err(err("Некорректное приложение."));}
                match &mut s.step {Step::Open{app:a,..}|Step::Maps{app:a,..}=>*a=Some(app),_=>return Err(err("Этот шаг не открывает приложение."))}
                s.status="waiting".into();s.detail=String::new();
                if let Some(p)=&mut run.learning.alias {p.remember=true;p.asked=true;}
                Ok(json!({"handled":true,"run_id":run.id}))
            },
            "bind" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                let i=v["index"].as_u64().unwrap_or(99) as usize;
                let s=run.steps.get_mut(i).ok_or_else(||err("Шаг не найден."))?;
                if s.status!="running" {return Err(err("Этот шаг сейчас не выполняется."));}
                let app: App=serde_json::from_value(v["app"].clone()).map_err(|_|err("Выберите приложение."))?;
                if !app_valid(&app) {return Err(err("Некорректное приложение."));}
                match &mut s.step { Step::Open{app:a,..}|Step::Maps{app:a,..}=>*a=Some(app),_=>return Err(err("Таймеру приложение не нужно.")) }
                Ok(json!({"ok":true}))
            },
            "result" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                let i=v["index"].as_u64().unwrap_or(99) as usize;
                let s=run.steps.get_mut(i).ok_or_else(||err("Шаг не найден."))?;
                if s.status!="running" {return Err(err("Устаревший результат шага."));}
                let success=v["ok"].as_bool()==Some(true);
                s.status=if success {"success"} else {"failed"}.into(); s.detail=text(&v,"detail").chars().take(2000).collect(); s.data=v["data"].clone();
                if !success {for next in run.steps.iter_mut().skip(i+1) {next.status="skipped".into();}}
                let complete=run.steps.iter().all(|s|s.status=="success");
                if complete {run.at=now();}
                if complete && run.testing {
                    let d=self.draft.as_ref().filter(|d|d.id==run.command_id && d.revision==run.revision).cloned().ok_or_else(||err("Черновик изменился. Проверьте заново."))?;
                    let mut c=d; c.active=true; keep_app_choices(&mut c.steps, &run.steps);
                    self.commands.retain(|x|x.id!=c.id); self.commands.push(c); self.draft=None;
                } else if complete {
                    if let Some(c) = self.commands.iter_mut().find(|c| c.id == run.command_id && c.revision == run.revision && !c.id.starts_with("builtin.")) {
                        keep_app_choices(&mut c.steps, &run.steps);
                    }
                }
                let result = json!({"complete":complete,"run":run});
                if complete { self.learn_from_run(text(&v,"run_id"))?; }
                Ok(result)
            },
            "retry" => {
                let run=self.runs.iter_mut().find(|r|r.id==text(&v,"run_id")).ok_or_else(||err("Запуск не найден."))?;
                let i=run.steps.iter().position(|s|s.status=="failed").ok_or_else(||err("Ошибочного шага нет."))?;
                if matches!(run.steps[i].step,Step::Timer{..}|Step::Tap{..}) {return Err(err("Запустите сценарий заново."));}
                let app: App=serde_json::from_value(v["app"].clone()).map_err(|_|err("Выберите другое приложение."))?; if !app_valid(&app) {return Err(err("Некорректное приложение."));}
                match &mut run.steps[i].step {Step::Open{app:a,..}|Step::Maps{app:a,..}=>*a=Some(app.clone()),_=>unreachable!()}
                if run.testing { if let Some(d)=self.draft.as_mut().filter(|d|d.id==run.command_id && d.revision==run.revision) { match &mut d.steps[i] {Step::Open{app:a,..}|Step::Maps{app:a,..}=>*a=Some(app),_=>{}} } }
                run.steps[i].status="waiting".into();
                if let Some(p)=&mut run.learning.alias {p.remember=true;p.asked=true;}
                Ok(json!({"handled":true,"run_id":run.id}))
            },
            "rename" => {
                let id=text(&v,"id"); let name=key(text(&v,"name"));
                let steps = &self.commands.iter().find(|c| c.id == id).ok_or_else(|| err("Команда не найдена."))?.steps;
                if !valid_scenario_name(&name, steps) {return Err(err("Выберите другое имя."));}
                if self.collision(&name,id).is_some() {return Err(err("Имя занято. Переименуйте или откройте редактор для явной замены."));}
                let c=self.commands.iter_mut().find(|c|c.id==id && !c.id.starts_with("builtin.")).ok_or_else(||err("Команда не найдена."))?; c.name=name; c.revision+=1; Ok(self.state())
            },
            "delete" => {self.remove_command(text(&v,"id")); Ok(self.state())},
            "export" => {
                let c=self.commands.iter().find(|c|c.id==text(&v,"id")).ok_or_else(||err("Команда удалена."))?;
                let steps: Vec<Value> = c.steps.iter().map(|step| match step {
                    Step::Timer { seconds } => Ok(json!({"kind":"timer","seconds":seconds})),
                    Step::Open { .. } => Ok(json!({"kind":"open"})),
                    Step::Maps { .. } => Ok(json!({"kind":"maps"})),
                    Step::Tap { .. } => Err(err("Сценарий с нажатиями привязан к приложениям на этом телефоне.")),
                }).collect::<Result<_, _>>()?;
                Ok(json!({"format":"jarvis-free-command","version":1,"name":c.name,"steps":steps}))
            },
            "import" => {
                #[derive(Deserialize)] #[serde(deny_unknown_fields)] struct File { format:String, version:u32, name:String, steps:Vec<Portable> }
                #[derive(Deserialize)] #[serde(tag="kind",rename_all="snake_case",deny_unknown_fields)] enum Portable {Timer{seconds:u32},Open,Maps}
                for s in v["file"]["steps"].as_array().ok_or_else(||err("Нет списка шагов."))? {
                    let fields=s.as_object().ok_or_else(||err("Некорректный шаг."))?;
                    if fields.keys().any(|k| k!="kind" && !(text(s,"kind")=="timer" && k=="seconds")) {return Err(err("Файл содержит неизвестные или личные параметры."));}
                }
                let file:File=serde_json::from_value(v["file"].clone()).map_err(|_|err("Файл содержит неизвестные шаги или параметры."))?;
                if file.format!="jarvis-free-command" || file.version!=1 {return Err(err("Версия формата не поддерживается."));}
                let steps=file.steps.into_iter().map(|s|match s {Portable::Timer{seconds}=>Step::Timer{seconds},Portable::Open=>Step::Open{app:None,query:String::new(),binding:String::new()},Portable::Maps=>Step::Maps{app:None,address:String::new(),binding:String::new()}}).collect::<Vec<_>>();
                validate(&steps,false)?; self.recording=false; self.new_draft(&file.name,steps)
            },
            "later_add" => {let body=text(&v,"text").trim(); if body.is_empty()||body.len()>16000 {return Err(err("Текст пустой или слишком длинный."));} let id=self.id("later"); self.later.push(Later{id,text:body.into(),at:now()}); if self.later.len()>100 {self.later.remove(0);} Ok(reply("Сохранено на потом."))},
            "later_delete" => {self.later.retain(|x|x.id!=text(&v,"id"));Ok(self.state())},
            "memo_replace" => {if v["accept"].as_bool()==Some(true) {self.memo=self.replacement.take().or(self.memo.take());} else {self.replacement=None;} Ok(self.state())},
            _ => Err(err("Неизвестная операция.")),
        }
    }
}

pub fn request(dir: &str, raw: &str) -> String {
    let mut cache=CACHE.lock().unwrap_or_else(|e|e.into_inner());
    let result=(|| -> Result<Value,String> {
        if raw.len()>64*1024 {return Err(err("Запрос слишком большой."));}
        let v:Value=serde_json::from_str(raw).map_err(|_|err("Некорректный JSON."))?;
        let path=Path::new(dir).join("free-personal-v1.json");
        if cache.as_ref().is_none_or(|(loaded,_)| loaded!=dir) {
            let mut store=match fs::read_to_string(&path) {Ok(s)=>serde_json::from_str::<Store>(&s).map_err(|_|err("Не удалось прочитать команды. Данные сохранены для восстановления."))?,Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Store::default(),Err(_)=>return Err(err("Не удалось прочитать хранилище."))};
            if store.schema_version>2 {return Err(err("Хранилище создано более новой версией Jarvis. Данные сохранены."));}
            for c in &store.commands {store.learning.command_origins.entry(c.id.clone()).or_insert_with(||"user".into());}
            store.schema_version=2;
            store.learning.rebuild();
            *cache=Some((dir.into(),store));
        }
        let current=&cache.as_ref().unwrap().1;
        if text(&v,"op")=="state" {return Ok(current.state());}
        if text(&v,"op")=="learning_state" {return Ok(current.learning.state());}
        if text(&v,"op")=="probe" {return Ok(current.probe_result(text(&v,"text")));}
        if text(&v,"op")=="resolve" {return current.resolve_learning(&v);}
        // Work on a copy: neither a failed operation nor a failed fsync publishes partial state.
        let mut store=current.clone();
        let out=store.apply(v.clone())?;
        if !["export","probe"].contains(&text(&v,"op")) && out["handled"].as_bool()!=Some(false) {
            fs::create_dir_all(dir).map_err(|_|err("Не удалось сохранить команды."))?;
            let tmp=path.with_extension("tmp");
            let mut f=fs::File::create(&tmp).map_err(|_|err("Не удалось сохранить команды."))?;
            f.write_all(serde_json::to_string(&store).unwrap().as_bytes()).and_then(|_|f.sync_all()).and_then(|_|fs::rename(&tmp,&path)).map_err(|_|err("Не удалось сохранить команды."))?;
            *cache=Some((dir.into(),store));
        }
        Ok(out)
    })();
    result.unwrap_or_else(|e|json!({"handled":true,"error":e,"reply":e})).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn store()->Store {Store::default()}
    fn timer(n:u32)->Step {Step::Timer{seconds:n}}
    fn open()->Step {Step::Open{app:Some(App{package:"app.notes".into(),label:"Notes".into()}),query:String::new(),binding:String::new()}}
    #[test]
    fn deleted_ready_modes_stay_deleted_after_reload_and_migration() {
        let mut s = store();
        s.apply(json!({"op":"migrate","commands":[]})).unwrap();
        s.commands.push(Command{id:"mine".into(),name:"репетиция".into(),steps:vec![timer(60)],active:true,revision:1});
        for id in ["builtin.study", "builtin.travel"] { s.apply(json!({"op":"delete","id":id})).unwrap(); }
        let mut restored: Store = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        restored.apply(json!({"op":"migrate","commands":[]})).unwrap();
        for phrase in ["учеба", "учиться на пять минут", "я собираюсь учиться", "в дорогу", "дорога", "я собираюсь в дорогу"] {
            assert!(restored.probe(phrase));
            assert!(restored.voice(phrase,None).is_err(), "{phrase}");
        }
        assert!(restored.runs.is_empty());
        assert_eq!(restored.commands.len(),1);
        assert!(restored.start("mine",false,None).is_ok());
    }
    #[test]
    fn deleting_ready_mode_cancels_waiting_run_and_only_its_learning() {
        let mut s = store();
        s.apply(json!({"op":"migrate","commands":[]})).unwrap();
        s.commands.push(Command{id:"mine".into(),name:"репетиция".into(),steps:vec![timer(60)],active:true,revision:1});
        s.apply(json!({"op":"duration_preference","command_id":"builtin.study","seconds":600})).unwrap();
        s.apply(json!({"op":"duration_preference","command_id":"mine","seconds":120})).unwrap();
        let run = s.start("builtin.study",false,None).unwrap()["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"delete","id":"builtin.study"})).unwrap();
        assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["done"],true);
        assert!(s.learning.rules.iter().all(|r|r.scope!="builtin.study"));
        assert!(s.learning.rules.iter().any(|r|r.scope=="mine"));
        assert!(s.start("builtin.travel",false,None).is_ok());
    }
    #[test] fn limits_and_order(){assert!(validate(&[open(),timer(60)],true).is_err());assert!(validate(&[open(),open()],true).is_err());assert!(validate(&[timer(0)],true).is_err());assert!(validate(&[timer(60),open()],true).is_ok());}
    #[test] fn recording_never_runs(){let mut s=store();s.voice("запиши команду Репетиция",None).unwrap();s.voice("таймер на двенадцать минут",None).unwrap();s.voice("открой диктофон",None).unwrap();let r=s.voice("готово",None).unwrap();assert_eq!(r["ui"],"draft");assert!(s.runs.is_empty());assert!(s.commands.is_empty());}
    #[test] fn empty_done_undo_cancel(){let mut s=store();s.voice("запиши команду Репетиция",None).unwrap();assert_eq!(s.voice("готово",None).unwrap()["listen"],true);s.voice("таймер на минуту",None).unwrap();s.voice("убери последний шаг",None).unwrap();assert!(s.draft.as_ref().unwrap().steps.is_empty());s.voice("отмена",None).unwrap();assert!(s.draft.is_none());}
    #[test] fn duration_whole_and_override(){assert_eq!(duration("пять минут",false),Some(300));assert_eq!(duration("сорок",true),Some(2400));assert_eq!(duration("не пять минут",false),None);assert_eq!(duration("пять минут потом позвони",false),None);let mut s=store();s.commands.push(Command{id:"x".into(),name:"репетиция".into(),steps:vec![timer(720),open()],active:true,revision:1});s.voice("Джарвис, репетиция на пять минут",None).unwrap();assert_eq!(s.runs[0].steps[0].step,timer(300));assert_eq!(s.commands[0].steps[0],timer(720));}
    #[test] fn import_rejects_unknown_and_private(){let mut s=store();for file in [json!({"format":"jarvis-free-command","version":2,"name":"a","steps":[]}),json!({"format":"jarvis-free-command","version":1,"name":"репетиция","steps":[{"kind":"shell"}]}),json!({"format":"jarvis-free-command","version":1,"name":"репетиция","steps":[{"kind":"maps","address":"home"}]})]{assert!(s.apply(json!({"op":"import","file":file})).is_err());}assert!(s.commands.is_empty());}
    #[test] fn export_has_no_apps_addresses_or_notes(){let mut s=store();s.commands.push(Command{id:"x".into(),name:"репетиция".into(),steps:vec![timer(720),open()],active:true,revision:1});let mut out=s.apply(json!({"op":"export","id":"x"})).unwrap();assert!(!out.to_string().contains("app.notes"));out["name"]=json!("копия");s.apply(json!({"op":"import","file":out})).unwrap();assert!(s.commands.len()==1);assert!(!s.draft.as_ref().unwrap().active);assert!(s.start(&s.draft.as_ref().unwrap().id.clone(),true,None).is_err());}
    #[test] fn verification_and_retry_only_failed_step(){let mut s=store();s.new_draft("репетиция",vec![timer(720),open()]).unwrap();let id=s.draft.as_ref().unwrap().id.clone();let run=s.start(&id,true,None).unwrap()["run_id"].as_str().unwrap().to_string();let next=s.apply(json!({"op":"next","run_id":run})).unwrap();assert_eq!(next["index"],0);s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true,"data":{"end":123}})).unwrap();s.apply(json!({"op":"next","run_id":run})).unwrap();s.apply(json!({"op":"result","run_id":run,"index":1,"ok":false})).unwrap();assert!(s.commands.is_empty());s.apply(json!({"op":"retry","run_id":run,"app":{"package":"other.notes","label":"Other"}})).unwrap();assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["index"],1);s.apply(json!({"op":"result","run_id":run,"index":1,"ok":true})).unwrap();assert!(s.commands[0].active);assert_eq!(s.runs[0].steps[0].data["end"],123);assert!(s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).is_err());}
    #[test] fn memo_and_later_are_separate(){let mut s=store();s.apply(json!({"op":"later_add","text":"https://example.com"})).unwrap();s.voice("Запомни, на чём я остановился: проверил микрофон",None).unwrap();s.voice("Запомни, на чём я остановился: дальше Bluetooth",None).unwrap();assert!(s.memo.as_ref().unwrap().text.contains("микрофон"));assert!(s.replacement.is_some());s.voice("я закончил",None).unwrap();assert!(s.memo.is_none());assert_eq!(s.later.len(),1);}
    #[test] fn rename_keeps_id_delete_disables_shortcut(){let mut s=store();s.commands.push(Command{id:"x".into(),name:"репетиция".into(),steps:vec![timer(720)],active:true,revision:1});s.apply(json!({"op":"rename","id":"x","name":"подготовка"})).unwrap();assert!(s.start("x",false,None).is_ok());s.apply(json!({"op":"delete","id":"x"})).unwrap();assert!(s.start("x",false,None).is_err());}
    #[test] fn selection_before_timer_does_not_claim_any_action(){let mut s=store();s.ensure_builtin("builtin.study","Учёба",vec![timer(2400),Step::Open{app:None,query:String::new(),binding:"study".into()}]);let run=s.start("builtin.study",false,None).unwrap()["run_id"].as_str().unwrap().to_owned();s.apply(json!({"op":"pause_for_app","run_id":run,"index":1})).unwrap();assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["done"],true);assert_eq!(s.runs[0].steps[0].status,"waiting");s.apply(json!({"op":"select","run_id":run,"index":1,"app":{"package":"notes.app","label":"Notes"}})).unwrap();assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["index"],0);}
    #[test] fn negative_voice_duration_is_rejected(){let mut s=store();assert!(s.voice("учиться на -5 минут",None).is_err());assert!(s.voice("добавь -5 минут",None).is_err());assert!(parse_step("таймер на -5 минут").is_err());assert!(s.runs.is_empty());}
    #[test] fn repeated_import_requires_a_new_name_or_explicit_replace(){let mut s=store();s.commands.push(Command{id:"x".into(),name:"репетиция".into(),steps:vec![timer(720)],active:true,revision:1});s.new_draft("репетиция",vec![timer(300)]).unwrap();let id=s.draft.as_ref().unwrap().id.clone();assert_eq!(s.start(&id,true,None).unwrap()["collision"],true);assert_eq!(s.commands[0].steps[0],timer(720));s.apply(json!({"op":"draft_save","name":"репетиция","steps":[{"kind":"timer","seconds":300}],"replace":true})).unwrap();assert_eq!(s.draft.as_ref().unwrap().id,"x");assert_eq!(s.commands[0].steps[0],timer(720));}
    #[test] fn disk_migration_is_idempotent_and_keeps_legacy_duration(){let dir=std::env::temp_dir().join(format!("jarvis-personal-test-{}-{}",std::process::id(),now()));let d=dir.to_str().unwrap();let old=json!({"id":"legacy-x","name":"сессия","steps":[{"kind":"timer","seconds":2400},{"kind":"open","binding":"study"}],"active":true,"revision":1});let result:Value=serde_json::from_str(&request(d,&json!({"op":"migrate","commands":[old]}).to_string())).unwrap();assert_eq!(result["commands"].as_array().unwrap().len(),3);let again:Value=serde_json::from_str(&request(d,&json!({"op":"migrate","commands":[]}).to_string())).unwrap();assert_eq!(again["commands"].as_array().unwrap().len(),3);let run:Value=serde_json::from_str(&request(d,&json!({"op":"voice","text":"сессия"}).to_string())).unwrap();assert!(run["run_id"].is_string());let state:Value=serde_json::from_str(&request(d,r#"{"op":"state"}"#)).unwrap();assert_eq!(state["runs"][0]["steps"][0]["step"]["seconds"],2400);fs::remove_file(dir.join("free-personal-v1.json")).unwrap();fs::remove_dir(dir).unwrap();}
    #[test] fn corrupt_store_is_not_overwritten(){let dir=std::env::temp_dir().join(format!("jarvis-personal-corrupt-{}-{}",std::process::id(),now()));fs::create_dir_all(&dir).unwrap();let path=dir.join("free-personal-v1.json");fs::write(&path,"broken").unwrap();let result:Value=serde_json::from_str(&request(dir.to_str().unwrap(),r#"{"op":"later_add","text":"hello"}"#)).unwrap();assert!(result["error"].is_string());assert_eq!(fs::read_to_string(&path).unwrap(),"broken");fs::remove_file(path).unwrap();fs::remove_dir(dir).unwrap();}
    #[test]
    fn repaired_app_is_saved_without_persisting_run_duration() {
        let mut s = store();
        s.commands.push(Command { id: "x".into(), name: "репетиция".into(), steps: vec![timer(720), open()], active: true, revision: 1 });
        let run = s.start("x", false, Some(300)).unwrap()["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run})).unwrap();
        s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true,"data":{"end":123}})).unwrap();
        s.apply(json!({"op":"next","run_id":run})).unwrap();
        s.apply(json!({"op":"result","run_id":run,"index":1,"ok":false})).unwrap();
        s.apply(json!({"op":"retry","run_id":run,"app":{"package":"other.recorder","label":"Recorder"}})).unwrap();
        assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["index"], 1);
        s.apply(json!({"op":"result","run_id":run,"index":1,"ok":true})).unwrap();
        assert_eq!(s.commands[0].steps[0], timer(720));
        assert_eq!(s.runs[0].steps[0].data["end"], 123);
        s.start("x", false, None).unwrap();
        assert_eq!(s.runs[1].steps[0].step, timer(720));
        assert!(matches!(&s.runs[1].steps[1].step, Step::Open { app: Some(app), .. } if app.package == "other.recorder"));
    }
    #[test]
    fn verified_draft_keeps_app_selected_during_preflight() {
        let mut s = store();
        s.new_draft("репетиция", vec![timer(720), open()]).unwrap();
        let id = s.draft.as_ref().unwrap().id.clone();
        let run = s.start(&id, true, None).unwrap()["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"pause_for_app","run_id":run,"index":1})).unwrap();
        s.apply(json!({"op":"select","run_id":run,"index":1,"app":{"package":"new.recorder","label":"Recorder"}})).unwrap();
        for i in 0..2 {
            s.apply(json!({"op":"next","run_id":run})).unwrap();
            s.apply(json!({"op":"result","run_id":run,"index":i,"ok":true})).unwrap();
        }
        assert!(s.draft.is_none());
        assert!(matches!(&s.commands[0].steps[1], Step::Open { app: Some(app), .. } if app.package == "new.recorder"));
    }

    #[test]
    fn explicit_alias_is_learned_only_after_successful_manual_choice() {
        let mut s = store();
        let context = json!({"interaction":"i-1","session":"s-1","day":"2026-12-09","ambiguous":false,"temporary":false,"automated":false});

        let asked = s.apply(json!({"op":"voice","text":"открой студию","context":context.clone()})).unwrap();
        assert_eq!(asked["resolve_app"], "студию");
        let chosen = s.apply(json!({"op":"app_choice","app":{"package":"recorder.app","label":"Диктофон"},"source":"manual","remember":true,"context":context.clone()})).unwrap();
        let run_id = chosen["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run_id})).unwrap();
        s.apply(json!({"op":"result","run_id":run_id,"index":0,"ok":true,"context":context.clone()})).unwrap();

        let state = s.learning.state();
        assert_eq!(state["rules"].as_array().unwrap().len(), 1);
        assert_eq!(state["observation_count"], 0);

        // The next invocation resolves locally without asking for the app again.
        let replay = s.apply(json!({"op":"voice","text":"открой студию","context":context})).unwrap();
        assert!(replay["run_id"].is_string());
    }

    #[test]
    fn explicit_nominative_alias_matches_accusative_command() {
        let mut s = store();
        let context = json!({"interaction":"i-4","session":"s-4","day":"2026-12-09","ambiguous":false,"temporary":false,"automated":false});
        let asked = s.apply(json!({"op":"voice","text":"запомни что студия это диктофон","context":context.clone()})).unwrap();
        assert_eq!(asked["resolve_app"], "диктофон");
        let chosen = s.apply(json!({"op":"app_choice","app":{"package":"recorder.app","label":"Диктофон"},"source":"resolved","context":context.clone()})).unwrap();
        let run_id = chosen["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run_id})).unwrap();
        s.apply(json!({"op":"result","run_id":run_id,"index":0,"ok":true,"context":context})).unwrap();
        let question = s.apply(json!({"op":"voice","text":"открой студию"})).unwrap();
        assert_eq!(question["listen"],true);
        let confirmation=s.apply(json!({"op":"voice","text":"да и запомни"})).unwrap();
        let run=confirmation["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run})).unwrap();
        s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).unwrap();
        let replay=s.apply(json!({"op":"voice","text":"открой студию"})).unwrap();
        assert!(replay["run_id"].is_string(),"{replay}");
    }

    #[test]
    fn ambiguous_asr_and_automatic_choice_never_create_positive_observations() {
        let mut s = store();
        let ambiguous = json!({"interaction":"i-2","session":"s-2","day":"2026-12-09","ambiguous":true,"temporary":false,"automated":false});
        let asked = s.apply(json!({"op":"voice","text":"открой студия","context":ambiguous.clone()})).unwrap();
        assert_eq!(asked["resolve_app"], "студия");
        let chosen = s.apply(json!({"op":"app_choice","app":{"package":"recorder.app","label":"Диктофон"},"source":"manual","context":ambiguous.clone()})).unwrap();
        let run_id = chosen["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run_id})).unwrap();
        s.apply(json!({"op":"result","run_id":run_id,"index":0,"ok":true,"context":ambiguous})).unwrap();
        assert_eq!(s.learning.state()["observation_count"], 0);

        let normal = json!({"interaction":"i-3","session":"s-3","day":"2026-12-09","ambiguous":false,"temporary":false,"automated":false});
        let automatic = s.apply(json!({"op":"voice","text":"открой диктофон","context":normal})).unwrap();
        assert_eq!(automatic["resolve_app"], "диктофон");
        let chosen = s.apply(json!({"op":"app_choice","app":{"package":"recorder.app","label":"Диктофон"},"source":"resolved","context":normal})).unwrap();
        let run_id = chosen["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run_id})).unwrap();
        s.apply(json!({"op":"result","run_id":run_id,"index":0,"ok":true,"context":normal})).unwrap();
        let saved=serde_json::to_value(&s.learning).unwrap();
        assert!(saved["observations"].as_array().unwrap().iter().all(|o|o["kind"]!="alias"));
        assert!(s.learning.rules.is_empty());
        assert!(s.learning.proposals.is_empty());
    }

    #[test]
    fn demonstration_allows_deletion_but_not_reordering_or_new_steps() {
        let verified = vec![timer(60), open()];
        assert!(learning::verified_subset(&[timer(60)], &verified));
        assert!(learning::verified_subset(&verified, &verified));
        assert!(!learning::verified_subset(&[open(), timer(60)], &verified));
        assert!(!learning::verified_subset(&[timer(60), timer(60)], &verified));
        assert!(!learning::verified_subset(&[timer(120)], &verified));
    }

    #[test]
    fn completed_run_keeps_its_context_when_a_later_request_is_ambiguous() {
        let mut s = store();
        s.commands.push(Command { id:"x".into(), name:"репетиция".into(), steps:vec![timer(720)], active:true, revision:1 });
        let normal = json!({"interaction":"i-5","session":"s-5","day":"2026-12-09","ambiguous":false,"temporary":false,"automated":false});
        let run = s.apply(json!({"op":"start","id":"x","seconds":300,"context":normal})).unwrap()["run_id"].as_str().unwrap().to_owned();
        s.apply(json!({"op":"next","run_id":run})).unwrap();
        // This changes only the store's current request context, not the run.
        s.apply(json!({"op":"learning_settings","mode":"suggest","context":{"ambiguous":true,"temporary":false,"automated":false}})).unwrap();
        s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).unwrap();
        assert_eq!(s.learning.state()["observation_count"], 1);
    }
}
