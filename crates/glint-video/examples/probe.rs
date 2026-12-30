//! Opens a video, plays about a second while pulling frames like the UI would,
//! and prints what came out.
//!
//! ```text
//! cargo run -p glint-video --example probe -- <file> [seconds]
//! ```

#[cfg(target_os = "macos")]
fn main() -> std::process::ExitCode {
    mac::main()
}

#[cfg(not(target_os = "macos"))]
fn main() {
    let path = std::env::args_os().nth(1).expect("usage: probe <file>");
    match glint_video::Player::open(std::path::Path::new(&path)) {
        Ok(_) => println!("opened"),
        Err(err) => println!("error: {err}"),
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use glint_video::{Frame, Player, State};
    use objc2_core_foundation::{CFRunLoop, kCFRunLoopDefaultMode};
    use objc2_core_video::{
        CVPixelBufferGetHeight, CVPixelBufferGetIOSurface, CVPixelBufferGetPixelFormatType,
        CVPixelBufferGetWidth,
    };

    /// Spins the main run loop for `seconds`, like the UI's event loop would.
    fn pump(seconds: f64) {
        // SAFETY: reading a framework constant.
        let mode = unsafe { kCFRunLoopDefaultMode };
        CFRunLoop::run_in_mode(mode, seconds, false);
    }

    fn fourcc(code: u32) -> String {
        code.to_be_bytes().iter().map(|b| *b as char).collect()
    }

    fn describe(frame: &Frame) -> String {
        format!(
            "{} {}x{} iosurface={}",
            fourcc(CVPixelBufferGetPixelFormatType(frame)),
            CVPixelBufferGetWidth(frame),
            CVPixelBufferGetHeight(frame),
            CVPixelBufferGetIOSurface(Some(frame)).is_some()
        )
    }

    fn key(frame: &Frame) -> usize {
        let pointer: *const objc2_core_video::CVPixelBuffer = &**frame;
        pointer as usize
    }

    /// Writes the luma plane of `frame` as a binary PGM (for eyeballing or
    /// comparing against `ffmpeg -pix_fmt gray`).
    fn dump_luma(frame: &Frame, path: &std::path::Path) -> std::io::Result<()> {
        use objc2_core_video::{
            CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
            CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidthOfPlane,
            CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        };
        let width = CVPixelBufferGetWidthOfPlane(frame, 0);
        let height = CVPixelBufferGetHeightOfPlane(frame, 0);
        let stride = CVPixelBufferGetBytesPerRowOfPlane(frame, 0);
        let mut out = format!("P5\n{width} {height}\n255\n").into_bytes();
        // SAFETY: the buffer is locked read-only while we copy plane 0, whose
        // rows are `stride` bytes apart and at least `width` bytes long.
        unsafe {
            CVPixelBufferLockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly);
            let base = CVPixelBufferGetBaseAddressOfPlane(frame, 0).cast::<u8>();
            for row in 0..height {
                let line = std::slice::from_raw_parts(base.add(row * stride), width);
                out.extend_from_slice(line);
            }
            CVPixelBufferUnlockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly);
        }
        std::fs::write(path, out)
    }

    /// Writes `frame` as a binary PPM, converted exactly like GPUI's surface
    /// shader does (full-range BT.601 matrix), to check colours end to end.
    fn dump_rgb(frame: &Frame, path: &std::path::Path) -> std::io::Result<()> {
        use objc2_core_video::{
            CVPixelBufferGetBaseAddressOfPlane, CVPixelBufferGetBytesPerRowOfPlane,
            CVPixelBufferGetHeightOfPlane, CVPixelBufferGetWidthOfPlane,
            CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        };
        let width = CVPixelBufferGetWidthOfPlane(frame, 0);
        let height = CVPixelBufferGetHeightOfPlane(frame, 0);
        let y_stride = CVPixelBufferGetBytesPerRowOfPlane(frame, 0);
        let c_stride = CVPixelBufferGetBytesPerRowOfPlane(frame, 1);
        let c_height = CVPixelBufferGetHeightOfPlane(frame, 1);
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        // SAFETY: the buffer is locked read-only while we read both planes
        // within their strides and heights.
        unsafe {
            CVPixelBufferLockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly);
            let y_base = CVPixelBufferGetBaseAddressOfPlane(frame, 0).cast::<u8>();
            let c_base = CVPixelBufferGetBaseAddressOfPlane(frame, 1).cast::<u8>();
            for row in 0..height {
                let c_row = (row / 2).min(c_height - 1);
                for col in 0..width {
                    let y = f32::from(*y_base.add(row * y_stride + col)) / 255.0;
                    let chroma = c_base.add(c_row * c_stride + (col / 2) * 2);
                    let cb = f32::from(*chroma) / 255.0;
                    let cr = f32::from(*chroma.add(1)) / 255.0;
                    // The constants of gpui's `surface_fragment`.
                    let r = y + 1.4020 * cr - 0.7010;
                    let g = y - 0.3441 * cb - 0.7141 * cr + 0.5291;
                    let b = y + 1.7720 * cb - 0.8860;
                    for c in [r, g, b] {
                        out.push(glint_platform::num::saturate::<u8>((c * 255.0).round()));
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(frame, CVPixelBufferLockFlags::ReadOnly);
        }
        std::fs::write(path, out)
    }

    /// Pulls frames until `done` says stop or `timeout` passes; returns the
    /// frames that were new (different from the previous call's) and the last one.
    fn pull(
        player: &mut Player,
        timeout: Duration,
        mut done: impl FnMut(&Player, Option<&Frame>) -> bool,
    ) -> (Vec<Frame>, Option<Frame>) {
        let start = Instant::now();
        let mut fresh = Vec::new();
        let mut last: Option<Frame> = None;
        while start.elapsed() < timeout {
            pump(1.0 / 120.0);
            let frame = player.frame();
            if let Some(frame) = &frame
                && last.as_ref().map(key) != Some(key(frame))
            {
                fresh.push(frame.clone());
            }
            last = frame;
            if done(player, last.as_ref()) {
                break;
            }
        }
        (fresh, last)
    }

    pub(super) fn main() -> ExitCode {
        let mut args = std::env::args_os().skip(1);
        let Some(path) = args.next().map(PathBuf::from) else {
            eprintln!("usage: probe <file> [seconds]");
            return ExitCode::FAILURE;
        };
        let seconds: f64 = args
            .next()
            .and_then(|s| s.to_str()?.parse().ok())
            .unwrap_or(1.0);

        if std::env::var_os("PROBE_WARM").is_some() {
            // Open once first, to time a second open in a warmed-up process.
            let warm = Instant::now();
            if let Ok(mut player) = Player::open(&path) {
                pull(&mut player, Duration::from_secs(10), |player, frame| {
                    player.state() != State::Loading && frame.is_some()
                });
                println!("warm-up open took {:?}", warm.elapsed());
            }
        }

        let opened = Instant::now();
        let mut player = match Player::open(&path) {
            Ok(player) => player,
            Err(err) => {
                println!("open failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        println!("open() returned in {:?}", opened.elapsed());

        let (_, _) = pull(&mut player, Duration::from_secs(10), |player, _| {
            player.state() != State::Loading
        });
        match player.state() {
            State::Ready => {}
            state => {
                println!("state: {state:?} after {:?}", opened.elapsed());
                return ExitCode::FAILURE;
            }
        }
        println!("ready after {:?}", opened.elapsed());
        let info = player.info().expect("ready player has info");
        println!("info: {info:#?}");

        let (_, poster) = pull(&mut player, Duration::from_secs(3), |_, frame| {
            frame.is_some()
        });
        match &poster {
            Some(frame) => println!(
                "poster frame (paused) after {:?}: {}",
                opened.elapsed(),
                describe(frame)
            ),
            None => println!("NO poster frame while paused"),
        }
        if let (Some(frame), Some(out)) = (&poster, std::env::var_os("PROBE_DUMP_RGB")) {
            match dump_rgb(frame, std::path::Path::new(&out)) {
                Ok(()) => println!("poster RGB written to {}", out.to_string_lossy()),
                Err(err) => println!("cannot write {}: {err}", out.to_string_lossy()),
            }
        }
        if let (Some(frame), Some(out)) = (&poster, std::env::var_os("PROBE_DUMP")) {
            match dump_luma(frame, std::path::Path::new(&out)) {
                Ok(()) => println!("poster luma written to {}", out.to_string_lossy()),
                Err(err) => println!("cannot write {}: {err}", out.to_string_lossy()),
            }
        }

        player.play();
        let play_start = Instant::now();
        let (fresh, last) = pull(&mut player, Duration::from_secs_f64(seconds), |_, _| false);
        let played = play_start.elapsed();
        println!(
            "played {:?}: {} distinct frames ({:.1} fps), position {:?}, playing={}",
            played,
            fresh.len(),
            fresh.len() as f64 / played.as_secs_f64(),
            player.position(),
            player.is_playing()
        );
        let formats: HashSet<String> = fresh.iter().map(describe).collect();
        println!("frame formats: {formats:?}");
        let all_420f = fresh
            .iter()
            .all(|frame| fourcc(CVPixelBufferGetPixelFormatType(frame)) == "420f");
        println!("all frames 420f: {all_420f}");

        player.pause();
        // PROBE_SEEK=<seconds> picks the seek target (default: the middle).
        let target = std::env::var("PROBE_SEEK")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .map_or(info.duration / 2, Duration::from_secs_f64);
        let before = last.as_ref().map(key);
        player.seek(target);
        let seek_start = Instant::now();
        let (_, after) = pull(&mut player, Duration::from_secs(3), |_, frame| {
            frame.map(key) != before
        });
        println!(
            "seek to {:?} while paused: new frame={} after {:?}, position {:?}",
            target,
            after.as_ref().map(key) != before,
            seek_start.elapsed(),
            player.position()
        );
        if let (Some(frame), Some(out)) = (&after, std::env::var_os("PROBE_DUMP_SEEK")) {
            // Give a frame-accurate seek time to settle on the exact frame.
            let (_, settled) = pull(&mut player, Duration::from_millis(300), |_, _| false);
            let frame = settled.as_ref().unwrap_or(frame);
            match dump_luma(frame, std::path::Path::new(&out)) {
                Ok(()) => println!("frame after seek written to {}", out.to_string_lossy()),
                Err(err) => println!("cannot write {}: {err}", out.to_string_lossy()),
            }
        }

        player.set_volume(0.5);
        player.set_muted(true);
        println!(
            "volume {} muted {} looping {}",
            player.volume(),
            player.muted(),
            player.looping()
        );

        // Play to the end and check that it is detected.
        player.set_muted(false);
        player.seek(info.duration.saturating_sub(Duration::from_millis(300)));
        player.play();
        let (_, _) = pull(&mut player, Duration::from_secs(3), |player, _| {
            player.ended()
        });
        println!(
            "near end: ended={} playing={} position {:?}",
            player.ended(),
            player.is_playing(),
            player.position()
        );
        drop(player);
        println!("dropped");
        if all_420f && poster.is_some() && !fresh.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }
}
