//! Channel cache: one lazily connected channel and one retry budget per `(address, discovery)`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tonic::client::Grpc;
use tonic::transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity};

use crate::retry::Budget;
use crate::sdk::split_address;
use crate::{Error, Result, Throttling, TlsConfig, TransportOptions};

/// Connect timeout of discovery channels at most: without it a network that silently drops
/// packets would delay the static-map fallback by the system TCP timeout.
const DISCOVERY_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// A cached channel with its retry budget and message size limits.
#[derive(Clone)]
pub(crate) struct Entry {
    pub channel: Channel,
    // used from Task 9
    #[allow(dead_code)]
    pub budget: Arc<Budget>,
    max_decoding: Option<usize>,
    max_encoding: Option<usize>,
}

impl Entry {
    pub fn grpc(&self) -> Grpc<Channel> {
        let mut g = Grpc::new(self.channel.clone());
        if let Some(n) = self.max_decoding {
            g = g.max_decoding_message_size(n);
        }
        if let Some(n) = self.max_encoding {
            g = g.max_encoding_message_size(n);
        }
        g
    }
}

pub(crate) struct Channels {
    tls: TlsConfig,
    transport: TransportOptions,
    throttling: Throttling,
    cache: Mutex<HashMap<(String, bool), Entry>>,
}

impl Channels {
    pub fn new(tls: TlsConfig, transport: TransportOptions, throttling: Throttling) -> Channels {
        Channels {
            tls,
            transport,
            throttling,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Must be called inside a tokio runtime (`connect_lazy` spawns the connection task there).
    pub fn get(&self, address: &str, discovery: bool) -> Result<Entry> {
        let key = (address.to_owned(), discovery);
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = cache.get(&key) {
            return Ok(e.clone());
        }
        let entry = Entry {
            channel: self.connect(address, discovery)?,
            budget: Arc::new(Budget::new(self.throttling)),
            max_decoding: self.transport.max_receive_message_size,
            max_encoding: self.transport.max_send_message_size,
        };
        cache.insert(key, entry.clone());
        Ok(entry)
    }

    fn connect(&self, address: &str, discovery: bool) -> Result<Channel> {
        let bad = |why: &dyn std::fmt::Display| {
            Error::endpoint(format!("invalid endpoint {address:?}: {why}"), None)
        };
        let (host, _) = split_address(address).map_err(|e| bad(&e))?;
        let mut tls = ClientTlsConfig::new().domain_name(host);
        tls = match &self.tls.root_certs {
            Some(pem) => tls.ca_certificate(Certificate::from_pem(pem)),
            None => tls.with_enabled_roots(),
        };
        if let Some(id) = &self.tls.client_identity {
            tls = tls.identity(Identity::from_pem(&id.cert, &id.key));
        }
        let t = &self.transport;
        let mut ep = Endpoint::from_shared(format!("https://{address}"))
            .and_then(|ep| ep.tls_config(tls))
            .map_err(|e| bad(&e))?;
        if let Some(d) = t.http2_keep_alive_interval {
            ep = ep.http2_keep_alive_interval(d);
        }
        if let Some(d) = t.keep_alive_timeout {
            ep = ep.keep_alive_timeout(d);
        }
        if let Some(b) = t.keep_alive_while_idle {
            ep = ep.keep_alive_while_idle(b);
        }
        let connect_timeout = match (t.connect_timeout, discovery) {
            (Some(d), true) => Some(d.min(DISCOVERY_CONNECT_TIMEOUT)),
            (None, true) => Some(DISCOVERY_CONNECT_TIMEOUT),
            (d, false) => d,
        };
        if let Some(d) = connect_timeout {
            ep = ep.connect_timeout(d);
        }
        if let Some(b) = t.tcp_nodelay {
            ep = ep.tcp_nodelay(b);
        }
        Ok(ep.connect_lazy())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Throttling, TlsConfig, TransportOptions};

    #[tokio::test]
    async fn channels_are_cached() {
        let c = Channels::new(
            TlsConfig::default(),
            TransportOptions::default(),
            Throttling::Temporary,
        );
        let a = c.get("localhost:1", false).unwrap();
        let b = c.get("localhost:1", false).unwrap();
        assert!(Arc::ptr_eq(&a.budget, &b.budget));
        let d = c.get("localhost:1", true).unwrap();
        assert!(!Arc::ptr_eq(&a.budget, &d.budget));
    }
}
