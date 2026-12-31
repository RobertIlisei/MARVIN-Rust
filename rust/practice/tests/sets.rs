//! The user's choice of working rules (ADR-0158).

#![allow(clippy::unwrap_used)]

use marvin_practice::sets::{Change, Set, Start, WORKING_RULES};
use marvin_practice::{BUILTIN_RULE_IDS, Note, Rules};
use serde_json::{Value, json};

const P: &str = "proj";

fn rules() -> (tempfile::TempDir, Rules) {
    let dir = tempfile::tempdir().unwrap();
    let rules = Rules::new(dir.path());
    (dir, rules)
}

fn row(id: &str, tier: &str, status: &str) -> serde_json::Value {
    json!({"id": id, "builtin": true, "tier": tier, "status": status,
        "message": marvin_practice::builtin_seed_message(id).unwrap(),
        "scope": {"projectId": null},
        "metrics": {"fired": 0, "bypasses": 0}})
}

fn own_rule() -> serde_json::Value {
    json!({"id": "rule-own", "title": "Mine", "message": "Mine.", "tier": "prompt",
        "status": "active", "trigger": null, "scope": {"projectId": null}})
}

fn switch(r: &Rules, set: Set, from: Option<Start>) {
    r.choose(P, r.target(Some(P), set, from)).unwrap();
}

#[test]
fn nobody_chose_is_the_table_with_its_edits() {
    let (_d, r) = rules();
    r.update(|rows| {
        rows.push(row("builtin:ship-review", "nudge", "retired"));
        rows.push(own_rule());
        ((), true)
    })
    .unwrap();
    assert!(!r.choice(P).chosen);
    assert!(r.gate(P, "builtin:ship-review").off);
    // The blast radius was part of that row.
    assert!(r.gate(P, "builtin:ship-impact").off);
    for id in BUILTIN_RULE_IDS {
        assert_eq!(r.gate(P, id), r.builtin(id), "{id}");
    }
    assert!(r.prompt_block(P).contains("Mine."));
}

#[test]
fn blank_is_blank_and_the_template_is_as_built() {
    let (_d, r) = rules();
    r.update(|rows| {
        rows.push(row("builtin:plan-spine", "nudge", "active"));
        rows.push(own_rule());
        ((), true)
    })
    .unwrap();
    switch(&r, Set::Blank, None);
    assert_eq!(r.off(P).len(), WORKING_RULES.len());
    assert_eq!(r.prompt_block(P), "");
    // Another project is not touched.
    assert!(r.off("other").is_empty());

    switch(&r, Set::Template, None);
    assert!(r.off(P).is_empty());
    for w in WORKING_RULES {
        let gate = r.gate(P, w.id);
        assert_eq!(
            (gate.tier.as_str(), gate.message),
            (w.tier, None),
            "{}",
            w.id
        );
    }
    assert_eq!(r.prompt_block(P), "");
}

#[test]
fn a_switch_there_and_back_loses_nothing() {
    let (_d, r) = rules();
    r.update(|rows| {
        rows.push(row("builtin:plan-spine", "nudge", "active"));
        rows.push(own_rule());
        ((), true)
    })
    .unwrap();
    let change = Change {
        message: Some("End with the hand-off."),
        ..Change::default()
    };
    r.change(P, "builtin:scope-met", &change).unwrap().unwrap();
    let before: Vec<_> = WORKING_RULES.iter().map(|w| r.gate(P, w.id)).collect();
    for away in [Set::Blank, Set::Template] {
        switch(&r, away, None);
        assert_ne!(r.gate(P, "builtin:scope-met"), before[9]);
        switch(&r, Set::Own, None);
        let after: Vec<_> = WORKING_RULES.iter().map(|w| r.gate(P, w.id)).collect();
        assert_eq!(after, before);
        assert!(r.prompt_block(P).contains("Mine."));
    }
    // A list from blank has changes of its own.
    switch(&r, Set::Own, Some(Start::Blank));
    assert_eq!(r.off(P).len(), WORKING_RULES.len());
    let on = Change {
        on: Some(true),
        ..Change::default()
    };
    r.change(P, "builtin:wording", &on).unwrap().unwrap();
    assert_eq!(r.off(P).len(), WORKING_RULES.len() - 1);
    switch(&r, Set::Own, Some(Start::Table));
    let after: Vec<_> = WORKING_RULES.iter().map(|w| r.gate(P, w.id)).collect();
    assert_eq!(after, before);
}

