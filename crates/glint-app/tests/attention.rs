//! A sound and the app icon's badge for chats that need the person: which sound plays and when, and
//! what the icon shows on each system. A recording stands in for the system's output and the app's
//! icon, and holds the time sounds are measured by, so no test here waits for a pause to pass.

use std::path::Path;
use std::time::{Duration, Instant};

use glint_app::attention::{self, Badge, Chime, Overlay, Sound};
use glint_l10n::Locale;

/// Windows' overlay on the taskbar button.
fn overlay(text: &str, description: &str) -> Badge {
    Badge::Overlay(Some(Overlay {
        text: text.into(),
        description: description.into(),
    }))
}

/// The Dock's label, the taskbar's overlay and what a screen reader says of it, and the launcher's
/// count.
#[test]
fn the_badge_on_each_system() {
    use Locale::{En, Ru};
    use glint_platform::Platform::{Linux, Mac, Windows};
    for (platform, locale, count, shown) in [
        (Mac, En, 0, Badge::DockLabel(None)),
        (Mac, En, 120, Badge::DockLabel(Some("120".into()))),
        (Windows, En, 0, Badge::Overlay(None)),
        (Windows, En, 1, overlay("1", "1 chat needs you")),
        (Windows, En, 9, overlay("9", "9 chats need you")),
        (Windows, En, 10, overlay("9+", "10 chats need you")),
        (Windows, Ru, 3, overlay("3", "3 чата ждут вас")),
        (Windows, Ru, 21, overlay("9+", "21 чат ждёт вас")),
        (Linux, En, 0, Badge::LauncherCount(0)),
        (Linux, En, 120, Badge::LauncherCount(120)),
    ] {
        assert_eq!(attention::badge(platform, count, locale), shown);
    }
}

/// Of several sounds at once one plays, `needs-you` first. What comes within 1.5 s of it makes no
/// sound of its own, unless a chat needs the person after a `done`.
#[test]
fn several_at_once_play_once() {
    use Sound::{Done, NeedsYou};
    let start = Instant::now();
    let mut chime = Chime::default();
    for (ms, due, plays) in [
        (0, &[Done, NeedsYou, Done][..], Some(NeedsYou)),
        (500, &[Done], None),
        (1499, &[NeedsYou], None),
        (1500, &[Done], Some(Done)),
        (2900, &[Done], None),
        (2950, &[NeedsYou], Some(NeedsYou)),
        (4000, &[Done], None),
        (9000, &[], None),
    ] {
        let now = start + Duration::from_millis(ms);
        assert_eq!(chime.ring(due, now), plays, "at {ms} ms");
    }
}

/// The sounds are Glint's own files, each under 0.5 s and 50 KB.
#[test]
fn the_sounds_are_short() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sounds");
    for (sound, file) in [
        (Sound::NeedsYou, "needs-you.ogg"),
        (Sound::Done, "done.ogg"),
    ] {
        let bytes = sound.bytes();
        let kept = std::fs::read(folder.join(file)).expect("the sound's file");
        assert!(bytes == kept, "{file} is the one played");
        assert!(bytes.len() < 50 * 1024, "{file}: {} bytes", bytes.len());
        let length = glint_media::cue::length(bytes).expect("the sound decodes");
        let most = Duration::from_millis(500);
        assert!(
            length > Duration::ZERO && length < most,
            "{file}: {length:?}"
        );
    }
    // Made for Glint, as the folder says, with the script that made them.
    let readme = std::fs::read_to_string(folder.join("README.md")).expect("the sounds' README");
    assert!(readme.contains("make.py"), "{readme}");
    assert!(folder.join("make.py").is_file());
}

/// What the app plays and shows, in Glint's window.
#[cfg(unix)]
mod in_the_window {
    use glint_agent::fake::{self, Step, workflow};
    use glint_agent_ui::agent::chats_list;
    use glint_app::attention::{self, Badge, Sound, TOGETHER};
    use glint_platform::Platform;
    use gpui_kit::TestAppContext;
    use serde_json::json;

    use super::overlay;
    use crate::app::{App, RESULT, agent, asks, replies};
    use crate::common::{self, Project};

