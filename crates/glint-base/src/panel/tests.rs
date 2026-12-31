use super::*;
use glint_extensions::glint::manifest::{PanelAccess, PanelContribution};
use glint_extensions::glint::panel::{Invalid, Tone, View};
use serde_json::json;

fn panel() -> PanelContribution {
    PanelContribution {
        id: "sample.view".into(),
        title: "Activity".into(),
        ru: None,
        status_bar: true,
        access: vec![
            PanelAccess::Chats,
            PanelAccess::Reply,
            PanelAccess::Storage,
            PanelAccess::Notifications,
        ],
    }
}

#[test]
fn local_panel_state_is_scoped_bounded_and_survives_reopening() {
    let root = glint_platform::temp::run_dir("glint-base").join("panel_store");
    let first = StateFile::new(&root, "sample", "sample.one").expect("first");
    let next = StateFile::new(&root, "sample", "sample.two").expect("second");
    let other = StateFile::new(&root, "example", "example.one").expect("another extension");
    assert!(StateFile::new(&root, "sample", "../other").is_none());
    assert!(StateFile::new(&root, "sample", "example.one").is_none());
    assert!(StateFile::new(&root, "..", "...one").is_none());
    first.save(&json!({"seen":[1,2]})).expect("save");
    first
        .save(&json!("x".repeat(65537)))
        .expect_err("bounded state");
    let reopened = StateFile::new(&root, "sample", "sample.one").expect("reopen");
    assert_eq!(reopened.read().expect("record"), json!({"seen":[1,2]}));
    assert!(other.read().expect("empty").is_null());
    assert!(next.read().expect("empty").is_null());
    reopened.save(&Value::Null).expect("reset");
    assert_eq!(first.read().expect("after reset"), Value::Null);
}

#[test]
fn a_retired_panel_cannot_save_over_its_replacement() {
    let root = glint_platform::temp::run_dir("glint-base").join("panel_replace");
    let old = StateFile::new(&root, "sample", "sample.one").expect("first");
    old.save(&json!(1)).expect("first save");
    let queued = old;
    let new = StateFile::new(&root, "sample", "sample.one").expect("second");
    new.save(&json!(2)).expect("new value");
    queued.save(&json!(0)).expect("old write is superseded");
    assert_eq!(new.read().expect("saved state"), json!(2));
}

fn view() -> Value {
    json!({"title":"Results","status":{"text":"2","tone":"warning"},
        "sections":[{"id":"first","title":"Live","rows":[
            {"id":"b","title":"Second","target":"source2","reply":{"undoMs":4000}},
            {"id":"a","title":"First","target":"source1","actions":[{"id":"when","label":"Later","options":[{"id":"today","label":"Today"}]}]}
        ]}],
        "filters":[{"id":"active","label":"Active","selected":true}],
        "state":{"x":1},"wakeAt":1780000000000u64,"notify":"A result is ready."})
}

fn read(raw: Value, permission: &PanelContribution) -> Result<View, Invalid> {
    View::read(raw, permission, |s| match s {
        "source1" => Some(false),
        "source2" => Some(true),
        _ => None,
    })
}

#[test]
fn the_guest_chooses_order_but_only_the_host_can_bind_a_row() {
    let p = panel();
    let accepted = read(view(), &p).expect("a panel");
    assert_eq!(accepted.sections[0].rows[0].id, "b");
    assert_eq!(accepted.sections[0].rows[1].id, "a");
    assert_eq!(accepted.status.expect("status").tone, Tone::Warning);
    for target in ["source1", "unknown", ""] {
        let mut value = view();
        value["sections"][0]["rows"][0]["target"] = json!(target);
        assert!(
            read(value, &p).is_err(),
            "the guest cannot make {target} answerable"
        );
    }
    for (key, v) in [
        ("command", json!("anything.execute")),
        ("href", json!("file:///")),
        ("title", json!("")),
        ("id", json!("b")),
    ] {
        let mut raw = view();
        raw["sections"][0]["rows"][1][key] = v;
        assert!(read(raw, &p).is_err(), "{key}");
    }
    for feature in [
        PanelAccess::Storage,
        PanelAccess::Reply,
        PanelAccess::Notifications,
    ] {
        let mut narrower = panel();
        narrower.access.retain(|access| *access != feature);
        assert!(read(view(), &narrower).is_err(), "{feature:?}");
    }
    let mut plain = panel();
    plain.status_bar = false;
    read(view(), &plain).expect_err("unrequested status");
    read(json!({}), &plain).expect("empty view");
}

