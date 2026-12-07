//! The session of one flight and its commands: every action the viewer and its hosts can do on
//! an open flight, in one registry, on one [`Session`]. Panels only dispatch commands; this crate
//! knows no UI and no backend.
//!
//! A command has a stable id in snake case (`playback_seek`), declares its effects and what it
//! requires, and takes its parameters as JSON, so that a host lists the same commands the viewer
//! runs. Commands read no file: `flight_open` brings its file with the call, read by the host.
//! What the commands change is kept in a journal ([`Session::changes`]), which the viewer turns
//! into events for its host.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use serde_json::Value;

mod params;
mod registry;
mod session;

pub use flight_import::Source;
pub use registry::{command, commands, waiting};
pub use session::{work, Changes, MaybeSend, Session};

/// A call of a command
#[derive(Debug, Clone)]
pub struct Call {
    pub id: String,
    pub params: Value,
    /// A file brought with the call, for the commands that import
    pub source: Option<Source>,
    pub caller: Caller,
}

impl Call {
    pub fn new(id: &str, params: Value) -> Self {
        Call {
            id: id.to_owned(),
            params,
            source: None,
            caller: Caller::Ui,
        }
    }

    pub fn with_source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }

    pub fn from(mut self, caller: Caller) -> Self {
        self.caller = caller;
        self
    }
}

/// Who called a command: the viewer's own controls, which follow the features its host left on,
/// or the host, which may do anything
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Caller {
    Ui,
    Host,
}

/// What a command does, as flags: what a host shows of a command, and whether it needs consent,
/// are computed from them, never written by hand
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effects(u16);

impl Effects {
    pub const NONE: Effects = Effects(0);
    /// Changes the session: open flight, playhead, selection
    pub const SESSION: Effects = Effects(1);
    /// Changes the viewer: its layouts, theme, units, map imagery
    pub const VIEW: Effects = Effects(1 << 1);
    pub const WRITES_FILES: Effects = Effects(1 << 2);
    pub const NETWORK: Effects = Effects(1 << 3);
    /// May lose data the user can't get back
    pub const DESTRUCTIVE: Effects = Effects(1 << 4);
    /// Running it twice is the same as once
    pub const IDEMPOTENT: Effects = Effects(1 << 5);
    /// Returns text from a log (app messages, names): untrusted data for an agent or a page
    pub const LOG_CONTENT: Effects = Effects(1 << 6);

    pub const fn union(self, other: Effects) -> Effects {
        Effects(self.0 | other.0)
    }

    pub const fn contains(self, other: Effects) -> bool {
        self.0 & other.0 == other.0
    }

    /// Changes nothing
    pub const fn is_read_only(self) -> bool {
        self.0 & (Effects::SESSION.0 | Effects::VIEW.0 | Effects::WRITES_FILES.0) == 0
    }
}

/// What a command needs to be available
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requires {
    Nothing,
    /// A flight open in the session
    OpenFlight,
}

/// Why a command can't run now, and what to do
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unavailable {
    pub reason: String,
    pub fix: String,
}

/// The description of a command
pub struct CommandSpec {
    /// Stable id, `<area>_<object>_<action>` in snake case: never renamed
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub effects: Effects,
    pub requires: Requires,
    /// JSON schema of the parameters
    pub params: fn() -> Value,
}

impl fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandSpec").field("id", &self.id).finish()
    }
}

pub(crate) enum Run {
    /// Runs on the session at once
    Now(fn(&mut Session, &Call) -> Result<Value, CommandError>),
    /// Starts work off the session (an import), then applies its result to the session
    Later(fn(&Session, Call) -> Result<Work, CommandError>),
}

/// Work that runs off the UI thread: on a thread natively, on the page's event loop on the web
#[cfg(not(target_arch = "wasm32"))]
pub type Work = Pin<Box<dyn Future<Output = Result<Apply, CommandError>> + Send>>;
#[cfg(target_arch = "wasm32")]
pub type Work = Pin<Box<dyn Future<Output = Result<Apply, CommandError>>>>;

/// The end of a command, applied to the session once its work is done
#[cfg(not(target_arch = "wasm32"))]
pub type Apply = Box<dyn FnOnce(&mut Session) -> Result<Value, CommandError> + Send>;
#[cfg(target_arch = "wasm32")]
pub type Apply = Box<dyn FnOnce(&mut Session) -> Result<Value, CommandError>>;

/// What dispatching a call gave
pub enum Dispatched {
    Done(Result<Value, CommandError>),
    /// To run, then to give to [`Session::apply`]
    Work(Work),
}

/// The one error of all commands: what a host is told, and the viewer's toasts, come from it
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct CommandError {
    pub code: ErrorCode,
    pub message: String,
    /// What people can do about it
    pub fix: Option<String>,
}

impl CommandError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        CommandError {
            code,
            message: message.into(),
            fix: None,
        }
    }

    pub fn with_fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    /// Whether the same call may work later
    pub fn retryable(&self) -> bool {
        matches!(self.code, ErrorCode::Pending | ErrorCode::Network)
    }

    /// The message and the fix, for people
    pub fn for_people(&self) -> String {
        match &self.fix {
            Some(fix) => format!("{} {fix}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Stable codes, in snake case in JSON: never renamed
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    UnknownCommand,
    InvalidParams,
    Unavailable,
    NotFound,
    UnknownFormat,
    Parse,
    /// The flight waits for its keychains
    Pending,
    Network,
    Internal,
}
