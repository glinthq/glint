//! Pictures and sounds in Glint's window: they open in a viewer's tab, not as a binary file, and
//! the viewer has keys and gestures of its own.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_app::workspace::Workspace;
use glint_base::item::OpenMode;
use glint_platform::num::saturate;
use glint_tabs::items::media::{MediaItem, MediaKind, Zoom};
use gpui_kit::{
    Bounds, ClipboardEntry, Entity, ImageFormat, Modifiers, MouseButton, PinchEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
};

use crate::common::{self, Project};

/// A copy of one of Glint's own pictures (`assets/brand`) in the project.
fn picture(project: &Project, brand: &str, name: &str) -> PathBuf {
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/brand");
    project.write(name, std::fs::read(own.join(brand)).expect(brand));
    project.path(name)
}

fn viewers(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(Entity<MediaItem>, MediaKind)> {
    workspace.read_with(cx, |ws, cx| {
        let items = ws.items_of::<MediaItem>(cx).into_iter();
        let mut viewers: Vec<_> = items.map(|it| (it.clone(), it.read(cx).kind())).collect();
        viewers.sort_by_key(|(_, kind)| *kind == MediaKind::Svg);
        viewers
    })
}

/// Opens a file, which is then in front.
fn open(path: &Path, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.open_path(path, OpenMode::Permanent, None, window, cx)
        })
    });
    common::settle(cx);
}

/// A PNG and an SVG open in a viewer, and ⌘C copies what it shows: a PNG as its own file, an SVG
/// as a PNG. A picture that is decoded already is drawn when its tab opens again, though nothing
/// is loaded that would draw it. Both tabs come back with the saved layout. Open as Binary puts
/// the text editor into the viewer's place, and the picture stays there.
#[gpui_kit::test]
fn pictures_open_draw_copy_and_come_back_in_a_viewer(cx: &mut TestAppContext) {
    let project = Project::rust();
    let png = picture(&project, "png/app-icon-64.png", "icon.png");
    let svg = picture(&project, "mark.svg", "logo.svg");
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    let kinds = |cx: &mut VisualTestContext| {
        let viewers = viewers(&workspace, cx).into_iter();
        viewers.map(|(_, kind)| kind).collect::<Vec<_>>()
    };
    let close_all = |cx: &mut VisualTestContext| {
        common::run("workbench.action.closeAllEditors", &workspace, cx);
        assert!(kinds(cx).is_empty());
        assert_eq!(cx.debug_bounds("media-image"), None);
    };
    let copied = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| workspace.update(cx, |ws, cx| ws.focus_editor(window, cx)));
        common::keys("cmd-c", cx);
        common::settle(cx);
        let item = cx.read_from_clipboard().expect("something is copied");
        let [ClipboardEntry::Image(image)] = item.entries() else {
            panic!("a picture is copied");
        };
        assert_eq!(image.format, ImageFormat::Png);
        image.bytes.clone()
    };

    for _ in 0..2 {
        open(&png, &workspace, cx);
        assert_eq!(kinds(cx), [MediaKind::Image]);
        assert!(cx.debug_bounds("media-image").is_some());
        assert_eq!(copied(cx), std::fs::read(&png).expect("the picture"));
        close_all(cx);
    }
    open(&png, &workspace, cx);
    open(&svg, &workspace, cx);
    let both = [MediaKind::Image, MediaKind::Svg];
    assert_eq!(kinds(cx), both);
    let drawn = copied(cx);
    assert!(drawn.starts_with(b"\x89PNG") && drawn.len() > 100);

    let layout = workspace.read_with(cx, |ws, cx| ws.serialize_layout(cx));
    close_all(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| {
            ws.apply_layout(&layout, project.root(), window, cx)
        })
    });
    common::settle(cx);
    assert_eq!(kinds(cx), both);

    open(&png, &workspace, cx);
    let place = |cx: &mut VisualTestContext| {
        workspace.read_with(cx, |ws, cx| ws.active_pane().read(cx).active_index())
    };
    let before = place(cx);
    common::click("media-open-binary", cx);
    for _ in 0..2 {
        assert_eq!(kinds(cx), [MediaKind::Svg]);
        assert_eq!(place(cx), before);
        let editor = common::active_editor(&workspace, cx);
        let document = common::document(&editor, cx);
        document.read_with(cx, |document, _| {
            assert_eq!(document.path(), Some(png.as_path()));
            assert!(document.load_refusal().is_none());
        });
        open(&png, &workspace, cx);
    }
}

