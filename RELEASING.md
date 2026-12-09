# Releasing

Runbook for the repo owner. The first release is `0.1.0-rc.0` (token), then Trusted Publishing is
configured, then `0.1.0` goes out through OIDC. All 58 crates share one version.

`release.yml` (`workflow_dispatch`, `main` only) runs `ci` -> `smoke` -> `publish`. `publish` verifies
all crates (`cargo package --workspace`), publishes them in dependency order with
`.github/scripts/publish.sh` (skips versions already in the index, waits out 429 and index lag), then
tags `v<version>`. It uses the repo secret `CARGO_REGISTRY_TOKEN` if set, otherwise a Trusted
Publishing token from `rust-lang/crates-io-auth-action`.

## One-time setup

0. Check that the names are free. crates.io treats `-` and `_` as the same name, so check both
   spellings; every line of output is a problem (anything but 404 means taken or a lookup failure).
   Stop and rename before rc.0 if a name is taken. Repeat right before rc.0.

   ```sh
   for c in $(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.publish != []) | .name'); do
     for n in "$c" "$(echo "$c" | tr - _)"; do
       code=$(curl -s -o /dev/null -w '%{http_code}' -A yc-sdk-release "https://index.crates.io/$(echo "$n" | cut -c1-2)/$(echo "$n" | cut -c3-4)/$n")
       [ "$code" = 404 ] || echo "$n: $code"
     done
   done
   ```

1. crates.io: sign in with GitHub as the owner; the account needs a verified email (otherwise
   publishing is rejected). Create an API token with scopes `publish-new`, `publish-update`, crate
   pattern `yc-sdk*`, expiry 7 days, and save it as the repo secret `CARGO_REGISTRY_TOKEN`. Optionally email `help@crates.io` to raise the new-crate rate limit for the
   58 crates of the family; otherwise rc.0 takes about 9 hours (see "Rate limits").
2. Yandex Cloud: a folder with spare quota `vpc.networks.count` (default 2 per cloud; shared with the
   js SDK smoke, so keep room for both). A service account with the role `vpc.privateAdmin` on the
   folder, and an authorized key:

   ```sh
   yc iam key create --service-account-name <sa> -o key.json
   ```

   Put the whole `key.json` into the repo secret `YC_SA_KEY` and the folder ID into the repo variable
   `YC_FOLDER_ID`.
3. Run `smoke.yml` manually (Actions -> Smoke -> Run workflow). It must be green.

## First release: 0.1.0-rc.0

4. Open the bump PR to `0.1.0-rc.0` (see "Every later release"), merge it, then run `release.yml` from
   `main`. Without a raised limit `publish` hits the 6 hour job limit: use "Re-run failed jobs"; it
   restarts only `publish` and continues where it stopped (the token lives 7 days, enough for both
   runs).
5. Configure Trusted Publishing for every crate and forbid token publishing (`trustpub_only`). Create a
   fresh crates.io token with only the `trusted-publishing` scope, crate pattern `yc-sdk*`, expiry 1
   day (the step-1 token cannot be read back from the secret), and set `TOKEN` to it. A repeated `POST` creates a duplicate configuration, so after a
   failure re-run the loop only for the crates printed as `FAILED`.

   ```sh
   TOKEN=...   # the new token with only the trusted-publishing scope
   for c in $(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.publish != []) | .name'); do
     curl -sSf -A yc-sdk-release -H "Authorization: $TOKEN" -H 'Content-Type: application/json' \
       -X POST https://crates.io/api/v1/trusted_publishing/github_configs \
       -d "{\"github_config\":{\"crate\":\"$c\",\"repository_owner\":\"yc-sdk\",\"repository_name\":\"rust\",\"workflow_filename\":\"release.yml\",\"environment\":null}}" > /dev/null \
     && curl -sSf -A yc-sdk-release -H "Authorization: $TOKEN" -H 'Content-Type: application/json' \
       -X PATCH "https://crates.io/api/v1/crates/$c" -d '{"crate":{"trustpub_only":true}}' > /dev/null \
     && echo "ok $c" || echo "FAILED $c"
     sleep 1
   done
   ```

   Then check the result in the crates.io UI on one crate (Settings -> Trusted Publishing).