#[test]
fn the_preview_says_what_goes_on_and_off() {
    let (_d, r) = rules();
    let to = r.target(Some(P), Set::Blank, None);
    let shown = r.preview(P, to);
    assert_eq!(shown["off"].as_array().unwrap().len(), WORKING_RULES.len());
    assert_eq!(
        (&shown["on"], &shown["ownRules"]),
        (&json!([]), &json!(false))
    );
    // Looking changes nothing.
    assert!(!r.choice(P).chosen);
}

#[test]
fn a_new_default_leaves_the_known_projects_alone() {
    let (_d, r) = rules();
    let blank = r.target(None, Set::Blank, None);
    r.choose_default(blank, &[P.to_string()]).unwrap();
    assert!(r.off(P).is_empty());
    assert!(r.own_rules_work(P));
    assert_eq!(r.off("new").len(), WORKING_RULES.len());
}

#[test]
fn a_change_fits_the_rule_or_is_refused() {
    let (_d, r) = rules();
    let refuse = |id: &str, change: Change| r.change(P, id, &change).unwrap().unwrap_err();
    let tier = |t| Change {
        tier: Some(t),
        ..Change::default()
    };
    let brake = |b| Change {
        brake: Some(b),
        ..Change::default()
    };
    assert!(refuse("builtin:wording", tier("deny")).contains("only be advice"));
    assert!(refuse("builtin:scope-met", brake("always")).contains("for ever"));
    refuse("builtin:none", tier("deny"));
    refuse("builtin:ship-review", tier("file"));
    for id in [
        "go-ahead",
        "skills-named",
        "scope-met",
        "plan-upkeep",
        "backlog-care",
    ] {
        let id = format!("builtin:{id}");
        assert!(refuse(&id, tier("nudge")).contains("reach nobody"), "{id}");
    }
    for id in ["builtin:command-retry", "builtin:prose-question"] {
        assert!(refuse(id, tier("deny")).contains("only remind"), "{id}");
        assert!(refuse(id, tier("prompt")).contains("only remind"), "{id}");
    }
    for id in ["plan-spine", "skills-first", "skills-named"] {
        let id = format!("builtin:{id}");
        assert!(refuse(&id, tier("prompt")).contains("do nothing"), "{id}");
    }

    let set = |b| {
        r.change(P, "builtin:graphify-first", &brake(b))
            .unwrap()
            .unwrap();
        r.gate(P, "builtin:graphify-first").always()
    };
    assert_eq!((set("twice"), set("always")), (false, true));
    // Taking the choice back is the brake it is built with.
    assert_eq!((set("twice"), set("")), (false, true));

    switch(&r, Set::Template, None);
    let why = r.change(P, "builtin:wording", &tier("prompt")).unwrap();
    assert_eq!(why.unwrap_err(), marvin_practice::sets::NOT_OWN);
}

const ALWAYS: [&str; 8] = [
    "builtin:graphify-first",
    "builtin:graph-drift-deny",
    "builtin:ship-impact",
    "builtin:ship-review",
    "builtin:advisor-on-adr",
    "builtin:plan-spine",
    "builtin:skills-named",
    "builtin:skills-first",
];

#[test]
fn eight_rules_stop_every_time_and_the_others_cannot() {
    let (_d, r) = rules();
    // A row of the table has no brake of its own.
    r.update(|rows| {
        rows.push(row("builtin:plan-spine", "deny", "active"));
        ((), true)
    })
    .unwrap();
    let always = || -> Vec<&str> {
        let ids = WORKING_RULES.iter().map(|w| w.id);
        ids.filter(|id| r.gate(P, id).always()).collect()
    };
    assert_eq!(always(), ALWAYS);
    for from in [Start::Table, Start::Template] {
        switch(&r, Set::Own, Some(from));
        assert_eq!(always(), ALWAYS, "{from:?}");
    }
    switch(&r, Set::Template, None);
    assert_eq!(always(), ALWAYS);
    switch(&r, Set::Blank, None);
    assert_eq!(r.off(P).len(), WORKING_RULES.len());
}

