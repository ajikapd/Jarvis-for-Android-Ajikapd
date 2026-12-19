use super::*;

fn app(pkg: &str) -> App { App {package:pkg.into(),label:pkg.into()} }
fn timer(seconds: u32) -> Step { Step::Timer{seconds} }
fn context(session: &str, day: &str) -> Value {
    json!({"interaction":format!("i-{session}"),"session":session,"day":day,"ambiguous":false,"temporary":false,"automated":false})
}
fn finish(s: &mut Store, run: &str, success: bool) {
    while let Some(i)=s.apply(json!({"op":"next","run_id":run})).unwrap()["index"].as_u64() {
        s.apply(json!({"op":"result","run_id":run,"index":i,"ok":success})).unwrap();
        if !success {break;}
    }
}
fn choose(s: &mut Store, phrase: &str, pkg: &str, session: &str, remember: bool) -> String {
    let c=context(session,"2026-12-09");
    s.apply(json!({"op":"voice","text":format!("открой {phrase}"),"context":c})).unwrap();
    s.apply(json!({"op":"app_unresolved"})).unwrap();
    s.apply(json!({"op":"app_choice","app":app(pkg),"source":"manual","remember":remember,"context":c})).unwrap()["run_id"].as_str().unwrap().into()
}
fn command(s: &mut Store) {
    s.commands.push(Command{id:"session".into(),name:"репетиция".into(),steps:vec![timer(720)],active:true,revision:1});
}
fn duration_run(s: &mut Store, seconds: u32, session: &str, day: &str) {
    let run=s.apply(json!({"op":"start","id":"session","seconds":seconds,"context":context(session,day)})).unwrap()["run_id"].as_str().unwrap().to_string();
    finish(s,&run,true);
}
fn action(s: &mut Store, event: &str, step: Step, session: &str) {
    s.apply(json!({"op":"tool_observation","event":event,"step":step,"ok":true,"context":context(session,"2026-12-09")})).unwrap();
}

fn timed_run(s: &mut Store, session: &str, day: &str, seconds: u32, token: &str) -> String {
    let run = s.apply(json!({"op":"start","id":"session","seconds":seconds,"context":context(session,day)})).unwrap()["run_id"].as_str().unwrap().to_owned();
    s.apply(json!({"op":"next","run_id":run})).unwrap();
    s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true,"data":{"timer_id":token}})).unwrap();
    run
}

fn timer_change(s: &mut Store, action: &str, old: &str, new: &str, seconds: u32, c: Value) -> Value {
    s.apply(json!({"op":"timer_feedback","action":action,"previous_timer_id":old,"ok":true,"seconds":seconds,
        "data":{"timer_id":new},"detail":"Таймер изменён пользователем.","context":c})).unwrap()
}

#[test]
fn corrected_duration_replaces_the_original_vote_and_keeps_the_saved_command() {
    let mut s = Store::default(); command(&mut s);
    for n in 0..5 {
        let run = timed_run(&mut s, &format!("s-{n}"), if n < 2 {"2026-12-08"} else {"2026-12-09"}, 1500, &format!("old-{n}"));
        let c = context(&format!("s-{n}"), "2026-12-10");
        timer_change(&mut s, "correct", &format!("old-{n}"), &format!("new-{n}"), 2400, c);
        assert_eq!(s.runs.iter().find(|r| r.id == run).unwrap().steps[0].step, timer(2400));
    }
    let rows: Vec<_> = s.learning.observations.iter().filter(|o| o.kind == "duration").collect();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|o| o.value["seconds"] == 2400));
    assert_eq!(s.commands[0].steps[0], timer(720));
    assert_eq!(s.learning.proposals.iter().find(|p| p.kind == "duration").unwrap().value["seconds"],2400);
    assert!(s.learning.last_explanation.contains("исправлен"));
}

#[test]
fn correction_targets_the_actual_timer_and_a_duplicate_token_cannot_vote_twice() {
    let mut s = Store::default(); command(&mut s);
    let original = timed_run(&mut s, "first", "2026-12-09", 1500, "original-timer");
    s.commands.push(Command { id:"other".into(), name:"другая".into(), steps:vec![timer(60)], active:true, revision:1 });
    s.apply(json!({"op":"start","id":"other","context":context("second","2026-12-10")})).unwrap();
    assert_eq!(timer_change(&mut s,"correct","original-timer","corrected-timer",2400,context("reply","2026-12-10"))["matched"],true);
    assert_eq!(timer_change(&mut s,"correct","original-timer","duplicate",300,context("reply","2026-12-10"))["matched"],false);
    let observed = s.learning.observations.iter().find(|o| o.kind == "duration").unwrap();
    assert_eq!(observed.run, original); assert_eq!(observed.scope, "session");
    assert_eq!(observed.session, "first"); assert_eq!(observed.value["seconds"],2400);
    assert_eq!(s.runs.last().unwrap().steps[0].step,timer(60));
}

