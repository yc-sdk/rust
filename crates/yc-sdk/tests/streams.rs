mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::*;
use prost::Message as _;
use prost::bytes::Bytes;
use tokio_stream::StreamExt;
use tonic::Status;
use yc_sdk::__private::{CallOptions, Client, RequestStream};
use yc_sdk::{Code, Error};

const SERVER: &str = "/yandex.cloud.test.v1.TestService/Watch";
const CLIENT: &str = "/yandex.cloud.test.v1.TestService/Upload";
const BIDI: &str = "/yandex.cloud.test.v1.TestService/Chat";

fn echo(text: &str) -> Echo {
    Echo { text: text.into() }
}

fn bytes(text: &str) -> Bytes {
    Bytes::from(echo(text).encode_to_vec())
}

fn requests(texts: &[&str]) -> Option<RequestStream<Echo>> {
    let items: Vec<Echo> = texts.iter().map(|t| echo(t)).collect();
    Some(Box::pin(tokio_stream::iter(items)))
}

fn client(fake: &Fake) -> Client {
    Client::new(&fake.sdk().build().unwrap(), SERVICE).unwrap()
}

fn timeout(ms: u64) -> CallOptions {
    CallOptions {
        timeout: Some(Duration::from_millis(ms)),
        ..Default::default()
    }
}

fn api(e: Error) -> Box<yc_sdk::ApiError> {
    match e {
        Error::Api(a) => a,
        e => panic!("not an API error: {e:?}"),
    }
}

#[tokio::test]
async fn server_streaming_yields_items() {
    let fake = Fake::builder()
        .server_streaming(SERVER, |_| async {
            Ok(tonic::Response::new(out(vec![
                Ok(bytes("a")),
                Ok(bytes("b")),
                Ok(bytes("c")),
            ])))
        })
        .start()
        .await;
    let mut s = client(&fake)
        .server_streaming::<_, Echo>(SERVER, echo("req"), CallOptions::default())
        .await
        .unwrap();
    for t in ["a", "b", "c"] {
        assert_eq!(s.next().await.unwrap().unwrap().text, t);
    }
    assert!(s.next().await.is_none());

    let call = &fake.calls(SERVER)[0];
    assert_eq!(decode::<Echo>(&call.body[0]).text, "req");
    let h = &call.headers;
    assert_eq!(h.get("authorization").unwrap(), "Bearer test-token");
    uuid_v4(h.get("x-request-id").unwrap().to_str().unwrap());
    assert!(h.get("idempotency-key").is_none());
}

#[tokio::test]
async fn client_streaming_sends_all() {
    let fake = Fake::builder()
        .client_streaming(CLIENT, |c| async move {
            reply(&echo(&c.body.len().to_string()))
        })
        .start()
        .await;
    let c = client(&fake);
    let r: Echo = c
        .client_streaming(CLIENT, requests(&["a", "b", "c"]), CallOptions::default())
        .await
        .unwrap();
    assert_eq!(r.text, "3");
    let texts: Vec<_> = fake.calls(CLIENT)[0]
        .body
        .iter()
        .map(|b| decode::<Echo>(b).text)
        .collect();
    assert_eq!(texts, ["a", "b", "c"]);

    let r: Echo = c
        .client_streaming::<Echo, Echo>(CLIENT, None, CallOptions::default())
        .await
        .unwrap();
    assert_eq!(r.text, "0");
}

#[tokio::test]
async fn bidi_echoes() {
    let fake = Fake::builder()
        .bidi(BIDI, |_, incoming| async move {
            Ok(tonic::Response::new(Box::pin(incoming) as Out))
        })
        .start()
        .await;
    let mut s = client(&fake)
        .bidi_streaming::<Echo, Echo>(BIDI, requests(&["x", "y"]), CallOptions::default())
        .await
        .unwrap();
    assert_eq!(s.next().await.unwrap().unwrap().text, "x");
    assert_eq!(s.next().await.unwrap().unwrap().text, "y");
    assert!(s.next().await.is_none());
}