/// A second of a 440 Hz tone: a WAV file with one channel of 16 bits, 8000 times a second.
fn tone() -> Vec<u8> {
    let sample = |at: u16| (f32::from(at) / 8000. * 440. * std::f32::consts::TAU).sin() * 20_000.;
    let data: Vec<u8> = (0..8000)
        .flat_map(|at| saturate::<i16>(sample(at)).to_le_bytes())
        .collect();
    let size: u32 = saturate(data.len());
    let mut file = b"RIFF".to_vec();
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend([16, 0, 0, 0, 1, 0, 1, 0]);
    file.extend(8000_u32.to_le_bytes());
    file.extend(16_000_u32.to_le_bytes());
    file.extend([2, 0, 16, 0]);
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(data);
    file
}

/// A picture that only the system can decode (HEIC, on a Mac) shows at its size. A sound's tab
/// measures its wave in the background, and → and ← move the playhead five seconds, no further
/// than the ends, without a device to play on.
#[gpui_kit::test]
fn system_images_and_audio_open_in_the_viewer(cx: &mut TestAppContext) {
    let project = Project::rust();
    project.write("tone.wav", tone());
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    #[cfg(target_os = "macos")]
    {
        use glint_platform::process::Spawn as _;
        let png = picture(&project, "png/app-icon-64.png", "icon.png");
        let heic = project.path("icon.heic");
        let mut sips = std::process::Command::new("sips");
        sips.args(["-s", "format", "heic"])
            .arg(&png)
            .arg("--out")
            .arg(&heic);
        assert!(sips.output_alone().expect("sips").status.success());
        open(&heic, &workspace, cx);
        let (image, kind) = viewers(&workspace, cx).remove(0);
        assert_eq!(kind, MediaKind::Image);
        let size = image.read_with(cx, |image, _| image.system_image_size());
        assert_eq!(size, Some((64, 64)));
        common::run("workbench.action.closeAllEditors", &workspace, cx);
    }

    open(&project.path("tone.wav"), &workspace, cx);
    let (player, kind) = viewers(&workspace, cx).remove(0);
    assert_eq!(kind, MediaKind::Audio);
    assert!(player.read_with(cx, |player, _| player.has_waveform()));
    let second = Duration::from_secs(1);
    for (key, at) in [
        ("", Duration::ZERO),
        ("right", second),
        ("left", Duration::ZERO),
    ] {
        common::keys(key, cx);
        let position = player.read_with(cx, |player, _| player.audio_position());
        assert_eq!(position, Some((at, Some(second))), "after {key:?}");
    }
}

