//! Dictation: speech from the microphone to text, recognized by macOS (the
//! Speech framework) — on the Mac itself when the language allows it, which
//! the big ones (English, Russian, …) do.
//!
//! One [`Dictation`] is one recording. [`Dictation::start`] asks for the
//! microphone and for speech recognition the first time (macOS shows its own
//! prompts, with the reasons the app's Info.plist gives), then listens; the
//! text grows as one speaks. [`Dictation::finish`] stops listening and lets the
//! last words come in; [`Dictation::cancel`] drops it all.
//!
//! Apple calls back on its own queues and on the audio thread. Those callbacks
//! only write the shared [`Snapshot`] and call the `wake` the caller gave,
//! which brings the caller back to read it ([`Dictation::snapshot`]).

use std::sync::{Arc, Mutex};

/// Where a recording is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for the person to allow the microphone or speech recognition.
    Authorizing,
    /// Listening: the text grows.
    Listening,
    /// Stopped listening; the last words are being recognized.
    Finishing,
    /// The text is complete (or the recording was cancelled).
    Done,
    /// It cannot go on: why, in words for the person.
    Failed(String),
}

/// What a recording has so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub phase: Phase,
    /// The words recognized so far.
    pub text: String,
    /// How loud the microphone is now, 0–1 (for a waveform).
    pub level: f32,
}

/// A language dictation understands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    /// The recognizer's locale, BCP 47: "ru-RU".
    pub id: String,
    /// Its name in the system's language: "Russian".
    pub name: String,
    /// The tag a button shows: "RU".
    pub short: String,
}

/// Called, on any thread, whenever a recording has news.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Whether this build can dictate at all: the recognizer is the system's, and
/// only macOS has one Glint knows. Where it is false a recording fails at once,
/// so the app offers no microphone.
pub const fn is_supported() -> bool {
    cfg!(target_os = "macos")
}

/// One recording. See the [module docs](self).
pub struct Dictation {
    shared: Arc<Mutex<Shared>>,
    #[cfg(target_os = "macos")]
    live: Arc<Mutex<Option<imp::Live>>>,
}

#[derive(Debug)]
struct Shared {
    snapshot: Snapshot,
    /// Finished or cancelled before it started listening: don't start.
    stopped: bool,
    /// The words of the recording across its utterances.
    // Filled by the recognizer, which only the macOS backend has.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    transcript: Transcript,
}

/// The text of a recording across its utterances.
///
/// Recognizing on the Mac, macOS ends an utterance at a pause and starts the
/// next one from nothing: the results after it carry only the new words, so
/// taking each result as the whole text kept only the last phrase (twenty
/// seconds of speech came out as "Yes"). An utterance's last result says so
/// (`speechRecognitionMetadata`), but not always; a result that starts over
/// — shorter, and not from the same word — is taken as a new utterance too.
/// A result that repeats what is kept (the recognizer did not start over
/// after all) has that part cut.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Transcript {
    /// The utterances that ended, joined.
    done: String,
    /// The utterance in progress, as its last result has it.
    current: String,
}

impl Transcript {
    /// Takes a result's `text`; `ended`: it is its utterance's last result.
    /// Returns the whole text so far.
    pub fn take(&mut self, text: &str, ended: bool) -> String {
        let mut text = text.trim();
        if let Some(rest) = strip_prefix_ignoring_case(text, &self.done) {
            text = rest.trim_start();
        }
        if starts_over(&self.current, text) {
            self.done = join(&self.done, &self.current);
        }
        if ended {
            self.done = join(&self.done, text);
            self.current.clear();
        } else {
            self.current = text.to_string();
        }
        self.text()
    }

    /// The whole text so far.
    pub fn text(&self) -> String {
        join(&self.done, &self.current)
    }
}

/// Whether `next` begins a new utterance rather than revising `current`: it
/// is much shorter than a phrase of a few words, or shorter and from another
/// word.
fn starts_over(current: &str, next: &str) -> bool {
    if current.is_empty() || next.is_empty() {
        return false;
    }
    let (now, then) = (next.chars().count(), current.chars().count());
    let first = |text: &str| {
        text.split_whitespace()
            .next()
            .map(|word| {
                word.trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase()
            })
            .unwrap_or_default()
    };
    let shrunk = now * 2 < then && current.split_whitespace().count() >= 3;
    shrunk || (now < then && first(current) != first(next))
}