#[tokio::test]
async fn error_mid_stream_keeps_ids() {
    let fake = Fake::builder()
        .server_streaming(SERVER, |_| async {
            let mut r =
                tonic::Response::new(out(vec![Ok(bytes("a")), Err(Status::internal("boom"))]));
            r.metadata_mut()
                .insert("x-server-trace-id", "st-h".parse().unwrap());
            Ok(r)
        })
        .start()
        .await;
    let mut s = client(&fake)
        .server_streaming::<_, Echo>(SERVER, echo("req"), CallOptions::default())
        .await
        .unwrap();
    assert_eq!(s.next().await.unwrap().unwrap().text, "a");
    let e = api(s.next().await.unwrap().unwrap_err());
    assert_eq!(e.code, Code::Internal);
    assert_eq!(e.server_trace_id.as_deref(), Some("st-h"));
    assert_eq!(e.method, SERVER);
    assert_eq!(e.endpoint, fake.addr);
    let sent = fake.calls(SERVER)[0].headers.clone();
    assert_eq!(
        e.request_id,
        sent.get("x-request-id").unwrap().to_str().unwrap()
    );
    assert!(s.next().await.is_none());
}

#[tokio::test]
async fn stream_deadline() {
    let fake = Fake::builder()
        .server_streaming(SERVER, |_| async {
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.send(Ok(bytes("a"))).await.unwrap();
            // Silent, but open.
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(10)).await;
                drop(tx);
            });
            Ok(tonic::Response::new(channel_out(rx)))
        })
        .start()
        .await;
    let start = Instant::now();
    let mut s = client(&fake)
        .server_streaming::<_, Echo>(SERVER, echo("req"), timeout(200))
        .await
        .unwrap();
    assert_eq!(s.next().await.unwrap().unwrap().text, "a");
    let e = api(s.next().await.unwrap().unwrap_err());
    assert_eq!(e.code, Code::DeadlineExceeded);
    assert!(s.next().await.is_none());
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn drop_cancels_call() {
    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel();
    let closed_tx = Arc::new(std::sync::Mutex::new(Some(closed_tx)));
    let fake = Fake::builder()
        .server_streaming(SERVER, move |_| {
            let closed_tx = closed_tx.clone();
            async move {
                let (tx, rx) = tokio::sync::mpsc::channel(1);
                tokio::spawn(async move {
                    loop {
                        tokio::select! {
                            _ = tx.closed() => break,
                            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                                if tx.send(Ok(bytes("tick"))).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    if let Some(t) = closed_tx.lock().unwrap().take() {
                        let _ = t.send(());
                    }
                });
                Ok(tonic::Response::new(channel_out(rx)))
            }
        })
        .start()
        .await;
    let mut s = client(&fake)
        .server_streaming::<_, Echo>(SERVER, echo("req"), CallOptions::default())
        .await
        .unwrap();
    assert!(s.next().await.unwrap().is_ok());
    drop(s);
    tokio::time::timeout(Duration::from_secs(1), closed_rx)
        .await
        .expect("the server did not see the call cancelled")
        .unwrap();
}

#[tokio::test]
async fn streaming_is_not_retried() {
    let n = Arc::new(AtomicUsize::new(0));
    let k = n.clone();
    let fake = Fake::builder()
        .server_streaming(SERVER, move |_| {
            k.fetch_add(1, SeqCst);
            async { Err(Status::unavailable("down")) }
        })
        .start()
        .await;
    let sdk = fake.sdk().retry(fast_retry()).build().unwrap();
    let e = Client::new(&sdk, SERVICE)
        .unwrap()
        .server_streaming::<_, Echo>(SERVER, echo("req"), CallOptions::default())
        .await
        .err()
        .expect("must fail");
    assert_eq!(api(e).code, Code::Unavailable);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(n.load(SeqCst), 1);
}