#[test]
fn cancelled_or_extended_timer_retracts_the_original_duration_and_its_proposal() {
    for action in ["cancel", "add"] {
        let mut s = Store::default(); command(&mut s);
        for n in 0..5 {
            let c = context(&format!("s-{n}"), if n < 2 {"2026-12-08"} else {"2026-12-09"});
            let run = s.apply(json!({"op":"start","id":"session","seconds":2400,"context":c})).unwrap()["run_id"].as_str().unwrap().to_owned();
            s.apply(json!({"op":"next","run_id":run})).unwrap();
            s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true,"data":{"timer_id":format!("timer-{n}")}})).unwrap();
        }
        assert!(s.learning.proposals.iter().any(|p| p.kind == "duration"));
        timer_change(&mut s,action,"timer-4","new-timer",300,context("reply","2026-12-09"));
        assert_eq!(s.learning.observations.iter().filter(|o| o.kind == "duration").count(),4);
        assert!(s.learning.proposals.iter().all(|p| p.kind != "duration"));
        if action == "cancel" { assert_eq!(s.runs.last().unwrap().steps[0].status,"skipped"); }
    }
}

#[test]
fn failed_ambiguous_and_temporary_corrections_never_teach_a_duration() {
    for flag in ["ambiguous", "temporary", "automated"] {
        let mut s = Store::default(); command(&mut s);
        timed_run(&mut s,"original","2026-12-09",1500,"old-timer");
        let mut c = context("reply","2026-12-09"); c[flag] = json!(true);
        timer_change(&mut s,"correct","old-timer","new-timer",2400,c);
        assert!(s.learning.observations.iter().all(|o| o.kind != "duration"));
        assert!(s.learning.proposals.is_empty());
    }
    let mut s = Store::default(); command(&mut s);
    timed_run(&mut s,"original","2026-12-09",1500,"old-timer");
    s.apply(json!({"op":"timer_feedback","action":"correct","previous_timer_id":"old-timer","ok":false,"seconds":2400})).unwrap();
    assert_eq!(s.learning.observations.iter().find(|o| o.kind=="duration").unwrap().value["seconds"],1500);
}

#[test]
fn pending_app_choice_does_not_consume_a_timer_correction_or_a_cancellation() {
    let mut s = Store::default();
    s.voice("открой студию",None).unwrap();
    assert_eq!(s.probe_result("открой диктофон")["pending_alias"],true);
    assert_eq!(s.voice("да",None).unwrap()["listen"],true);
    assert!(s.learning.pending.is_some());
    let correction = s.voice("Нет, на сорок",None).unwrap();
    assert_eq!(correction["timer"]["action"],"correct");
    assert!(s.learning.pending.is_none());
    s.voice("открой студию",None).unwrap();
    assert_eq!(s.voice("отмени",None).unwrap()["close_window"],true);
    assert!(s.learning.pending.is_none());
    assert!(s.runs.is_empty());
}

#[test]
fn opening_an_app_as_an_answer_keeps_the_original_personal_word() {
    let mut s = Store::default();
    s.apply(json!({"op":"voice","text":"открой студию","context":context("teach","2026-12-10")})).unwrap();
    s.apply(json!({"op":"app_unresolved"})).unwrap();
    let answer = s.apply(json!({"op":"voice","text":"открой диктофон и запомни это","context":context("teach","2026-12-10")})).unwrap();
    assert_eq!(answer["resolve_app"],"диктофон");
    let run = s.apply(json!({"op":"app_choice","source":"resolved","app":app("recorder.app"),"context":context("teach","2026-12-10")})).unwrap()["run_id"].as_str().unwrap().to_owned();
    finish(&mut s,&run,true);
    assert_eq!(s.learning.rules.len(),1);
    assert_eq!(s.learning.rules[0].scope,"студию");
    assert!(s.voice("открой студию",None).unwrap()["run_id"].is_string());
}

#[test]
fn explicit_open_phrase_can_name_an_app_and_preserves_the_original_alias() {
    let mut s = Store::default();
    s.apply(json!({"op":"voice","text":"открой студию","context":context("teach","2026-12-10")})).unwrap();
    s.apply(json!({"op":"app_unresolved"})).unwrap();
    let answer = s.apply(json!({"op":"voice","text":"открой диктофон и запомни это","context":context("teach","2026-12-10")})).unwrap();
    assert_eq!(answer["resolve_app"],"диктофон");
    let run = s.apply(json!({"op":"app_choice","source":"resolved","app":app("recorder.app"),"context":context("teach","2026-12-10")})).unwrap()["run_id"].as_str().unwrap().to_owned();
    finish(&mut s,&run,true);
    assert_eq!(s.learning.rules[0].scope,"студию");
}

