//! What a person does with a question in a panel (spec 145): one press answers it, each reply on
//! its way has its own Undo, and the keys of the list.
use super::*;
use glint_agent_ui::agent::panel::Answer;
use gpui_kit::{
    Focusable as _, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    Pixels, Point,
};
use std::time::Instant;

/// An agent that writes `words` and then asks `questions`.
fn asks(words: &str, questions: serde_json::Value) -> Vec<Step> {
    let request = json!({"type":"control_request","request_id":"ask-list","request":{
        "subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"input",
        "input":{"questions":questions}
    }});
    let mut steps = app::replies(words);
    steps.push(Step::Say(request.to_string()));
    steps.push(Step::ReadFor("ask-list".into()));
    steps
}

/// One question whose second answer is recommended.
fn column() -> Vec<Step> {
    asks(
        "The table has no order yet.",
        json!([{"question":"Which column?","options":[
            {"label":"Name"},{"label":"Age (Recommended)"},{"label":"Height"}
        ]}]),
    )
}

/// The panel `probe.inbox` of the test extension, which gives a minute for Undo.
fn inbox(app: &mut App, name: &str) -> (Installed, Entity<PanelItem>) {
    let store = Installed::new(name);
    store.add_probe(&["chats"]);
    store.read(app.cx);
    app.run("probe.inbox");
    click("extension-panel-grant", app.cx);
    let tab = tabs(&app.workspace, app.cx).remove(0);
    wait_for_view(&tab, app.cx);
    (store, tab)
}

/// A chat with its question in the panel. Gives the chat and its row's id.
fn asked(
    app: &mut App,
    tab: &Entity<PanelItem>,
    name: &str,
    turn: Vec<Step>,
) -> (Entity<AgentView>, String) {
    let chat = app.new_chat(name, &[turn]);
    app.with(&chat, |v, _, cx| v.send(name, cx));
    let id = format!("chat-{}", chat.entity_id().as_u64());
    app.until("the question row", |app| {
        rows(tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
    app.run("probe.inbox");
    (chat, id)
}

fn leak(selector: String) -> &'static str {
    selector.leak()
}

fn list_has_keyboard(app: &mut App, tab: &Entity<PanelItem>) {
    let list = tab.read_with(app.cx, |tab, cx| tab.focus_handle(cx));
    app.cx.update(|window, cx| window.focus(&list, cx));
    common::frame(app.cx);
}

/// The event the extension got last, as it echoes it.
fn heard(app: &mut App, tab: &Entity<PanelItem>) -> serde_json::Value {
    let view = tab.read_with(app.cx, |tab, cx| tab.view(cx));
    view.map_or(json!(null), |view| view.memory["event"].clone())
}

fn hears(app: &mut App, tab: &Entity<PanelItem>, event: serde_json::Value) {
    app.held("the extension's view of the gesture", |app| {
        heard(app, tab) == event
    });
}

/// Goes past the time for Undo.
fn minute(app: &mut App) {
    app.cx.executor().advance_clock(Duration::from_secs(61));
    common::settle(app.cx);
}

fn undo_key(app: &mut App) -> &'static str {
    match app.cx.update(|_, cx| glint_ui::platform(cx)).is_mac() {
        true => "cmd-z",
        false => "ctrl-z",
    }
}

#[gpui_kit::test]
fn a_press_is_the_answer_and_undo_gives_the_form_back(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "one-press");
    let (chat, id) = asked(&mut app, &tab, "pressed", column());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    let undo = format!("extension-undo-{}", target(&mut app, &tab, &id));
    assert!(app.draws(leak(undo)), "it is taken back in the row itself");
    assert!(
        !app.draws("panel-choice-0-0"),
        "the answer is in their place"
    );
    app.click_drawn("extension-panel-undo");
    assert!(app.draws("panel-choice-0-0"), "the form is back");
    minute(&mut app);
    assert!(app.waits(&chat), "what was taken back never goes");
    app.click_drawn("panel-choice-0-2");
    assert!(app.waits(&chat), "there is still time");
    minute(&mut app);
    receives(&mut app, "pressed", "Height");
}

/// What the row `id` answers.
fn target(app: &mut App, tab: &Entity<PanelItem>, id: &str) -> String {
    tab.read_with(app.cx, |tab, cx| {
        let view = tab.view(cx).expect("a view");
        let mut rows = view.sections.iter().flat_map(|s| &s.rows);
        let row = rows.find(|row| row.id == id).expect("the row");
        row.target.clone().expect("its target")
    })
}