/// `text` without `prefix` at its start, letters compared without case;
/// `None` when it does not start so (or `prefix` is empty).
fn strip_prefix_ignoring_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return None;
    }
    let mut rest = text.char_indices();
    for wanted in prefix.chars() {
        let (_, got) = rest.next()?;
        if !got.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(rest.next().map_or("", |(at, _)| &text[at..]))
}

/// Two pieces of text with a space between them (none when one is empty).
fn join(left: &str, right: &str) -> String {
    match (left.trim(), right.trim()) {
        ("", right) => right.to_string(),
        (left, "") => left.to_string(),
        (left, right) => format!("{left} {right}"),
    }
}

impl Dictation {
    /// Starts a recording in `language` (a [`Language::id`]); `wake` is called
    /// whenever there is news. It fails at once where dictation is unavailable.
    pub fn start(language: &str, wake: Wake) -> Self {
        let shared = Arc::new(Mutex::new(Shared {
            snapshot: Snapshot {
                phase: Phase::Authorizing,
                text: String::new(),
                level: 0.,
            },
            stopped: false,
            transcript: Transcript::default(),
        }));
        #[cfg(target_os = "macos")]
        {
            let live = Arc::new(Mutex::new(None));
            imp::authorize_then_listen(language.to_string(), shared.clone(), live.clone(), wake);
            Self { shared, live }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (language, wake);
            set_phase(&shared, Phase::Failed("Dictation needs macOS.".into()));
            Self { shared }
        }
    }

