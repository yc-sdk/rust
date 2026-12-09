//! Lazy `List` pagination and `resolve_id` over the unary call path.

use std::collections::VecDeque;

use prost::bytes::Bytes;

use crate::__private::{CallOptions, Client, Paging};
use crate::call::{self, Route};
use crate::error::CallInfo;
use crate::{BoxStream, Error, Result, stream};

/// The request and the position in the list.
struct State<Req, Res, Item> {
    client: Client,
    path: &'static str,
    req: Req,
    o: CallOptions,
    p: Paging<Req, Res, Item>,
    started: bool,
    /// The token of the next page; `None` once the list is over.
    token: Option<String>,
}

impl<Req, Res, Item> State<Req, Res, Item>
where
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default + Send + 'static,
    Item: Send + 'static,
{
    fn new(
        client: Client,
        path: &'static str,
        req: Req,
        o: CallOptions,
        p: Paging<Req, Res, Item>,
    ) -> Self {
        State {
            client,
            path,
            req,
            o,
            p,
            started: false,
            token: Some(String::new()),
        }
    }

    /// Requests the next page: `None` at the end of the list. Any error ends the list.
    async fn fetch(&mut self) -> Option<Result<(Bytes, CallInfo)>> {
        if !self.started {
            self.started = true;
            if let Some(v) = self.p.validate
                && let Err(e) = v(&self.req)
            {
                self.token = None;
                return Some(Err(e));
            }
        }
        let token = self.token.take()?;
        if !token.is_empty() {
            (self.p.set_page_token)(&mut self.req, token);
        }
        let body = Bytes::from(self.req.encode_to_vec());
        Some(
            call::unary_raw(
                &self.client.sdk,
                self.path,
                body,
                self.o.clone(),
                Route::Resolve,
            )
            .await,
        )
    }

    /// Decodes a page for its items and remembers the next token.
    fn split(&mut self, bytes: Bytes, info: &CallInfo) -> Result<Vec<Item>> {
        let (token, items) = (self.p.split)(call::decode::<Res>(bytes, info)?);
        self.token = (!token.is_empty()).then_some(token);
        Ok(items)
    }
}

pub(crate) fn pages<Req, Res, Item>(
    client: Client,
    path: &'static str,
    req: Req,
    o: CallOptions,
    p: Paging<Req, Res, Item>,
) -> BoxStream<Res>
where
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default + Send + 'static,
    Item: Send + 'static,
{
    stream::unfold(State::new(client, path, req, o, p), |mut st| async move {
        let out = match st.fetch().await? {
            // ponytail: `split` consumes `Res`, which is not `Clone`, so a page is decoded twice
            // (once for the token, once for the consumer); give `Paging` a token getter if it hurts.
            Ok((bytes, info)) => st
                .split(bytes.clone(), &info)
                .and_then(|_| call::decode::<Res>(bytes, &info)),
            Err(e) => Err(e),
        };
        Some((out, st))
    })
}

pub(crate) fn items<Req, Res, Item>(
    client: Client,
    path: &'static str,
    req: Req,
    o: CallOptions,
    p: Paging<Req, Res, Item>,
) -> BoxStream<Item>
where
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default + Send + 'static,
    Item: Send + 'static,
{
    let state = (State::new(client, path, req, o, p), VecDeque::new());
    stream::unfold(state, |(mut st, mut buf)| async move {
        loop {
            if let Some(item) = buf.pop_front() {
                return Some((Ok(item), (st, buf)));
            }
            let page = match st.fetch().await? {
                Ok((bytes, info)) => st.split(bytes, &info),
                Err(e) => Err(e),
            };
            match page {
                Ok(items) => buf.extend(items),
                Err(e) => return Some((Err(e), (st, buf))),
            }
        }
    })
}

/// `name="<name>"` with `\` and `"` escaped.
pub(crate) fn name_filter(name: &str) -> String {
    format!(
        r#"name="{}""#,
        name.replace('\\', r"\\").replace('"', r#"\""#)
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn resolve_id<Req, Res, Item>(
    client: &Client,
    path: &'static str,
    mut req: Req,
    name: String,
    o: CallOptions,
    p: Paging<Req, Res, Item>,
    set_filter: fn(&mut Req, String),
    id_name: fn(&Item) -> (&str, &str),
) -> Result<String>
where
    Req: prost::Message + Send + 'static,
    Res: prost::Message + Default + Send + 'static,
    Item: Send + 'static,
{
    set_filter(&mut req, name_filter(&name));
    let mut st = State::new(client.clone(), path, req, o, p);
    let mut found: Option<String> = None;
    while let Some(page) = st.fetch().await {
        let (bytes, info) = page?;
        for item in st.split(bytes, &info)? {
            let (id, n) = id_name(&item);
            if n != name {
                continue;
            }
            if found.is_some() {
                return Err(Error::Usage(format!(
                    "more than one resource named \"{name}\" found by {path}"
                )));
            }
            found = Some(id.to_owned());
        }
    }
    found.ok_or_else(|| Error::Usage(format!("no resource named \"{name}\" found by {path}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_filter_escapes() {
        assert_eq!(name_filter(r#"a"b\c"#), r#"name="a\"b\\c""#);
    }
}
