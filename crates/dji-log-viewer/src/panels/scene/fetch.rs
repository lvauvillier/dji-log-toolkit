//! Tiles from their servers, natively and in the browser.

/// Requests at once to a tile server
pub(crate) const PARALLEL: usize = 12;

/// Why a tile didn't come
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Failure {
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

/// What came of a request, by its status
fn outcome(status: u16, reason: &str, body: Vec<u8>) -> Result<Vec<u8>, Failure> {
    match status {
        204 | 404 | 410 => Err(Failure::Missing),
        200..=299 => Ok(body),
        _ => Err(Failure::Failed(format!("{status} {reason}"))),
    }
}

/// Fetches an address, in a job
#[cfg(target_arch = "wasm32")]
pub(crate) async fn get(url: String) -> Result<Vec<u8>, Failure> {
    match ehttp::fetch_async(ehttp::Request::get(url)).await {
        Ok(response) => outcome(response.status, &response.status_text, response.bytes),
        Err(error) => Err(Failure::Failed(error)),
    }
}

/// Fetches an address, in a job: through one agent for all, which keeps its connections open,
/// so that a tile doesn't wait for a connection and its handshake of its own
#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn get(url: String) -> Result<Vec<u8>, Failure> {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .http_status_as_error(false)
            .max_idle_connections_per_host(PARALLEL)
            .build()
            .into()
    });
    let mut response = AGENT
        .get(&url)
        .call()
        .map_err(|error| Failure::Failed(error.to_string()))?;
    let status = response.status();
    let body = response
        .body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .map_err(|error| Failure::Failed(error.to_string()))?;
    outcome(
        status.as_u16(),
        status.canonical_reason().unwrap_or(""),
        body,
    )
}