#[test]
fn automatic_learning_never_overwrites_a_confirmed_user_preference() {
    let mut s = Store::default(); command(&mut s);
    s.learning.mode="automatic".into(); s.learning.auto_durations=true;
    s.learning.upsert("user-rule".into(),"duration","session",json!({"seconds":300}),"explicit",1,None);
    for n in 0..5 { duration_run(&mut s,2400,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3)); }
    assert_eq!(s.learning.rules.len(),1);
    assert_eq!(s.learning.rules[0].source,"explicit");
    assert_eq!(s.learning.rules[0].value["seconds"],300);
    assert!(s.learning.proposals.iter().any(|p|p.kind=="duration"&&p.value["seconds"]==2400));
}

#[test]
fn explicit_preference_replaces_automatic_rollback_lineage() {
    let mut s = Store::default(); command(&mut s);
    s.learning.mode="automatic".into(); s.learning.auto_durations=true;
    for n in 0..5 { timed_run(&mut s,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3),2400,&format!("timer-{n}")); }
    let id=s.learning.rules[0].id.clone();
    s.apply(json!({"op":"duration_preference","command_id":"session","seconds":300})).unwrap();
    assert_eq!(s.learning.rules[0].source,"explicit");
    timer_change(&mut s,"cancel","timer-4","",0,context("later","2026-12-10"));
    assert_eq!(s.learning.rules.iter().find(|r|r.id==id).unwrap().value["seconds"],300);
    assert_eq!(s.learning.rules.iter().find(|r|r.id==id).unwrap().source,"explicit");
}

#[test]
fn a_new_scenario_with_duration_exits_the_pending_app_dialogue() {
    let mut s = Store::default(); command(&mut s);
    s.voice("открой студию",None).unwrap();
    let run = s.voice("репетиция на пять минут",None).unwrap();
    assert!(run["run_id"].is_string());
    assert!(s.learning.pending.is_none());
    assert_eq!(s.runs.last().unwrap().steps[0].step,timer(300));
}

#[test]
fn cancelled_app_selection_stays_closed_after_restore_without_repeating_a_timer() {
    let mut s = Store::default();
    s.apply(json!({"op":"migrate","commands":[]})).unwrap();
    let run = s.start("builtin.study",false,None).unwrap()["run_id"].as_str().unwrap().to_owned();
    s.apply(json!({"op":"pause_for_app","run_id":run,"index":1})).unwrap();
    s.apply(json!({"op":"cancel_run","run_id":run})).unwrap();
    s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap(); s.learning.rebuild();
    assert_eq!(s.apply(json!({"op":"next","run_id":run})).unwrap()["done"],true);
    assert!(s.apply(json!({"op":"select","run_id":run,"index":1,"app":app("recorder.app")})).is_err());
    assert!(s.apply(json!({"op":"retry","run_id":run,"app":app("recorder.app")})).is_err());
    assert!(s.learning.observations.is_empty());
    assert!(s.runs[0].steps.iter().all(|step| step.status == "skipped"));
}

#[test]
fn cancelling_the_fifth_timer_undoes_an_automatic_preference_even_after_restore() {
    let mut s = Store::default(); command(&mut s);
    s.learning.mode = "automatic".into(); s.learning.auto_durations = true;
    for n in 0..5 {
        timed_run(&mut s,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3),2400,&format!("timer-{n}"));
    }
    assert!(s.learning.rules.iter().any(|r| r.kind == "duration" && r.active));
    s = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap(); s.learning.rebuild();
    timer_change(&mut s,"cancel","timer-4","",0,context("reply","2026-12-09"));
    assert!(!s.learning.rules.iter().any(|r| r.kind == "duration" && r.active));
    let run = s.start("session",false,None).unwrap()["run_id"].as_str().unwrap().to_owned();
    assert_eq!(s.runs.iter().find(|r| r.id == run).unwrap().steps[0].step,timer(720));
}

