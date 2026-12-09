mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::{ECHO, Echo, Fake, SERVICE, decode, reply};
use prost::Message;
use prost_types::Any;
use yc_sdk::__private::{CallOptions, Client, unpack, unpack_raw, unpack_unit};
use yc_sdk::operation::operation::Result as OpResult;
use yc_sdk::operation::{CancelOperationRequest, GetOperationRequest, Operation as Raw};
use yc_sdk::{Code, Error, Operation, WaitOptions};

const GET: &str = "/yandex.cloud.operation.OperationService/Get";
const CANCEL: &str = "/yandex.cloud.operation.OperationService/Cancel";

fn echo(s: &str) -> Echo {
    Echo { text: s.into() }
}

fn raw(done: bool, result: Option<OpResult>) -> Raw {
    Raw {
        id: "op1".into(),
        description: "desc".into(),
        done,
        result,
        ..Default::default()
    }
}

fn resp(s: &str) -> Option<OpResult> {
    Some(OpResult::Response(Any::from_msg(&echo(s)).unwrap()))
}

async fn start<M: Send + 'static, R: Send + 'static>(
    fake: &Fake,
    metadata: yc_sdk::__private::Unpack<M>,
    response: yc_sdk::__private::Unpack<R>,
) -> Result<Operation<M, R>, Error> {
    let sdk = fake
        .sdk()
        .poll_interval(Duration::from_millis(1))
        .build()
        .unwrap();
    Client::new(&sdk, SERVICE)
        .unwrap()
        .operation(
            ECHO,
            echo("req"),
            CallOptions::default(),
            metadata,
            response,
        )
        .await
}

fn start_with(first: Raw) -> common::FakeBuilder {
    Fake::builder().unary(ECHO, move |_| {
        let r = first.clone();
        async move { reply(&r) }
    })
}

#[tokio::test]
async fn wait_returns_immediately_when_done() {
    let fake = start_with(raw(true, resp("r"))).start().await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    assert_eq!(op.wait().await.unwrap(), echo("r"));
    assert!(fake.calls(GET).is_empty());
}

#[tokio::test]
async fn wait_polls_until_done() {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let fake = start_with(raw(false, None))
        .unary(GET, move |_| {
            let i = n2.fetch_add(1, Ordering::SeqCst);
            async move { reply(&raw(i == 2, if i == 2 { resp("r") } else { None })) }
        })
        .start()
        .await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    assert_eq!(op.wait().await.unwrap(), echo("r"));
    let calls = fake.calls(GET);
    assert_eq!(calls.len(), 3);
    for c in calls {
        assert_eq!(
            decode::<GetOperationRequest>(&c.body[0]).operation_id,
            "op1"
        );
    }
}

#[tokio::test]
async fn wait_with_options_interval() {
    let fake = start_with(raw(false, None))
        .unary(GET, |_| async { reply(&raw(true, resp("r"))) })
        .start()
        .await;
    // The Sdk interval is 10 s: only the `WaitOptions` one can make this finish quickly.
    let sdk = fake
        .sdk()
        .poll_interval(Duration::from_secs(10))
        .build()
        .unwrap();
    let op = Client::new(&sdk, SERVICE)
        .unwrap()
        .operation(
            ECHO,
            echo("req"),
            CallOptions::default(),
            unpack_unit,
            unpack::<Echo>,
        )
        .await
        .unwrap();
    let opts = WaitOptions {
        poll_interval: Some(Duration::from_millis(1)),
    };
    let t = std::time::Instant::now();
    assert_eq!(op.wait_with(opts).await.unwrap(), echo("r"));
    assert!(t.elapsed() < Duration::from_secs(2));
    assert_eq!(fake.calls(GET).len(), 1);
}

#[tokio::test]
async fn operation_error() {
    let status = yc_sdk::google::rpc::Status {
        code: 9,
        message: "m".into(),
        details: vec![],
    };
    let fake = start_with(raw(true, Some(OpResult::Error(status))))
        .start()
        .await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    match op.wait().await.unwrap_err() {
        Error::Operation(e) => {
            assert_eq!(e.code, Code::FailedPrecondition);
            assert_eq!(e.operation_id, "op1");
            assert_eq!(e.message, "m");
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn unit_and_any_responses() {
    let fake = start_with(raw(true, resp("r"))).start().await;
    let op = start(&fake, unpack_unit, unpack_unit).await.unwrap();
    op.wait().await.unwrap();
    let op = start(&fake, unpack_unit, unpack_raw).await.unwrap();
    assert_eq!(op.wait().await.unwrap(), Any::from_msg(&echo("r")).unwrap());
}

#[tokio::test]
async fn type_url_mismatch_is_internal() {
    let any = Any {
        type_url: "type.googleapis.com/other.Type".into(),
        value: echo("r").encode_to_vec(),
    };
    let fake = start_with(raw(true, Some(OpResult::Response(any))))
        .start()
        .await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    match op.wait().await.unwrap_err() {
        Error::Api(a) => {
            assert_eq!(a.code, Code::Internal);
            assert_eq!(a.method, ECHO);
            assert!(!a.request_id.is_empty());
            assert!(!a.endpoint.is_empty());
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn metadata_is_unpacked() {
    let mut r = raw(false, None);
    r.metadata = Some(Any::from_msg(&echo("m")).unwrap());
    let fake = start_with(r).start().await;
    let op = start(&fake, unpack::<Echo>, unpack_unit).await.unwrap();
    assert_eq!(op.metadata(), Some(&echo("m")));

    let fake = start_with(raw(false, None)).start().await;
    let op = start(&fake, unpack::<Echo>, unpack_unit).await.unwrap();
    assert_eq!(op.metadata(), None);
}

#[tokio::test]
async fn cancel_returns_new_handle() {
    let fake = start_with(raw(false, None))
        .unary(CANCEL, |_| async { reply(&raw(true, resp("c"))) })
        .start()
        .await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    let c = op.cancel().await.unwrap();
    assert!(c.done());
    assert_eq!(
        decode::<CancelOperationRequest>(&fake.calls(CANCEL)[0].body[0]).operation_id,
        "op1"
    );
    assert_eq!(c.wait().await.unwrap(), echo("c"));
}

#[tokio::test]
async fn accessors_and_debug() {
    let mut r = raw(false, None);
    r.created_at = Some(prost_types::Timestamp {
        seconds: 5,
        nanos: 0,
    });
    r.created_by = "u".into();
    let fake = start_with(r).start().await;
    let op = start(&fake, unpack_unit, unpack_unit).await.unwrap();
    assert_eq!(op.id(), "op1");
    assert_eq!(op.description(), "desc");
    assert_eq!(op.created_at().unwrap().seconds, 5);
    assert!(!op.done());
    assert_eq!(op.raw().created_by, "u");
    assert!(format!("{op:?}").contains("op1"));
}

#[tokio::test]
async fn done_without_result() {
    let fake = start_with(raw(true, None)).start().await;
    let op = start(&fake, unpack_unit, unpack::<Echo>).await.unwrap();
    match op.wait().await.unwrap_err() {
        Error::Api(a) => assert_eq!(a.code, Code::Internal),
        e => panic!("{e:?}"),
    }
    let op = start(&fake, unpack_unit, unpack_unit).await.unwrap();
    op.wait().await.unwrap();
    let op = start(&fake, unpack_unit, unpack_raw).await.unwrap();
    assert_eq!(op.wait().await.unwrap(), Any::default());
}
