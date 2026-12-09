//! Small stream helpers: `futures-util` is not in the allowlist.

use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use prost::bytes::Bytes;

use crate::__private::RequestStream;
use crate::{BoxStream, Result, Stream};

struct Unfold<S, F, Fut> {
    state: Option<S>,
    f: F,
    fut: Option<Pin<Box<Fut>>>,
}

// The future is boxed and never pinned in place, so nothing here depends on its address.
impl<S, F, Fut> Unpin for Unfold<S, F, Fut> {}

impl<S, T, F, Fut> Stream for Unfold<S, F, Fut>
where
    F: FnMut(S) -> Fut,
    Fut: Future<Output = Option<(Result<T>, S)>>,
{
    type Item = Result<T>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<T>>> {
        let this = self.get_mut();
        if let Some(s) = this.state.take() {
            this.fut = Some(Box::pin((this.f)(s)));
        }
        let Some(fut) = this.fut.as_mut() else {
            return Poll::Ready(None);
        };
        let out = std::task::ready!(fut.as_mut().poll(cx));
        this.fut = None;
        Poll::Ready(out.map(|(item, s)| {
            this.state = Some(s);
            item
        }))
    }
}

/// A stream driven by `f`: it gets the state and returns the next item with the new state, or
/// `None` to end the stream.
pub(crate) fn unfold<S, T, F, Fut>(state: S, f: F) -> BoxStream<T>
where
    S: Send + 'static,
    T: Send + 'static,
    F: FnMut(S) -> Fut + Send + 'static,
    Fut: Future<Output = Option<(Result<T>, S)>> + Send + 'static,
{
    Box::pin(Unfold {
        state: Some(state),
        f,
        fut: None,
    })
}

struct Empty<T>(std::marker::PhantomData<fn() -> T>);

impl<T> Stream for Empty<T> {
    type Item = T;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<T>> {
        Poll::Ready(None)
    }
}

/// The request stream used when the caller passes `None`.
pub(crate) fn empty<T: Send + 'static>() -> RequestStream<T> {
    Box::pin(Empty(std::marker::PhantomData))
}

struct Encode<Req>(RequestStream<Req>);

impl<Req: prost::Message> Stream for Encode<Req> {
    type Item = Bytes;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Bytes>> {
        self.0
            .as_mut()
            .poll_next(cx)
            .map(|m| m.map(|m| Bytes::from(m.encode_to_vec())))
    }
}

/// Encodes requests one by one as they are read.
pub(crate) fn encode<Req: prost::Message + Send + 'static>(
    reqs: RequestStream<Req>,
) -> impl Stream<Item = Bytes> + Send + 'static {
    Encode(reqs)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn next<T>(s: &mut (impl Stream<Item = T> + Unpin)) -> Option<T> {
        std::future::poll_fn(|cx| Pin::new(&mut *s).poll_next(cx)).await
    }

    #[tokio::test]
    async fn unfold_yields_until_none() {
        let mut s = unfold(0u32, |i| async move { (i < 3).then_some((Ok(i), i + 1)) });
        for i in 0..3 {
            assert_eq!(next(&mut s).await.unwrap().unwrap(), i);
        }
        assert!(next(&mut s).await.is_none());
        assert!(next(&mut s).await.is_none());
    }

    #[tokio::test]
    async fn empty_is_empty() {
        let mut s = empty::<u32>();
        assert!(next(&mut s).await.is_none());
    }

    #[tokio::test]
    async fn encode_encodes_each_message() {
        let reqs: RequestStream<M> = Box::pin(Once(Some(M { t: "ab".into() })));
        let mut s = Box::pin(encode(reqs));
        assert_eq!(next(&mut s).await.unwrap().as_ref(), &[10, 2, b'a', b'b']);
        assert!(next(&mut s).await.is_none());
    }

    #[derive(Clone, PartialEq, prost::Message)]
    struct M {
        #[prost(string, tag = "1")]
        t: String,
    }

    struct Once<T>(Option<T>);
    impl<T: Unpin> Stream for Once<T> {
        type Item = T;
        fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<T>> {
            Poll::Ready(self.0.take())
        }
    }
}
