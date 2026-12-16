//! `harvest` subcommand: fetches the go-sdk endpoint map and the `ApiEndpointService.List`
//! snapshot, writes `endpoints/harvested.json`, then runs the probe gate (spec section 4).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use prost_reflect::{DescriptorPool, DynamicMessage, Value};
use tonic::Request;
use tonic::client::Grpc;
use tonic::codegen::Bytes;
use tonic::codegen::http::uri::PathAndQuery;

use crate::endpoints::{
    Harvested, method_names, parse_go_map, parse_harvested, parse_overrides, services, to_json,
};
use crate::probe::{BytesCodec, DELAYS, Prober, TIMEOUT, Transport, gate};

pub const GO_MAP_URL: &str = "https://raw.githubusercontent.com/yandex-cloud/go-sdk/v2/services/endpoints/dynamic_endpoints.go";
pub const DISCOVERY_URL: &str = "api.cloud.yandex.net:443";
/// Deadline for `List` and for the go-map download.
const LIST_DEADLINE: Duration = Duration::from_secs(30);
const LIST_PATH: &str = "/yandex.cloud.endpoint.ApiEndpointService/List";
const LIST_RESPONSE: &str = "yandex.cloud.endpoint.ListApiEndpointsResponse";

/// `id -> address` from a `ListApiEndpointsResponse`; an empty list is an error.
pub fn decode_list(pool: &DescriptorPool, body: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let desc = pool
        .get_message_by_name(LIST_RESPONSE)
        .ok_or_else(|| format!("{LIST_RESPONSE} is not in the pool"))?;
    let msg = DynamicMessage::decode(desc, body).map_err(|e| format!("List response: {e}"))?;
    // The request is empty by spec (page_size/page_token are deprecated); a next page would be lost.
    if let Some(t) = msg
        .get_field_by_name("next_page_token")
        .and_then(|v| v.as_str().map(str::to_string))
        && !t.is_empty()
    {
        return Err("List response: next_page_token is set, the list is paginated".to_string());
    }
    let mut out = BTreeMap::new();
    if let Some(list) = msg.get_field_by_name("endpoints").and_then(|v| match &*v {
        Value::List(l) => Some(l.clone()),
        _ => None,
    }) {
        for item in list {
            let Value::Message(e) = item else { continue };
            let field = |n: &str| {
                e.get_field_by_name(n)
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default()
            };
            out.insert(field("id"), field("address"));
        }
    }
    if out.is_empty() {
        return Err("List response: empty endpoint list".to_string());
    }
    Ok(out)
}

async fn list(pool: &DescriptorPool, prober: &Prober) -> Result<BTreeMap<String, String>, String> {
    let call = async {
        let mut grpc = Grpc::new(prober.channel(DISCOVERY_URL)?);
        grpc.ready().await.map_err(|e| format!("not ready: {e}"))?;
        let path = PathAndQuery::from_static(LIST_PATH);
        grpc.unary(Request::new(Bytes::new()), path, BytesCodec)
            .await
            .map_err(|s| s.to_string())
    };
    let body = tokio::time::timeout(LIST_DEADLINE, call)
        .await
        .map_err(|_| "ApiEndpointService.List: deadline exceeded".to_string())?
        .map_err(|e| format!("ApiEndpointService.List: {e}"))?
        .into_inner();
    decode_list(pool, &body)
}