#[gpui_kit::test]
fn without_time_for_undo_a_press_only_marks(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "no-undo");
    let (chat, id) = asked(&mut app, &tab, "marked", column());
    list_has_keyboard(&mut app, &tab);
    common::keys("n", app.cx);
    app.until("a row without Undo", |app| {
        tab.read_with(app.cx, |tab, cx| {
            tab.view(cx).is_some_and(|v| v.memory["hurry"] == true)
        })
    });
    let row = leak(format!("extension-row-{id}"));
    // Without a way back no key of the list answers either: Enter opens the row and closes it.
    common::keys("j", app.cx);
    assert!(!app.draws(leak(format!("extension-quick-{id}"))));
    common::keys("enter", app.cx);
    assert!(app.draws("panel-choice-0-0"));
    common::keys("enter", app.cx);
    assert!(!app.draws("panel-choice-0-0"));
    app.click_drawn(row);
    app.click_drawn("panel-choice-0-0");
    common::keys("3", app.cx);
    minute(&mut app);
    assert!(app.waits(&chat), "a mark is not an answer");
    app.click_drawn("panel-submit");
    receives(&mut app, "marked", "Height");
}

#[gpui_kit::test]
fn two_replies_go_each_in_its_time(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "two");
    let (a, first) = asked(&mut app, &tab, "one", column());
    let (b, second) = asked(&mut app, &tab, "two", column());
    let (c, third) = asked(&mut app, &tab, "three", column());
    let key = undo_key(&mut app);
    for id in [&first, &second] {
        app.click_drawn(leak(format!("extension-row-{id}")));
        app.click_drawn("panel-choice-0-1");
    }
    // In a field the key is the field's.
    app.click_drawn(leak(format!("extension-row-{third}")));
    app.click_drawn("panel-input-0");
    common::typed("No", app.cx);
    common::keys(key, app.cx);
    common::keys("escape", app.cx);
    app.click_drawn("panel-choice-0-1");
    let undo = |app: &mut App, id: &str| {
        let target = target(app, &tab, id);
        leak(format!("extension-undo-{target}"))
    };
    let buttons = [&first, &second, &third].map(|id| undo(&mut app, id));
    assert!(buttons.iter().all(|button| app.draws(button)));
    // The first one by its own button, and the latest by the key.
    let place = app.cx.debug_bounds(buttons[0]).expect("Undo in its row");
    app.cx.simulate_click(place.center(), Modifiers::none());
    common::settle(app.cx);
    assert!(!app.draws(buttons[0]));
    list_has_keyboard(&mut app, &tab);
    common::keys(key, app.cx);
    assert!(!app.draws(buttons[2]));
    assert!(app.draws(buttons[1]), "the other reply stays");
    minute(&mut app);
    receives(&mut app, "two", "Age (Recommended)");
    app.until("only that one went", |app| !app.waits(&b));
    assert!(app.waits(&a) && app.waits(&c));
}

fn three() -> Vec<Step> {
    let options =
        |names: &[&str]| -> Vec<_> { names.iter().map(|name| json!({"label":name})).collect() };
    asks(
        "Three things to settle.",
        json!([
            {"question":"Which column?","options":options(&["Name","Age"])},
            {"question":"Which way?","options":options(&["Up","Down"])},
            {"question":"Which marks?","options":options(&["Dots","Lines"]),"multiSelect":true}
        ]),
    )
}

#[gpui_kit::test]
fn questions_come_one_at_a_time_and_an_answer_can_be_changed(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "three");
    let (chat, id) = asked(&mut app, &tab, "all", three());
    app.click_drawn(leak(format!("extension-row-{id}")));
    assert!(!app.draws("panel-send-now"), "nothing is answered yet");
    app.click_drawn("panel-choice-0-0");
    assert!(app.draws("panel-open-question-1"));
    app.click_drawn("panel-choice-1-0");
    // Back to the first one. The questions that are answered are not asked again.
    app.click_drawn("panel-question-0");
    app.click_drawn("panel-choice-0-1");
    assert!(app.draws("panel-open-question-2"));
    app.click_drawn("panel-choice-2-0");
    app.click_drawn("panel-choice-2-1");
    assert!(!app.draws("extension-panel-undo"), "several can be marked");
    app.click_drawn("panel-submit");
    assert!(app.draws("extension-panel-undo"));
    minute(&mut app);
    app.until("the answers went", |app| !app.waits(&chat));
    let lines = receives(&mut app, "all", "ask-list").join("\n");
    for answer in [
        r#""Which column?":"Age""#,
        r#""Which way?":"Up""#,
        r#""Which marks?":"Dots, Lines""#,
    ] {
        assert!(lines.contains(answer), "{answer} in {lines}");
    }
}