#[test]
fn correcting_the_active_step_of_a_two_timer_command_cannot_create_a_duration_preference() {
    let mut s = Store::default();
    s.commands.push(Command { id:"two".into(), name:"два этапа".into(), steps:vec![timer(300),timer(720)], active:true, revision:1 });
    for n in 0..5 {
        let c = context(&format!("s-{n}"), &format!("2026-12-0{}",7+n%3));
        let run = s.apply(json!({"op":"start","id":"two","context":c})).unwrap()["run_id"].as_str().unwrap().to_owned();
        for i in 0..2 {
            s.apply(json!({"op":"next","run_id":run})).unwrap();
            s.apply(json!({"op":"result","run_id":run,"index":i,"ok":true,"data":{"timer_id":format!("timer-{n}-{i}")}})).unwrap();
        }
        timer_change(&mut s,"correct",&format!("timer-{n}-1"),&format!("corrected-{n}"),2400,c);
        let completed = s.runs.iter().find(|r| r.id == run).unwrap();
        assert_eq!(completed.steps[0].step,timer(300));
        assert_eq!(completed.steps[1].step,timer(2400));
    }
    assert!(s.learning.observations.is_empty());
    assert!(s.learning.proposals.is_empty());
    assert!(s.learning.rules.is_empty());
}

#[test]
fn clearing_history_drops_automatic_rollback_evidence_but_keeps_the_rule() {
    let mut s = Store::default(); command(&mut s);
    s.learning.mode = "automatic".into(); s.learning.auto_durations = true;
    for n in 0..5 {
        timed_run(&mut s,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3),2400,&format!("timer-{n}"));
    }
    let rule = s.learning.rules.iter().find(|r| r.kind == "duration").unwrap().id.clone();
    s.apply(json!({"op":"learning_clear_history"})).unwrap();
    assert_eq!(s.learning.rules.iter().find(|r| r.id == rule).unwrap().source,"automatic");
    timer_change(&mut s,"cancel","timer-4","",0,context("later","2026-12-10"));
    assert!(s.learning.rules.iter().any(|r| r.id == rule && r.active));
    assert!(s.learning.observations.is_empty());
}

#[test]
fn pausing_an_automatic_preference_detaches_its_rollback_evidence() {
    let mut s = Store::default(); command(&mut s);
    s.learning.mode="automatic".into(); s.learning.auto_durations=true;
    for n in 0..5 { timed_run(&mut s,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3),2400,&format!("timer-{n}")); }
    let id=s.learning.rules[0].id.clone();
    s.apply(json!({"op":"rule_pause","id":id,"active":false})).unwrap();
    timer_change(&mut s,"cancel","timer-4","",0,context("later","2026-12-10"));
    assert!(!s.learning.rules[0].active);
    assert_eq!(s.learning.rules[0].source,"automatic");
}

#[test]
fn alias_needs_success_and_distinct_manual_sessions() {
    let mut s=Store::default();
    let run=choose(&mut s,"студию","recorder.app","one",false);finish(&mut s,&run,false);
    assert!(s.learning.observations.is_empty());
    for _ in 0..3 {let run=choose(&mut s,"студию","recorder.app","two",false);finish(&mut s,&run,true);}
    assert!(s.learning.proposals.is_empty());
    let run=choose(&mut s,"студию","recorder.app","three",false);finish(&mut s,&run,true);
    let p=s.learning.proposals.iter().find(|p|p.kind=="alias").unwrap();
    assert_eq!(p.evidence,2);assert!(s.learning.rules.is_empty());
    let id=p.id.clone();
    s.apply(json!({"op":"proposal_feedback","id":id,"choice":"accept"})).unwrap();
    assert_eq!(s.learning.rules[0].source,"confirmed");
    assert!(s.voice("открой студию",None).unwrap()["run_id"].is_string());
}

#[test]
fn confirming_our_fuzzy_guess_does_not_confirm_a_habit() {
    let mut s=Store::default();
    let run=choose(&mut s,"студия","recorder.app","teach",true);finish(&mut s,&run,true);
    for n in 0..8 {
        let q=s.apply(json!({"op":"voice","text":"открой студию","context":context(&format!("s-{n}"),"2026-12-09")})).unwrap();
        assert_eq!(q["listen"],true);
        let id=s.voice("да",None).unwrap()["run_id"].as_str().unwrap().to_owned();finish(&mut s,&id,true);
    }
    assert!(s.learning.observations.is_empty());
    assert!(s.learning.proposals.is_empty());
    assert_eq!(s.learning.rules[0].confirmations,1);
    assert_eq!(s.learning.rules[0].value["forms"],json!(["студия"]));
}

#[test]
fn later_ambiguous_reply_cannot_turn_an_unknown_word_into_a_rule() {
    let mut s=Store::default();
    s.apply(json!({"op":"voice","text":"открой студию","context":context("a","2026-12-09")})).unwrap();
    let mut c=context("a","2026-12-09");c["ambiguous"]=json!(true);
    s.apply(json!({"op":"voice","text":"диктофон и запомни это","context":c})).unwrap();
    let q=s.apply(json!({"op":"app_choice","source":"resolved","app":app("recorder.app"),"context":c})).unwrap();
    assert_eq!(q["listen"],true);assert!(q["run_id"].is_null());
    let run=s.voice("да",None).unwrap()["run_id"].as_str().unwrap().to_owned();finish(&mut s,&run,true);
    assert!(s.learning.rules.is_empty());assert!(s.learning.observations.is_empty());
}

