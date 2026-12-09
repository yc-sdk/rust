//! Core of the Yandex Cloud SDK for Rust: credentials, transport, errors and endpoint resolution
//! shared by the `yc-sdk-*` service crates.
//!
//! Work in progress: the runtime behind the generated clients is not implemented yet.

// Generated code refers to this crate as `::yc_sdk` everywhere, including inside it.
extern crate self as yc_sdk;

// Hand-written modules must not be named `operation`, `endpoint`, `iam`, `google` or `generated`:
// those names belong to the generated modules re-exported at the crate root.
#[doc(hidden)]
pub mod __private;
mod credentials;
mod endpoints;
mod error;
// used from Task 7 (Policies::new), Tasks 8-9 (Policies::get, Budget, run)
#[cfg_attr(not(test), allow(dead_code))]
mod retry;
// used from Task 7 (Sdk state)
#[cfg_attr(not(test), allow(dead_code))]
mod single_flight;

/// Deadline of internal calls (token exchange, endpoint discovery).
// used from Task 7
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const INTERNAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

use std::marker::PhantomData;
use std::pin::Pin;

pub use credentials::{
    Credentials, CredentialsProvider, default_credentials, iam_token, metadata_service,
    metadata_service_at, service_account_key, service_account_key_file,
};
pub use error::{ApiError, Code, Error, ErrorDetail, OperationError, Result};
pub use futures_core::Stream;
pub use retry::{MethodRetry, RetryConfig, Throttling};

/// A boxed stream of results: what streaming calls, `items()` and `pages()` return.
///
/// It is `Unpin`, so `next()`/`try_next()` work without pinning.
pub type BoxStream<T> = Pin<Box<dyn Stream<Item = Result<T>> + Send>>;

/// Entry point of the SDK: configuration, credentials and connections shared by all clients.
#[derive(Clone)]
pub struct Sdk {
    _private: (),
}

/// A long-running operation started by a call, with metadata `M` and result `R`.
pub struct Operation<M, R> {
    _types: PhantomData<fn() -> (M, R)>,
}

mod generated;
pub use generated::*;