#[gpui_kit::test]
fn send_now_sends_what_is_answered_and_skips_the_rest(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "send-now");
    let (chat, id) = asked(&mut app, &tab, "part", three());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("panel-send-now");
    // Taken back, the answers are still there.
    app.click_drawn("extension-panel-undo");
    assert!(app.draws("panel-open-question-1"));
    app.click_drawn("panel-send-now");
    minute(&mut app);
    app.until("the answer went", |app| !app.waits(&chat));
    let lines = receives(&mut app, "part", "ask-list").join("\n");
    assert!(lines.contains(r#""Which column?":"Name""#), "{lines}");
    assert!(!lines.contains(r#""Which way?":"Up""#), "{lines}");
}

#[gpui_kit::test]
fn an_answer_of_ones_own_goes_with_enter_and_escape_keeps_the_draft(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "own-words");
    let (chat, id) = asked(&mut app, &tab, "written", column());
    let row = leak(format!("extension-row-{id}"));
    app.click_drawn(row);
    app.click_drawn("panel-input-0");
    // Enter with nothing written sends nothing, and the field keeps the keyboard.
    common::keys("enter", app.cx);
    common::typed("2", app.cx);
    common::keys("escape", app.cx);
    assert!(app.draws("panel-choice-0-0"), "Escape goes to the choices");
    assert!(!app.draws("panel-submit"), "the field is closed");
    // Another row, another view: the draft is still there.
    common::keys("escape", app.cx);
    assert!(!app.draws("panel-choice-0-0"), "and then out of the row");
    assert!(
        !app.draws(leak(format!("extension-quick-{id}"))),
        "a row with a draft does not offer another answer"
    );
    let (_other, _) = asked(&mut app, &tab, "later", column());
    app.click_drawn(row);
    app.click_drawn("panel-input-0");
    common::typed(" columns", app.cx);
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-undo"));
    minute(&mut app);
    app.until("the answer went", |app| !app.waits(&chat));
    receives(&mut app, "written", "2 columns");
}

#[gpui_kit::test]
fn enter_answers_a_row_with_a_quick_reply_and_a_click_never_does(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "quick");
    let (plain, first) = asked(&mut app, &tab, "plain", question());
    let (quick, second) = asked(&mut app, &tab, "quick", column());
    // A click opens the row, also where the answer stands.
    app.click_drawn(leak(format!("extension-row-{second}")));
    assert!(app.draws("panel-choice-0-1"));
    minute(&mut app);
    assert!(app.waits(&quick));
    common::keys("escape", app.cx);
    let offer = leak(format!("extension-quick-{second}"));
    assert!(
        app.draws(offer),
        "the row with the cursor offers its answer"
    );
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-undo"));
    assert!(!app.draws("panel-choice-0-1"), "the row stays closed");
    // One Enter too many neither answers again nor opens the row.
    common::keys("enter", app.cx);
    assert!(app.draws("extension-panel-undo"));
    app.click_drawn("extension-panel-undo");
    app.click_drawn(offer);
    minute(&mut app);
    receives(&mut app, "quick", "Age (Recommended)");
    app.until("the answered row leaves", |app| {
        rows(&tab, app.cx).iter().all(|r| r.0 != second || !r.2)
    });
    // Without a recommended answer Enter opens the row, and closes it.
    let place = rows(&tab, app.cx).iter().position(|r| r.0 == first);
    common::keys("home", app.cx);
    for _ in 0..place.expect("the first row") {
        common::keys("j", app.cx);
    }
    common::keys("enter", app.cx);
    assert!(app.draws("panel-choice-0-1"));
    common::keys("enter", app.cx);
    assert!(!app.draws("panel-choice-0-1"));
    minute(&mut app);
    assert!(app.waits(&plain));
}

#[gpui_kit::test]
fn numbers_and_enter_answer_the_open_row(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "numbers");
    let (a, first) = asked(&mut app, &tab, "number", column());
    let (_b, second) = asked(&mut app, &tab, "enter", column());
    list_has_keyboard(&mut app, &tab);
    common::keys("3", app.cx);
    assert!(!app.draws("extension-panel-undo"), "no row is open");
    app.click_drawn(leak(format!("extension-row-{first}")));
    common::keys("9", app.cx);
    assert!(
        !app.draws("extension-panel-undo"),
        "there is no such answer"
    );
    common::keys("3", app.cx);
    assert!(app.draws("extension-panel-undo"));
    app.click_drawn(leak(format!("extension-row-{second}")));
    common::keys("enter", app.cx);
    let both = app
        .cx
        .update(|_, cx| tab.read(cx).content().read(cx).replies.len());
    assert_eq!(both, 2);
    assert!(app.waits(&a));
    minute(&mut app);
    receives(&mut app, "number", "Height");
    receives(&mut app, "enter", "Age (Recommended)");
}

