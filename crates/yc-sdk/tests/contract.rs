//! Contract between the core and the generated clients, end to end.

mod common;

use common::*;
use prost_types::Any;
use tokio_stream::StreamExt;
use yc_sdk::__private::{CallOptions, Client, unpack};
use yc_sdk::endpoint::{ApiEndpoint, ApiEndpointClient, ListApiEndpointsResponse};
use yc_sdk::operation::operation::Result as OpResult;
use yc_sdk::operation::{GetOperationRequest, Operation as Raw, OperationClient};
use yc_sdk::{Operation, Sdk};

const GET: &str = "/yandex.cloud.operation.OperationService/Get";
const ENDPOINT_LIST: &str = "/yandex.cloud.endpoint.ApiEndpointService/List";

#[tokio::test]
async fn generated_operation_client_end_to_end() {
    let result = Any::from_msg(&Echo { text: "r".into() }).unwrap();
    let done = Raw {
        id: "op1".into(),
        done: true,
        result: Some(OpResult::Response(result.clone())),
        ..Default::default()
    };
    let fake = Fake::builder()
        .unary(GET, move |_| {
            let done = done.clone();
            async move { reply(&done) }
        })
        .start()
        .await;
    let sdk = fake.sdk().build().unwrap();
    let op = OperationClient::new(&sdk)
        .unwrap()
        .get()
        .operation_id("op1")
        .send()
        .await
        .unwrap();
    assert_eq!(op.wait().await.unwrap(), result);
    let calls = fake.calls(GET);
    assert_eq!(calls.len(), 1);
    assert_eq!(
        decode::<GetOperationRequest>(&calls[0].body[0]).operation_id,
        "op1"
    );
}

#[tokio::test]
async fn generated_endpoint_client_items() {
    let fake = Fake::builder()
        .unary(ENDPOINT_LIST, |_| async {
            reply(&ListApiEndpointsResponse {
                endpoints: ["a", "b", "c"]
                    .map(|id| ApiEndpoint {
                        id: id.into(),
                        address: format!("{id}.example.com:443"),
                    })
                    .into(),
                ..Default::default()
            })
        })
        .start()
        .await;
    // The discovery service itself is reached through `discovery_url`.
    let sdk = fake.sdk_no_overrides().build().unwrap();
    let mut items = ApiEndpointClient::new(&sdk).unwrap().list().items();
    let mut ids = Vec::new();
    while let Some(item) = items.next().await {
        ids.push(item.unwrap().id);
    }
    assert_eq!(ids, ["a", "b", "c"]);
}

/// Futures are `Send`, so clients work inside `tokio::spawn`. Nothing is polled: no runtime needed.
#[test]
fn futures_are_send() {
    fn send<T: Send>(_: T) {}
    fn wait<M: Send + 'static, R: Send + 'static>(op: Operation<M, R>) {
        send(op.wait())
    }
    let _ = wait::<Any, Any>;

    let sdk = Sdk::builder()
        .endpoint_override("yandex", "localhost:1")
        .build()
        .unwrap();
    let c = Client::new(&sdk, SERVICE).unwrap();
    send(c.unary::<Echo, Echo>(ECHO, Echo::default(), CallOptions::default()));
    send(c.operation(
        ECHO,
        Echo::default(),
        CallOptions::default(),
        unpack::<Echo>,
        unpack::<Echo>,
    ));
    send(c.resolve_id(
        LIST,
        ListReq::default(),
        "n".into(),
        CallOptions::default(),
        paging(),
        |r, f| r.filter = f,
        |i| (&i.id, &i.name),
    ));
    send(
        OperationClient::new(&sdk)
            .unwrap()
            .get()
            .operation_id("x")
            .send(),
    );
}