#[test]
fn four_of_five_duration_uses_majority_even_if_last_choice_differs() {
    let mut s=Store::default();command(&mut s);
    for n in 0..5 {duration_run(&mut s,if n==4 {300}else{2400},&format!("s-{n}"),if n<2 {"2026-12-08"}else{"2026-12-09"});}
    let p=s.learning.proposals.iter().find(|p|p.kind=="duration").unwrap();
    assert_eq!(p.value["seconds"],2400);assert_eq!(p.evidence,4);assert_eq!(p.total,5);
    duration_run(&mut s,300,"six","2026-12-09");
    assert!(s.learning.proposals.iter().all(|p|p.kind!="duration"));
}

#[test]
fn automatic_duration_needs_category_permission_five_sessions_and_three_days() {
    let mut s=Store::default();command(&mut s);
    s.learning.mode="automatic".into();
    for n in 0..5 {duration_run(&mut s,2400,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3));}
    assert!(s.learning.rules.is_empty());
    s.learning.auto_durations=true;
    duration_run(&mut s,2400,"six","2026-12-10");
    let r=s.learning.rules.iter().find(|r|r.kind=="duration").unwrap();assert_eq!(r.source,"automatic");
    let id=r.id.clone();
    s.apply(json!({"op":"rule_undo","id":id})).unwrap();
    let run=s.start("session",false,None).unwrap()["run_id"].as_str().unwrap().to_owned();
    assert_eq!(s.runs.iter().find(|r|r.id==run).unwrap().steps[0].step,timer(720));
    duration_run(&mut s,2400,"seven","2026-12-11");
    assert!(!s.learning.rules[0].active);
}

#[test]
fn competing_choice_in_same_session_prevents_automatic_change() {
    let mut s=Store::default();command(&mut s);s.learning.mode="automatic".into();s.learning.auto_durations=true;
    duration_run(&mut s,300,"s-0","2026-12-07");
    for n in 0..5 {duration_run(&mut s,2400,&format!("s-{n}"),&format!("2026-12-0{}",7+n%3));}
    assert!(s.learning.rules.is_empty());
}

#[test]
fn never_suppresses_only_the_proposed_target() {
    let mut s=Store::default();
    for n in 0..2 {let run=choose(&mut s,"студию","one.app",&format!("s-{n}"),false);finish(&mut s,&run,true);}
    let id=s.learning.proposals[0].id.clone();
    s.apply(json!({"op":"proposal_feedback","id":id,"choice":"never"})).unwrap();
    for n in 2..7 {let run=choose(&mut s,"студию","two.app",&format!("s-{n}"),false);finish(&mut s,&run,true);}
    assert!(s.learning.proposals.iter().any(|p|p.kind=="alias" && p.value["app"]["package"]=="two.app"));
    assert!(!s.learning.proposals.iter().any(|p|p.kind=="alias" && p.value["app"]["package"]=="one.app"));
}

#[test]
fn bluetooth_uses_exact_device_and_unknown_state_does_not_match() {
    let mut s=Store::default();let run=choose(&mut s,"студию","recorder.app","teach",true);finish(&mut s,&run,true);
    let id=s.learning.rules[0].id.clone();
    s.apply(json!({"op":"rule_condition","id":id,"condition":{"device_id":"car","label":"Магнитола"}})).unwrap();
    for ids in [Value::Null,json!([]),json!(["headphones"])] {
        let mut c=context("test","2026-12-09");c["bluetooth"]=ids;
        let out=s.apply(json!({"op":"voice","text":"открой студию","context":c})).unwrap();assert!(out["run_id"].is_null());
    }
    let mut c=context("test","2026-12-09");c["bluetooth"]=json!(["car"]);
    assert!(s.apply(json!({"op":"voice","text":"открой студию","context":c})).unwrap()["run_id"].is_string());
}

#[test]
fn temporary_override_and_rename_keep_the_preference_scoped_to_command_id() {
    let mut s=Store::default();command(&mut s);
    s.apply(json!({"op":"duration_preference","command_id":"session","seconds":2400})).unwrap();
    s.apply(json!({"op":"rename","id":"session","name":"сессия"})).unwrap();
    let run=s.apply(json!({"op":"voice","text":"только сегодня сессия на пять минут","context":context("temp","2026-12-09")})).unwrap()["run_id"].as_str().unwrap().to_owned();finish(&mut s,&run,true);
    assert_eq!(s.runs.last().unwrap().steps[0].step,timer(300));assert!(s.learning.observations.is_empty());
    s.apply(json!({"op":"voice","text":"сессия","context":context("normal","2026-12-09")})).unwrap();
    assert_eq!(s.runs.last().unwrap().steps[0].step,timer(2400));assert!(s.learning.rules[0].scope=="session");
}

