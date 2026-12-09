//! Typed long-running operations.

use std::fmt;
use std::time::Duration;

use crate::__private::{Client, Unpack};
use crate::call::{self, Route, internal_options};
use crate::error::{CallInfo, operation_error, with_call};
use crate::operation::{
    CancelOperationRequest, GetOperationRequest, operation::Result as OpResult,
};
use crate::{Result, Sdk};

pub(crate) const OPERATION_SERVICE: &str = "yandex.cloud.operation.OperationService";
const GET: &str = "/yandex.cloud.operation.OperationService/Get";
const CANCEL: &str = "/yandex.cloud.operation.OperationService/Cancel";

/// Options of [`Operation::wait_with`].
#[derive(Clone, Debug, Default)]
pub struct WaitOptions {
    /// Pause between polls; `None` means the `Sdk` default.
    pub poll_interval: Option<Duration>,
}

/// A long-running operation started by a call, with metadata `M` and result `R`.
pub struct Operation<M, R> {
    raw: crate::operation::Operation,
    metadata: Option<M>,
    client: Client,
    /// The call that returned `raw`.
    info: CallInfo,
    unpack_metadata: Unpack<M>,
    unpack_response: Unpack<R>,
}

impl<M, R> Operation<M, R> {
    pub(crate) fn new(
        raw: crate::operation::Operation,
        client: Client,
        info: CallInfo,
        unpack_metadata: Unpack<M>,
        unpack_response: Unpack<R>,
    ) -> Result<Self> {
        let metadata = match raw.metadata.clone() {
            None => None,
            Some(any) => Some(unpack_metadata(Some(any)).map_err(|e| with_call(e, &info))?),
        };
        Ok(Operation {
            raw,
            metadata,
            client,
            info,
            unpack_metadata,
            unpack_response,
        })
    }

    /// Operation id assigned by the server.
    pub fn id(&self) -> &str {
        &self.raw.id
    }

    /// Human-readable description of the operation.
    pub fn description(&self) -> &str {
        &self.raw.description
    }

    /// Creation time, if the server sent it.
    pub fn created_at(&self) -> Option<&prost_types::Timestamp> {
        self.raw.created_at.as_ref()
    }

    /// Whether the operation had finished when it was last fetched.
    pub fn done(&self) -> bool {
        self.raw.done
    }

    /// Decoded operation metadata, if the method has any and the server sent it.
    pub fn metadata(&self) -> Option<&M> {
        self.metadata.as_ref()
    }

    /// The operation as the server sent it (`created_by`, `modified_at`, ...).
    pub fn raw(&self) -> &crate::operation::Operation {
        &self.raw
    }

    /// Waits for completion, polling at the `Sdk` interval. There is no built-in timeout.
    pub async fn wait(self) -> Result<R> {
        self.wait_with(WaitOptions::default()).await
    }

    /// Like [`Operation::wait`], with per-call options.
    pub async fn wait_with(mut self, options: WaitOptions) -> Result<R> {
        let sdk: Sdk = self.client.sdk.clone();
        let interval = options.poll_interval.unwrap_or(sdk.0.poll_interval);
        while !self.raw.done {
            tokio::time::sleep(interval).await;
            let req = GetOperationRequest {
                operation_id: self.raw.id.clone(),
            };
            let (raw, info) = call::unary::<_, crate::operation::Operation>(
                &sdk,
                GET,
                &req,
                internal_options(),
                Route::Resolve,
            )
            .await?;
            self.raw = raw;
            self.info = info;
        }
        match self.raw.result.take() {
            Some(OpResult::Error(status)) => Err(operation_error(status, &self.raw.id)),
            Some(OpResult::Response(any)) => (self.unpack_response)(Some(any)),
            None => (self.unpack_response)(None),
        }
        .map_err(|e| with_call(e, &self.info))
    }

    /// Requests cancellation; returns the operation as the server reports it.
    pub async fn cancel(&self) -> Result<Operation<M, R>> {
        let req = CancelOperationRequest {
            operation_id: self.raw.id.clone(),
        };
        let (raw, info) = call::unary::<_, crate::operation::Operation>(
            &self.client.sdk,
            CANCEL,
            &req,
            internal_options(),
            Route::Resolve,
        )
        .await?;
        Operation::new(
            raw,
            self.client.clone(),
            info,
            self.unpack_metadata,
            self.unpack_response,
        )
    }
}

impl<M, R> fmt::Debug for Operation<M, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Operation")
            .field("id", &self.raw.id)
            .field("description", &self.raw.description)
            .field("done", &self.raw.done)
            .finish()
    }
}