#[gpui_kit::test]
fn c_opens_the_chat_and_a_question_mark_the_keys(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "letters");
    let (chat, _) = asked(&mut app, &tab, "source", column());
    list_has_keyboard(&mut app, &tab);
    common::keys("?", app.cx);
    assert!(app.draws("extension-panel-keys"));
    common::keys("escape", app.cx);
    assert!(!app.draws("extension-panel-keys"));
    // The keyboard is with the rows again.
    common::keys("j c", app.cx);
    app.until("the chat is in front", |app| app.in_sight(&chat));
    app.run("probe.inbox");
    list_has_keyboard(&mut app, &tab);
    common::keys("l", app.cx);
    app.until("the letters are the extension's", |app| {
        tab.read_with(app.cx, |tab, cx| {
            tab.view(cx).is_some_and(|v| v.memory["letters"] == true)
        })
    });
    common::keys("j c", app.cx);
    hears(
        &mut app,
        &tab,
        json!({"type":"action","owner":"","id":"copy"}),
    );
    common::keys("?", app.cx);
    hears(
        &mut app,
        &tab,
        json!({"type":"action","owner":"","id":"help"}),
    );
    assert!(!app.draws("extension-panel-keys"));
}

#[gpui_kit::test]
fn a_menus_key_works_with_the_menu_closed(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "menu-keys");
    let (_chat, id) = asked(&mut app, &tab, "later", column());
    list_has_keyboard(&mut app, &tab);
    common::keys("j d", app.cx);
    assert!(!app.draws("menu-content 0"));
    let event = json!({"type":"action","owner":id,"id":"snooze","option":"day"});
    hears(&mut app, &tab, event);
}

#[gpui_kit::test]
fn a_press_on_the_chosen_filter_goes_back_to_the_first(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "filters");
    for chosen in ["mine", "all"] {
        // Both times the same button.
        click("mine", app.cx);
        hears(&mut app, &tab, json!({"type":"filter","id":chosen}));
    }
}

#[gpui_kit::test]
fn the_agents_words_are_drawn_and_the_extension_never_gets_them(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "words");
    let (_asks, id) = asked(&mut app, &tab, "words", column());
    let (_silent, other) = asked(&mut app, &tab, "silent", question());
    app.click_drawn(leak(format!("extension-row-{id}")));
    assert!(app.draws("panel-words-before"));
    app.click_drawn(leak(format!("extension-row-{other}")));
    assert!(!app.draws("panel-words-before"), "this one wrote nothing");
    let waits = app.new_chat("permission", &[app::asks()]);
    app.with(&waits, |v, _, cx| v.send("permission", cx));
    app.until("the agent waits", |app| app.waits(&waits));
    let id = format!("chat-{}", waits.entity_id().as_u64());
    app.until("its row", |app| {
        rows(&tab, app.cx).iter().any(|r| r.0 == id)
    });
    app.run("probe.inbox");
    app.click_drawn(leak(format!("extension-row-{id}")));
    assert!(app.draws("panel-permission-asked"));
    let view = tab
        .read_with(app.cx, |tab, cx| tab.view(cx))
        .expect("a view");
    let given = view.memory["chats"].to_string();
    assert!(given.contains("Which column?"), "{given}");
    for secret in ["The table has no order yet", "cargo test"] {
        assert!(!given.contains(secret), "{secret} in {given}");
    }
}

#[gpui_kit::test]
fn the_cursor_goes_to_the_row_that_took_the_place(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "cursor");
    let mut chats: Vec<_> = ["first", "second", "third"]
        .into_iter()
        .map(|name| asked(&mut app, &tab, name, column()))
        .collect();
    list_has_keyboard(&mut app, &tab);
    let order: Vec<_> = rows(&tab, app.cx).into_iter().map(|r| r.0).collect();
    common::keys("j j", app.cx);
    let middle = chats.iter().position(|(_, id)| *id == order[1]);
    let (chat, _) = chats.remove(middle.expect("the row's chat"));
    app.close(chat);
    app.until("its row leaves", |app| rows(&tab, app.cx).len() == 2);
    app.run("probe.inbox");
    list_has_keyboard(&mut app, &tab);
    assert!(
        app.draws(leak(format!("extension-quick-{}", order[2]))),
        "the next row has the cursor"
    );
}

