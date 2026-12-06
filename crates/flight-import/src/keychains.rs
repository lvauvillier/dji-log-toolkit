//! Keychains of the encrypted DJI logs: fetched from the DJI API with a key, which only the
//! providers hold. Importers never see the key, and do no network: a
//! provider is called before them, by whoever opens the log.

use std::future::Future;
use std::pin::Pin;

use crate::dji::{Keychains, KeychainsRequest};

/// A future the providers return: `Send` on native targets, where it may run
/// on another thread; not on the web, where futures run on the page's only thread
#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// `Send + Sync` on native targets, nothing on the web
#[cfg(not(target_arch = "wasm32"))]
pub trait Shared: Send + Sync {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + Sync> Shared for T {}
#[cfg(target_arch = "wasm32")]
pub trait Shared {}
#[cfg(target_arch = "wasm32")]
impl<T> Shared for T {}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeychainError {
    #[error("no DJI key is set")]
    NoKey,
    #[error("the DJI API gave no keychains: {0}")]
    Api(String),
}

pub trait KeychainProvider: Shared {
    /// The keychains for the first of the requests the DJI API accepts: the next one is tried
    /// when it rejects the department of the previous one
    fn fetch<'a>(
        &'a self,
        requests: &'a [KeychainsRequest],
    ) -> BoxFuture<'a, Result<Keychains, KeychainError>>;
}

/// No key: encrypted logs wait
pub struct NoKeychains;

impl KeychainProvider for NoKeychains {
    fn fetch<'a>(
        &'a self,
        _requests: &'a [KeychainsRequest],
    ) -> BoxFuture<'a, Result<Keychains, KeychainError>> {
        Box::pin(async { Err(KeychainError::NoKey) })
    }
}

/// The DJI API, with the user's own key
#[cfg(feature = "dji-api")]
pub struct DjiApi {
    api_key: String,
    /// Another URL for the keychains: a proxy, for browsers the DJI API refuses (CORS)
    endpoint: Option<String>,
}

#[cfg(feature = "dji-api")]
impl DjiApi {
    pub fn new(api_key: impl Into<String>) -> Self {
        DjiApi {
            api_key: api_key.into(),
            endpoint: None,
        }
    }

    /// Asks this URL instead of the DJI API: a proxy that forwards to it
    pub fn with_endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }
}

#[cfg(feature = "dji-api")]
impl std::fmt::Debug for DjiApi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key
        f.write_str("DjiApi")
    }
}

#[cfg(feature = "dji-api")]
impl KeychainProvider for DjiApi {
    fn fetch<'a>(
        &'a self,
        requests: &'a [KeychainsRequest],
    ) -> BoxFuture<'a, Result<Keychains, KeychainError>> {
        Box::pin(async move {
            let mut result = Err(KeychainError::Api("no keychains request".into()));
            for request in requests {
                // Blocking on native targets: the backends run imports off the UI thread
                #[cfg(not(target_arch = "wasm32"))]
                let response = request.fetch(&self.api_key, self.endpoint.as_deref());
                #[cfg(target_arch = "wasm32")]
                let response = request
                    .fetch_async(&self.api_key, self.endpoint.as_deref())
                    .await;
                match response {
                    Ok(keychains) => return Ok(keychains),
                    Err(error) => {
                        let rejected = error.is_department_rejected();
                        result = Err(KeychainError::Api(error.to_string()));
                        if !rejected {
                            break;
                        }
                    }
                }
            }
            result
        })
    }
}