6. Delete the repo secret `CARGO_REGISTRY_TOKEN` and revoke both tokens (step 1 and step 5) on crates.io. From now on
   `release.yml` publishes through OIDC.

## 0.1.0

7. Open the bump PR to `0.1.0`, merge it, run `release.yml` from `main`. Trusted Publishing is not
   subject to the new-crate rate limit: it takes minutes. All publishes share one 30-minute OIDC token;
   an auth failure after about 30 minutes means it expired: use "Re-run failed jobs" (published crates
   are skipped).
8. Acceptance (master spec §9), by hand. In a clean directory:

   ```sh
   cargo new try-yc-sdk && cd try-yc-sdk
   cargo add yc-sdk yc-sdk-vpc futures-util
   cargo add tokio --features macros,rt-multi-thread
   # put the README quickstart into src/main.rs
   YC_FOLDER_ID=<folder id> YC_SERVICE_ACCOUNT_KEY_FILE=key.json cargo run
   cargo tree -e normal | grep -E 'openssl|native-tls' || echo "no openssl/native-tls"
   ```

   The quickstart must run with real credentials and the last line must print
   `no openssl/native-tls`. Check that docs.rs built `yc-sdk`, `yc-sdk-vpc` and the largest crate,
   `yc-sdk-mdb`.

## Every later release

1. Bump PR (generator and `Cargo.lock` must stay consistent, CI gates it):
   - set `version` in `[workspace.package]` of the root `Cargo.toml`;
   - rewrite the `=` pins in the generated manifests (the workspace does not resolve until they
     match; `\Q...\E` makes the dots literal), e.g. for `0.0.0` -> `0.1.0-rc.0`:
     `perl -pi -e 's/"=\Q0.0.0\E"/"=0.1.0-rc.0"/g' crates/yc-sdk-*/Cargo.toml`;
   - `cargo run -p yc-sdk-codegen` (must reproduce exactly these files);
   - `cargo check` and commit `Cargo.lock`;
   - set the `yc-sdk` and `yc-sdk-vpc` requirements in `examples/Cargo.toml` to `"0.1.0-rc.0"` (the
     new version).

   The generation gate in `ci.yml` catches a missed pin. Step 5 of `consumer.sh` catches an
   `examples` requirement that does not match the new version (an incompatible one); a compatible
   stale one (e.g. `"0.1.0"` with V = 0.1.1) passes and is harmless. A breaking change
   bumps the minor (`0.x` -> `0.(x+1)`), anything else the patch.
2. Merge, then run `release.yml` from `main` (Actions -> Release -> Run workflow).
3. If a job fails midway, use "Re-run failed jobs": green `ci` and `smoke` are not repeated, and
   `publish.sh` skips what is already published; an existing tag `v<version>` is left alone. A version
   cannot be republished: a bug in a released version is fixed by a new version (yank by hand if
   needed).

Locally, `sh .github/scripts/publish.sh --dry-run` prints the order and `skip`/`publish` for each
crate without publishing.

## Rate limits

New crates: 5 at once, then 1 per 10 minutes, so 58 new crates take about 9 hours, longer than the
6 hour job limit; hence two runs for rc.0. Publishing with a Trusted Publishing token is not
rate-limited. The token lives 30 minutes; that is why `publish` verifies all crates before obtaining
it and publishes with `--no-verify`.

## Leaked networks

If a smoke run is killed in the middle of `operations`, a network stays behind. Find it and delete it:

```sh
yc vpc network list --folder-id <id>   # label yc-sdk-example, name prefix yc-sdk-example-
yc vpc network delete <network id>
```