#[test]
fn a_brake_the_user_stored_stays() {
    let (d, r) = rules();
    let twice = Change {
        brake: Some("twice"),
        ..Change::default()
    };
    for id in ALWAYS {
        r.change(P, id, &twice).unwrap().unwrap();
    }
    let r = Rules::new(d.path());
    for id in ALWAYS {
        assert!(!r.gate(P, id).always(), "{id}");
        // It is this project's choice.
        assert!(r.gate("other", id).always(), "{id}");
    }
    // As a reminder it stops nothing, whatever its brake.
    let nudge = Change {
        tier: Some("nudge"),
        brake: Some("always"),
        ..Change::default()
    };
    r.change(P, ALWAYS[0], &nudge).unwrap().unwrap();
    assert!(!r.gate(P, ALWAYS[0]).always());
}

#[test]
fn a_damaged_choice_keeps_the_rules_on_and_is_kept() {
    let (d, r) = rules();
    let file = d.path().join("practice/sets.json");
    switch(&r, Set::Blank, None);
    std::fs::write(&file, "{ torn").unwrap();
    let r = Rules::new(d.path());
    assert!(r.sets_damaged(P));
    assert!(r.off(P).is_empty());
    switch(&r, Set::Template, None);
    assert!(!r.sets_damaged(P));
    let kept = std::fs::read_dir(d.path().join("practice"))
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.unwrap().path()).ok())
        .any(|t| t == "{ torn");
    assert!(kept);
}

/// What is stored and means nothing never switches a rule off: MARVIN's rules
/// count in its place, and the pane is told.
#[test]
fn a_choice_that_means_nothing_is_marvins_rules() {
    let blank = json!({"set": "blank", "from": "template"});
    let table = json!({"set": "own", "from": "table"});
    let own = |change: serde_json::Value| {
        json!({"projects": {P: {"set": "own", "from": "template",
            "changes": {"template": {"builtin:ship-review": change}}}}})
    };
    for (n, sets) in [
        json!({"projects": {P: {"set": "templat"}}, "default": blank}),
        json!({"projects": {P: {"set": 7}}, "default": blank}),
        json!({"projects": {P: {}}, "default": blank}),
        json!({"projects": {P: "own"}, "default": blank}),
        json!({"projects": [], "default": blank}),
        json!({"projects": {P: {"set": "own", "from": "blnk"}}, "default": blank}),
        json!({"default": {"set": "blankk"}}),
        json!([]),
        own(json!({"tier": "denny"})),
        own(json!({"tier": 3})),
        own(json!({"brake": "alway"})),
        own(json!({"on": "false"})),
    ]
    .into_iter()
    .enumerate()
    {
        let (d, r) = rules();
        // The row of the table is off and must not come back with a bad choice.
        r.update(|rows| {
            rows.push(row("builtin:ship-review", "nudge", "retired"));
            ((), true)
        })
        .unwrap();
        std::fs::write(d.path().join("practice/sets.json"), sets.to_string()).unwrap();
        assert!(r.off(P).is_empty(), "{n}");
        assert!(r.gate(P, "builtin:ship-review").always(), "{n}");
        assert!(r.sets_damaged(P), "{n}");
        // The next choice cures it.
        switch(&r, Set::Template, None);
        assert!(!r.sets_damaged(P), "{n}");
    }
    // A row of the table that means nothing is as built, too.
    for (tier, status) in [("denny", "active"), ("deny", "activ"), ("", "")] {
        let (d, r) = rules();
        r.update(|rows| {
            rows.push(row("builtin:ship-review", tier, status));
            ((), true)
        })
        .unwrap();
        assert!(r.gate(P, "builtin:ship-review").always(), "{tier} {status}");
        assert!(r.sets_damaged(P), "{tier} {status}");
        let sets = json!({"projects": {P: table}}).to_string();
        std::fs::write(d.path().join("practice/sets.json"), sets).unwrap();
        assert!(r.gate(P, "builtin:ship-review").always(), "{tier} {status}");
        assert!(r.sets_damaged(P), "{tier} {status}");
        // MARVIN's own list does not read the table.
        switch(&r, Set::Template, None);
        assert!(!r.sets_damaged(P));
    }
    // What is good stays good.
    let (_d, r) = rules();
    assert!(!r.sets_damaged(P));
    switch(&r, Set::Own, Some(Start::Table));
    for change in [
        Change {
            on: Some(false),
            ..Change::default()
        },
        Change {
            tier: Some("nudge"),
            brake: Some("twice"),
            ..Change::default()
        },
    ] {
        r.change(P, "builtin:ship-review", &change)
            .unwrap()
            .unwrap();
        assert!(!r.sets_damaged(P));
    }
}

