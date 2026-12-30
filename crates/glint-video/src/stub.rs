//! Platforms without a playback backend: every file fails to open.

use std::path::Path;
use std::time::Duration;

use crate::{Error, Frame, Info, State};

/// Nothing plays here, so `can_play` is false and the UI can fall back to the
/// system's default application.
pub(crate) const EXTENSIONS: &[&str] = &[];

pub(crate) enum Player {}

impl Player {
    pub(crate) fn open(_path: &Path) -> Result<Self, Error> {
        Err(Error::new(
            "Video playback is not supported on this platform yet",
        ))
    }

    pub(crate) fn state(&self) -> State {
        match *self {}
    }

    pub(crate) fn info(&self) -> Option<Info> {
        match *self {}
    }

    pub(crate) fn play(&self) {
        match *self {}
    }

    pub(crate) fn pause(&self) {
        match *self {}
    }

    pub(crate) fn is_playing(&self) -> bool {
        match *self {}
    }

    pub(crate) fn ended(&self) -> bool {
        match *self {}
    }

    pub(crate) fn seek(&self, _to: Duration) {
        match *self {}
    }

    pub(crate) fn position(&self) -> Duration {
        match *self {}
    }

    pub(crate) fn set_volume(&self, _volume: f32) {
        match *self {}
    }

    pub(crate) fn volume(&self) -> f32 {
        match *self {}
    }

    pub(crate) fn set_muted(&self, _muted: bool) {
        match *self {}
    }

    pub(crate) fn muted(&self) -> bool {
        match *self {}
    }

    pub(crate) fn set_looping(&self, _looping: bool) {
        match *self {}
    }

    pub(crate) fn looping(&self) -> bool {
        match *self {}
    }

    pub(crate) fn frame(&mut self) -> Option<Frame> {
        match *self {}
    }
}
