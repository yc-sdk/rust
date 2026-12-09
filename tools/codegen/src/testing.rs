//! Test helpers: the fixture protos in `tools/codegen/fixtures`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use prost_reflect::{DescriptorPool, FileDescriptor};

use crate::input;
use crate::layout::Loc;

pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// All fixture protos.
pub fn pool() -> DescriptorPool {
    pool_with(&[]).unwrap()
}

/// All fixture protos plus `extra` files (path, content), written to a fresh temporary directory.
pub fn pool_with(extra: &[(&str, &str)]) -> Result<DescriptorPool, String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yc-sdk-codegen-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut files = input::proto_files(&fixtures()).unwrap();
    for (name, content) in extra {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        files.push(name.to_string());
    }
    let result = input::compile(&[dir.clone(), fixtures()], &files);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

pub fn groups(pool: &DescriptorPool) -> BTreeMap<Loc, Vec<FileDescriptor>> {
    crate::groups(pool).unwrap()
}

/// Plaintext gRPC server on `127.0.0.1:0`: every path answers trailers-only with the status from
/// `codes` (UNIMPLEMENTED, 12, for a path not in the map). Returns `127.0.0.1:PORT`.
pub async fn grpc_server(
    codes: std::collections::HashMap<String, i32>,
) -> (String, tokio::task::JoinHandle<()>) {
    use axum::http::{Request, Response};
    let codes = std::sync::Arc::new(codes);
    let app = axum::Router::new().fallback(move |req: Request<axum::body::Body>| {
        let code = codes.get(req.uri().path()).copied().unwrap_or(12);
        async move {
            Response::builder()
                .status(200)
                .header("content-type", "application/grpc")
                .header("grpc-status", code.to_string())
                .body(axum::body::Body::empty())
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let server = tonic::transport::Server::builder()
        .add_routes(tonic::service::Routes::from(app))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener));
    (
        addr,
        tokio::spawn(async move {
            let _ = server.await;
        }),
    )
}