#[test]
fn bounded_payloads_do_not_smuggle_an_action_or_large_state() {
    for raw in [
        json!({"state":"s".repeat(65537)}),
        json!({"title":"s".repeat(2048)}),
        json!({"notify":"a\0b"}),
        json!({"sections":vec![json!({"id":"a","title":"A"});33]}),
        json!({"status":{"text":"x".repeat(130)}}),
        json!({"status":{"text":"A","command":"git.push"}}),
        json!({"sections":[{"id":"s","title":"A","rows":[{"id":"1","title":"x","target":"source2","reply":{"undoMs":60001}}]}]}),
        json!({"sections":[{"id":"s","title":"A","rows":[{"id":"1","title":"x","target":"source2","reply":{"answer":"grant"}}]}]}),
        json!({"actions":[{"id":"bad","label":"A","options":[{"id":"run","label":""}]}]}),
    ] {
        read(raw, &panel()).expect_err("invalid response");
    }
}

#[test]
fn panel_shortcuts_and_action_owners_are_unambiguous() {
    for value in [
        json!({"sections":[{"id":"shared","title":"Group","rows":[{"id":"shared","title":"Entry"}]}]}),
        json!({"actions":[{"id":"help","label":"Help","key":"J"}]}),
        json!({"actions":[{"id":"more","label":"More","key":"t","options":[{"id":"now","label":"Now"}]}]}),
        json!({"sections":[{"id":"first","title":"Group","actions":[{"id":"next","label":"More","key":"m"}]}]}),
    ] {
        read(value, &panel()).expect_err("the action must be reachable as declared");
    }
    read(
        json!({"actions":[{"id":"start","label":"Start","key":"s"}]}),
        &panel(),
    )
    .expect("a panel shortcut");
}

#[test]
fn panel_objects_have_names_even_when_all_fields_have_defaults() {
    for raw in [
        json!([]),
        json!(["title"]),
        json!({"status":["label","warning","tooltip"]}),
        json!({"filters":[["one","First",false,null]]}),
        json!({"actions":[["run","Run",null,[]]]}),
        json!({"sections":[["id","Title",null,false,[],[]]]}),
    ] {
        read(raw, &panel()).expect_err("positional JSON cannot silently reset saved state");
    }
    read(json!({"state":[1,2]}), &panel()).expect("state itself may be an array");
}

#[test]
fn a_guest_error_names_its_panel_and_category() {
    use glint_extensions::glint::panel::InvalidKind;
    let mut p = panel();
    p.access.retain(|a| a != &PanelAccess::Notifications);
    for (value, kind) in [
        (json!({"notify":"Message"}), InvalidKind::Access),
        (json!({"memory":"x".repeat(65537)}), InvalidKind::StateSize),
        (
            json!({"filters":[{"id":"one","label":"One","target":"gone"}]}),
            InvalidKind::Target,
        ),
        (json!([]), InvalidKind::Structure),
    ] {
        let error = read(value, &p).expect_err("invalid response");
        assert_eq!(error.panel, p.id);
        assert_eq!(error.kind, kind);
    }
}

#[test]
fn random_panel_events_preserve_gestures_and_coalesce_source_changes() {
    use glint_platform::seeds::{self, DEFAULT_ITERATIONS};
    seeds::run(
        env!("CARGO_PKG_NAME"),
        "random_panel_events_preserve_gestures_and_coalesce_source_changes",
        DEFAULT_ITERATIONS,
        |rng| {
            let mut events = Mailbox::default();
            let mut pending = Vec::new();
            let mut fresh = false;
            for i in 0..400 {
                match rng.below(4) {
                    0 | 1 => {
                        events.changed();
                        fresh = true;
                    }
                    2 => {
                        let e = json!({"type":"action","id":i});
                        if pending.len() < 32 {
                            assert!(events.push(e.clone()));
                            pending.push(e);
                        } else {
                            assert!(!events.push(e));
                        }
                    }
                    _ => {
                        let expected = if pending.is_empty() {
                            fresh.then(|| json!({"type":"sync"}))
                        } else {
                            Some(pending.remove(0))
                        };
                        fresh = false;
                        assert_eq!(events.take(), expected);
                    }
                }
            }
        },
    );
}