/// Returns `true` when the probe gate is green.
pub fn harvest(root: &Path) -> Result<bool, String> {
    let pool = crate::compile_cloudapi(root)?;
    let services = services(&pool)?;
    let dir = root.join("tools/codegen/endpoints");
    let overrides_path = dir.join("overrides.json");
    let overrides_file = "tools/codegen/endpoints/overrides.json";
    let overrides = parse_overrides(
        &fs::read_to_string(&overrides_path).map_err(|e| format!("{overrides_file}: {e}"))?,
        &method_names(&services),
    )
    .map_err(|e| format!("{overrides_file}: {e}"))?;
    // The gate fails only for services this harvest moved: relative to the file on disk, the
    // committed one in CI, the last run's on a local rerun.
    let path = dir.join("harvested.json");
    let previous = fs::read_to_string(&path)
        .map_err(|e| e.to_string())
        .and_then(|t| parse_harvested(&t))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    // ureq without `aws-lc` has no provider of its own; tonic's TLS uses ring as well.
    #[allow(deprecated)] // rustls offers no non-deprecated ring-only provider
    let _ = rustls::crypto::ring::default_provider().install_default();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(LIST_DEADLINE))
        .build()
        .into();
    let source = agent
        .get(GO_MAP_URL)
        .call()
        .map_err(|e| format!("{GO_MAP_URL}: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("{GO_MAP_URL}: {e}"))?;
    let map = parse_go_map(&source)?;
    let rt = tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime: {e}"))?;
    let prober = Arc::new(Prober::new(Transport::Tls, TIMEOUT, DELAYS.to_vec()));
    let snapshot = rt.block_on(list(&pool, &prober))?;
    let harvested = Harvested { map, snapshot };
    // Before the probe: a red gate leaves the new data visible in the diff.
    fs::write(&path, to_json(&harvested)).map_err(|e| format!("{}: {e}", path.display()))?;
    let report = rt.block_on(gate(prober, &services, &overrides, &harvested, &previous));
    let summary = report.summary();
    println!("{summary}");
    if let Some(file) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)
            .map_err(|e| format!("GITHUB_STEP_SUMMARY: {e}"))?;
        writeln!(f, "```text\n{summary}\n```").map_err(|e| format!("GITHUB_STEP_SUMMARY: {e}"))?;
    }
    Ok(report.passed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost_reflect::prost::Message as _;

    const ENDPOINT_PROTO: &str = "syntax = \"proto3\"; package yandex.cloud.endpoint; \
      message ApiEndpoint { string id = 1; string address = 2; } \
      message ListApiEndpointsResponse { repeated ApiEndpoint endpoints = 1; string next_page_token = 100; }";

    fn pool() -> DescriptorPool {
        crate::testing::pool_with(&[(
            "yandex/cloud/endpoint/api_endpoint_service.proto",
            ENDPOINT_PROTO,
        )])
        .unwrap()
    }

    #[test]
    fn decode_list_reads_ids_and_addresses() {
        let pool = pool();
        let item = |id: &str, addr: &str| {
            let mut m = DynamicMessage::new(
                pool.get_message_by_name("yandex.cloud.endpoint.ApiEndpoint")
                    .unwrap(),
            );
            m.set_field_by_name("id", Value::String(id.into()));
            m.set_field_by_name("address", Value::String(addr.into()));
            Value::Message(m)
        };
        let mut resp = DynamicMessage::new(pool.get_message_by_name(LIST_RESPONSE).unwrap());
        resp.set_field_by_name(
            "endpoints",
            Value::List(vec![
                item("compute", "compute.api.cloud.yandex.net:443"),
                item("iam", "iam.api.cloud.yandex.net:443"),
            ]),
        );
        let m = decode_list(&pool, &resp.encode_to_vec()).unwrap();
        assert_eq!(m["iam"], "iam.api.cloud.yandex.net:443");
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn decode_list_rejects_next_page_token() {
        let pool = pool();
        let mut resp = DynamicMessage::new(pool.get_message_by_name(LIST_RESPONSE).unwrap());
        resp.set_field_by_name("next_page_token", Value::String("more".into()));
        let err = decode_list(&pool, &resp.encode_to_vec()).unwrap_err();
        assert!(err.contains("next_page_token"), "{err}");
    }

    #[test]
    fn decode_list_rejects_empty_list() {
        assert!(decode_list(&pool(), &[]).unwrap_err().contains("empty"));
    }
}