#[gpui_kit::test]
fn a_reply_whose_row_is_folded_away_can_still_be_taken_back(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "folded");
    let (chat, id) = asked(&mut app, &tab, "folded", column());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("section-label-Now");
    assert!(!app.draws(leak(format!("extension-row-{id}"))));
    app.click_drawn("extension-panel-undo");
    minute(&mut app);
    assert!(app.waits(&chat));
}

/// The second press of a key that is held.
fn held_key(app: &mut App, key: &'static str) {
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(key).expect("a key"),
        is_held: true,
        prefer_character_input: false,
    };
    app.cx.simulate_event(event);
    common::frame(app.cx);
}

/// Two clicks on the middle of the element, as fast as the system counts them for one gesture.
fn double_click(app: &mut App, selector: &'static str) {
    assert!(app.draws(selector), "{selector} is not drawn");
    let position = app.cx.debug_bounds(selector).expect("its place").center();
    double_click_at(app, position)
}

fn double_click_at(app: &mut App, position: Point<Pixels>) {
    app.cx
        .simulate_mouse_move(position, None, Modifiers::none());
    common::frame(app.cx);
    for click_count in 1..=2 {
        app.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count,
            ..Default::default()
        });
        app.cx.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count,
            ..Default::default()
        });
        common::frame(app.cx);
    }
}

fn point_at(app: &mut App, selector: &'static str) {
    assert!(app.draws(selector), "{selector} is not drawn");
    let position = app.cx.debug_bounds(selector).expect("its place").center();
    app.cx
        .simulate_mouse_move(position, None, Modifiers::none());
    common::frame(app.cx);
}

#[gpui_kit::test]
fn enter_sends_what_the_person_gave_before_what_is_recommended(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "own-first");
    let (_a, written) = asked(&mut app, &tab, "written", column());
    app.click_drawn(leak(format!("extension-row-{written}")));
    app.click_drawn("panel-input-0");
    common::typed("Weight", app.cx);
    // The words stand in the field, and the keyboard is with the list: after a click beside it.
    list_has_keyboard(&mut app, &tab);
    common::keys("enter", app.cx);
    minute(&mut app);
    receives(&mut app, "written", "Weight");
    // A closed field keeps a draft. Enter goes back to it and sends nothing in its place.
    let (b, drafted) = asked(&mut app, &tab, "drafted", column());
    app.click_drawn(leak(format!("extension-row-{drafted}")));
    app.click_drawn("panel-input-0");
    common::typed("Wei", app.cx);
    common::keys("escape enter", app.cx);
    assert!(!app.draws("extension-panel-undo"));
    common::typed("ght", app.cx);
    common::keys("enter", app.cx);
    minute(&mut app);
    receives(&mut app, "drafted", "Weight");
    app.until("it is answered", |app| !app.waits(&b));
}

/// Two questions, the first with a recommended answer.
fn two() -> Vec<Step> {
    asks(
        "Two things.",
        json!([
            {"question":"Which column?","options":[
                {"label":"Name"},{"label":"Age (Recommended)"}
            ]},
            {"question":"Which way?","options":[{"label":"Up (Recommended)"},{"label":"Down"}]}
        ]),
    )
}

#[gpui_kit::test]
fn enter_on_a_question_opened_again_keeps_its_answer(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "again");
    let (_chat, id) = asked(&mut app, &tab, "again", two());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("panel-question-0");
    list_has_keyboard(&mut app, &tab);
    common::keys("enter", app.cx);
    assert!(app.draws("panel-open-question-1"));
    app.click_drawn("panel-choice-1-1");
    minute(&mut app);
    let lines = receives(&mut app, "again", "ask-list").join("\n");
    for answer in [r#""Which column?":"Name""#, r#""Which way?":"Down""#] {
        assert!(lines.contains(answer), "{answer} in {lines}");
    }
}

