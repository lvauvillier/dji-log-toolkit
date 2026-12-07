//! Tiles from their servers, natively and in the browser.

use flight_scene::geo::TileId;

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

/// The tiles from a server, [`PARALLEL`] at a time, in the order asked: each request starts as
/// soon as another ends
pub(super) async fn fetch(
    tiles: Vec<TileId>,
    template: &str,
) -> Vec<(TileId, Result<Vec<u8>, Failure>)> {
    let (sender, receiver) = async_channel::unbounded();
    let start = |index: usize| {
        let sender = sender.clone();
        get(tiles[index].url(template), move |bytes| {
            // The receiver waits for every tile
            let _ = sender.try_send((index, bytes));
        });
    };
    let mut next = tiles.len().min(PARALLEL);
    (0..next).for_each(&start);
    let mut results: Vec<Option<Result<Vec<u8>, Failure>>> = vec![None; tiles.len()];
    for _ in 0..tiles.len() {
        let Ok((index, bytes)) = receiver.recv().await else {
            break;
        };
        results[index] = Some(bytes);
        if next < tiles.len() {
            start(next);
            next += 1;
        }
    }
    tiles
        .iter()
        .zip(results)
        .map(|(id, result)| {
            let result = result.unwrap_or_else(|| Err(Failure::Failed("no answer".to_owned())));
            (*id, result)
        })
        .collect()
}