    /// What the recording has so far.
    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared).snapshot.clone()
    }

    /// Stops listening; the last words still come in, then the phase is
    /// [`Phase::Done`].
    pub fn finish(&self) {
        let mut shared = lock(&self.shared);
        shared.stopped = true;
        match shared.snapshot.phase {
            Phase::Listening => shared.snapshot.phase = Phase::Finishing,
            Phase::Authorizing => shared.snapshot.phase = Phase::Done,
            _ => {}
        }
        shared.snapshot.level = 0.;
        drop(shared);
        #[cfg(target_os = "macos")]
        if let Some(live) = lock(&self.live).as_ref() {
            live.finish();
        }
    }

    /// Stops listening and drops what was recognized.
    pub fn cancel(&self) {
        {
            let mut shared = lock(&self.shared);
            shared.stopped = true;
            shared.snapshot.phase = Phase::Done;
            shared.snapshot.text.clear();
            shared.snapshot.level = 0.;
        }
        #[cfg(target_os = "macos")]
        {
            let live = lock(&self.live).take();
            if let Some(live) = live {
                live.cancel();
            }
        }
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let live = lock(&self.live).take();
            if let Some(live) = live {
                live.cancel();
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_phase(shared: &Mutex<Shared>, phase: Phase) {
    lock(shared).snapshot.phase = phase;
}

/// The languages to offer: the person's preferred languages (System Settings
/// → Language & Region) that speech recognition knows, in their order.
pub fn languages() -> Vec<Language> {
    #[cfg(target_os = "macos")]
    {
        imp::languages()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// The recognizer's locale for a preferred language: the same one when it is
/// supported, else the main locale of its language ("en-UZ" → "en-US", "ru-UZ"
/// → "ru-RU"), else any of its language.
pub fn match_locale(preferred: &str, supported: &[String]) -> Option<String> {
    let preferred = preferred.replace('_', "-");
    if supported
        .iter()
        .any(|id| id.eq_ignore_ascii_case(&preferred))
    {
        return Some(preferred);
    }
    let language = preferred.split('-').next()?.to_ascii_lowercase();
    let main = match language.as_str() {
        "en" => "en-US".to_string(),
        "es" => "es-ES".to_string(),
        "pt" => "pt-BR".to_string(),
        "zh" => "zh-CN".to_string(),
        "ar" => "ar-SA".to_string(),
        other => format!("{other}-{}", other.to_ascii_uppercase()),
    };
    if supported.iter().any(|id| id.eq_ignore_ascii_case(&main)) {
        return Some(main);
    }
    let mut same: Vec<&String> = supported
        .iter()
        .filter(|id| {
            id.split('-')
                .next()
                .is_some_and(|code| code.eq_ignore_ascii_case(&language))
        })
        .collect();
    same.sort();
    same.first().map(|id| id.to_string())
}

/// A loudness for a waveform, 0–1, from samples: their RMS on a 50 dB scale.
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.;
    }
    let mean = samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32;
    let db = 20. * mean.sqrt().max(1e-6).log10();
    ((db + 50.) / 50.).clamp(0., 1.)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ptr::NonNull;
    use std::sync::{Arc, Mutex};

    use block2::RcBlock;
    use objc2::AllocAnyThread as _;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
    use objc2_avf_audio::{AVAudioEngine, AVAudioPCMBuffer, AVAudioTime};
    use objc2_foundation::{NSError, NSLocale, NSString};
    use objc2_speech::{
        SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask,
        SFSpeechRecognitionTaskHint, SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
    };

    use super::{Language, Phase, Shared, Wake, lock, set_phase};

    /// The objects of a recording that is listening.
    pub(super) struct Live {
        engine: Retained<AVAudioEngine>,
        request: Retained<SFSpeechAudioBufferRecognitionRequest>,
        task: Retained<SFSpeechRecognitionTask>,
        _recognizer: Retained<SFSpeechRecognizer>,
    }

    // SAFETY: the engine, the request and the task are used from the main
    // thread and Apple's callback queues, as Apple's own samples do: the
    // engine and the task are thread-safe, the request takes audio from the
    // audio thread by design.
    unsafe impl Send for Live {}

    impl Live {
        fn stop_audio(&self) {
            // SAFETY: valid objects; stopping twice is harmless.
            unsafe {
                self.engine.stop();
                self.engine.inputNode().removeTapOnBus(0);
            }
        }

        pub(super) fn finish(&self) {
            self.stop_audio();
            // SAFETY: the request is ours; the final result follows.
            unsafe { self.request.endAudio() };
        }

        pub(super) fn cancel(&self) {
            self.stop_audio();
            // SAFETY: the task is ours.
            unsafe { self.task.cancel() };
        }
    }

    /// Why a recording does not start, in words for the person.
    #[derive(Debug, thiserror::Error)]
    enum StartError {
        /// The Info.plist has no such usage description: macOS cannot be asked.
        #[error("Dictation needs Glint run as an app: this copy cannot ask macOS for permission.")]
        NotAnApp {
            /// The key the Info.plist lacks.
            usage_key: &'static str,
        },
        #[error("Speech recognition is restricted on this Mac.")]
        SpeechRestricted,
        #[error(
            "Speech recognition is off for Glint: turn it on in System Settings → \
             Privacy & Security → Speech Recognition."
        )]
        SpeechOff,
        #[error("No microphone support on this Mac.")]
        NoAudio,
        #[error(
            "Microphone access is off for Glint: turn it on in System Settings → \
             Privacy & Security → Microphone."
        )]
        MicrophoneOff,
        /// The recognizer has no such language (its locale).
        #[error("Dictation does not know {0}.")]
        Language(String),
        #[error("Speech recognition is not available right now.")]
        Unavailable,
        #[error("No microphone is connected.")]
        NoMicrophone,
        #[error("The microphone does not start: {}", .0.localizedDescription())]
        Engine(Retained<NSError>),
    }

    /// The recording cannot go on: its text is what the person sees.
    fn fail(shared: &Mutex<Shared>, error: &StartError) {
        set_phase(shared, Phase::Failed(error.to_string()));
    }

    /// Asks for speech recognition, then for the microphone (each only the
    /// first time), then listens. Each step goes on in the callback of the
    /// one before.
    pub(super) fn authorize_then_listen(
        language: String,
        shared: Arc<Mutex<Shared>>,
        live: Arc<Mutex<Option<Live>>>,
        wake: Wake,
    ) {
        let next = move |allowed: Result<(), StartError>| match allowed {
            Ok(()) => ask_microphone(language, shared, live, wake),
            Err(error) => {
                fail(&shared, &error);
                wake();
            }
        };
        // SAFETY: class methods on the Speech framework.
        let status = unsafe { SFSpeechRecognizer::authorizationStatus() };
        match status {
            SFSpeechRecognizerAuthorizationStatus::Authorized => next(Ok(())),
            SFSpeechRecognizerAuthorizationStatus::NotDetermined => {
                if let Err(error) = may_ask("NSSpeechRecognitionUsageDescription") {
                    next(Err(error));
                    return;
                }
                let next = Mutex::new(Some(next));
                let handler = RcBlock::new(move |status: SFSpeechRecognizerAuthorizationStatus| {
                    let next = lock(&next).take();
                    if let Some(next) = next {
                        next(speech_allowed(status));
                    }
                });
                // SAFETY: the app's Info.plist has NSSpeechRecognitionUsageDescription.
                unsafe { SFSpeechRecognizer::requestAuthorization(&handler) };
            }
            status => next(speech_allowed(status)),
        }
    }

    /// Whether macOS lets this program ask for a permission: only with the permission's
    /// usage description in its Info.plist. A program without one (Glint run straight
    /// from its build folder, a test) that asks anyway is killed by macOS on the spot.
    fn may_ask(usage_key: &'static str) -> Result<(), StartError> {
        let described = objc2_foundation::NSBundle::mainBundle()
            .objectForInfoDictionaryKey(&NSString::from_str(usage_key))
            .is_some();
        if described {
            Ok(())
        } else {
            Err(StartError::NotAnApp { usage_key })
        }
    }

    fn speech_allowed(status: SFSpeechRecognizerAuthorizationStatus) -> Result<(), StartError> {
        match status {
            SFSpeechRecognizerAuthorizationStatus::Authorized => Ok(()),
            SFSpeechRecognizerAuthorizationStatus::Restricted => Err(StartError::SpeechRestricted),
            _ => Err(StartError::SpeechOff),
        }
    }

    fn ask_microphone(
        language: String,
        shared: Arc<Mutex<Shared>>,
        live: Arc<Mutex<Option<Live>>>,
        wake: Wake,
    ) {
        // SAFETY: an AVFoundation constant.
        let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
            fail(&shared, &StartError::NoAudio);
            wake();
            return;
        };
        // SAFETY: a class method with the audio media type.
        let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) };
        match status {
            AVAuthorizationStatus::Authorized => listen(&language, &shared, &live, &wake),
            AVAuthorizationStatus::NotDetermined => {
                if let Err(error) = may_ask("NSMicrophoneUsageDescription") {
                    fail(&shared, &error);
                    wake();
                    return;
                }
                let next = Mutex::new(Some((language, shared, live, wake)));
                let handler = RcBlock::new(move |granted: Bool| {
                    let Some((language, shared, live, wake)) = lock(&next).take() else {
                        return;
                    };
                    if granted.as_bool() {
                        listen(&language, &shared, &live, &wake);
                    } else {
                        fail(&shared, &StartError::MicrophoneOff);
                        wake();
                    }
                });
                // SAFETY: the app's Info.plist has NSMicrophoneUsageDescription.
                unsafe {
                    AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler)
                };
            }
            _ => {
                fail(&shared, &StartError::MicrophoneOff);
                wake();
            }
        }
    }

    /// Starts the microphone and the recognizer.
    fn listen(
        language: &str,
        shared: &Arc<Mutex<Shared>>,
        live: &Arc<Mutex<Option<Live>>>,
        wake: &Wake,
    ) {
        if lock(shared).stopped {
            return;
        }
        match start(language, shared, wake) {
            Ok(started) => {
                // Stopped while it started: let it go at once.
                let mut shared_now = lock(shared);
                if shared_now.stopped {
                    drop(shared_now);
                    started.cancel();
                } else {
                    shared_now.snapshot.phase = Phase::Listening;
                    drop(shared_now);
                    *lock(live) = Some(started);
                }
            }
            Err(error) => fail(shared, &error),
        }
        wake();
    }

    fn start(language: &str, shared: &Arc<Mutex<Shared>>, wake: &Wake) -> Result<Live, StartError> {
        // SAFETY: plain AppKit/Speech/AVFAudio calls on objects we create and
        // keep in `Live` for as long as the recording runs.
        unsafe {
            let locale = NSLocale::localeWithLocaleIdentifier(&NSString::from_str(language));
            let recognizer =
                SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
                    .ok_or_else(|| StartError::Language(language.to_string()))?;
            if !recognizer.isAvailable() {
                return Err(StartError::Unavailable);
            }
            let request = SFSpeechAudioBufferRecognitionRequest::new();
            request.setShouldReportPartialResults(true);
            request.setTaskHint(SFSpeechRecognitionTaskHint::Dictation);
            request.setAddsPunctuation(true);
            // On the Mac when it can: private, and no time limit.
            if recognizer.supportsOnDeviceRecognition() {
                request.setRequiresOnDeviceRecognition(true);
            }

            let engine = AVAudioEngine::new();
            let input = engine.inputNode();
            let format = input.outputFormatForBus(0);
            if format.sampleRate() <= 0. {
                return Err(StartError::NoMicrophone);
            }
            let tap_request = request.clone();
            let tap_shared = shared.clone();
            let tap_wake = wake.clone();
            let tap = RcBlock::new(
                move |buffer: NonNull<AVAudioPCMBuffer>, _: NonNull<AVAudioTime>| {
                    let buffer = buffer.as_ref();
                    tap_request.appendAudioPCMBuffer(buffer);
                    let channels = buffer.floatChannelData();
                    if !channels.is_null() {
                        let frames = buffer.frameLength() as usize;
                        let samples = std::slice::from_raw_parts((*channels).as_ptr(), frames);
                        lock(&tap_shared).snapshot.level = super::level(samples);
                        tap_wake();
                    }
                },
            );
            input.installTapOnBus_bufferSize_format_block(
                0,
                1024,
                Some(&format),
                RcBlock::as_ptr(&tap),
            );

            let result_shared = shared.clone();
            let result_wake = wake.clone();
            let handler = RcBlock::new(
                move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                    let mut shared = lock(&result_shared);
                    if let Some(result) = result.as_ref() {
                        let text = result.bestTranscription().formattedString().to_string();
                        let ended =
                            result.isFinal() || result.speechRecognitionMetadata().is_some();
                        shared.snapshot.text = shared.transcript.take(&text, ended);
                        if result.isFinal() {
                            shared.snapshot.phase = Phase::Done;
                            shared.snapshot.level = 0.;
                        }
                    }
                    if let Some(error) = error.as_ref() {
                        shared.snapshot.level = 0.;
                        shared.snapshot.phase = match &shared.snapshot.phase {
                            // After the end, an error ("no speech", "cancelled")
                            // only means there is no more.
                            Phase::Finishing | Phase::Done => Phase::Done,
                            _ if no_speech(error) => Phase::Done,
                            _ => Phase::Failed(error.localizedDescription().to_string()),
                        };
                    }
                    drop(shared);
                    result_wake();
                },
            );
            let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler);

            engine.prepare();
            if let Err(error) = engine.startAndReturnError() {
                task.cancel();
                input.removeTapOnBus(0);
                return Err(StartError::Engine(error));
            }
            Ok(Live {
                engine,
                request,
                task,
                _recognizer: recognizer,
            })
        }
    }

    /// Speech's "no speech detected" (kAFAssistantErrorDomain 1110) and its
    /// cancellations (216, 301): not failures, there is just nothing to add.
    fn no_speech(error: &NSError) -> bool {
        matches!(error.code(), 1110 | 216 | 301)
    }

    pub(super) fn languages() -> Vec<Language> {
        // SAFETY: class methods on the Speech framework and Foundation.
        let supported: Vec<String> = unsafe {
            SFSpeechRecognizer::supportedLocales()
                .allObjects()
                .iter()
                .map(|locale| locale.localeIdentifier().to_string().replace('_', "-"))
                .collect()
        };
        let current = NSLocale::currentLocale();
        let mut out: Vec<Language> = Vec::new();
        for preferred in NSLocale::preferredLanguages().iter() {
            let Some(id) = super::match_locale(&preferred.to_string(), &supported) else {
                continue;
            };
            if out.iter().any(|language| language.id == id) {
                continue;
            }
            let code = id.split('-').next().unwrap_or_default().to_string();
            let name = current
                .localizedStringForLanguageCode(&NSString::from_str(&code))
                .map(|name| name.to_string())
                .unwrap_or_else(|| code.clone());
            out.push(Language {
                short: code.to_ascii_uppercase(),
                name,
                id,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn preferred_languages_map_to_supported_locales() {
        let supported = ids(&[
            "en-AU", "en-GB", "en-US", "ru-RU", "uk-UA", "de-AT", "de-DE",
        ]);
        assert_eq!(match_locale("en-GB", &supported).as_deref(), Some("en-GB"));
        // A region speech does not know: the language's main one.
        assert_eq!(match_locale("en-UZ", &supported).as_deref(), Some("en-US"));
        assert_eq!(match_locale("ru_UZ", &supported).as_deref(), Some("ru-RU"));
        assert_eq!(match_locale("de-CH", &supported).as_deref(), Some("de-DE"));
        // A bare language.
        assert_eq!(match_locale("uk", &supported).as_deref(), Some("uk-UA"));
        // Not known at all.
        assert_eq!(match_locale("uz-UZ", &supported), None);
        // Without its main locale: any of the language, in order.
        assert_eq!(
            match_locale("en-UZ", &ids(&["en-GB", "en-AU"])).as_deref(),
            Some("en-AU")
        );
    }

    /// The recognizer gives the words of an utterance anew with each result, and begins again
    /// after a pause.
    #[test]
    fn what_was_said_is_kept_across_pauses() {
        // `true` marks a result that is an utterance's last.
        let rows: [(&[(&str, bool)], &str); 6] = [
            (
                &[
                    ("Где", false),
                    ("Где-то", false),
                    ("Где-то там", false),
                    ("Где-то там каретка", false),
                ],
                "Где-то там каретка",
            ),
            // A one-word revision is not a new utterance.
            (&[("Да", false), ("Так", false)], "Так"),
            // Marked as ended: the next one starts from nothing.
            (
                &[
                    ("Почему каретка", false),
                    ("Почему каретка дёргается.", true),
                    ("Когда", false),
                    ("Когда я быстро печатаю.", true),
                    ("Да", false),
                ],
                "Почему каретка дёргается. Когда я быстро печатаю. Да",
            ),
            // Not marked: a result that starts over is a new utterance all the same.
            (
                &[
                    ("Почему каретка", false),
                    ("Почему каретка дёргается", false),
                    ("Когда", false),
                    ("Когда я быстро печатаю", false),
                    ("Да", false),
                ],
                "Почему каретка дёргается Когда я быстро печатаю Да",
            ),
            // From the same word, but far shorter than a long phrase.
            (
                &[("Да я хочу чтобы это работало", false), ("Да", false)],
                "Да я хочу чтобы это работало Да",
            ),
            // The recognizer did not start over after the end of an utterance.
            (
                &[
                    ("Раз два", true),
                    ("раз два три", false),
                    ("Раз два три четыре", true),
                ],
                "Раз два три четыре",
            ),
        ];
        for (results, text) in rows {
            let mut transcript = Transcript::default();
            let mut said = String::new();
            for (result, ended) in results {
                said = transcript.take(result, *ended);
            }
            assert_eq!(said, text);
        }
    }

    #[test]
    fn loudness_on_a_50_db_scale() {
        assert_eq!(level(&[]), 0.);
        assert_eq!(level(&[0.; 64]), 0., "silence");
        assert!((level(&[1.; 64]) - 1.).abs() < 1e-4, "full scale");
        let quiet = level(&[0.01; 64]);
        assert!((quiet - 0.2).abs() < 1e-3, "−40 dB is a fifth: {quiet}");
    }

    #[test]
    fn a_finished_or_cancelled_recording_stays_done() {
        // Off macOS it fails at once; on macOS the first step is authorizing.
        // Either way finishing or cancelling before it listens ends it.
        let shared = Arc::new(Mutex::new(Shared {
            snapshot: Snapshot {
                phase: Phase::Authorizing,
                text: "half a sent".into(),
                level: 0.5,
            },
            stopped: false,
            transcript: Transcript::default(),
        }));
        let dictation = Dictation {
            shared: shared.clone(),
            #[cfg(target_os = "macos")]
            live: Arc::new(Mutex::new(None)),
        };
        dictation.finish();
        let after = dictation.snapshot();
        assert_eq!(after.phase, Phase::Done);
        assert_eq!(after.text, "half a sent", "finishing keeps the words");
        assert_eq!(after.level, 0.);
        assert!(lock(&shared).stopped, "it will not start listening");
        dictation.cancel();
        assert_eq!(dictation.snapshot().text, "", "cancelling drops them");
    }
}