#[gpui_kit::test]
fn what_was_written_and_deleted_is_not_an_answer(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "deleted");
    let (_chat, id) = asked(&mut app, &tab, "deleted", two());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-input-0");
    common::typed("ab", app.cx);
    common::keys("enter", app.cx);
    app.click_drawn("panel-question-0");
    app.click_drawn("panel-input-0");
    common::keys("end backspace backspace", app.cx);
    app.click_drawn("panel-question-1");
    app.click_drawn("panel-choice-1-1");
    // The first question has no answer any more, so it is asked again before anything goes.
    assert!(app.draws("panel-open-question-0"));
    app.click_drawn("panel-choice-0-0");
    minute(&mut app);
    let lines = receives(&mut app, "deleted", "ask-list").join("\n");
    assert!(lines.contains(r#""Which column?":"Name""#), "{lines}");
}

#[gpui_kit::test]
fn a_held_enter_and_a_double_click_answer_once(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "once");
    let (_chat, id) = asked(&mut app, &tab, "once", two());
    let row = leak(format!("extension-row-{id}"));
    app.click_drawn(row);
    list_has_keyboard(&mut app, &tab);
    common::keys("enter", app.cx);
    assert!(app.draws("panel-open-question-1"));
    held_key(&mut app, "enter");
    assert!(
        app.draws("panel-open-question-1"),
        "a held Enter goes no further"
    );
    app.click_drawn("panel-question-0");
    double_click(&mut app, "panel-choice-0-0");
    assert!(
        app.draws("panel-open-question-1"),
        "nor does a second click"
    );
    // Undo takes the place of the answer a closed row offers.
    let (_quick, other) = asked(&mut app, &tab, "quick", column());
    point_at(&mut app, leak(format!("extension-row-{other}")));
    double_click(&mut app, leak(format!("extension-quick-{other}")));
    assert!(app.draws("extension-panel-undo"), "the reply is on its way");
    // The command without a key, from the palette, does what the key does.
    list_has_keyboard(&mut app, &tab);
    app.cx.dispatch_action(glint_tools::list::SelectFirst);
    app.cx.dispatch_action(glint_tools::list::OpenSelected);
    common::frame(app.cx);
    assert!(!app.draws("panel-open-question-1"));
}

/// The replies that can be taken back, in words.
fn on_their_way(app: &mut App, tab: &Entity<PanelItem>) -> Vec<String> {
    tab.read_with(app.cx, |tab, cx| {
        let replies = tab.content().read(cx).replies.iter();
        let replies = replies.filter(|reply| reply.undo);
        replies.map(|reply| reply.answer.clone()).collect()
    })
}

#[gpui_kit::test]
fn a_double_click_does_nothing_to_what_comes_under_the_pointer(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "double");
    let long = || {
        let about = "What this one means for the table, in a line or two of its own.";
        let option = |label: &str| json!({"label":label,"description":about});
        asks(
            "Three ways.",
            json!([{"question":"Which column?","options":[
                option("Name"), option("Height"), option("As the system says (Recommended)")
            ]}]),
        )
    };
    let _chats = ["one", "two", "three"].map(|name| asked(&mut app, &tab, name, long()));
    let first = rows(&tab, app.cx).remove(0).0;
    let row = leak(format!("extension-row-{first}"));
    let quick = leak(format!("extension-quick-{first}"));
    // The form closes, and the next chat with its recommended answer comes under the pointer. Tried
    // from the top of the choice to its bottom: which row comes there depends on the place.
    app.click_drawn(row);
    for part in [0.1, 0.3, 0.5, 0.7, 0.9] {
        assert!(app.draws("panel-choice-0-1"));
        let choice = app.cx.debug_bounds("panel-choice-0-1").expect("its place");
        let (x, y) = (choice.size.width * 0.8, choice.size.height * part);
        double_click_at(&mut app, choice.origin + gpui_kit::point(x, y));
        assert_eq!(on_their_way(&mut app, &tab), ["Height"], "at {part}");
        list_has_keyboard(&mut app, &tab);
        let undo = undo_key(&mut app);
        common::keys(undo, app.cx);
    }
    // Undo in a closed row, and the answer that the row offers again in its place.
    app.click_drawn(row);
    app.click_drawn(quick);
    double_click(&mut app, "extension-panel-undo");
    assert_eq!(on_their_way(&mut app, &tab), [""; 0]);
}

#[gpui_kit::test]
fn a_look_at_the_field_loses_no_answer(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "look");
    let (_chat, id) = asked(&mut app, &tab, "look", three());
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    app.click_drawn("panel-choice-1-0");
    app.click_drawn("panel-question-0");
    app.click_drawn("panel-input-0");
    common::keys("escape", app.cx);
    app.click_drawn("panel-send-now");
    minute(&mut app);
    let lines = receives(&mut app, "look", "ask-list").join("\n");
    for answer in [r#""Which column?":"Name""#, r#""Which way?":"Up""#] {
        assert!(lines.contains(answer), "{answer} in {lines}");
    }
}

#[gpui_kit::test]
fn enter_marks_the_recommended_one_of_several_and_then_sends(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "mark");
    let turn = asks(
        "Marks.",
        json!([{"question":"Which marks?","multiSelect":true,"options":[
            {"label":"Dots"},{"label":"Lines (Recommended)"}
        ]}]),
    );
    let (_chat, id) = asked(&mut app, &tab, "mark", turn);
    app.click_drawn(leak(format!("extension-row-{id}")));
    common::keys("enter", app.cx);
    assert_eq!(on_their_way(&mut app, &tab), [""; 0], "more can be marked");
    common::keys("enter", app.cx);
    assert_eq!(on_their_way(&mut app, &tab).len(), 1);
}

