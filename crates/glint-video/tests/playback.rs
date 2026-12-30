//! End-to-end playback tests on real files.
//!
//! AVFoundation objects must live on the main thread and need its run loop, so
//! this target has its own `main` (`harness = false`) and runs the cases one
//! after another on the main thread. Fixtures are generated with ffmpeg; when
//! ffmpeg (or one of its encoders) is missing, the cases that need it are
//! skipped. Pass a substring as the first argument to run matching cases only.
//!
//! cargo-nextest asks a test binary for its tests with `--list` and runs each by its name. The
//! cases share their fixtures' folder and the main thread, so they are listed as one test,
//! [`ALL_CASES`], that runs them all in one process, as `cargo test` does
//! (<https://nexte.st/docs/design/custom-test-harnesses/>).

/// The one test this binary lists: every case, one after another.
#[cfg(target_os = "macos")]
const ALL_CASES: &str = "all_cases";

/// Whether nextest asks for the list of tests rather than for a run.
fn listing() -> bool {
    std::env::args().any(|arg| arg == "--list")
}

#[cfg(not(target_os = "macos"))]
fn main() {
    // No tests here: the list is empty, and nothing else may go to stdout with it.
    if !listing() {
        println!("playback tests only run on macOS");
    }
}

#[cfg(target_os = "macos")]
fn main() {
    if listing() {
        // None of the cases is ignored: the list of ignored tests is empty.
        if !std::env::args().any(|arg| arg == "--ignored") {
            println!("{ALL_CASES}: test");
        }
        return;
    }
    mac::main();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use glint_platform::process::Spawn as _;
    use glint_platform::timing::HANG_GUARD;
    use glint_video::{Frame, Player, State};
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
    use objc2_core_video::{
        CVPixelBufferGetHeight, CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType,
        CVPixelBufferGetWidth, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
    };

    /// `Err` = skipped, with the reason.
    type Outcome = Result<(), &'static str>;
    type Case = (&'static str, fn(&Fixtures) -> Outcome);

    pub(super) fn main() {
        // `all_cases`, nextest's name for the whole binary, filters nothing.
        let filter: Option<String> = std::env::args()
            .skip(1)
            .find(|arg| !arg.starts_with('-'))
            .filter(|arg| arg != super::ALL_CASES);
        let Some(fixtures) = Fixtures::generate() else {
            println!("ffmpeg not found: skipping playback tests");
            return;
        };
        let cases: &[Case] = &[
            ("mp4_opens_with_info", mp4_opens_with_info),
            ("mp4_plays", |f| playback(&f.h264_aac_mp4, 320, 180)),
            ("mp4_seek_while_paused", |f| {
                seek_while_paused(&f.h264_aac_mp4)
            }),
            ("mp4_seek_while_playing", |f| {
                seek_while_playing(&f.h264_aac_mp4)
            }),
            ("mp4_end_and_replay", |f| end_and_replay(&f.h264_aac_mp4)),
            ("mp4_loops", |f| loops(&f.h264_aac_mp4)),
            ("mov_rotation_is_applied", mov_rotation_is_applied),
            ("mp4_anamorphic_square_pixels", |f| {
                square_pixels(&f.anamorphic_mp4)
            }),
            ("mp4_volume_and_mute", |f| volume_and_mute(&f.h264_aac_mp4)),
            ("mp4_garbage_fails", |f| garbage_fails(&f.garbage_mp4)),
            ("webm_vp9_opus_info", webm_vp9_opus_info),
            ("webm_plays", |f| {
                playback(need(&f.vp9_opus_webm)?, 320, 180)
            }),
            ("webm_seek_while_paused", |f| {
                seek_while_paused(need(&f.vp9_opus_webm)?)
            }),
            ("webm_seek_while_playing", |f| {
                seek_while_playing(need(&f.vp9_opus_webm)?)
            }),
            ("webm_end_and_replay", |f| {
                end_and_replay(need(&f.vp9_opus_webm)?)
            }),
            ("webm_loops", |f| loops(need(&f.vp9_opus_webm)?)),
            ("webm_volume_and_mute", |f| {
                volume_and_mute(need(&f.vp9_opus_webm)?)
            }),
            ("webm_without_cues", webm_without_cues),
            ("webm_anamorphic_square_pixels", |f| {
                square_pixels(need(&f.anamorphic_webm)?)
            }),
            ("webm_av1", webm_av1),
            ("webm_vp8_is_unsupported", webm_vp8_is_unsupported),
            ("webm_garbage_fails", |f| garbage_fails(&f.garbage_webm)),
            ("mkv_h264_bframes_aac", mkv_h264_bframes_aac),
        ];
        let (mut passed, mut skipped) = (0, 0);
        for (name, case) in cases {
            if filter
                .as_deref()
                .is_some_and(|filter| !name.contains(filter))
            {
                continue;
            }
            print!("test {name} ... ");
            let start = Instant::now();
            match case(&fixtures) {
                Ok(()) => {
                    println!("ok ({:?})", start.elapsed());
                    passed += 1;
                }
                Err(reason) => {
                    println!("skipped: {reason}");
                    skipped += 1;
                }
            }
        }
        println!("playback tests: {passed} passed, {skipped} skipped");
    }

    fn need(path: &Option<PathBuf>) -> Result<&Path, &'static str> {
        path.as_deref().ok_or("fixture encoder not available")
    }

    struct Fixtures {
        h264_aac_mp4: PathBuf,
        rotated_mov: PathBuf,
        anamorphic_mp4: PathBuf,
        garbage_mp4: PathBuf,
        vp9_opus_webm: Option<PathBuf>,
        vp9_piped_webm: Option<PathBuf>,
        anamorphic_webm: Option<PathBuf>,
        av1_webm: Option<PathBuf>,
        vp8_webm: Option<PathBuf>,
        h264_aac_mkv: Option<PathBuf>,
        garbage_webm: PathBuf,
    }

    struct Maker {
        ffmpeg: &'static str,
        dir: PathBuf,
    }

    impl Maker {
        /// Runs ffmpeg with `args` writing `name` (to a pipe when `piped`,
        /// which makes the WebM muxer omit cues and duration).
        fn make(&self, name: &str, args: &[&str], piped: bool) -> Option<PathBuf> {
            let path = self.dir.join(name);
            if path.exists() {
                return Some(path);
            }
            let mut command = Command::new(self.ffmpeg);
            command
                .args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(args);
            if piped {
                command
                    .args(["-f", "webm", "-"])
                    .stdout(Stdio::from(File::create(&path).ok()?));
            } else {
                command.arg(&path);
            }
            let ok = command.status_alone().is_ok_and(|status| status.success());
            if !ok {
                std::fs::remove_file(&path).ok();
            }
            ok.then_some(path)
        }
    }

    impl Fixtures {
        fn generate() -> Option<Self> {
            let ffmpeg = [
                "/opt/homebrew/bin/ffmpeg",
                "/usr/local/bin/ffmpeg",
                "ffmpeg",
            ]
            .into_iter()
            .find(|candidate| {
                Command::new(candidate)
                    .arg("-version")
                    .output_alone()
                    .is_ok_and(|out| out.status.success())
            })?;
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("glint-video-fixtures");
            std::fs::create_dir_all(&dir).ok()?;
            let maker = Maker {
                ffmpeg,
                dir: dir.clone(),
            };
            let video = ["-f", "lavfi", "-i", "testsrc=size=320x180:rate=30"];
            let audio = ["-f", "lavfi", "-i", "sine=frequency=440"];
            let av = |extra: &[&str]| -> Vec<String> {
                [
                    &video[..],
                    &audio[..],
                    &["-t", "2", "-pix_fmt", "yuv420p"],
                    extra,
                ]
                .concat()
                .into_iter()
                .map(str::to_owned)
                .collect()
            };
            let make = |name: &str, args: Vec<String>, piped: bool| {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                maker.make(name, &args, piped)
            };
            let h264_aac_mp4 = make(
                "h264_aac.mp4",
                av(&["-c:v", "libx264", "-c:a", "aac"]),
                false,
            )?;
            let rotated_mov = make(
                "rotated.mov",
                [
                    "-display_rotation",
                    "90",
                    "-i",
                    h264_aac_mp4.to_str()?,
                    "-c",
                    "copy",
                ]
                .map(str::to_owned)
                .to_vec(),
                false,
            )?;
            // 240x180 stored with 4:3 pixels: displays as 320x180.
            let anamorphic = |codec: &str| -> Vec<String> {
                [
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=size=240x180:rate=30",
                    "-t",
                    "1",
                    "-vf",
                    "setsar=4/3",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    codec,
                ]
                .map(str::to_owned)
                .to_vec()
            };
            let anamorphic_mp4 = make("anamorphic.mp4", anamorphic("libx264"), false)?;
            let vp9 = [
                "-c:v",
                "libvpx-vp9",
                "-b:v",
                "200k",
                "-g",
                "30",
                "-c:a",
                "libopus",
            ];
            let vp9_opus_webm = make("vp9_opus.webm", av(&vp9), false);
            let vp9_piped_webm = make("vp9_piped.webm", av(&vp9), true);
            let anamorphic_webm = make("anamorphic.webm", anamorphic("libvpx-vp9"), false);
            let av1_webm = make(
                "av1.webm",
                av(&["-c:v", "libsvtav1", "-c:a", "libopus"]),
                false,
            );
            let vp8_webm = make(
                "vp8.webm",
                av(&["-c:v", "libvpx", "-c:a", "libopus"]),
                false,
            );
            let h264_aac_mkv = make(
                "h264_aac.mkv",
                av(&["-c:v", "libx264", "-bf", "3", "-c:a", "aac"]),
                false,
            );
            let garbage_mp4 = dir.join("garbage.mp4");
            std::fs::write(&garbage_mp4, b"this is not a video file at all").ok()?;
            let garbage_webm = dir.join("garbage.webm");
            std::fs::write(&garbage_webm, b"\x1a\x45\xdf\xa3 broken").ok()?;
            Some(Self {
                h264_aac_mp4,
                rotated_mov,
                anamorphic_mp4,
                garbage_mp4,
                vp9_opus_webm,
                vp9_piped_webm,
                anamorphic_webm,
                av1_webm,
                vp8_webm,
                h264_aac_mkv,
                garbage_webm,
            })
        }
    }

    // ---- Driving a player like the UI does ----

    /// Spins the main run loop for `seconds`, like the UI's event loop would.
    fn pump(seconds: f64) {
        // SAFETY: reading a framework constant.
        let mode = unsafe { kCFRunLoopDefaultMode };
        CFRunLoop::run_in_mode(mode, seconds, false);
    }

    /// Pumps and polls `frame()` until `done` or the timeout; returns whether
    /// `done` was reached.
    fn wait(
        player: &mut Player,
        timeout: Duration,
        mut done: impl FnMut(&mut Player) -> bool,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            pump(1.0 / 120.0);
            player.frame();
            if done(player) {
                return true;
            }
        }
        false
    }

    /// Pumps and polls `frame()` for `time`: a pause in which the player plays, or stays
    /// paused, not a wait for something.
    fn run_for(player: &mut Player, time: Duration) {
        wait(player, time, |_| false);
    }

    fn open_ready(path: &Path) -> Player {
        let mut player = Player::open(path).expect("open");
        assert!(
            wait(&mut player, HANG_GUARD, |p| p.state() != State::Loading),
            "still loading"
        );
        assert_eq!(player.state(), State::Ready);
        player
    }

    fn key(frame: &Frame) -> usize {
        let pointer: *const objc2_core_video::CVPixelBuffer = &**frame;
        pointer as usize
    }

    fn assert_drawable(frame: &Frame, width: usize, height: usize) {
        assert_eq!(
            CVPixelBufferGetPixelFormatType(frame),
            kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        );
        assert_eq!(
            (CVPixelBufferGetWidth(frame), CVPixelBufferGetHeight(frame)),
            (width, height)
        );
        assert!(
            CVPixelBufferGetIOSurface(Some(frame)).is_some(),
            "not IOSurface-backed"
        );
    }

    fn poster(player: &mut Player) -> Frame {
        assert!(
            wait(player, HANG_GUARD, |p| p.frame().is_some()),
            "no poster frame"
        );
        player.frame().unwrap()
    }

    /// Counts frame changes while pumping for `duration`.
    fn count_frames(player: &mut Player, duration: Duration) -> usize {
        let mut changes = 0;
        let mut last = player.frame().as_ref().map(key);
        wait(player, duration, |p| {
            let current = p.frame().as_ref().map(key);
            if current.is_some() && current != last {
                changes += 1;
                last = current;
            }
            false
        });
        changes
    }

    // ---- Cases shared by the backends ----

    fn playback(path: &Path, width: usize, height: usize) -> Outcome {
        let mut player = open_ready(path);
        assert!(!player.is_playing());
        assert!(!player.ended());
        assert_eq!(player.position(), Duration::ZERO);
        assert_drawable(&poster(&mut player), width, height);
        assert!(
            !player.is_playing(),
            "the poster frame must not start playback"
        );
        player.play();
        assert!(player.is_playing());
        let changes = count_frames(&mut player, Duration::from_millis(700));
        assert!(changes >= 8, "only {changes} frame changes in 0.7 s");
        assert!(
            player.position() > Duration::from_millis(300),
            "{:?}",
            player.position()
        );
        assert_drawable(&player.frame().unwrap(), width, height);
        player.pause();
        assert!(!player.is_playing());
        let paused_at = player.position();
        run_for(&mut player, Duration::from_millis(200));
        assert!(player.position().abs_diff(paused_at) < Duration::from_millis(40));
        Ok(())
    }

    fn seek_while_paused(path: &Path) -> Outcome {
        let mut player = open_ready(path);
        let first = key(&poster(&mut player));
        player.seek(Duration::from_millis(1000));
        assert!(
            wait(&mut player, HANG_GUARD, |p| p.frame().map(|f| key(&f))
                != Some(first)),
            "no new frame after seeking"
        );
        assert!(player.position().abs_diff(Duration::from_secs(1)) < Duration::from_millis(40));
        assert!(!player.is_playing());
        // Seeking past the end clamps.
        player.seek(Duration::from_secs(60));
        run_for(&mut player, Duration::from_millis(300));
        assert!(player.position() <= player.info().unwrap().duration);
        Ok(())
    }

    fn seek_while_playing(path: &Path) -> Outcome {
        let mut player = open_ready(path);
        player.play();
        run_for(&mut player, Duration::from_millis(200));
        player.seek(Duration::from_millis(1200));
        assert!(player.is_playing());
        assert!(
            wait(&mut player, HANG_GUARD, |p| p.position()
                > Duration::from_millis(1400)),
            "playback did not continue after the seek: {:?}",
            player.position()
        );
        Ok(())
    }

    fn end_and_replay(path: &Path) -> Outcome {
        let mut player = open_ready(path);
        let duration = player.info().unwrap().duration;
        player.seek(duration.saturating_sub(Duration::from_millis(300)));
        player.play();
        assert!(
            wait(&mut player, HANG_GUARD, |p| p.ended()),
            "end not detected"
        );
        assert!(!player.is_playing());
        assert_eq!(player.position(), duration);
        player.play();
        assert!(player.is_playing());
        assert!(!player.ended());
        assert!(
            wait(&mut player, HANG_GUARD, |p| p.position() > Duration::ZERO
                && p.position() < Duration::from_millis(900)),
            "replay did not start over: {:?}",
            player.position()
        );
        Ok(())
    }

    fn loops(path: &Path) -> Outcome {
        let mut player = open_ready(path);
        player.set_looping(true);
        assert!(player.looping());
        let duration = player.info().unwrap().duration;
        player.seek(duration.saturating_sub(Duration::from_millis(300)));
        player.play();
        let wrapped = wait(&mut player, HANG_GUARD, |p| {
            p.position() < Duration::from_millis(500) && p.position() > Duration::ZERO
        });
        assert!(wrapped, "did not loop, position {:?}", player.position());
        assert!(player.is_playing());
        assert!(!player.ended());
        Ok(())
    }

    fn square_pixels(path: &Path) -> Outcome {
        let mut player = open_ready(path);
        let info = player.info().unwrap();
        assert_eq!((info.width, info.height), (320, 180));
        assert_drawable(&poster(&mut player), 320, 180);
        Ok(())
    }

    fn volume_and_mute(path: &Path) -> Outcome {
        let player = open_ready(path);
        assert_eq!(player.volume(), 1.0);
        assert!(!player.muted());
        player.set_volume(0.25);
        player.set_muted(true);
        assert_eq!(player.volume(), 0.25);
        assert!(player.muted());
        player.set_volume(7.0);
        assert_eq!(player.volume(), 1.0);
        Ok(())
    }

    fn garbage_fails(path: &Path) -> Outcome {
        let mut player = Player::open(path).expect("open defers parsing");
        assert!(wait(&mut player, HANG_GUARD, |p| p.state() != State::Loading));
        assert!(matches!(player.state(), State::Failed(message) if !message.is_empty()));
        assert!(player.info().is_none());
        assert!(player.frame().is_none());
        player.play();
        assert!(!player.is_playing());
        Ok(())
    }

    // ---- Backend-specific cases ----

    fn mp4_opens_with_info(f: &Fixtures) -> Outcome {
        let player = open_ready(&f.h264_aac_mp4);
        let info = player.info().unwrap();
        assert_eq!((info.width, info.height), (320, 180));
        assert!(
            info.duration.abs_diff(Duration::from_secs(2)) < Duration::from_millis(100),
            "{info:?}"
        );
        assert!((info.frame_rate - 30.0).abs() < 0.5, "{info:?}");
        assert!(info.has_audio);
        assert_eq!(info.video_codec, "H.264");
        assert_eq!(info.audio_codec.as_deref(), Some("AAC"));
        Ok(())
    }

    fn mov_rotation_is_applied(f: &Fixtures) -> Outcome {
        let mut player = open_ready(&f.rotated_mov);
        let info = player.info().unwrap();
        assert_eq!((info.width, info.height), (180, 320));
        assert_drawable(&poster(&mut player), 180, 320);
        Ok(())
    }

    fn webm_vp9_opus_info(f: &Fixtures) -> Outcome {
        let player = open_ready(need(&f.vp9_opus_webm)?);
        let info = player.info().unwrap();
        assert_eq!((info.width, info.height), (320, 180));
        assert!(
            info.duration.abs_diff(Duration::from_secs(2)) < Duration::from_millis(100),
            "{info:?}"
        );
        assert_eq!(info.frame_rate, 30.0);
        assert!(info.has_audio);
        assert_eq!(info.video_codec, "VP9");
        assert_eq!(info.audio_codec.as_deref(), Some("Opus"));
        Ok(())
    }

    fn webm_without_cues(f: &Fixtures) -> Outcome {
        // Written to a pipe: no cues, no duration, unknown-size clusters.
        let mut player = open_ready(need(&f.vp9_piped_webm)?);
        let info = player.info().unwrap();
        assert!(
            info.duration.abs_diff(Duration::from_secs(2)) < Duration::from_millis(100),
            "{info:?}"
        );
        let first = key(&poster(&mut player));
        player.seek(Duration::from_millis(1500));
        assert!(wait(&mut player, HANG_GUARD, |p| p
            .frame()
            .map(|f| key(&f))
            != Some(first)));
        assert!(
            player.position().abs_diff(Duration::from_millis(1500)) < Duration::from_millis(40)
        );
        Ok(())
    }

    fn webm_av1(f: &Fixtures) -> Outcome {
        let path = need(&f.av1_webm)?;
        let mut player = Player::open(path).expect("open");
        wait(&mut player, HANG_GUARD, |p| p.state() != State::Loading);
        if let State::Failed(message) = player.state() {
            // Macs without an AV1 decoder (before M3) say so.
            assert!(message.contains("AV1"), "{message}");
            return Err("no AV1 decoder on this Mac");
        }
        drop(player);
        playback(path, 320, 180)
    }

    fn webm_vp8_is_unsupported(f: &Fixtures) -> Outcome {
        let mut player = Player::open(need(&f.vp8_webm)?).expect("open");
        wait(&mut player, HANG_GUARD, |p| p.state() != State::Loading);
        assert!(
            matches!(player.state(), State::Failed(message) if message.contains("VP8")),
            "{:?}",
            player.state()
        );
        Ok(())
    }

    fn mkv_h264_bframes_aac(f: &Fixtures) -> Outcome {
        let path = need(&f.h264_aac_mkv)?;
        let player = open_ready(path);
        let info = player.info().unwrap();
        assert_eq!(info.video_codec, "H.264");
        assert_eq!(info.audio_codec.as_deref(), Some("AAC"));
        assert!(info.has_audio);
        drop(player);
        playback(path, 320, 180)?;
        seek_while_paused(path)
    }
}
