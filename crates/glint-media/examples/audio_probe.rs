//! `cargo run -p glint-media --example audio_probe -- <file>...`: prints each
//! file's format and waveform length, then plays a muted second of it.

use std::path::Path;
use std::time::{Duration, Instant};

use glint_media::audio::{self, AudioPlayer};

fn main() {
    for arg in std::env::args().skip(1) {
        let path = Path::new(&arg);
        let started = Instant::now();
        let waveform = audio::waveform(path);
        let measured = started.elapsed();
        match AudioPlayer::open(path) {
            Err(error) => println!("{arg}: error: {error}"),
            Ok(mut player) => {
                let info = player.info();
                player.set_muted(true);
                let played = player.play().map(|()| {
                    std::thread::sleep(Duration::from_millis(600));
                    player.seek(Duration::from_millis(1500));
                    std::thread::sleep(Duration::from_millis(300));
                    player.position()
                });
                println!(
                    "{arg}: {info:?}; waveform {:?} in {measured:?}; position after seek {played:?}",
                    waveform.map(|w| (w.duration, w.peaks.len())),
                );
            }
        }
    }
}