#[gpui_kit::test]
fn beside_an_offered_answer_stands_the_question_it_answers(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "asks");
    let (_a, first) = asked(&mut app, &tab, "first", column());
    let (_b, second) = asked(&mut app, &tab, "second", column());
    let order: Vec<_> = rows(&tab, app.cx).into_iter().map(|r| r.0).collect();
    let words = |id: &str| leak(format!("extension-asks-{id}"));
    list_has_keyboard(&mut app, &tab);
    common::keys("home", app.cx);
    assert!(app.draws(words(&order[0])), "the row with the cursor");
    assert!(
        !app.draws(words(&order[1])),
        "the other has the extension's"
    );
    point_at(&mut app, leak(format!("extension-row-{}", order[1])));
    assert!(app.draws(words(&order[1])), "the row under the pointer");
    assert!(order.contains(&first) && order.contains(&second));
}

#[gpui_kit::test]
fn a_reply_out_of_sight_says_whose_it_is(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "whose");
    let (_chat, id) = asked(&mut app, &tab, "whose", column());
    let reply = leak(format!("extension-reply-{}", target(&mut app, &tab, &id)));
    app.click_drawn(leak(format!("extension-row-{id}")));
    app.click_drawn("panel-choice-0-0");
    assert!(!app.draws(reply), "its own row says it");
    app.click_drawn("section-label-Now");
    assert!(app.draws(reply));
    let words = app.cx.debug_bounds(leak(format!("{reply}-words")));
    let undo = app.cx.debug_bounds("extension-panel-undo").expect("Undo");
    assert!(words.expect("its words").bottom() >= undo.center().y);
}

