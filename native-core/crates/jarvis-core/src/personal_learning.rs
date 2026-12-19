//! Local, explainable learning. The personal store is the sole writer and transaction boundary.
use super::*;
use std::collections::{HashMap, HashSet};

const HISTORY_MS: u64 = 30 * 86_400_000;
const MAX_OBSERVATIONS: usize = 2_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Context {
    pub interaction: String,
    pub session: String,
    pub day: String,
    pub ambiguous: bool,
    pub temporary: bool,
    pub automated: bool,
    pub bluetooth: Option<Vec<String>>,
}
impl Context {
    pub fn update(&mut self, v: &Value) {
        if let Some(c) = v.get("context") {
            *self = serde_json::from_value(c.clone()).unwrap_or_default();
        } else if matches!(text(v, "op"), "voice" | "start" | "app_choice" | "alias_replace" | "tool_observation" | "timer_feedback") {
            *self = Self::default();
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Condition {
    pub device_id: String,
    pub label: String,
}
impl Condition {
    fn matches(&self, c: &Context) -> bool {
        c.bluetooth.as_ref().is_some_and(|ids| ids.contains(&self.device_id))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Rule {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub value: Value,
    pub condition: Option<Condition>,
    pub source: String,
    pub confirmations: usize,
    pub version: u64,
    pub active: bool,
    pub previous: Vec<RuleVersion>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct RuleVersion {
    value: Value,
    condition: Option<Condition>,
    source: String,
    confirmations: usize,
    active: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Observation {
    event: String,
    interaction: String,
    run: String,
    step: usize,
    session: String,
    day: String,
    at: u64,
    kind: String,
    scope: String,
    value: Value,
    source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Proposal {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub value: Value,
    pub evidence: usize,
    pub total: usize,
    pub explanation: String,
    pub status: String,
    pub later_until: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct AliasRequest {
    phrase: String,
    query: String,
    pub(super) remember: bool,
    pub(super) asked: bool,
    candidate: Option<App>,
    at: u64,
    context: Context,
    #[serde(default)] replacing_rule: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct RunLearning {
    #[serde(default)] context: Context,
    #[serde(default)] pub(super) alias: Option<AliasRequest>,
    #[serde(default)] source: String,
    #[serde(default)] explicit_duration: bool,
    #[serde(default)] pub(super) reason: String,
}
impl RunLearning {
    pub(super) fn invalidate(&mut self) { self.context.temporary = true; }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Demonstration {
    pub name: String,
    pub steps: Vec<Step>,
    events: Vec<String>,
    pub recording: bool,
    #[serde(default)] pub started_at: u64,
    pub verified_steps: Vec<Step>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Learning {
    pub mode: String,
    pub auto_aliases: bool,
    pub auto_durations: bool,
    pub speak_suggestions: bool,
    pub rules: Vec<Rule>,
    observations: Vec<Observation>,
    pub proposals: Vec<Proposal>,
    suppressed: HashSet<String>,
    pub pending: Option<AliasRequest>,
    pub demonstration: Option<Demonstration>,
    pub last_explanation: String,
    pub last_run: String,
    #[serde(default)] pub last_change: String,
    #[serde(default)] pub legacy_aliases_migrated: bool,
    #[serde(default)] pub command_origins: HashMap<String, String>,
    #[serde(default)] pub demo_draft: Option<String>,
    #[serde(default)] external_events: Vec<String>,
    #[serde(default)] automatic_evidence: HashMap<String, Vec<String>>,
    #[serde(skip)] pub context: Context,
    #[serde(skip)] aliases: HashMap<String, Vec<usize>>,
}
impl Default for Learning {
    fn default() -> Self {
        Self { mode: "suggest".into(), auto_aliases: false, auto_durations: false,
            speak_suggestions: false, rules: vec![], observations: vec![], proposals: vec![],
            suppressed: HashSet::new(), pending: None, demonstration: None,
            last_explanation: String::new(), last_run: String::new(), external_events: vec![],
            last_change: String::new(), legacy_aliases_migrated: false, command_origins: HashMap::new(), demo_draft: None,
            automatic_evidence: HashMap::new(),
            context: Context::default(), aliases: HashMap::new() }
    }
}

pub(super) fn normalize(s: &str) -> String {
    let s = s.trim().trim_matches(|c: char| c.is_ascii_punctuation() || matches!(c, '«' | '»' | '—'));
    let s = s.to_lowercase().replace('ё', "е");
    let s = s.strip_prefix("джарвис").filter(|tail| tail.starts_with(|c: char| !c.is_alphanumeric()))
        .map(|tail| tail.trim_start_matches(|c: char| c.is_whitespace() || c == ',')).unwrap_or(&s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn phrase_valid(s: &str) -> bool {
    (2..=64).contains(&s.chars().count()) && s.split_whitespace().count() <= 8 &&
        s.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-')
}

// Only user-confirmed spellings enter the exact-match index.
fn phrase_forms(phrase: &str) -> Vec<String> { vec![normalize(phrase)] }
fn proposal_key(kind: &str, scope: &str, value: &Value) -> String {
    let target=if kind=="alias" {value["app"]["package"].clone()} else {value.clone()};
    format!("{}:{}", scope_key(kind, scope), target)
}
fn same_target(kind: &str, a: &Value, b: &Value) -> bool {
    if kind == "alias" { a["app"]["package"] == b["app"]["package"] } else { a == b }
}
fn action_step(step: &Step) -> Step {
    match step {
        Step::Open { app, .. } => Step::Open { app: app.clone(), query: String::new(), binding: String::new() },
        _ => step.clone(),
    }
}
fn source_text(s: &str) -> &'static str {
    match s { "explicit" => "Ты сам попросил это запомнить.", "automatic" => "Это повторялось в твоих самостоятельных выборах.",
        "migrated" => "Это твоё название из предыдущей версии.", _ => "Ты подтвердил предложенное изменение." }
}
fn token(s: &str, word: &str) -> bool { s.split_whitespace().any(|w| w == word) }
fn open_phrase(raw: &str) -> Option<String> {
    let t = normalize(raw);
    let q = t.strip_prefix("открой ").or_else(|| t.strip_prefix("запусти "))?;
    if q.contains(" и ") || q.contains(" потом ") || q.contains(" через ") ||
        ["не", "без", "только", "сегодня", "всегда"].iter().any(|w| token(q, w)) { return None; }
    phrase_valid(q).then(|| q.to_owned())
}
fn fresh_action(t: &str) -> bool {
    let t = key(t);
    t.starts_with("нет на ") || matches!(t.split_whitespace().next().unwrap_or(""), "поставь"|"таймер"|"включи"|"выключи"|"позвони"|"отправь"|"напиши"|"прочитай"|"скажи"|"расскажи"|"какая"|"какой"|"сколько"|"найди"|"покажи"|"добавь"|"отмени")
}
fn scope_key(kind: &str, scope: &str) -> String { format!("{kind}:{scope}") }

impl Learning {
    pub fn state(&self) -> Value {
        json!({"mode":self.mode,"auto_aliases":self.auto_aliases,"auto_durations":self.auto_durations,
            "speak_suggestions":self.speak_suggestions,"rules":self.rules,
            "proposals":self.proposals.iter().filter(|p| p.status == "pending" && p.later_until <= now()).collect::<Vec<_>>(),
            "suppressed":self.suppressed,"pending":self.pending.as_ref().filter(|p|now().saturating_sub(p.at)<90_000),"demonstration":self.demonstration,
            "observation_count":self.observations.len(),"last_explanation":self.last_explanation,"last_change":self.last_change})
    }
    pub fn rebuild(&mut self) {
        self.prune();
        self.automatic_evidence.retain(|id, _| self.rules.iter().any(|r| &r.id == id && r.active && r.source == "automatic"));
        self.aliases.clear();
        for (i, rule) in self.rules.iter().enumerate().filter(|(_, r)| r.kind == "alias") {
            if let Some(forms) = rule.value["forms"].as_array() {
                for form in forms.iter().filter_map(Value::as_str) { self.aliases.entry(normalize(form)).or_default().push(i); }
            }
        }
    }
    fn prune(&mut self) {
        let cutoff = now().saturating_sub(HISTORY_MS);
        self.observations.retain(|o| o.at >= cutoff);
        let n = self.observations.len().saturating_sub(MAX_OBSERVATIONS);
        self.observations.drain(..n);
        if self.external_events.len() > MAX_OBSERVATIONS { self.external_events.drain(..self.external_events.len() - MAX_OBSERVATIONS); }
    }
    fn exact(&self, phrase: &str) -> Result<Option<&Rule>, String> {
        self.exact_for(phrase, &self.context)
    }
    fn exact_for(&self, phrase: &str, context: &Context) -> Result<Option<&Rule>, String> {
        let mut selected: Option<&Rule> = None;
        let mut conflict = false;
        for &index in self.aliases.get(phrase).into_iter().flatten() {
            let rule = &self.rules[index];
            if !rule.active || rule.condition.as_ref().is_some_and(|c| !c.matches(context)) {
                continue;
            }
            if let Some(previous) = selected {
                match rule.condition.is_some().cmp(&previous.condition.is_some()) {
                    std::cmp::Ordering::Less => continue,
                    std::cmp::Ordering::Equal => {
                        conflict |= !same_target("alias", &previous.value, &rule.value);
                        continue;
                    }
                    std::cmp::Ordering::Greater => conflict = false,
                }
            }
            selected = Some(rule);
        }
        if conflict {
            return Err(err("Какое приложение открыть? Есть два подходящих личных правила."));
        }
        Ok(selected)
    }
    fn closest_alias(&self, phrase: &str, limit: usize, applies: impl Fn(&Rule) -> bool) -> Option<&Rule> {
        let length = phrase.chars().count();
        let mut closest = None;
        let mut best = limit + 1;
        let mut tied = false;
        for (form, indices) in &self.aliases {
            if form.chars().count().abs_diff(length) > best.min(limit) {
                continue;
            }
            let distance = jarvis_brain::text::edit_distance(form, phrase);
            if distance > best || distance > limit {
                continue;
            }
            for &index in indices {
                if !applies(&self.rules[index]) {
                    continue;
                }
                if distance < best {
                    best = distance;
                    closest = Some(index);
                    tied = false;
                } else if closest != Some(index) {
                    tied = true;
                }
            }
        }
        if tied { None } else { closest.map(|index| &self.rules[index]) }
    }

    fn upsert(&mut self, id: String, kind: &str, scope: &str, value: Value, source: &str, count: usize, condition: Option<Condition>) {
        if let Some(r) = self.rules.iter_mut().find(|r| r.kind == kind && r.scope == scope && r.condition == condition) {
            r.previous.push(RuleVersion { value: r.value.clone(), condition: r.condition.clone(), source: r.source.clone(), confirmations: r.confirmations, active: r.active });
            if r.previous.len() > 8 { r.previous.remove(0); }
            r.value = value; r.source = source.into(); r.confirmations = count; r.version += 1; r.active = true;
        } else {
            self.rules.push(Rule { id, kind: kind.into(), scope: scope.into(), value, source: source.into(),
                condition, confirmations: count, version: 1, active: true, previous: vec![] });
        }
        self.rebuild();
    }
    fn forget_evidence(&mut self, kind: &str, scope: &str) {
        self.observations.retain(|o| o.kind != kind || o.scope != scope);
        self.proposals.retain(|p| p.kind != kind || p.scope != scope);
        self.automatic_evidence.retain(|id, _| self.rules.iter().any(|r| {
            &r.id == id && (r.kind != kind || r.scope != scope)
        }));
        self.suppressed.insert(scope_key(kind, scope));
    }

    fn clear_history(&mut self) {
        self.observations.clear();
        self.proposals.clear();
        self.external_events.clear();
        self.automatic_evidence.clear();
    }
}

impl Store {
    pub(super) fn pending_alias(&self) -> bool {
        self.learning.pending.as_ref().is_some_and(|p| now().saturating_sub(p.at) < 90_000)
    }
    pub(super) fn resolve_learning(&self, v: &Value) -> Result<Value, String> {
        if !matches!(text(v,"action"),""|"open") {return Ok(json!({"matched":false}));}
        let phrase=open_phrase(text(v,"text")).unwrap_or_else(||normalize(text(v,"text")));
        let context:Context=serde_json::from_value(v["context"].clone()).unwrap_or_default();
        Ok(match self.learning.exact_for(&phrase,&context)? {
            Some(r)=>json!({"matched":true,"known":true,"app":r.value["app"],"rule_id":r.id,"version":r.version,"needs_confirmation":context.ambiguous}),
            None=>json!({"matched":false,"known":self.learning.aliases.contains_key(&phrase)}),
        })
    }
    pub(super) fn learning_accepts(&self, raw: &str) -> bool {
        let t = normalize(raw);
        open_phrase(raw).is_some() || self.pending_alias() ||
            t.starts_with("запомни что ") || t.starts_with("запомни, что ") || t.starts_with("забудь ") ||
            t.starts_with("под ") && t.contains(" я теперь имею в виду ") ||
            t.starts_with("я покажу") || t.starts_with("запомни как ") || t == "запомни" || t.starts_with("теперь всегда ") || t.starts_with("сегодня ") || t.starts_with("только сегодня ") ||
            matches!(t.as_str(), "заверши показ" | "готово") && self.learning.demonstration.is_some()
            || t.starts_with("почему ты ") || matches!(t.as_str(), "чему ты научился" | "чему я научился" | "выключи обучение")
    }
    pub(super) fn run_learning(&self, explicit: bool, reason: String) -> RunLearning {
        RunLearning { context: self.learning.context.clone(), explicit_duration: explicit,
            source: if explicit { "manual" } else { "jarvis" }.into(),
            reason: if explicit { "Длительность указана в текущей команде.".into() } else { reason }, alias: None }
    }
    pub(super) fn learned_duration(&self, command: &str) -> Result<(Option<u32>, String), String> {
        let all = self.learning.rules.iter().filter(|r| r.active && r.kind == "duration" && r.scope == command);
        let mut conditional = vec![]; let mut general = vec![];
        for r in all { match &r.condition { Some(c) if c.matches(&self.learning.context) => conditional.push(r), None => general.push(r), _ => {} } }
        let rows = if conditional.is_empty() { general } else { conditional };
        if rows.len() > 1 && rows.iter().any(|r| r.value != rows[0].value) { return Err(err("На сколько поставить таймер? Подходят два разных предпочтения.")); }
        Ok(rows.first().map(|r| (r.value["seconds"].as_u64().map(|n| n as u32), format!("{} Версия предпочтения {}.", source_text(&r.source), r.version)))
            .unwrap_or((None, "Использовано обычное значение сценария.".into())))
    }
    pub(super) fn check_command_condition(&self, id: &str) -> Result<(), String> {
        if let Some(r) = self.learning.rules.iter().find(|r| r.active && r.kind == "command_condition" && r.scope == id) {
            if !r.condition.as_ref().is_some_and(|c| c.matches(&self.learning.context)) { return Err(err("Команда доступна только с выбранным Bluetooth-устройством. Его подключение сейчас не подтверждено.")); }
        }
        Ok(())
    }
    pub(super) fn forget_command_learning(&mut self, id: &str) {
        self.learning.rules.retain(|r| r.scope != id);
        self.learning.observations.retain(|r| r.scope != id);
        self.learning.proposals.retain(|p| p.scope != id);
        self.learning.command_origins.remove(id);
        self.learning.rebuild();
    }
    fn alias_run(&mut self, app: App, pending: AliasRequest, source: &str) -> Result<Value, String> {
        if !app_valid(&app) { return Err(err("Некорректное приложение.")); }
        let id = self.id("run");
        let reason = if source == "learned" {
            self.learning.exact(&normalize(&pending.phrase))?.map(|r| format!("«{}» открывает {}. {} Версия {}.", pending.phrase, app.label, source_text(&r.source), r.version))
                .unwrap_or_else(|| "Ты подтвердил приложение перед открытием.".into())
        } else { "Приложение выбрано в этом обращении.".into() };
        self.runs.push(Run { id: id.clone(), command_id: String::new(), name: format!("Открыть {}", app.label),
            steps: vec![RunStep { step: Step::Open { app: Some(app), query: pending.phrase.clone(), binding: String::new() },
                status: "waiting".into(), detail: String::new(), data: Value::Null }], testing: false, revision: 0, at: now(),
            learning: RunLearning { context: pending.context.clone(), alias: Some(pending), source: source.into(), reason, explicit_duration: false } });
        if self.runs.len() > 30 { self.runs.remove(0); }
        self.learning.pending = None;
        Ok(json!({"handled":true,"run_id":id}))
    }
    fn ask_alias(&mut self, phrase: String, query: String, remember: bool) -> Value {
        self.learning.pending = Some(AliasRequest { phrase, query: query.clone(), remember, asked: false,
            candidate: None, at: now(), context: self.learning.context.clone(), replacing_rule: None });
        json!({"handled":true,"resolve_app":query})
    }
    pub(super) fn learning_voice(&mut self, raw: &str) -> Result<Option<Value>, String> {
        if self.recording { return Ok(None); }
        let t = normalize(raw);
        if t.starts_with("почему ты ") {
            return Ok(Some(reply(if self.learning.last_explanation.is_empty() { "Ещё нет проверенного результата для объяснения." } else { &self.learning.last_explanation })));
        }
        if matches!(t.as_str(), "чему я научился" | "чему ты научился") { return Ok(Some(json!({"handled":true,"ui":"learning","reply":"Открываю личные навыки."}))); }
        if t == "выключи обучение" { self.learning.mode = "off".into(); self.learning.pending = None; return Ok(Some(reply("Сбор наблюдений выключен. Сохранённые команды доступны."))); }
        if let Some(p) = self.learning.pending.clone().filter(|p| now().saturating_sub(p.at) < 90_000) {
            let control = key(raw);
            let opening_answer = control.strip_prefix("открой ").or_else(|| control.strip_prefix("запусти "))
                .is_some_and(|q| q.contains("запомни это") && q.split("запомни это").next().is_some_and(|head| !head.trim().is_empty()));
            if matches!(control.as_str(), "отмена" | "отмени" | "нет" | "не надо" | "стоп") { self.learning.pending = None; return Ok(Some(json!({"handled":true,"close_window":true,"reply":"Выбор отменён."}))); }
            if matches!(control.as_str(), "да" | "да запомни" | "да и запомни") {
                if let Some(app) = p.candidate.clone() {
                    let mut p = p; p.remember |= control != "да";
                    // Saying yes to our suggested target is not an independent app choice.
                    p.context.ambiguous |= self.learning.context.ambiguous;
                    p.context.temporary |= self.learning.context.temporary;
                    p.context.automated |= self.learning.context.automated;
                    return self.alias_run(app, p, "suggested").map(Some);
                }
                return Ok(Some(json!({"handled":true,"listen":true,"ui":"learning","reply":"Назовите приложение или выберите его на экране."})));
            }
            if !self.learning_special(&t) && (!fresh_action(&control) || opening_answer) {
                let mut p = p;
                let q = control.trim_end_matches('.').replace(". и запомни это", "").replace(" и запомни это", "").replace(" запомни это", "");
                let q = q.strip_prefix("открой ").or_else(|| q.strip_prefix("запусти ")).unwrap_or(&q);
                p.remember |= t.contains("запомни"); p.query = q.trim().trim_matches('.').to_owned(); p.at = now(); p.asked = true;
                p.candidate=None;
                p.context.ambiguous |= self.learning.context.ambiguous;
                p.context.temporary |= self.learning.context.temporary;
                p.context.automated |= self.learning.context.automated;
                self.learning.pending = Some(p.clone());
                return Ok(Some(json!({"handled":true,"resolve_app":p.query})));
            }
            self.learning.pending = None;
        }
        if let Some(phrase) = t.strip_prefix("забудь слово ").or_else(|| t.strip_prefix("забудь ")) {
            let phrase = normalize(phrase.trim_matches(|c| matches!(c, '«' | '»' | '"')));
            let scopes: Vec<String> = self.learning.rules.iter().filter(|r| r.kind == "alias" &&
                r.value["forms"].as_array().is_some_and(|forms| forms.iter().any(|v| v.as_str() == Some(&phrase))))
                .map(|r| r.scope.clone()).collect();
            for scope in scopes.iter().chain(std::iter::once(&phrase)) { self.learning.rules.retain(|r| r.kind != "alias" || r.scope != *scope); self.learning.forget_evidence("alias", scope); }
            self.learning.rebuild();
            return Ok(Some(reply("Личное название удалено вместе с основаниями для повторного предложения.")));
        }
        if let Some(body) = t.strip_prefix("под ") {
            if let Some((phrase, query)) = body.split_once(" я теперь имею в виду ") {
                let phrase = normalize(phrase);
                let rule = self.learning.closest_alias(&phrase, 2, |_| true)
                    .ok_or_else(|| err("Какой навык исправить? Выберите его в «Чему я научился»."))?;
                let (scope, id) = (rule.scope.clone(), rule.id.clone());
                let out = self.ask_alias(scope, if query == "другое приложение" { String::new() } else { query.into() }, true);
                self.learning.pending.as_mut().unwrap().replacing_rule = Some(id);
                return Ok(Some(out));
            }
        }
        if let Some(body) = t.strip_prefix("запомни что ").or_else(|| t.strip_prefix("запомни, что ")) {
            if let Some((phrase, query)) = body.split_once(" это ").or_else(|| body.split_once(" означает ")).or_else(|| body.split_once(" — ")).or_else(|| body.split_once(" - ")) {
                let phrase = phrase.trim();
                let query = query.trim().strip_prefix("это ").or_else(|| query.trim().strip_prefix("означает ")).unwrap_or(query.trim()).trim();
                if !phrase_valid(phrase) { return Err(err("Назовите короткое личное имя приложения.")); }
                return Ok(Some(self.ask_alias(phrase.into(), query.into(), true)));
            }
        }
        if t == "запомни" { return self.begin_demo("Мой новый сценарий").map(Some); }
        for prefix in ["я покажу как начинаю ", "я покажу, как начинаю ", "я покажу ", "запомни как "] {
            if let Some(name) = t.strip_prefix(prefix) {
                return self.begin_demo(name).map(Some);
            }
        }
        if matches!(t.as_str(), "заверши показ" | "готово") && self.learning.demonstration.is_some() {
            if let Some(d) = &mut self.learning.demonstration { d.recording = false; d.verified_steps = d.steps.clone(); }
            return Ok(Some(json!({"handled":true,"ui":"learning","reply":"Показ завершён. Проверьте шаги и сохраните команду на экране."})));
        }
        if let Some(body) = t.strip_prefix("теперь всегда ") {
            let (id, seconds) = self.duration_target(body)?;
            let rule_id = self.id("rule");
            self.learning.upsert(rule_id, "duration", &id, json!({"seconds":seconds}), "explicit", 1, None);
            self.learning.forget_evidence("duration", &id); self.learning.suppressed.remove(&scope_key("duration", &id));
            return Ok(Some(reply("Запомнил длительность только для этого сценария. Её можно отменить в личных навыках.")));
        }
        if let Some(body) = t.strip_prefix("только сегодня ").or_else(|| t.strip_prefix("сегодня ")) {
            let (id, seconds) = self.duration_target(body)?;
            self.learning.context.temporary = true;
            return self.start(&id, false, Some(seconds)).map(Some);
        }
        if let Some(phrase) = open_phrase(raw) {
            if let Some(rule) = self.learning.exact(&phrase)? {
                let app: App = serde_json::from_value(rule.value["app"].clone()).map_err(|_| err("Замените приложение в личном навыке."))?;
                let p = AliasRequest { phrase, query: String::new(), remember: false, asked: false, candidate: None, at: now(), context: self.learning.context.clone(), replacing_rule: Some(rule.id.clone()) };
                if self.learning.context.ambiguous {
                    self.learning.pending = Some(AliasRequest { candidate: Some(app.clone()), replacing_rule: Some(rule.id.clone()), ..p });
                    return Ok(Some(json!({"handled":true,"listen":true,"ui":"learning","reply":format!("Открыть {}, как в личном названии?", app.label)})));
                }
                return self.alias_run(app, p, "learned").map(Some);
            }
            if self.learning.aliases.contains_key(&phrase) {
                return Ok(Some(reply("Личное название приостановлено или требует подключения выбранного Bluetooth-устройства. Проверь «Чему я научился».")));
            }
            let length = phrase.chars().count();
            if length >= 4 {
                let near = self.learning.closest_alias(&phrase, if length >= 8 { 2 } else { 1 }, |rule| {
                    rule.active && rule.condition.as_ref().is_none_or(|c| c.matches(&self.learning.context))
                });
                if let Some(rule) = near {
                    let app: App = serde_json::from_value(rule.value["app"].clone())
                        .map_err(|_| err("Замените приложение в личном навыке."))?;
                    let reply = format!("Открыть {}, которое ты называешь «{}»?", app.label, rule.scope);
                    self.learning.pending = Some(AliasRequest { phrase, query: String::new(), remember: false,
                        asked: false, candidate: Some(app), at: now(), context: self.learning.context.clone(),
                        replacing_rule: Some(rule.id.clone()) });
                    return Ok(Some(json!({"handled":true,"listen":true,"ui":"learning","reply":reply})));
                }
            }
            return Ok(Some(self.ask_alias(phrase.clone(), phrase, false)));
        }
        Ok(None)
    }
    fn learning_special(&self, t: &str) -> bool {
        t.starts_with("запомни") || t.starts_with("забудь") || t.starts_with("под ") || t.starts_with("теперь ") ||
            t.starts_with("сегодня ") || t.starts_with("я покажу") || t.starts_with("запомни как ") || t == "запомни" || t.starts_with("почему ") || t == "мои команды" ||
            ["учиться", "учеба", "я собираюсь учиться", "собираюсь учиться", "в дорогу", "дорога", "я собираюсь в дорогу", "собираюсь в дорогу"].iter()
                .any(|p| t == *p || t.starts_with(&format!("{p} на ")) || t.starts_with(&format!("{p} давай на "))) ||
            self.commands.iter().any(|c| c.active && (normalize(&c.name) == t || t.starts_with(&format!("{} на ",normalize(&c.name)))))
    }
    fn duration_target(&self, body: &str) -> Result<(String, u32), String> {
        for c in self.commands.iter().filter(|c| c.active && c.steps.iter().filter(|s| matches!(s, Step::Timer { .. })).count() == 1) {
            if let Some(tail) = body.strip_prefix(&format!("{} на ", normalize(&c.name))) {
                return duration(tail, true).map(|n| (c.id.clone(), n)).ok_or_else(||err("Укажите длительность."));
            }
        }
        let seconds = duration(body.strip_prefix("на ").unwrap_or(body), true).ok_or_else(||err("Скажите, например: «Теперь всегда Репетиция на пять минут»."))?;
        let r = self.runs.last().filter(|r| !r.command_id.is_empty() && now().saturating_sub(r.at) <= 90_000 && r.steps.iter().any(|s| matches!(s.step, Step::Timer { .. })))
            .ok_or_else(||err("Для какого сценария изменить длительность? Назовите его вместе со временем."))?;
        Ok((r.command_id.clone(), seconds))
    }
    fn observation(&mut self, mut o: Observation) {
        // The caller supplies the run's context. Do not consult the mutable
        // store context here: a later request may have already replaced it
        // while an earlier tool result is being committed.
        if matches!(self.learning.mode.as_str(), "off" | "explicit") { return; }
        if o.session.is_empty() { o.session = o.interaction.clone(); }
        if o.day.is_empty() { o.day = (o.at / 86_400_000).to_string(); }
        if self.learning.observations.iter().any(|x| x.event == o.event && x.kind == o.kind) { return; }
        self.learning.observations.push(o); self.learning.prune();
    }
    fn consider(&mut self, kind: &str, scope: &str) {
        self.learning.prune();
        if matches!(self.learning.mode.as_str(), "off" | "explicit") || self.learning.suppressed.contains(&scope_key(kind, scope)) { return; }
        let mut seen = HashSet::new();
        let rows: Vec<_> = self.learning.observations.iter().rev().filter(|o| o.kind == kind && o.scope == scope && seen.insert(o.session.clone())).take(5).cloned().collect();
        let Some(best) = rows.iter().max_by_key(|o| rows.iter().filter(|r|same_target(kind,&o.value,&r.value)).count()) else {
            self.learning.proposals.retain(|p| p.kind != kind || p.scope != scope || p.status != "pending");
            return;
        };
        let value=best.value.clone();
        let count=rows.iter().filter(|r|same_target(kind,&r.value,&value)).count();
        let tied=rows.iter().any(|o|!same_target(kind,&o.value,&value) && rows.iter().filter(|r|same_target(kind,&o.value,&r.value)).count()==count);
        let days=rows.iter().filter(|o|same_target(kind,&o.value,&value)).map(|o|o.day.clone()).collect::<HashSet<_>>().len();
        let qualifies=!tied && match kind {"alias"=>count>=2,"duration"=>rows.len()==5 && count>=4 && days>=2,_=>false};
        // Retract a stale proposal when its evidence no longer qualifies.
        if !qualifies {self.learning.proposals.retain(|p|p.kind!=kind||p.scope!=scope||p.status!="pending");return;}
        if self.learning.suppressed.contains(&proposal_key(kind,scope,&value)) ||
            self.learning.rules.iter().any(|r| r.kind==kind && r.scope==scope && same_target(kind,&r.value,&value)) {
            self.learning.proposals.retain(|p| p.kind != kind || p.scope != scope || p.status != "pending");
            return;
        }
        let auto_allowed=self.learning.mode=="automatic" && match kind {"alias"=>self.learning.auto_aliases,"duration"=>self.learning.auto_durations,_=>false};
        if auto_allowed && count == 5 && days >= 3 &&
            !self.learning.rules.iter().any(|r| r.active && r.kind == kind && r.scope == scope && r.source != "automatic") &&
            self.learning.observations.iter().filter(|o| o.kind == kind && o.scope == scope && seen.contains(&o.session))
                .all(|o| same_target(kind, &o.value, &value)) {
            let id=self.id("rule");self.learning.upsert(id,kind,scope,value,"automatic",count,None);
            if let Some(rule) = self.learning.rules.iter().find(|r| r.kind == kind && r.scope == scope && r.condition.is_none()) {
                self.learning.automatic_evidence.insert(rule.id.clone(), rows.iter().map(|o| o.event.clone()).collect());
            }
            self.learning.proposals.retain(|p|p.kind!=kind||p.scope!=scope);
            self.learning.last_change=format!("Применено предпочтение: {count} самостоятельных выборов в разных сессиях, за {days} дней. Доступна отмена в личных навыках.");return;
        }
        let explanation=if kind=="alias" {format!("В {count} разных диалогах ты сам выбрал это приложение для «{scope}».")}
            else {format!("В {count} из {} последних сопоставимых запусков ты сам выбирал эту длительность, минимум в два дня.",rows.len())};
        // A proposal ID identifies the action the user actually saw.
        self.learning.proposals.retain(|p| {
            p.kind != kind || p.scope != scope || (p.status == "pending" && same_target(kind, &p.value, &value))
        });
        if let Some(p)=self.learning.proposals.iter_mut().find(|p|p.kind==kind&&p.scope==scope) {
            p.value=value;p.evidence=count;p.total=rows.len();p.explanation=explanation;
        } else {let id=self.id("proposal");self.learning.proposals.push(Proposal{id,kind:kind.into(),scope:scope.into(),value,evidence:count,total:rows.len(),explanation,status:"pending".into(),later_until:0});}
    }
    fn begin_demo(&mut self, name: &str) -> Result<Value, String> {
        if !phrase_valid_for_scenario(name) { return Err(err("Назовите показ, например «Включи VPN».")); }
        if self.draft.is_some() || self.learning.demonstration.is_some() {
            return Err(err("Сначала завершите или отмените текущий черновик."));
        }
        self.learning.pending = None;
        self.learning.demonstration = Some(Demonstration { name: name.into(), steps: vec![], events: vec![],
            started_at: now(), recording: true, verified_steps: vec![] });
        Ok(json!({"handled":true,"ui":"learning","reply":"Записываю показ. Откройте приложение, нажмите нужные кнопки, затем скажите «Заверши показ»."}))
    }

    fn capture_demo(&mut self, event: &str, step: &Step) {
        if let Some(d) = &mut self.learning.demonstration {
            if !d.recording || d.events.iter().any(|e| e == event) { return; }
            let mut candidate = d.steps.clone(); candidate.push(step.clone());
            if validate(&candidate, true).is_ok() { d.steps = candidate; d.events.push(event.into()); }
        }
    }
    pub(super) fn learn_from_run(&mut self, id: &str) -> Result<(), String> {
        let run = self.runs.iter().find(|r| r.id == id).cloned().ok_or_else(||err("Запуск не найден."))?;
        let m = &run.learning;
        self.learning.last_run = run.id.clone();
        self.learning.last_explanation = format!("{} {}", run.name, m.reason);
        if run.testing || m.context.ambiguous || m.context.temporary || m.context.automated { return Ok(()); }
        if let Some(p) = &m.alias {
            if let Step::Open { app: Some(app), .. } = &run.steps[0].step {
                if p.remember {
                    let old = if let Some(rule_id)=&p.replacing_rule {
                        let Some(r)=self.learning.rules.iter().find(|r|r.id==*rule_id).cloned() else { return Ok(()); };
                        Some(r)
                    } else { self.learning.rules.iter().find(|r|r.kind=="alias"&&r.scope==normalize(&p.phrase)).cloned() };
                    let scope = old.as_ref().map(|r|r.scope.clone()).unwrap_or_else(||normalize(&p.phrase)); let id = self.id("rule");
                    let mut forms = old.as_ref().map(|r|r.value["forms"].clone()).unwrap_or_else(||json!(phrase_forms(&scope)));
                    if let Some(forms)=forms.as_array_mut() { let form=normalize(&p.phrase);if !forms.iter().any(|v|v.as_str()==Some(&form)){forms.push(json!(form));} }
                    self.learning.upsert(id, "alias", &scope, json!({"phrase":p.phrase,"forms":forms,"app":app}), "explicit", 1, old.and_then(|r|r.condition));
                    self.learning.forget_evidence("alias", &scope); self.learning.suppressed.remove(&scope_key("alias", &scope));
                    self.learning.last_explanation = format!("«{}» открывает {}. Ты сам попросил это запомнить после успешного открытия.",p.phrase,app.label);
                } else if matches!(m.source.as_str(), "manual" | "confirmation") && p.asked {
                    let scope = normalize(&p.phrase);
                    self.observation(Observation { event: format!("{}:0",run.id), interaction: m.context.interaction.clone(), run: run.id.clone(), step: 0,
                        session: m.context.session.clone(), day: m.context.day.clone(), at: now(), kind: "alias".into(), scope: scope.clone(),
                        value: json!({"phrase":p.phrase,"forms":[scope],"app":app}), source: m.source.clone() });
                    self.consider("alias", &scope);
                }
            }
            let step=action_step(&run.steps[0].step);
            self.capture_demo(&format!("{}:0",run.id), &step);
            if !p.remember && m.source != "suggested" {
                self.sequence_step(&run.id, &m.context, &step);
            }
        } else if !run.command_id.is_empty() && m.explicit_duration && m.source == "manual" &&
            run.steps.iter().filter(|s| matches!(s.step, Step::Timer { .. })).count() == 1 {
            if let Some((i, Step::Timer { seconds })) = run.steps.iter().enumerate().find_map(|(i,s)| matches!(s.step,Step::Timer{..}).then_some((i,&s.step))) {
                self.observation(Observation { event: format!("{}:{i}",run.id), interaction: m.context.interaction.clone(), run: run.id.clone(), step: i,
                    session: m.context.session.clone(), day: m.context.day.clone(), at: now(), kind: "duration".into(), scope: run.command_id.clone(), value: json!({"seconds":seconds}), source: "manual".into() });
                self.consider("duration", &run.command_id);
            }
        }
        Ok(())
    }
    fn timer_feedback(&mut self, v: &Value) -> Result<Value, String> {
        let action = text(v, "action");
        let previous = text(v, "previous_timer_id");
        if v["ok"].as_bool() != Some(true) || previous.is_empty() || !matches!(action, "correct" | "add" | "cancel") {
            return Ok(json!({"ok":true,"matched":false}));
        }
        // A correction belongs to the timer that actually changed, even when
        // a different command was run more recently. An obsolete token cannot
        // revise evidence twice or teach a different scenario.
        let Some((r, i)) = self.runs.iter().enumerate().rev().find_map(|(r, run)| {
            run.steps.iter().position(|s| matches!(s.step, Step::Timer { .. }) && s.status == "success" && text(&s.data, "timer_id") == previous)
                .map(|i| (r, i))
        }) else { return Ok(json!({"ok":true,"matched":false})); };
        let seconds = if action == "cancel" { None } else {
            let n = v["seconds"].as_u64().filter(|n| (1..=MAX_SECONDS as u64).contains(n)).ok_or_else(|| err("Некорректная длительность исправления."))? as u32;
            if text(&v["data"], "timer_id").is_empty() || text(&v["data"], "timer_id") == previous {
                return Err(err("Не подтверждено изменение таймера."));
            }
            Some(n)
        };
        let run = &mut self.runs[r];
        let id = run.id.clone();
        let scope = run.command_id.clone();
        let step = &mut run.steps[i];
        if action == "correct" {
            step.step = Step::Timer { seconds: seconds.unwrap() };
            run.learning.explicit_duration = true;
            run.learning.source = "manual".into();
            run.learning.context.ambiguous |= self.learning.context.ambiguous;
            run.learning.context.temporary |= self.learning.context.temporary;
            run.learning.context.automated |= self.learning.context.automated;
            run.learning.reason = format!("Таймер исправлен тобой на {} мин {} сек в этом запуске.", seconds.unwrap() / 60, seconds.unwrap() % 60);
        } else {
            // Extending or cancelling a timer is not a positive vote for its
            // original duration. Keep these runs out of permanent preferences.
            run.learning.context.temporary = true;
            if action == "cancel" { step.status = "skipped".into(); }
            else if let Step::Timer { seconds: old } = &mut step.step {
                if let Some(total) = old.checked_add(seconds.unwrap()).filter(|n| *n <= MAX_SECONDS) { *old = total; }
            }
        }
        step.detail = text(v, "detail").chars().take(2000).collect();
        step.data = v["data"].clone();
        let complete = run.steps.iter().all(|s| s.status == "success");
        let name = run.name.clone();
        let invalidated: Vec<_> = self.learning.observations.iter().filter(|o| o.run == id && o.kind == "duration").map(|o| o.event.clone()).collect();
        let automatic: Vec<_> = self.learning.automatic_evidence.iter().filter(|(_, events)| events.iter().any(|e| invalidated.contains(e))).map(|(id, _)| id.clone()).collect();
        for rule_id in automatic {
            if let Some(rule) = self.learning.rules.iter_mut().find(|r| r.id == rule_id && r.source == "automatic") {
                if let Some(old) = rule.previous.pop() {
                    rule.value=old.value; rule.condition=old.condition; rule.source=old.source; rule.confirmations=old.confirmations; rule.active=old.active;
                } else { rule.active=false; }
                rule.version += 1;
                self.learning.last_change = "Автоматическое предпочтение отменено: исходный таймер был исправлен или отменён.".into();
            }
            self.learning.automatic_evidence.remove(&rule_id);
        }
        self.learning.observations.retain(|o| o.run != id || o.kind != "duration");
        self.learning.rebuild();
        self.consider("duration", &scope);
        if complete && action == "correct" { self.learn_from_run(&id)?; }
        else { self.learning.last_explanation = format!("{name}. {}", text(v, "detail")); }
        Ok(json!({"ok":true,"matched":true}))
    }
    fn sequence_step(&mut self, event: &str, c: &Context, step: &Step) {
        if c.ambiguous || c.temporary || c.automated || c.session.is_empty() || matches!(self.learning.mode.as_str(),"off"|"explicit") { return; }
        let step=action_step(step);
        self.observation(Observation { event: event.into(), interaction: c.interaction.clone(), run: event.into(), step: 0,
            session: c.session.clone(), day: c.day.clone(), at: now(), kind: "action".into(), scope: c.session.clone(), value: json!(step), source: "manual".into() });
        let actions: Vec<_> = self.learning.observations.iter().filter(|o| o.kind == "action" && o.session == c.session).rev().take(3).cloned().collect();
        for n in 2..=actions.len() {
            let steps: Vec<Step> = actions[..n].iter().rev().filter_map(|o| serde_json::from_value(o.value.clone()).ok()).collect();
            if validate(&steps,true).is_err() { continue; }
            let value = json!({"steps":steps});
            let scope = serde_json::to_string(&value).unwrap_or_default();
            // One sequence observation per session. It is never fed back from a saved command.
            self.observation(Observation { event: format!("sequence:{event}:{n}"), interaction: c.interaction.clone(), run: event.into(), step: 0,
                session: c.session.clone(), day: c.day.clone(), at: now(), kind: "sequence".into(), scope: scope.clone(), value: value.clone(), source: "manual".into() });
            let count = self.learning.observations.iter().filter(|o| o.kind == "sequence" && o.scope == scope).map(|o| &o.session).collect::<HashSet<_>>().len();
            if self.learning.mode != "explicit" && self.learning.mode != "off" && count >= 3 && !self.learning.suppressed.contains(&scope_key("sequence", &scope)) && !self.learning.suppressed.contains(&proposal_key("sequence", &scope, &value)) &&
                !self.learning.proposals.iter().any(|p| p.kind == "sequence" && p.scope == scope) {
                let id = self.id("proposal"); self.learning.proposals.push(Proposal { id, kind: "sequence".into(), scope, value,
                    evidence: count, total: count, explanation: format!("Эти действия повторились в этом порядке в {count} отдельных сессиях."), status:"pending".into(), later_until:0 });
            }
        }
    }
    pub(super) fn learning_operation(&mut self, v: &Value) -> Result<Option<Value>, String> {
        let result = match text(v,"op") {
            "timer_feedback" => self.timer_feedback(v)?,
            "learning_state" => self.learning.state(),
            "learning_settings" => {
                if let Some(mode) = v["mode"].as_str() { if !matches!(mode,"off"|"explicit"|"suggest"|"automatic") { return Err(err("Неизвестный режим обучения.")); } self.learning.mode=mode.into(); }
                if let Some(b)=v["auto_aliases"].as_bool() {self.learning.auto_aliases=b;}
                if let Some(b)=v["auto_durations"].as_bool() {self.learning.auto_durations=b;}
                if let Some(b)=v["speak_suggestions"].as_bool() {self.learning.speak_suggestions=b;}
                self.learning.state()
            },
            "app_unresolved" => {
                let p = self.learning.pending.as_mut().ok_or_else(||err("Выбор уже закрыт."))?; p.asked=true;
                json!({"handled":true,"listen":true,"ui":"learning","reply":format!("Какое приложение ты называешь «{}»? Можно выбрать на экране.",p.phrase)})
            },
            "app_choice" => {
                let mut p=self.learning.pending.clone().filter(|p| now().saturating_sub(p.at)<90_000).ok_or_else(||err("Выбор устарел. Повторите команду."))?;
                let app:App=serde_json::from_value(v["app"].clone()).map_err(|_|err("Выберите приложение."))?;
                p.remember |= v["remember"].as_bool()==Some(true);
                p.context.ambiguous |= self.learning.context.ambiguous;
                p.context.temporary |= self.learning.context.temporary;
                p.context.automated |= self.learning.context.automated;
                if text(v,"source")=="resolved" && self.learning.context.ambiguous {
                    p.candidate=Some(app.clone());self.learning.pending=Some(p);
                    return Ok(Some(json!({"handled":true,"listen":true,"ui":"learning","reply":format!("Открыть {}? Распознавание было неоднозначным.",app.label)})));
                }
                let source=if text(v,"source")=="resolved" && !p.asked {"resolved"} else {p.asked=true;"manual"};
                self.alias_run(app,p,source)?
            },
            "alias_replace" => {
                let r=self.learning.rules.iter().find(|r|r.id==text(v,"id")&&r.kind=="alias").cloned().ok_or_else(||err("Навык удалён."))?;
                let app:App=serde_json::from_value(v["app"].clone()).map_err(|_|err("Выберите приложение."))?;
                let p=AliasRequest{phrase:r.scope,query:String::new(),remember:true,asked:true,candidate:None,at:now(),context:self.learning.context.clone(),replacing_rule:Some(r.id)};
                self.alias_run(app,p,"manual")?
            },
            "duration_preference" => {
                let scope=text(v,"command_id");
                if !self.commands.iter().any(|c|c.active&&c.id==scope&&c.steps.iter().filter(|s|matches!(s,Step::Timer{..})).count()==1){return Err(err("Нужен сценарий с одним таймером."));}
                let n=v["seconds"].as_u64().filter(|n|(1..=86_400).contains(n)).ok_or_else(||err("От секунды до 24 часов."))?;
                let condition=if text(v,"id").is_empty(){None}else{self.learning.rules.iter().find(|r|r.id==text(v,"id")&&r.kind=="duration"&&r.scope==scope).ok_or_else(||err("Предпочтение удалено."))?.condition.clone()};
                let replaced: Vec<_> = self.learning.rules.iter().filter(|r|r.kind=="duration"&&r.scope==scope&&r.condition==condition).map(|r|r.id.clone()).collect();
                for id in replaced { self.learning.automatic_evidence.remove(&id); }
                let id=self.id("rule");self.learning.upsert(id,"duration",scope,json!({"seconds":n}),"explicit",1,condition);
                self.learning.forget_evidence("duration",scope);self.learning.suppressed.remove(&scope_key("duration",scope));self.learning.state()
            },
            "migrate_aliases" => {
                if !self.learning.legacy_aliases_migrated {
                    for row in v["aliases"].as_array().ok_or_else(||err("Ошибка переноса названий."))? {
                        let phrase=normalize(text(row,"phrase"));let app:App=serde_json::from_value(row["app"].clone()).map_err(|_|err("Ошибка переноса приложения."))?;
                        if !phrase_valid(&phrase)||!app_valid(&app){return Err(err("Ошибка переноса названия."));}
                        if !self.learning.rules.iter().any(|r|r.kind=="alias"&&r.scope==phrase){let id=self.id("rule");self.learning.upsert(id,"alias",&phrase,json!({"phrase":text(row,"phrase"),"forms":phrase_forms(&phrase),"app":app}),"migrated",1,None);}
                    }
                    self.learning.legacy_aliases_migrated=true;
                }
                self.learning.state()
            },
            "alias_form" => {
                let form=normalize(text(v,"form")); if !phrase_valid(&form) {return Err(err("Введите короткую форму названия."));}
                let r=self.learning.rules.iter_mut().find(|r|r.id==text(v,"id")&&r.kind=="alias").ok_or_else(||err("Навык не найден."))?;
                let forms=r.value["forms"].as_array_mut().ok_or_else(||err("Нет форм названия."))?;
                if !forms.iter().any(|f|f.as_str()==Some(&form)) {forms.push(json!(form));r.version+=1;}
                self.learning.rebuild(); self.learning.state()
            },
            "rule_pause" => {
                let id = text(v, "id").to_owned();
                let r=self.learning.rules.iter_mut().find(|r|r.id==id).ok_or_else(||err("Навык удалён."))?;
                r.active=v["active"].as_bool().unwrap_or(false);
                self.learning.automatic_evidence.remove(&id);
                self.learning.rebuild();self.learning.state()
            },
            "rule_forget" => {
                let r=self.learning.rules.iter().find(|r|r.id==text(v,"id")).cloned().ok_or_else(||err("Навык удалён."))?;
                self.learning.rules.retain(|x|x.id!=r.id);self.learning.automatic_evidence.remove(&r.id);self.learning.forget_evidence(&r.kind,&r.scope);self.learning.rebuild();self.learning.state()
            },
            "rule_undo" => {
                let id = text(v,"id").to_owned();
                let r=self.learning.rules.iter_mut().find(|r|r.id==id).ok_or_else(||err("Навык удалён."))?;
                if let Some(old)=r.previous.pop() {r.value=old.value;r.condition=old.condition;r.source=old.source;r.confirmations=old.confirmations;r.active=old.active;r.version+=1;}
                else {r.active=false;}
                let (kind,scope)=(r.kind.clone(),r.scope.clone());self.learning.automatic_evidence.remove(&id);self.learning.forget_evidence(&kind,&scope);self.learning.rebuild();self.learning.state()
            },
            "rule_condition" => {
                let condition:Option<Condition>=serde_json::from_value(v["condition"].clone()).map_err(|_|err("Выберите Bluetooth-устройство."))?;
                if condition.as_ref().is_some_and(|c| c.device_id.is_empty() || c.device_id.len()>200 || c.label.len()>240) {return Err(err("Некорректное устройство."));}
                if text(v,"command_id").is_empty() {
                    let id = text(v,"id").to_owned();
                    let r=self.learning.rules.iter_mut().find(|r|r.id==id).ok_or_else(||err("Навык удалён."))?;
                    r.previous.push(RuleVersion{value:r.value.clone(),condition:r.condition.clone(),source:r.source.clone(),confirmations:r.confirmations,active:r.active});
                    r.condition=condition;r.version+=1;
                    self.learning.automatic_evidence.remove(&id);
                } else {
                    let scope=text(v,"command_id");if !self.commands.iter().any(|c|c.id==scope&&c.active){return Err(err("Команда не найдена."));}
                    self.learning.rules.retain(|r|r.kind!="command_condition"||r.scope!=scope);
                    if condition.is_some(){let id=self.id("rule");self.learning.upsert(id,"command_condition",scope,json!({}),"explicit",1,condition);}
                }
                self.learning.rebuild();self.learning.state()
            },
            "proposal_feedback" => {
                let i=self.learning.proposals.iter().position(|p|p.id==text(v,"id")&&p.status=="pending").ok_or_else(||err("Предложение уже закрыто."))?;
                let p=self.learning.proposals[i].clone();
                match text(v,"choice") {
                    "accept" if p.kind=="sequence" => {let steps:Vec<Step>=serde_json::from_value(p.value["steps"].clone()).map_err(|_|err("Некорректные шаги."))?; self.new_draft(text(v,"name"),steps)?;self.learning.proposals[i].status="accepted".into();return Ok(Some(json!({"handled":true,"ui":"draft","reply":"Проверьте полный сценарий перед сохранением."})));},
                    "accept" => {let id=self.id("rule");self.learning.upsert(id,&p.kind,&p.scope,p.value,"confirmed",p.evidence,None);self.learning.proposals[i].status="accepted".into();},
                    "later" => self.learning.proposals[i].later_until=now()+86_400_000,
                    "never" => {
                        self.learning.suppressed.insert(proposal_key(&p.kind,&p.scope,&p.value));
                        self.learning.proposals.remove(i);
                    },
                    _ => return Err(err("Выберите Да, Позже или Больше не предлагай.")),
                }
                self.learning.state()
            },
            "learning_resume" => {self.learning.suppressed.remove(text(v,"key"));self.learning.state()},
            "learning_clear_history" => {self.learning.clear_history();self.learning.state()},
            "demo_start" => return self.begin_demo(text(v, "name")).map(Some),
            "demo_tap" => {
                let Some(d) = self.learning.demonstration.as_mut().filter(|d| d.recording && d.started_at > 0) else {
                    return Ok(Some(json!({"recorded":false})));
                };
                if now().saturating_sub(d.started_at) > 300_000 {
                    d.recording = false;
                    d.verified_steps = d.steps.clone();
                    return Ok(Some(json!({"recorded":false,"expired":true})));
                }
                let app: App = serde_json::from_value(v["app"].clone()).map_err(|_| err("Нет приложения для нажатия."))?;
                if !app_valid(&app) { return Err(err("Некорректное приложение.")); }
                let package = app.package.clone();
                let mut steps = d.steps.clone();
                let current = steps.iter().rev().find_map(|s| match s {
                    Step::Open { app: Some(app), .. } => Some(app.package.as_str()),
                    Step::Maps { .. } => Some(""),
                    _ => None,
                });
                if current != Some(package.as_str()) {
                    steps.push(Step::Open { app: Some(app), query: String::new(), binding: String::new() });
                }
                steps.push(Step::Tap { package, view_id: text(v, "view_id").into(), label: text(v, "label").into(),
                    checked: v["checked"].as_bool(), position: text(v, "position").into() });
                validate(&steps, true)?;
                d.steps = steps;
                json!({"recorded":true})
            },
            "demo_cancel" => {if self.draft.as_ref().is_some_and(|d|Some(&d.id)==self.learning.demo_draft.as_ref()){self.draft=None;}self.learning.demo_draft=None;self.learning.demonstration=None;self.learning.state()},
            "demo_finish" => {let d=self.learning.demonstration.as_mut().ok_or_else(||err("Показ не начат."))?;d.recording=false;d.verified_steps=d.steps.clone();self.learning.state()},
            "demo_edit" => {
                let d=self.learning.demonstration.clone().filter(|d|!d.recording).ok_or_else(||err("Сначала завершите показ."))?;
                self.new_draft(&d.name,d.steps)?;self.learning.demo_draft=self.draft.as_ref().map(|d|d.id.clone());self.state()
            },
            "demo_save" => {
                let d=self.learning.demonstration.clone().ok_or_else(||err("Показ не найден."))?;
                if d.recording {return Err(err("Сначала завершите показ."));}
                let steps:Vec<Step>=serde_json::from_value(v["steps"].clone()).map_err(|_|err("Проверьте шаги."))?;validate(&steps,true)?;
                let name=text(v,"name");if !valid_scenario_name(name, &steps)||self.collision(name,"").is_some(){return Err(err("Имя занято или недопустимо."));}
                if verified_subset(&steps,&d.verified_steps) {
                    let has_taps = steps.iter().any(|step| matches!(step, Step::Tap { .. }));
                    let id=self.id("cmd");self.learning.command_origins.insert(id.clone(),"demonstration".into());self.commands.push(Command{id,name:name.into(),steps,active:true,revision:1});self.learning.demonstration=None;
                    if has_taps { reply("Команда сохранена. Запустите её, чтобы проверить нажатия.") }
                    else { reply("Команда сохранена. Все её шаги уже проверены при показе.") }
                } else {self.new_draft(name,steps)?;self.learning.demonstration=None;json!({"handled":true,"ui":"draft","reply":"Шаги изменены. Проверьте обновлённый вариант."})}
            },
            "tool_observation" => {
                let event=text(v,"event");
                if v["ok"].as_bool()!=Some(true)||event.is_empty()||self.learning.external_events.iter().any(|e|e==event){return Ok(Some(json!({"ok":true})));}
                if matches!(self.learning.mode.as_str(),"off"|"explicit") && self.learning.demonstration.as_ref().is_none_or(|d|!d.recording){return Ok(Some(json!({"ok":true})));}
                self.learning.external_events.push(event.into());self.learning.prune();
                if self.learning.context.ambiguous||self.learning.context.temporary||self.learning.context.automated{return Ok(Some(json!({"ok":true})));}
                if let Ok(step)=serde_json::from_value::<Step>(v["step"].clone()) {
                    if validate(std::slice::from_ref(&step),true).is_ok(){let step=action_step(&step);self.capture_demo(event,&step);let c=self.learning.context.clone();self.sequence_step(event,&c,&step);}
                }
                json!({"ok":true})
            },
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}

pub(super) fn verified_subset(steps: &[Step], verified: &[Step]) -> bool {
    // A demonstrated command may intentionally omit a step, but it must not
    // reorder, duplicate, or invent one without going through verification.
    let mut at = 0;
    for step in steps {
        let Some(offset) = verified[at..].iter().position(|candidate| candidate == step) else {
            return false;
        };
        at += offset + 1;
    }
    true
}

impl Store {
    pub(super) fn commit_verified_demo(&mut self) -> bool {
        let Some(draft)=self.draft.clone().filter(|d|Some(&d.id)==self.learning.demo_draft.as_ref()) else {return false;};
        let Some(demo)=&self.learning.demonstration else {return false;};
        if !verified_subset(&draft.steps,&demo.verified_steps)||self.collision(&draft.name,&draft.id).is_some(){return false;}
        let mut c=draft;c.active=true;self.learning.command_origins.insert(c.id.clone(),"demonstration".into());
        self.commands.push(c);self.draft=None;self.learning.demonstration=None;self.learning.demo_draft=None;true
    }
}

#[cfg(test)]
#[path = "personal_learning_tests.rs"]
mod tests;