#[test]
fn demonstration_survives_restore_and_saves_without_running_another_timer() {
    let mut s=Store::default();s.learning.mode="explicit".into();
    s.voice("я покажу как начинаю репетицию",None).unwrap();
    action(&mut s,"timer",timer(720),"show");action(&mut s,"timer",timer(720),"show");
    s=serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();s.learning.rebuild();
    let run=choose(&mut s,"диктофон","recorder.app","show",false);finish(&mut s,&run,true);
    s.apply(json!({"op":"demo_finish"})).unwrap();
    let steps=s.learning.demonstration.as_ref().unwrap().steps.clone();assert_eq!(steps.len(),2);
    let before=s.runs.len();
    s.apply(json!({"op":"demo_save","name":"репетиция","steps":steps})).unwrap();
    assert_eq!(s.runs.len(),before);assert!(s.commands[0].active);assert!(s.learning.observations.is_empty());
}

#[test]
fn sequence_detection_uses_registered_actions_and_three_separate_sessions() {
    let mut s=Store::default();
    for n in 0..3 {let session=format!("s-{n}");action(&mut s,&format!("timer-{n}"),timer(720),&session);
        let run=choose(&mut s,if n==1 {"запись"}else{"диктофон"},"recorder.app",&session,false);finish(&mut s,&run,true);}
    let p=s.learning.proposals.iter().find(|p|p.kind=="sequence").unwrap();assert_eq!(p.evidence,3);
    let id=p.id.clone();
    s.apply(json!({"op":"proposal_feedback","id":id,"choice":"accept","name":"репетиция"})).unwrap();
    assert!(s.commands.is_empty());assert!(s.draft.is_some());
    let id=s.draft.as_ref().unwrap().id.clone();s.start(&id,true,None).unwrap();
    assert!(s.commands.is_empty());
}

#[test]
fn learned_command_steps_do_not_feed_back_as_new_sequences() {
    let mut s=Store::default();command(&mut s);
    for n in 0..5 {let run=s.apply(json!({"op":"start","id":"session","context":context(&format!("s-{n}"),"2026-12-09")})).unwrap()["run_id"].as_str().unwrap().to_owned();finish(&mut s,&run,true);}
    assert!(s.learning.observations.is_empty());assert!(s.learning.proposals.is_empty());
}

#[test]
fn interrupted_result_neither_teaches_nor_replays_and_late_duplicate_is_rejected() {
    let mut s=Store::default();let run=choose(&mut s,"студию","recorder.app","show",true);
    s.apply(json!({"op":"next","run_id":run})).unwrap();
    s=serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();s.learning.rebuild();s.apply(json!({"op":"recover"})).unwrap();
    assert!(s.apply(json!({"op":"next","run_id":run})).unwrap()["done"]==true);
    assert!(s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).is_err());
    assert!(s.learning.rules.is_empty());assert!(s.learning.observations.is_empty());
}

#[test]
fn forgetting_a_rule_blocks_its_inflight_replacement_from_resurrecting_it() {
    let mut s=Store::default();let run=choose(&mut s,"студию","one.app","teach",true);finish(&mut s,&run,true);
    let id=s.learning.rules[0].id.clone();
    let run=s.apply(json!({"op":"alias_replace","id":id,"app":app("two.app")})).unwrap()["run_id"].as_str().unwrap().to_owned();
    s.apply(json!({"op":"next","run_id":run})).unwrap();s.apply(json!({"op":"rule_forget","id":id})).unwrap();
    s.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).unwrap();
    assert!(s.learning.rules.is_empty());assert!(s.learning.proposals.is_empty());
}

#[test]
fn off_and_explicit_modes_do_not_collect_passive_observations() {
    for mode in ["off","explicit"] {
        let mut s=Store::default();s.learning.mode=mode.into();command(&mut s);
        duration_run(&mut s,2400,"s","2026-12-09");action(&mut s,"timer",timer(60),"s");
        assert!(s.learning.observations.is_empty());assert!(s.learning.external_events.is_empty());assert!(s.learning.proposals.is_empty());
        assert!(s.start("session",false,None).is_ok());
    }
}