#[test]
fn a_rule_without_a_row_is_counted_too() {
    let (d, r) = rules();
    r.note("proj", "builtin:scope-met", Note::Fired);
    r.note("proj", "builtin:scope-met", Note::Fired);
    r.note("proj", "builtin:scope-met", Note::Bypass);
    r.note("proj", "no-such-rule", Note::Fired);
    let counts = r.counts("proj");
    let row = &counts["builtin:scope-met"];
    assert_eq!((&row["fired"], &row["bypasses"]), (&json!(2), &json!(1)));
    // The day of the first count, which later ones leave alone.
    assert!(row["since"].is_string());
    assert_eq!(counts.len(), 1);
    // Another project has its own.
    r.note("other", "builtin:ship-review", Note::Fired);
    assert_eq!(r.counts("proj"), counts);
    assert_eq!(r.counts("other")["builtin:ship-review"]["fired"], 1);
    assert!(r.counts("new").is_empty());
    // A count that began without its day does not get a later one.
    let old = json!({"projects": {"old": {"builtin:scope-met": {"fired": 7}}}});
    std::fs::write(d.path().join("practice/counts.json"), old.to_string()).unwrap();
    r.note("old", "builtin:scope-met", Note::Fired);
    assert_eq!(r.counts("old")["builtin:scope-met"], json!({"fired": 8}));
}

/// A stored level that a rule does not have works as built. Only the user's own
/// choice is worth a word.
#[test]
fn a_level_a_rule_does_not_have() {
    let go = "builtin:go-ahead";
    let at = |id: &str, tier: &str, accepted: &str| {
        let mut r = row(id, tier, "active");
        r["createdAt"] = "2026-09-01T10:00:00.000Z".into();
        r["acceptedAt"] = accepted.into();
        r
    };
    let table = |rows: Vec<Value>| {
        let (d, r) = rules();
        r.update(|all| {
            all.extend(rows);
            ((), true)
        })
        .unwrap();
        (d, r)
    };
    // MARVIN wrote this row, and the user never touched its level.
    let (_d, r) = table(vec![at(go, "nudge", "2026-09-01T10:00:00.000Z")]);
    assert!(r.gate(P, go).stops());
    assert_eq!(r.missing_level(P, go), None);
    assert!(!r.sets_damaged(P));
    // This one the user set.
    let later = "2026-09-02T10:00:00.000Z";
    let (_d, r) = table(vec![
        at(go, "nudge", later),
        at("builtin:prose-question", "deny", later),
        at("builtin:ship-review", "nudge", later),
    ]);
    assert!(r.gate(P, go).stops());
    assert_eq!(r.missing_level(P, go).as_deref(), Some("nudge"));
    assert_eq!(r.gate(P, "builtin:prose-question").tier, "nudge");
    assert_eq!(
        r.missing_level(P, "builtin:prose-question").as_deref(),
        Some("deny")
    );
    // A level the rule has is the user's, and nothing is said about it.
    assert_eq!(r.gate(P, "builtin:ship-review").tier, "nudge");
    assert_eq!(r.missing_level(P, "builtin:ship-review"), None);
    // Advice where the start text has no words of the rule: the rule is as it
    // is built, and its row adds nothing to that text.
    let (_d, advice) = table(vec![
        at("builtin:plan-spine", "prompt", later),
        at("builtin:graphify-first", "prompt", later),
    ]);
    assert!(advice.gate(P, "builtin:plan-spine").stops());
    assert_eq!(
        advice.missing_level(P, "builtin:plan-spine").as_deref(),
        Some("prompt")
    );
    assert!(!advice.gate(P, "builtin:graphify-first").stops());
    assert!(!advice.prompt_block(P).contains("plan-spine"));
    // A new choice ends it.
    let stop = Change {
        tier: Some("deny"),
        ..Change::default()
    };
    r.change(P, go, &stop).unwrap().unwrap();
    assert_eq!(r.missing_level(P, go), None);
    // Under MARVIN's own list there is nothing of the user's.
    switch(&r, Set::Template, None);
    assert_eq!(r.missing_level(P, "builtin:prose-question"), None);
}
