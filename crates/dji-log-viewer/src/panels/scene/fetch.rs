//! Tiles from their servers, natively and in the browser.

/// Requests at once to a tile server
pub(super) const PARALLEL: usize = 12;

/// Why a tile didn't come
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Failure {
    /// The server has no such tile: asking again gives the same
    Missing,
    /// The request failed, for now
    Failed(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Missing => f.write_str("no such tile"),
            Failure::Failed(error) => f.write_str(error),
        }
    }
}

/// Fetches an address off the UI thread, and gives what came to `done` there
pub(super) fn get(url: String, done: impl FnOnce(Result<Vec<u8>, Failure>) + Send + 'static) {
    ehttp::fetch(ehttp::Request::get(url), move |result| {
        done(match result {
            Ok(response) if response.ok && response.status != 204 => Ok(response.bytes),
            Ok(response) if matches!(response.status, 204 | 404 | 410) => Err(Failure::Missing),
            Ok(response) => Err(Failure::Failed(format!(
                "{} {}",
                response.status, response.status_text
            ))),
            Err(error) => Err(Failure::Failed(error)),
        });
    });
}
