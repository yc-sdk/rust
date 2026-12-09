mod common;

use common::*;
use tokio_stream::StreamExt;
use yc_sdk::__private::{CallOptions, Client, Paging};
use yc_sdk::Error;

fn item(id: &str, name: &str) -> Item {
    Item {
        id: id.into(),
        name: name.into(),
    }
}

/// `pages[i]` is served for the token `p{i}` (`""` for the first page).
async fn server(pages: Vec<Vec<Item>>) -> Fake {
    Fake::builder()
        .unary(LIST, move |c| {
            let pages = pages.clone();
            async move {
                let req: ListReq = decode(&c.body[0]);
                let i = req
                    .page_token
                    .strip_prefix('p')
                    .map_or(0, |n| n.parse().unwrap());
                let next = if i + 1 < pages.len() {
                    format!("p{}", i + 1)
                } else {
                    String::new()
                };
                reply(&ListRes {
                    items: pages[i].clone(),
                    next_page_token: next,
                })
            }
        })
        .start()
        .await
}

fn client(fake: &Fake) -> Client {
    Client::new(&fake.sdk().build().unwrap(), SERVICE).unwrap()
}

fn req() -> ListReq {
    ListReq {
        page_size: 7,
        ..Default::default()
    }
}

fn abc() -> Vec<Vec<Item>> {
    vec![vec![item("1", "a"), item("2", "b")], vec![item("3", "c")]]
}

#[tokio::test]
async fn items_are_lazy() {
    let fake = server(abc()).await;
    let mut s = client(&fake).items(LIST, req(), CallOptions::default(), paging());
    assert_eq!(s.next().await.unwrap().unwrap().name, "a");
    assert_eq!(fake.calls(LIST).len(), 1);
    assert_eq!(s.next().await.unwrap().unwrap().name, "b");
    assert_eq!(fake.calls(LIST).len(), 1);
    assert_eq!(s.next().await.unwrap().unwrap().name, "c");
    assert_eq!(fake.calls(LIST).len(), 2);
    assert!(s.next().await.is_none());
    assert_eq!(fake.calls(LIST).len(), 2);
}

#[tokio::test]
async fn pages_stop_on_empty_token() {
    let fake = server(abc()).await;
    let mut s = client(&fake).pages(LIST, req(), CallOptions::default(), paging());
    assert_eq!(s.next().await.unwrap().unwrap().items.len(), 2);
    assert_eq!(s.next().await.unwrap().unwrap().items.len(), 1);
    assert!(s.next().await.is_none());
    let calls = fake.calls(LIST);
    assert_eq!(calls.len(), 2);
    for c in calls {
        assert_eq!(decode::<ListReq>(&c.body[0]).page_size, 7);
    }
}

#[tokio::test]
async fn validate_runs_on_first_poll() {
    let fake = server(abc()).await;
    let p = Paging {
        validate: Some(|_| Err(Error::Usage("bad".into()))),
        ..paging()
    };
    let mut s = client(&fake).items(LIST, req(), CallOptions::default(), p);
    assert_eq!(fake.calls(LIST).len(), 0);
    assert!(matches!(s.next().await, Some(Err(Error::Usage(_)))));
    assert!(s.next().await.is_none());
    assert_eq!(fake.calls(LIST).len(), 0);
}

async fn resolve(fake: &Fake, name: &str) -> yc_sdk::Result<String> {
    client(fake)
        .resolve_id(
            LIST,
            req(),
            name.into(),
            CallOptions::default(),
            paging(),
            |r, f| r.filter = f,
            |i| (&i.id, &i.name),
        )
        .await
}

#[tokio::test]
async fn resolve_id_exact_match() {
    let fake = server(vec![vec![item("10", "web-10"), item("1", "web-1")]]).await;
    assert_eq!(resolve(&fake, "web-1").await.unwrap(), "1");
    let filter = decode::<ListReq>(&fake.calls(LIST)[0].body[0]).filter;
    assert_eq!(filter, r#"name="web-1""#);
}

#[tokio::test]
async fn resolve_id_none_is_usage() {
    let fake = server(abc()).await;
    let e = resolve(&fake, "x").await.unwrap_err();
    assert!(
        matches!(e, Error::Usage(m) if m == format!("no resource named \"x\" found by {LIST}"))
    );
}

#[tokio::test]
async fn resolve_id_two_is_usage() {
    let fake = server(vec![
        vec![item("1", "x")],
        vec![item("2", "x")],
        vec![item("3", "x")],
    ])
    .await;
    let e = resolve(&fake, "x").await.unwrap_err();
    assert!(
        matches!(e, Error::Usage(m) if m == format!("more than one resource named \"x\" found by {LIST}"))
    );
    assert_eq!(fake.calls(LIST).len(), 2);
}