    /// A chat out of sight plays `done` when its turn ends, and `needs-you` when it starts to wait.
    /// A turn whose workflow goes on has not ended. One on screen plays nothing, unless
    /// `glint.agents.sound` is `always`, and `off` plays nothing.
    #[gpui_kit::test]
    fn sounds_for_waiting_and_done(cx: &mut TestAppContext) {
        let project = Project::rust();
        let mut app = App::open(&project, json!({}), cx);
        app.act(|_, window, _| window.activate_window());
        let heard = app.cx.update(|_, cx| attention::record(cx));
        let mut greets = workflow::launched("w", "greet");
        greets.extend([Step::Say(RESULT.into()), Step::Wait("ends".into())]);
        greets.extend([workflow::ended("w", "completed"), Step::Wait("own".into())]);
        greets.extend(workflow::own_turn("plays", "All greeted."));
        greets.push(workflow::own_turn_result());
        let mut turns = vec![replies("Done."); 4];
        turns.extend([asks(), greets]);
        let chat = app.new_chat("plays", &turns);
        let other = app.blank_chat();

        for (setting, front, plays) in [
            ("whenHidden", &other, &[Sound::Done][..]),
            ("whenHidden", &chat, &[]),
            ("always", &chat, &[Sound::Done]),
            ("off", &other, &[]),
        ] {
            let settings = json!({"glint.agents.sound": setting});
            common::settings(&settings.to_string(), app.cx);
            app.bring_to_front(front);
            heard.pass(TOGETHER);
            let before = heard.played().len();
            app.say("Go on", &chat);
            let shown = front == &chat;
            assert_eq!(heard.played()[before..], *plays, "{setting}, {shown}");
        }

        common::settings("{}", app.cx);
        heard.pass(TOGETHER);
        let mut before = heard.played();
        app.with(&chat, |chat, _, cx| chat.send("Run the tests", cx));
        app.until("the question", |app| app.waits(&chat));
        before.push(Sound::NeedsYou);
        assert_eq!(heard.played(), before);
        app.allow(&chat);
        app.until("the end", |app| !app.runs(&chat));
        assert_eq!(heard.played(), before, "so soon after the other");

        heard.pass(TOGETHER);
        app.say("Greet everyone", &chat);
        assert_eq!(heard.played(), before, "the workflow runs");
        let dir = agent(&project, "plays");
        fake::open_gate(&dir, "ends").expect("the gate");
        app.held("the workflow's end", |app| {
            !chat.read_with(app.cx, |chat, _| chat.runs_workflow())
        });
        assert_eq!(heard.played(), before, "Claude Code goes on");
        fake::open_gate(&dir, "own").expect("the gate");
        app.held("the end", |app| {
            !chat.read_with(app.cx, |chat, _| chat.is_working())
        });
        before.push(Sound::Done);
        assert_eq!(heard.played(), before);
    }

    /// The badge is the title bar's count of the chats that wait, as the system the app follows
    /// shows it. An answer and a closed chat take from it, and `glint.agents.badge` hides it at
    /// once.
    #[gpui_kit::test]
    fn the_badge_is_the_title_bars_count(cx: &mut TestAppContext) {
        cx.update(|cx| glint_theme::set_platform(Platform::Windows, cx));
        let project = Project::rust();
        let mut app = App::open(&project, json!({}), cx);
        let heard = app.cx.update(|_, cx| attention::record(cx));
        let shows = |app: &mut App| {
            let chats = app.cx.update(|_, cx| chats_list::chats(cx));
            let waiting = chats.read_with(app.cx, |chats, _| chats.waiting());
            (waiting, heard.badge())
        };
        let none = Badge::Overlay(None);
        let one = overlay("1", "1 chat needs you");
        let two = overlay("2", "2 chats need you");
        let [first, second] = ["first", "second"].map(|name| app.new_chat(name, &[asks()]));
        assert_eq!(shows(&mut app), (0, none.clone()));

        for (chat, count, badge) in [(&first, 1, &one), (&second, 2, &two)] {
            app.with(chat, |chat, _, cx| chat.send("Run the tests", cx));
            app.until("the question", |app| app.waits(chat));
            assert_eq!(shows(&mut app), (count, badge.clone()));
        }
        for (on, badge) in [(false, &none), (true, &two)] {
            let settings = json!({"glint.agents.badge": on});
            common::settings(&settings.to_string(), app.cx);
            assert_eq!(shows(&mut app), (2, badge.clone()));
        }
        app.allow(&first);
        app.until("the end", |app| !app.runs(&first));
        assert_eq!(shows(&mut app), (1, one.clone()));
        app.close(second);
        assert_eq!(shows(&mut app), (0, none.clone()));
        // Each was shown once.
        assert_eq!(
            heard.badges(),
            [&one, &two, &none, &two, &one, &none].map(Badge::clone)
        );
    }
}