/// The viewer zooms as a trackpad and a mouse expect. A pinch, and ⌘ with the wheel, zoom about
/// the pointer. A plain scroll and a drag move the picture. A click steps in and ⌥-click steps
/// out. 0 fits, 1 is 100 %, + and − step. The zoom stops at both ends, and all of a zoomed picture
/// can be reached.
#[gpui_kit::test]
fn the_image_viewer_zooms_with_a_pinch_the_wheel_and_keys(cx: &mut TestAppContext) {
    const SIDE: f32 = 512.;
    let project = Project::rust();
    let png = picture(&project, "png/app-icon-512.png", "icon.png");
    let (workspace, cx) = common::window(Some(project.root()), common::options(), cx);
    open(&png, &workspace, cx);
    let (viewer, _) = viewers(&workspace, cx).remove(0);
    let drawn = |cx: &mut VisualTestContext| -> Bounds<Pixels> {
        common::settle(cx);
        cx.debug_bounds("media-image").expect("the picture")
    };
    let scale = |cx: &mut VisualTestContext| f32::from(drawn(cx).size.width) / SIDE;
    let zoom = |cx: &mut VisualTestContext| viewer.read_with(cx, |viewer, _| viewer.zoom());
    let offset = |cx: &mut VisualTestContext| {
        common::settle(cx);
        viewer.read_with(cx, |viewer, _| viewer.scroll_offset())
    };
    // The picture's pixel under a point of the window.
    let under = |at: Point<Pixels>, cx: &mut VisualTestContext| {
        let picture = drawn(cx);
        let of = |at: Pixels, from: Pixels, size: Pixels| (at - from) / size * SIDE;
        (
            of(at.x, picture.origin.x, picture.size.width),
            of(at.y, picture.origin.y, picture.size.height),
        )
    };
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let same = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1.5 && (a.1 - b.1).abs() < 1.5;
    assert_eq!(zoom(cx), Zoom::Fit);
    let fit = scale(cx);
    let view = cx.debug_bounds("media-view").expect("the view");
    // Off the middle, where a zoom about the pointer differs from one about the middle.
    let at = view.center() + point(px(40.), px(25.));

    // While the picture fits it stays in the middle; larger than the view, it grows about the
    // fingers.
    let pinch = |delta: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(PinchEvent {
            position: at,
            delta,
            ..Default::default()
        });
    };
    pinch(1., cx);
    pinch(1., cx);
    assert!(near(scale(cx), fit * 4.), "{} of {fit}", scale(cx));
    let size = drawn(cx).size;
    assert!(size.width > view.size.width && size.height > view.size.height);
    assert!(
        under(view.origin, cx).0 > 0.,
        "scrolled into it, not cut off"
    );
    let spot = under(at, cx);
    for (delta, times) in [(0.5, 6.), (-1. / 3., 4.)] {
        pinch(delta, cx);
        assert!(near(scale(cx), fit * times), "{delta}: {}", scale(cx));
        assert!(same(under(at, cx), spot), "{delta}: {spot:?}");
    }
    let wheel = |delta: Point<Pixels>, modifiers, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(delta),
            modifiers,
            ..Default::default()
        });
    };
    let before = scale(cx);
    wheel(point(px(0.), px(200.)), Modifiers::command(), cx);
    let closer = scale(cx) / before;
    assert!(near(closer, 1_f32.exp()), "{closer}");
    assert!(same(under(at, cx), spot));

    let (zoomed, start) = (scale(cx), offset(cx));
    let up = point(px(0.), px(-30.));
    wheel(up, Modifiers::none(), cx);
    assert_eq!((offset(cx), scale(cx)), (start + up, zoomed));
    let moved = point(px(-50.), px(-20.));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(at + moved, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at + moved, MouseButton::Left, Modifiers::none());
    // The end of a drag is no click.
    assert_eq!((offset(cx), scale(cx)), (start + up + moved, zoomed));

    let spot = under(at, cx);
    cx.simulate_click(at, Modifiers::none());
    let stepped = scale(cx);
    assert!(stepped > zoomed, "{zoomed}, then {stepped}");
    assert!(same(under(at, cx), spot));
    cx.simulate_click(at, Modifiers::alt());
    assert!(scale(cx) < stepped);

    for (keys, to) in [
        ("0", Zoom::Fit),
        ("1", Zoom::Scale(1.)),
        ("=", Zoom::Scale(1.5)),
        ("- -", Zoom::Scale(0.9)),
        ("0", Zoom::Fit),
    ] {
        common::keys(keys, cx);
        assert_eq!(zoom(cx), to, "after {keys}");
    }
    assert_eq!((offset(cx), scale(cx)), (Point::default(), fit));

    for (delta, times, end) in [(-0.99, 3, fit.min(0.1)), (1., 12, 20.)] {
        for _ in 0..times {
            pinch(delta, cx);
        }
        assert_eq!(zoom(cx), Zoom::Scale(end));
    }

    viewer.update(cx, |viewer, cx| {
        viewer.zoom_at(4., None, Some((SIDE, SIDE)), cx);
    });
    // The corner shows the picture's edge and the padding outside it: 24 pixels of the view.
    for (delta, corner, edge) in [
        (px(100_000.), view.origin, -6.),
        (px(-100_000.), view.bottom_right(), SIDE + 6.),
    ] {
        // One direction at a time, as a scroll goes.
        wheel(point(delta, px(0.)), Modifiers::none(), cx);
        wheel(point(px(0.), delta), Modifiers::none(), cx);
        let (x, y) = under(corner, cx);
        assert!((x - edge).abs() < 0.5 && (y - edge).abs() < 0.5, "{x}, {y}");
    }
}
