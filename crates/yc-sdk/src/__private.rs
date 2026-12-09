//! Interface between generated clients and the core. Not a public API: it changes together with
//! the generator (`tools/codegen`).
//!
//! `Client::new`, `unary` and the three streaming calls are implemented so far; the other methods
//! are stubs.

use std::pin::Pin;
use std::time::Duration;

use crate::call::{self, Route};
use crate::error::{CallInfo, api_internal};
use crate::operations::OPERATION_SERVICE;
use crate::{BoxStream, Error, Operation, Result, Sdk, Stream};

/// A connection to one gRPC service.
#[derive(Clone, Debug)]
pub struct Client {
    pub(crate) sdk: Sdk,
    // used from Task 10 (discovery of method-level keys)
    #[allow(dead_code)]
    pub(crate) service: &'static str,
}

/// Per-call options set on a builder.
#[derive(Default)]
pub struct CallOptions {
    pub timeout: Option<Duration>,
    pub headers: Vec<(String, String)>,
    pub idempotency_key: Option<String>,
}

/// What the core needs to page through a `List`-like method.
pub struct Paging<Req, Res, Item> {
    /// Sets `page_token` in the request.
    pub set_page_token: fn(&mut Req, String),
    /// Splits a response into `next_page_token` and the page items.
    pub split: fn(Res) -> (String, Vec<Item>),
    /// Checks required fields of the request; `None` if it has none.
    pub validate: Option<fn(&Req) -> Result<()>>,
}

/// Requests sent by client-streaming and bidi calls.
pub type RequestStream<Req> = Pin<Box<dyn Stream<Item = Req> + Send>>;

/// Unpacks `Operation.metadata` or `Operation.response`.
pub type Unpack<T> = fn(Option<prost_types::Any>) -> Result<T>;

impl Client {
    /// Checks that an endpoint can be found for `service`; needs neither network nor a runtime.
    pub fn new(sdk: &Sdk, service: &'static str) -> Result<Self> {
        sdk.0.resolver.check_service(service)?;
        Ok(Client {
            sdk: sdk.clone(),
            service,
        })
    }

    pub async fn unary<Req, Res>(&self, path: &'static str, req: Req, o: CallOptions) -> Result<Res>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
    {
        let (res, _) = call::unary(&self.sdk, path, &req, o, Route::Resolve).await?;
        Ok(res)
    }

    pub async fn server_streaming<Req, Res>(
        &self,
        path: &'static str,
        req: Req,
        o: CallOptions,
    ) -> Result<BoxStream<Res>>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
    {
        call::server_streaming(&self.sdk, path, &req, o).await
    }

    /// `None` sends an empty stream.
    pub async fn client_streaming<Req, Res>(
        &self,
        path: &'static str,
        reqs: Option<RequestStream<Req>>,
        o: CallOptions,
    ) -> Result<Res>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
    {
        call::client_streaming(&self.sdk, path, reqs, o).await
    }

    /// `None` sends an empty stream.
    pub async fn bidi_streaming<Req, Res>(
        &self,
        path: &'static str,
        reqs: Option<RequestStream<Req>>,
        o: CallOptions,
    ) -> Result<BoxStream<Res>>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
    {
        call::bidi(&self.sdk, path, reqs, o).await
    }

    pub async fn operation<Req, M, R>(
        &self,
        path: &'static str,
        req: Req,
        o: CallOptions,
        metadata: Unpack<M>,
        response: Unpack<R>,
    ) -> Result<Operation<M, R>>
    where
        Req: prost::Message + Send + 'static,
        M: Send + 'static,
        R: Send + 'static,
    {
        let (raw, info) = call::unary::<Req, crate::operation::Operation>(
            &self.sdk,
            path,
            &req,
            o,
            Route::Resolve,
        )
        .await?;
        let client = Client::new(&self.sdk, OPERATION_SERVICE)?;
        Operation::new(raw, client, info, metadata, response)
    }

    pub fn pages<Req, Res, Item>(
        &self,
        _path: &'static str,
        _req: Req,
        _o: CallOptions,
        _p: Paging<Req, Res, Item>,
    ) -> BoxStream<Res>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
        Item: Send + 'static,
    {
        todo!("subproject 3")
    }

    pub fn items<Req, Res, Item>(
        &self,
        _path: &'static str,
        _req: Req,
        _o: CallOptions,
        _p: Paging<Req, Res, Item>,
    ) -> BoxStream<Item>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
        Item: Send + 'static,
    {
        todo!("subproject 3")
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_id<Req, Res, Item>(
        &self,
        _path: &'static str,
        _req: Req,
        _name: String,
        _o: CallOptions,
        _p: Paging<Req, Res, Item>,
        _set_filter: fn(&mut Req, String),
        _id_name: fn(&Item) -> (&str, &str),
    ) -> Result<String>
    where
        Req: prost::Message + Send + 'static,
        Res: prost::Message + Default + Send + 'static,
        Item: Send + 'static,
    {
        todo!("subproject 3")
    }
}

/// Unpacks a message of type `T`.
pub fn unpack<T: prost::Message + prost::Name + Default>(
    any: Option<prost_types::Any>,
) -> Result<T> {
    // The caller fills in the call details (`with_call`).
    let info = CallInfo::default();
    let any = any.ok_or_else(|| api_internal(&info, "the operation has no result"))?;
    any.to_msg::<T>()
        .map_err(|e| api_internal(&info, format!("cannot decode the operation result: {e}")))
}

/// For `google.protobuf.Empty` or an absent `metadata` annotation.
pub fn unpack_unit(_any: Option<prost_types::Any>) -> Result<()> {
    Ok(())
}

/// For methods without the `(yandex.cloud.api.operation)` annotation.
pub fn unpack_raw(any: Option<prost_types::Any>) -> Result<prost_types::Any> {
    Ok(any.unwrap_or_default())
}

/// Checks `(yandex.cloud.required)` fields; implemented for every message that has one at any depth.
pub trait Validate {
    fn validate(&self) -> Result<()>;
}

/// The error for an unset required field.
pub fn missing_field(message: &'static str, field: &'static str) -> Error {
    Error::MissingRequiredField { message, field }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Req {
        id: String,
    }

    impl Validate for Req {
        fn validate(&self) -> Result<()> {
            if self.id.is_empty() {
                return Err(missing_field("demo.Req", "id"));
            }
            Ok(())
        }
    }

    fn check(r: &Req) -> Result<&'static str> {
        r.validate()?;
        Ok("sent")
    }

    #[test]
    fn validate_composes_with_question_mark() {
        let err = check(&Req { id: String::new() }).unwrap_err();
        assert!(matches!(
            err,
            Error::MissingRequiredField {
                message: "demo.Req",
                field: "id"
            }
        ));
        assert_eq!(check(&Req { id: "x".into() }).unwrap(), "sent");
    }

    #[test]
    fn box_stream_is_unpin_and_send() {
        fn assert_unpin_send<T: Unpin + Send>() {}
        assert_unpin_send::<BoxStream<u32>>();
        assert_unpin_send::<RequestStream<u32>>();
    }

    #[test]
    fn call_options_default_is_empty() {
        let o = CallOptions::default();
        assert!(o.timeout.is_none() && o.headers.is_empty() && o.idempotency_key.is_none());
    }
}
