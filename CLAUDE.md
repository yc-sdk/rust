# yc-sdk/rust — agent and contributor rules

Evergreen Yandex Cloud SDK for Rust (`yc-sdk`, `yc-sdk-*` crates). The master spec is
[docs/spec/2026-12-08-yc-sdk-rust-design.md](docs/spec/2026-12-08-yc-sdk-rust-design.md) (in Russian),
the single source of requirements. Each subproject (spec §11) gets its own design and plan that
reference it. The whole `docs/` directory is local only (gitignored): the master spec in
`docs/spec/` (the copy to edit) and the designs and plans in `docs/superpowers/`.

## White room (mandatory)

No official Rust SDK for Yandex Cloud has ever existed; this one is a clean-room implementation.
You may use ONLY:

- the master spec (`docs/spec/`) and subproject designs/plans written in this repo;
- the protos in the `cloudapi/` submodule (github.com/yandex-cloud/cloudapi);
- public Yandex Cloud documentation (https://yandex.cloud/docs);
- github.com/yandex-cloud/go-sdk (branch `v2`) as a design reference (architectural principles,
  not line-by-line porting), and its `services/endpoints/dynamic_endpoints.go` as data only, for
  harvesting the endpoint map;
- our own github.com/yc-sdk/js (`~/oss/yc-sdk/js`): the owner's clean-room MIT code;
- documentation of crate dependencies and of specifications (gRPC A6, protobuf, OpenTelemetry
  semconv for RPC, JWT RFC 7519/7518).

FORBIDDEN: the community crates `yandex-cloud`, `yandex-cloud-sdk` and any other unofficial Rust
SDK for Yandex Cloud (source and generated code); the `yandex-cloud/nodejs-sdk` repository and any
of its forks. Do not open, search, fetch, install or quote them, not even to "just check". If a task
seems to need them, stop and ask the owner.

Every implementer and reviewer subagent prompt MUST include this section verbatim.

## Commands

- Clone with `git clone --recurse-submodules` to get `cloudapi/` (in an existing clone:
  `git submodule update --init`)
- `cargo fmt` / `cargo fmt --check`: format, apply / check
- `cargo clippy --all-targets -- -D warnings`: lint; CI fails on any warning
- `cargo test`: unit, integration and doc tests of the whole workspace
- `cargo +1.98 check --all-targets`: MSRV check (`rustup toolchain install 1.98 --profile minimal`)
- `cargo run -p yc-sdk-codegen`: regenerate `crates/yc-sdk-*/`, `crates/yc-sdk/src/generated/`
  and `crates/yc-sdk/src/endpoints/data.rs` from `cloudapi/` and `tools/codegen/endpoints/*.json`
  (needs `rustfmt`); CI fails if the committed output differs. It deletes and rewrites the
  directories and overwrites `data.rs` (the `yc-sdk-` prefix is reserved for generated crates).
  Then run any cargo command (e.g. `cargo check`) and commit `Cargo.lock` too, or CI fails at
  `--locked`
- `sh .github/scripts/consumer.sh "$(mktemp -d)"`: package the workspace and build `examples/` against
  the packages, as a consumer would (CI job `consumer`)
- `sh .github/scripts/deps.sh`: check direct dependencies against the allowlist (spec §8.1)
- `sh .github/scripts/publish.sh --dry-run`: print the publish order and which crates would be
  published or skipped; publishes nothing
- `sh .github/scripts/bump.sh <version>`: rewrite the version (workspace, generated pins, `examples/`,
  `Cargo.lock`)
- `sh .github/scripts/next-version.sh`: print the next version and why (needs `cargo-semver-checks`);
  `BASELINE_REV=<rev>` compares against a git revision instead of crates.io
- `sh .github/scripts/prepare.sh <dir>`: the release preparation of `release.yml`; it commits, so
  run it in a scratch worktree
- `CARGO_REGISTRY_TOKEN=... sh .github/scripts/reserve.sh <crate>...`: reserve a new crate name
  (see RELEASING.md)
- `cargo run -p yc-sdk-codegen -- harvest`: refresh `tools/codegen/endpoints/harvested.json` from
  the network (go-sdk endpoint map, `ApiEndpointService.List`) and run the probe gate; regenerate
  afterwards

## Conventions

- Edition 2024. MSRV is `rust-version` in `[workspace.package]` of the root `Cargo.toml`; the
  same version is repeated in the `msrv` job toolchain in `.github/workflows/ci.yml`, the MSRV
  command above and `README.md`. Change all four together. Policy (spec §8.2): no newer than
  stable minus 2 releases at SDK release time, raised only together with a 0.x minor bump.
- Versions stay 0.x with no API stability promise (spec §9): the SDK is generated over someone
  else's API. A release with a breaking change bumps the minor (`0.x` → `0.(x+1)`), any other
  release bumps the patch; the release pipeline picks the bump (`next-version.sh`); proto additions
  are not breaking.
- Shared package fields (`version`, `edition`, `license`, `repository`, `rust-version`, `keywords`) live in
  `[workspace.package]`; crates inherit them with `<field>.workspace = true`.
- Every crate under `crates/` has a `README.md`, plus a `LICENSE` and a `NOTICE` that are copies of
  the root files (keep them identical), `categories = ["api-bindings"]`, and lists `LICENSE` and
  `NOTICE` in `include`: cargo does not package them on its own. Exception: the core crate `yc-sdk`
  contains code generated from googleapis (Apache-2.0), so it sets `license = "MIT AND Apache-2.0"`
  instead of inheriting it and also ships `LICENSE-APACHE` (a copy of the root file) in `include`.
- `Cargo.lock` is committed. There is no `rust-toolchain.toml`: CI uses current stable plus the pinned MSRV.
- Runtime dependencies of published crates are limited by spec §8.1; do not add others.
  Dev-dependencies and the unpublished generator are not covered.
- Generated code (`crates/yc-sdk-*/`, `crates/yc-sdk/src/generated/`,
  `crates/yc-sdk/src/endpoints/data.rs`, produced by `tools/codegen`) is committed and never edited
  by hand: change the generator, regenerate, commit both. `tools/codegen/endpoints/overrides.json`
  is edited by hand, `harvested.json` only by the harvest. Hand-written
  core modules must not be named `operation`, `endpoint`, `iam`, `google` or `generated`.
- `examples/` is a standalone project (own `[workspace]`), not a workspace member; its
  `yc-sdk`/`yc-sdk-vpc` requirements equal the workspace version and are changed by `bump.sh` (the
  release pipeline raises the version; see RELEASING.md).
- Commit messages follow Conventional Commits.
