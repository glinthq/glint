//! macOS backends.

use std::path::Path;
use std::time::Duration;

use crate::{Error, Frame, Info, State};

mod av;
mod error;
mod util;
mod webm;

/// Containers AVFoundation opens.
const AV_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "3gp", "3g2"];

/// Containers our own demuxer opens.
const WEBM_EXTENSIONS: &[&str] = &["webm", "mkv"];

pub(crate) const EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "3gp", "3g2", "webm", "mkv"];

pub(crate) enum Player {
    Av(av::AvPlayer),
    Webm(webm::WebmPlayer),
}

macro_rules! dispatch {
    ($self:expr, $player:ident => $body:expr) => {
        match $self {
            Player::Av($player) => $body,
            Player::Webm($player) => $body,
        }
    };
}

impl Player {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let ext = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if AV_EXTENSIONS.contains(&ext.as_str()) {
            av::AvPlayer::open(path).map(Player::Av)
        } else if WEBM_EXTENSIONS.contains(&ext.as_str()) {
            webm::WebmPlayer::open(path).map(Player::Webm)
        } else {
            Err(Error::new(format!("Unsupported video format: .{ext}")))
        }
    }

    pub(crate) fn state(&self) -> State {
        dispatch!(self, p => p.state())
    }

    pub(crate) fn info(&self) -> Option<Info> {
        dispatch!(self, p => p.info())
    }

    pub(crate) fn play(&self) {
        dispatch!(self, p => p.play())
    }

    pub(crate) fn pause(&self) {
        dispatch!(self, p => p.pause())
    }

    pub(crate) fn is_playing(&self) -> bool {
        dispatch!(self, p => p.is_playing())
    }

    pub(crate) fn ended(&self) -> bool {
        dispatch!(self, p => p.ended())
    }

    pub(crate) fn seek(&self, to: Duration) {
        dispatch!(self, p => p.seek(to))
    }

    pub(crate) fn position(&self) -> Duration {
        dispatch!(self, p => p.position())
    }

    pub(crate) fn set_volume(&self, volume: f32) {
        dispatch!(self, p => p.set_volume(volume))
    }

    pub(crate) fn volume(&self) -> f32 {
        dispatch!(self, p => p.volume())
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        dispatch!(self, p => p.set_muted(muted))
    }

    pub(crate) fn muted(&self) -> bool {
        dispatch!(self, p => p.muted())
    }

    pub(crate) fn set_looping(&self, looping: bool) {
        dispatch!(self, p => p.set_looping(looping))
    }

    pub(crate) fn looping(&self) -> bool {
        dispatch!(self, p => p.looping())
    }

    pub(crate) fn frame(&mut self) -> Option<Frame> {
        dispatch!(self, p => p.frame())
    }
}