#[test]
fn changed_demo_steps_require_a_new_verification() {
    let mut s=Store::default();s.voice("я покажу репетиция",None).unwrap();action(&mut s,"timer",timer(720),"show");
    s.apply(json!({"op":"demo_finish"})).unwrap();
    let out=s.apply(json!({"op":"demo_save","name":"репетиция","steps":[timer(300)]})).unwrap();
    assert_eq!(out["ui"],"draft");assert!(s.commands.is_empty());assert!(!s.draft.unwrap().active);
}

#[test]
fn old_observations_are_pruned_on_restore_and_history_has_a_hard_limit() {
    let mut s=Store::default();command(&mut s);duration_run(&mut s,2400,"s","2026-12-09");
    s.learning.observations[0].at=now().saturating_sub(HISTORY_MS+1);s.learning.rebuild();assert!(s.learning.observations.is_empty());
    for n in 0..MAX_OBSERVATIONS+5 {s.observation(Observation{event:n.to_string(),interaction:n.to_string(),run:n.to_string(),step:0,session:n.to_string(),day:"today".into(),at:now(),kind:"action".into(),scope:"s".into(),value:json!({"kind":"timer","seconds":60}),source:"manual".into()});}
    assert_eq!(s.learning.observations.len(),MAX_OBSERVATIONS);
}

#[test]
fn warm_exact_lookup_of_five_hundred_rules_reports_latency() {
    let mut s=Store::default();
    for n in 0..500 {let scope=format!("студия {n}");s.learning.rules.push(Rule{id:n.to_string(),kind:"alias".into(),scope:scope.clone(),value:json!({"forms":[scope],"app":app("recorder.app")}),condition:None,source:"explicit".into(),confirmations:1,version:1,active:true,previous:vec![]});}
    s.learning.rebuild();let mut elapsed=vec![];
    for n in 0..1000 {let start=std::time::Instant::now();assert!(s.resolve_learning(&json!({"action":"open","text":format!("открой студия {}",n%500)})).unwrap()["matched"]==true);elapsed.push(start.elapsed().as_nanos());}
    elapsed.sort();eprintln!("500 rules, host warm resolve p95={}ns",elapsed[949]);
    elapsed.clear();
    let unknown = json!({"action":"open","text":"открой незнакомое приложение"});
    for _ in 0..1000 {
        let start = std::time::Instant::now();
        assert_eq!(s.resolve_learning(&unknown).unwrap()["known"], false);
        elapsed.push(start.elapsed().as_nanos());
    }
    elapsed.sort(); eprintln!("500 rules, host unknown resolve p95={}ns", elapsed[949]);
}

#[test]
fn a_rejected_sequence_stays_suppressed_after_more_sessions() {
    let mut s=Store::default();
    for n in 0..3 {let session=format!("s-{n}");action(&mut s,&format!("timer-{n}"),timer(720),&session);
        let run=choose(&mut s,"диктофон","recorder.app",&session,false);finish(&mut s,&run,true);}
    let p=s.learning.proposals.iter().find(|p|p.kind=="sequence").unwrap().id.clone();
    s.apply(json!({"op":"proposal_feedback","id":p,"choice":"never"})).unwrap();
    action(&mut s,"timer-4",timer(720),"four");let run=choose(&mut s,"диктофон","recorder.app","four",false);finish(&mut s,&run,true);
    assert!(s.learning.proposals.iter().all(|p|p.kind!="sequence"));
}

#[test]
fn a_rejected_alias_winning_again_retracts_the_previous_suggestion() {
    let mut store = Store::default();
    for (n, pkg) in ["app.b", "app.b", "app.a", "app.a", "app.a", "app.b", "app.b", "app.b"].iter().enumerate() {
        let run = choose(&mut store, "студию", pkg, &format!("s-{n}"), false);
        finish(&mut store, &run, true);
        let suggestion = store.learning.proposals.iter().find(|p| p.kind == "alias");
        if n == 1 {
            let id = suggestion.unwrap().id.clone();
            store.apply(json!({"op":"proposal_feedback","id":id,"choice":"never"})).unwrap();
        } else if n == 6 {
            assert_eq!(suggestion.unwrap().value["app"]["package"], "app.a");
        } else if n == 7 {
            assert!(suggestion.is_none());
        }
    }
}

#[test]
fn relearning_uses_the_exact_name_and_closest_suggestion_requires_confirmation() {
    let mut store = Store::default();
    for (name, pkg) in [("арт студия", "app.a"), ("арт студии", "app.b"), ("арт статия", "app.c")] {
        store.learning.upsert(pkg.into(), "alias", name,
            json!({"forms":[name],"app":app(pkg)}), "explicit", 1, None);
    }
    store.apply(json!({"op":"voice","text":"под арт студия я теперь имею в виду другое приложение"})).unwrap();
    assert_eq!(store.learning.pending.as_ref().unwrap().replacing_rule.as_deref(), Some("app.a"));
    store.apply(json!({"op":"voice","text":"отмена"})).unwrap();

    let suggestion = store.apply(json!({"op":"voice","text":"открой арт стауия"})).unwrap();
    assert_eq!(suggestion["listen"], true);
    assert!(suggestion.get("run_id").is_none());
    assert_eq!(store.learning.pending.as_ref().unwrap().replacing_rule.as_deref(), Some("app.c"));
}

