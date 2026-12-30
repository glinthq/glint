//! Ultracode in a Claude Code chat: what the chat asked for, what Claude Code confirmed, and why it
//! cannot be on.
//!
//! No I/O: [`crate::session::Session`] sends the requests and takes the answers here.

use std::collections::BTreeSet;
use std::sync::Mutex;

use serde_json::Value;

/// Why ultracode cannot be on in a chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoUltracode {
    /// The model has no `xhigh` effort: its title ("Opus 4.6").
    Model(String),
    /// Claude Code's dynamic workflows are off (its `/config`, the plan or the organization).
    Workflows,
    /// Claude Code is too old to say what is in effect.
    TooOld,
}

impl NoUltracode {
    /// Why, as the end of a notice: "Ultracode is off: …".
    pub fn because(&self) -> String {
        match self {
            Self::Model(model) => format!("{model} does not support it."),
            Self::Workflows => "dynamic workflows are off (/config in Claude Code).".into(),
            Self::TooOld => "this Claude Code is too old for it.".into(),
        }
    }
}

/// What a running Claude Code has in effect: `applied` of its `get_settings` answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// The model's id.
    pub model: Option<String>,
    /// Ultracode is in effect.
    pub ultracode: bool,
    /// It was asked for, by the host or by a settings file.
    pub requested: bool,
    /// It can be in effect, with this model and these settings.
    pub available: bool,
}

impl Applied {
    /// Reads the answer; `None` when it does not speak of ultracode, as one of a Claude Code
    /// that has `get_settings` but no ultracode yet.
    pub fn read(answer: &Value) -> Option<Self> {
        let applied = answer.get("applied")?;
        let flag = |key: &str| applied.get(key).and_then(Value::as_bool);
        let ultracode = flag("ultracode")?;
        Some(Self {
            model: applied
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            ultracode,
            requested: flag("ultracodeRequested").unwrap_or(ultracode),
            available: flag("ultracodeAvailable").unwrap_or(ultracode),
        })
    }
}

/// One chat's ultracode.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ultracode {
    /// What the chat asks for; `None`: nothing, Claude Code's own settings decide.
    pub choice: Option<bool>,
    /// What the running Claude Code said last; it goes with the process.
    pub applied: Option<Applied>,
    /// What this chat's last Claude Code confirmed, for the time between two processes.
    pub confirmed: Option<bool>,
    /// The person's pick that no answer has confirmed yet.
    pub picked: Option<bool>,
    /// The running Claude Code refused `get_settings`: it is not asked again.
    pub refused: bool,
    /// The `get_settings` request whose answer is waited for: only the last one counts.
    pub reading: Option<String>,
    /// Requests under way that change the settings: they are read once all are answered.
    pub changing: Vec<String>,
    /// An effort was picked before the first answer of this process: it goes after it, so
    /// that ultracode a settings file turned on is known and kept.
    pub effort_waits: bool,
}

impl Ultracode {
    /// The process ended: what it said, and what it was asked, go with it.
    pub fn process_ended(&mut self) {
        *self = Self {
            choice: self.choice,
            confirmed: self.confirmed,
            picked: self.picked,
            ..Self::default()
        };
    }

    /// What `ultracode` is sent as beside another setting, so that the setting does not turn
    /// it off: the choice, else what a settings file asked for.
    pub fn to_keep(&self) -> Option<bool> {
        self.choice
            .or_else(|| self.applied.as_ref().map(|applied| applied.requested))
    }

    /// Takes in what Claude Code has in effect. `shown` is whether the chat showed it on until
    /// now; `why_not` says what keeps it off, asked once the answer is known. Returns what the
    /// chat says about it: only a change the person did not just make themselves.
    pub fn read(
        &mut self,
        applied: Applied,
        shown: bool,
        why_not: Option<NoUltracode>,
    ) -> Option<String> {
        let first = self.applied.is_none();
        let asked_before = self
            .applied
            .as_ref()
            .is_some_and(|applied| applied.requested);
        let had_choice = self.choice;
        // Something else than Glint changed what is asked for (`/effort` typed in the chat):
        // the chat goes by it from now on. What a settings file asks for from the start is
        // left to the file.
        if had_choice.is_some_and(|choice| choice != applied.requested)
            || (had_choice.is_none() && !first && applied.requested != asked_before)
        {
            self.choice = Some(applied.requested);
        }
        let on = applied.ultracode;
        let requested = applied.requested;
        self.applied = Some(applied);
        self.confirmed = Some(on);
        let because = || match &why_not {
            Some(why) => why.because(),
            None => "Claude Code turned it off.".into(),
        };
        match self.picked.take() {
            Some(true) if !on => Some(format!("Ultracode did not turn on: {}", because())),
            Some(false) if on => Some("Ultracode did not turn off.".into()),
            Some(_) => None,
            None if shown && !on => Some(format!("Ultracode is off: {}", because())),
            None if !shown && on && had_choice.is_none() && first => {
                Some("Ultracode is on: Claude Code's settings turn it on.".into())
            }
            // It was asked for all along, and the model takes it again.
            None if !shown && on && (asked_before || had_choice == Some(requested)) => None,
            None if !shown && on => Some("Ultracode is on: Claude Code turned it on.".into()),
            None => None,
        }
    }
}

/// What the Claude Codes of this run of the app said of themselves, by installation and
/// account: a chat not started yet shows what they allow.
#[derive(Default)]
struct Known {
    too_old: BTreeSet<String>,
    workflows_off: BTreeSet<String>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    too_old: BTreeSet::new(),
    workflows_off: BTreeSet::new(),
});

fn known<T>(read: impl FnOnce(&mut Known) -> T) -> T {
    read(&mut KNOWN.lock().unwrap_or_else(|error| error.into_inner()))
}

fn set(all: &mut BTreeSet<String>, installation: &str, is: bool) {
    if is {
        all.insert(installation.to_string());
    } else {
        all.remove(installation);
    }
}

/// The Claude Code of `installation` refused `get_settings`, or answered it.
pub(crate) fn note_too_old(installation: &str, too_old: bool) {
    known(|known| set(&mut known.too_old, installation, too_old));
}

/// The Claude Code of `installation` said its dynamic workflows are off, or on.
pub(crate) fn note_workflows_off(installation: &str, off: bool) {
    known(|known| set(&mut known.workflows_off, installation, off));
}

/// What keeps ultracode off in every chat of `installation`, as far as its Claude Codes said.
pub(crate) fn kept_off(installation: &str) -> Option<NoUltracode> {
    known(|known| {
        if known.too_old.contains(installation) {
            Some(NoUltracode::TooOld)
        } else if known.workflows_off.contains(installation) {
            Some(NoUltracode::Workflows)
        } else {
            None
        }
    })
}
