use std::ops::Range;
use std::sync::Arc;

use flight_import::{KeychainProvider, NoKeychains};
use flight_model::FlightLog;
use serde_json::Value;

use crate::registry::{command, run_of};
use crate::{
    Call, CommandError, CommandSpec, Dispatched, ErrorCode, Requires, Run, Unavailable, Work,
};

/// Slowest and fastest playback
pub const SPEEDS: Range<f64> = 0.1..10.0;

/// What the session's commands changed since the journal was last read: each at most once, with
/// its value read from the session
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    /// A flight opened, or closed
    pub flight: bool,
    pub playhead: bool,
    pub playing: bool,
    pub speed: bool,
    pub selection: bool,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        *self == Changes::default()
    }
}

/// What the viewer works on: the open flight and its playback. It has no backend: a flight is
/// given to it, or imported from a file brought with `flight_open`. View state (panel sizes, the
/// layout) belongs to the viewer.
pub struct Session {
    /// Where the keychains of an encrypted log come from
    keychains: Arc<dyn KeychainProvider>,
    flight: Option<Arc<FlightLog>>,
    /// Seconds since the first frame
    playhead: f64,
    playing: bool,
    speed: f64,
    selection: Option<Range<f64>>,
    /// What changed since [`Session::changes`] was last called
    changes: Changes,
}

impl Session {
    /// A session with no flight, and no way to get keychains: see [`Session::set_keychains`]
    pub fn new() -> Self {
        Session {
            keychains: Arc::new(NoKeychains),
            flight: None,
            playhead: 0.0,
            playing: false,
            speed: 1.0,
            selection: None,
            changes: Changes::default(),
        }
    }

    /// What changed since the last call: the viewer reads it once per frame
    pub fn changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Where `flight_open` gets the keychains of an encrypted log: the host's, or the DJI API
    /// with a key
    pub fn set_keychains(&mut self, keychains: Arc<dyn KeychainProvider>) {
        self.keychains = keychains;
    }

    pub(crate) fn keychains(&self) -> Arc<dyn KeychainProvider> {
        Arc::clone(&self.keychains)
    }

    pub fn flight(&self) -> Option<&Arc<FlightLog>> {
        self.flight.as_ref()
    }

    pub fn playhead(&self) -> f64 {
        self.playhead
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn selection(&self) -> Option<Range<f64>> {
        self.selection.clone()
    }

    /// Whether a command can run now, and why not
    pub fn availability(&self, spec: &CommandSpec) -> Result<(), Unavailable> {
        match spec.requires {
            Requires::Nothing => Ok(()),
            Requires::OpenFlight if self.flight.is_some() => Ok(()),
            Requires::OpenFlight => Err(Unavailable {
                reason: "No flight is open.".into(),
                fix: "Open a flight log first.".into(),
            }),
        }
    }

    /// Dispatches a call: the result at once, or work to run then to apply
    pub fn dispatch(&mut self, call: Call) -> Dispatched {
        let Some(spec) = command(&call.id) else {
            return Dispatched::Done(Err(CommandError::new(
                ErrorCode::UnknownCommand,
                format!("no command `{}`", call.id),
            )));
        };
        if let Err(unavailable) = self.availability(spec) {
            return Dispatched::Done(Err(CommandError::new(
                ErrorCode::Unavailable,
                unavailable.reason,
            )
            .with_fix(unavailable.fix)));
        }
        match run_of(spec.id) {
            Some(Run::Now(run)) => Dispatched::Done(run(self, &call)),
            Some(Run::Later(start)) => match start(self, call) {
                Ok(work) => Dispatched::Work(work),
                Err(error) => Dispatched::Done(Err(error)),
            },
            None => Dispatched::Done(Err(CommandError::new(
                ErrorCode::UnknownCommand,
                format!("no command `{}`", spec.id),
            ))),
        }
    }

    /// Applies the result of a command's work
    pub fn apply(
        &mut self,
        done: Result<crate::Apply, CommandError>,
    ) -> Result<Value, CommandError> {
        done.and_then(|apply| apply(self))
    }

    /// Runs a call to its end: for a host that owns its session, with no viewer
    pub async fn run(&mut self, call: Call) -> Result<Value, CommandError> {
        match self.dispatch(call) {
            Dispatched::Done(result) => result,
            Dispatched::Work(work) => {
                let done = work.await;
                self.apply(done)
            }
        }
    }

    /// Moves the playhead while playing: `dt` seconds of real time. True when it moved.
    pub fn tick(&mut self, dt: f64) -> bool {
        if !self.playing {
            return false;
        }
        let end = self.end();
        self.set_playhead((self.playhead + dt * self.speed).min(end));
        if self.playhead >= end {
            self.set_playing_flag(false);
        }
        true
    }

    fn set_playhead(&mut self, t: f64) {
        if t != self.playhead {
            self.playhead = t;
            self.changes.playhead = true;
        }
    }

    fn set_playing_flag(&mut self, playing: bool) {
        if playing != self.playing {
            self.playing = playing;
            self.changes.playing = true;
        }
    }

    fn set_selection_range(&mut self, selection: Option<Range<f64>>) {
        if selection != self.selection {
            self.selection = selection;
            self.changes.selection = true;
        }
    }

    /// The time of the flight's last record, 0 without a flight
    pub fn end(&self) -> f64 {
        self.flight()
            .and_then(|log| log.timeline.t.last().copied())
            .unwrap_or(0.0)
    }

    /// The time of the flight's first record, 0 without a flight
    pub fn start(&self) -> f64 {
        self.flight()
            .and_then(|log| log.timeline.t.first().copied())
            .unwrap_or(0.0)
    }

    /// Opens a flight already imported, which the host gives
    pub fn set_flight(&mut self, log: Arc<FlightLog>) {
        self.set_playhead(log.timeline.t.first().copied().unwrap_or(0.0));
        self.flight = Some(log);
        self.changes.flight = true;
        self.set_playing_flag(false);
        self.set_selection_range(None);
    }

    pub fn close_flight(&mut self) {
        if self.flight.take().is_some() {
            self.changes.flight = true;
        }
        self.set_playing_flag(false);
        self.set_selection_range(None);
        self.set_playhead(0.0);
    }

    // Changes made by the commands only

    /// The playhead, kept within the flight
    pub(crate) fn seek(&mut self, t: f64) -> f64 {
        self.set_playhead(t.clamp(self.start(), self.end()));
        self.playhead
    }

    pub(crate) fn set_playing(&mut self, playing: bool) {
        // Playing from the end starts again
        if playing && self.playhead >= self.end() {
            self.set_playhead(self.start());
        }
        self.set_playing_flag(playing);
    }

    pub(crate) fn set_speed(&mut self, speed: f64) -> f64 {
        let speed = speed.clamp(SPEEDS.start, SPEEDS.end);
        if speed != self.speed {
            self.speed = speed;
            self.changes.speed = true;
        }
        self.speed
    }

    pub(crate) fn set_selection(&mut self, selection: Option<Range<f64>>) {
        self.set_selection_range(selection);
    }
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

/// Makes the work of a command that runs later
pub fn work<F>(future: F) -> Work
where
    F: std::future::Future<Output = Result<crate::Apply, CommandError>> + MaybeSend + 'static,
{
    Box::pin(future)
}

/// What a command's work must be: `Send` on native targets, anything on the web
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T> MaybeSend for T {}