#[gpui_kit::test]
fn a_chat_hidden_until_it_changes_is_seen_when_it_waits_again(cx: &mut TestAppContext) {
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = install(&mut app, "activity-hide");
    let mut turn = question();
    turn.push(Step::Wait("work".into()));
    turn.extend(question());
    let chat = app.new_chat("hidden", &[turn]);
    app.with(&chat, |v, _, cx| v.send("hidden", cx));
    let id = format!("chat-{}", chat.entity_id().as_u64());
    let shows = |app: &mut App| rows(&tab, app.cx).iter().any(|r| r.0 == id);
    app.until("its row", |app| {
        rows(&tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
    app.run("panel.show");
    list_has_keyboard(&mut app, &tab);
    common::keys("j h", app.cx);
    app.held("the row is hidden", |app| !shows(app));
    app.with(&chat, |v, _, cx| {
        let q = v.panel_questions().remove(0);
        assert!(v.answer_panel(&q, &[Answer::Choice(vec![1])], cx));
    });
    app.until("the chat works, and its row is back", shows);
    let dir = app::agent(app.project, "hidden");
    glint_agent::fake::open_gate(&dir, "work").expect("a gate");
    app.until("it waits again", |app| app.waits(&chat));
    app.until("the row with its question", |app| {
        rows(&tab, app.cx).iter().any(|r| r.0 == id && r.2)
    });
}

/// A chat of the random test, and what its agent is to hear.
struct Asks {
    name: String,
    row: String,
    chat: Entity<AgentView>,
    /// How many of its questions are answered.
    done: usize,
    /// The answer on its way, and when it goes.
    sends: Option<(&'static str, Instant)>,
    heard: Vec<String>,
}

const LABELS: [&str; 3] = ["Name", "Age", "Height"];
const QUESTIONS: usize = 5;

impl Asks {
    fn hears(&mut self, answer: &str) {
        let question = self.done + 1;
        self.heard
            .push(format!(r#""Question {question}?":"{answer}""#));
        self.done += 1;
        self.sends = None;
    }

    /// The answers its agent read, one for a line it asked for.
    fn read(&self, app: &App) -> Vec<String> {
        let lines = glint_agent::fake::received(&app::agent(app.project, &self.name));
        let answers = lines.iter().filter_map(|line| {
            let (_, answers) = line.split_once(r#""answers":{"#)?;
            Some(answers.split_once('}')?.0.to_owned())
        });
        answers.collect()
    }
}

/// Whatever is answered, taken back and answered in the chat itself, in whatever order and time,
/// every agent hears the answers that were not taken back, each once.
#[gpui_kit::test(iterations = 3)]
fn random_replies_match_a_plain_model(cx: &mut TestAppContext) {
    let rng = &mut glint_platform::seeds::Rng::new(cx.executor().rng().random::<u64>());
    let project = Project::new(&[]);
    let mut app = App::open(&project, json!({"glint.agents.mainChat":false}), cx);
    common::trust(&app.workspace, app.cx);
    let (_store, tab) = inbox(&mut app, "random");
    let turn = || -> Vec<Step> {
        let options: Vec<_> = LABELS.iter().map(|label| json!({"label":label})).collect();
        let one = |n: usize| {
            let request = json!({"type":"control_request","request_id":format!("ask-{n}-"),
            "request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion",
                "tool_use_id":format!("input-{n}"),"input":{"questions":[
                    {"question":format!("Question {n}?"),"options":options}
                ]}}});
            [
                Step::Say(request.to_string()),
                Step::ReadFor(format!("ask-{n}-")),
            ]
        };
        (1..=QUESTIONS).flat_map(one).collect()
    };
    let mut chats: Vec<Asks> = ["one", "two", "three"]
        .into_iter()
        .map(|name| {
            let (chat, row) = asked(&mut app, &tab, name, turn());
            Asks {
                name: name.into(),
                row,
                chat,
                done: 0,
                sends: None,
                heard: Vec::new(),
            }
        })
        .collect();
    let key = undo_key(&mut app);
    // The replies on their way, the latest at the end, and the open row.
    let (mut order, mut open): (Vec<usize>, Option<usize>) = (Vec::new(), None);
    let mut log: Vec<String> = Vec::new();
    for _ in 0..16 {
        let at = rng.below(chats.len());
        let asks = chats[at].done < QUESTIONS;
        match rng.next_u64() % 8 {
            0..=2 if asks && chats[at].sends.is_none() => {
                if open != Some(at) {
                    app.click_drawn(leak(format!("extension-row-{}", chats[at].row)));
                    open = Some(at);
                }
                let choice = rng.below(LABELS.len());
                app.click_drawn(leak(format!("panel-choice-0-{choice}")));
                let goes = app.cx.executor().now() + Duration::from_secs(60);
                chats[at].sends = Some((LABELS[choice], goes));
                order.push(at);
                log.push(format!("{at} answers {}", LABELS[choice]));
            }
            3 if !order.is_empty() => {
                list_has_keyboard(&mut app, &tab);
                common::keys(key, app.cx);
                let latest = order.pop().expect("a reply");
                chats[latest].sends = None;
                log.push(format!("the latest, {latest}, is taken back"));
            }
            4 if chats[at].sends.is_some() => {
                let target = target(&mut app, &tab, &chats[at].row);
                let undo = leak(format!("extension-undo-{target}"));
                app.click_drawn(undo);
                chats[at].sends = None;
                order.retain(|had| *had != at);
                log.push(format!("{at} is taken back"));
            }
            5 if asks => {
                let choice = rng.below(LABELS.len());
                app.with(&chats[at].chat, |chat, _, cx| {
                    let question = chat.panel_questions().remove(0);
                    assert!(chat.answer_panel(&question, &[Answer::Choice(vec![choice])], cx));
                });
                chats[at].hears(LABELS[choice]);
                order.retain(|had| *had != at);
                log.push(format!("{at} is answered in the chat: {}", LABELS[choice]));
            }
            _ => {
                app.cx.executor().advance_clock(Duration::from_secs(35));
                log.push("35 seconds".into());
            }
        }
        common::settle(app.cx);
        let now = app.cx.executor().now();
        for chat in &mut chats {
            if let Some((answer, _)) = chat.sends.filter(|(_, goes)| *goes <= now) {
                chat.hears(answer)
            }
        }
        order.retain(|at| chats[*at].sends.is_some());
        // Each agent has read its answers and asked the next question, and the panel shows it.
        // The clock stands still meanwhile, so nothing more goes.
        for chat in &chats {
            app.held(&format!("{} after {log:#?}", chat.name), |app| {
                let next = format!("Question {}?", chat.done + 1);
                let asked = tab.read_with(app.cx, |tab, cx| {
                    let content = tab.content().read(cx);
                    let view = content.view.as_ref()?;
                    let mut rows = view.sections.iter().flat_map(|section| &section.rows);
                    let row = rows.find(|row| row.id == chat.row)?;
                    let target = content.targets.get(row.target.as_ref()?)?;
                    Some(target.question.as_ref()?.items[0].text.clone())
                });
                chat.read(app) == chat.heard && asked == (chat.done < QUESTIONS).then_some(next)
            });
        }
        let sending: Vec<_> = order
            .iter()
            .map(|at| chats[*at].sends.expect("a reply").0.to_owned())
            .collect();
        assert_eq!(on_their_way(&mut app, &tab), sending, "after {log:#?}");
    }
}