#[test]
fn a_new_proposal_target_cannot_be_accepted_from_an_old_card() {
    let mut store = Store::default();
    for n in 0..5 {
        let run = choose(&mut store, "студию", if n < 3 { "app.a" } else { "app.b" }, &format!("s-{n}"), false);
        finish(&mut store, &run, true);
    }
    let old = store.learning.proposals.iter().find(|p| p.kind == "alias").unwrap().id.clone();
    store.apply(json!({"op":"proposal_feedback","id":old,"choice":"later"})).unwrap();
    let run = choose(&mut store, "студию", "app.b", "s-5", false);
    finish(&mut store, &run, true);
    let proposal = store.learning.proposals.iter().find(|p| p.kind == "alias").unwrap();
    assert_ne!(proposal.id, old);
    assert_eq!(proposal.value["app"]["package"], "app.b");
    assert_eq!(proposal.later_until, 0);
    assert!(store.apply(json!({"op":"proposal_feedback","id":old,"choice":"accept"})).is_err());
    assert!(store.learning.rules.is_empty());
}

#[test]
fn demonstrated_button_becomes_an_exact_voice_scenario_with_a_guarded_app() {
    let mut store = Store::default();
    let video_app = app("video.app");
    let record = json!({"op":"demo_tap","app":video_app,"view_id":"video.app:id/play","label":"Воспроизвести"});
    assert_eq!(store.apply(record.clone()).unwrap()["recorded"], false);
    store.apply(json!({"op":"voice","text":"запомни"})).unwrap();
    assert_eq!(store.apply(record).unwrap()["recorded"], true);
    let shown = store.apply(json!({"op":"demo_finish"})).unwrap();
    let steps = shown["demonstration"]["steps"].clone();
    assert_eq!(steps[0]["app"]["package"], "video.app");
    assert_eq!(steps[1]["kind"], "tap");
    store.apply(json!({"op":"demo_save","name":"включи видео","steps":steps})).unwrap();
    assert!(store.runs.is_empty(), "review and save must not replay");
    assert!(store.apply(json!({"op":"export","id":store.commands[0].id})).is_err());
    assert!(store.apply(json!({"op":"start","id":store.commands[0].id,"shortcut":true})).is_err());

    let ambiguous = store.apply(json!({"op":"voice","text":"включи видео","context":{"ambiguous":true}})).unwrap();
    assert!(ambiguous.get("run_id").is_none());
    let run = store.apply(json!({"op":"voice","text":"включи видео"})).unwrap()["run_id"].as_str().unwrap().to_owned();
    assert_eq!(store.apply(json!({"op":"next","run_id":run})).unwrap()["step"]["kind"], "open");
    store.apply(json!({"op":"result","run_id":run,"index":0,"ok":true})).unwrap();
    assert_eq!(store.apply(json!({"op":"next","run_id":run})).unwrap()["step"]["package"], "video.app");
    store.apply(json!({"op":"result","run_id":run,"index":1,"ok":false})).unwrap();
    assert!(store.apply(json!({"op":"retry","run_id":run,"app":app("different.app")})).is_err());
    let mut invalid: Vec<Step> = serde_json::from_value(steps).unwrap();
    invalid.remove(0);
    assert!(validate(&invalid, true).is_err());
}

#[test]
fn an_unlabelled_button_can_be_saved_with_a_window_selector() {
    let mut store = Store::default();
    store.apply(json!({"op":"demo_start","name":"включи VPN"})).unwrap();
    let mut tap = json!({"op":"demo_tap","app":app("vpn.client"),"view_id":"","label":""});
    assert!(store.apply(tap.clone()).is_err());
    tap["position"] = json!("0.3.1:android.view.View:15.8.35.19");
    assert_eq!(store.apply(tap).unwrap()["recorded"], true);
    let shown = store.apply(json!({"op":"demo_finish"})).unwrap();
    let steps = shown["demonstration"]["steps"].clone();
    assert_eq!(steps[1]["position"], "0.3.1:android.view.View:15.8.35.19");
    store.apply(json!({"op":"demo_save","name":"включи VPN","steps":steps})).unwrap();
    assert!(store.runs.is_empty());
    assert!(store.apply(json!({"op":"voice","text":"включи VPN"})).unwrap()["run_id"].is_string());
}
