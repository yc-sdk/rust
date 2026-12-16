# Releasing

Runbook for the repo owner. Releases are automatic: `release.yml` runs every Tuesday at 06:00 UTC
(and on demand) and publishes all 58 crates under one version through Trusted Publishing. You step
in only when a new crate appears (see "New crate") or a run fails (see "When a run fails").

A run does this, in order:

1. `prepare`: moves the `cloudapi` submodule to its latest `v*` tag, refreshes the endpoint map
   (`harvest`, with the probe gate), regenerates the crates. If nothing changed in `crates/` or the
   root `Cargo.toml` since the tag `v<current version>`, it ends successfully with "nothing to
   release". Otherwise it picks the version (see "How the version is chosen"), runs `bump.sh`, writes
   the release notes and pushes the commit `chore(release): v<new>` to the branch `release/next`.
2. `ci`, `smoke` (live, against Yandex Cloud) and `verify` (`cargo package --workspace` with
   verification, no secrets) run on that exact commit, with lint switched off.
3. `promote`: fast-forwards `main` to the commit and pushes the tag `v<new>` in one atomic push. If
   `main` moved meanwhile, the push is rejected and the run fails; next week's run starts again.
4. `publish`: `.github/scripts/publish.sh` through a Trusted Publishing token (two attempts, the
   second with a fresh token; versions already in the index are skipped).
5. `release`: creates the GitHub Release `v<new>` from the notes. It is the changelog; there is no
   `CHANGELOG.md`.

## One-time setup

1. Yandex Cloud: a folder with spare quota `vpc.networks.count` (default 2 per cloud; shared with the
   js SDK smoke, so keep room for both). A service account with the role `vpc.privateAdmin` on the
   folder, and an authorized key:

   ```sh
   yc iam key create --service-account-name <sa> -o key.json
   ```

   Put the whole `key.json` into the repo secret `YC_SA_KEY` and the folder ID into the repo variable
   `YC_FOLDER_ID`.
2. Trusted Publishing is already configured on every existing crate (`release.yml` of `yc-sdk/rust`,
   `trustpub_only` on). There is no crates.io token in the repo secrets, and there must not be one.

## Running it by hand

Actions -> Release -> Run workflow.

- From `main`: a real release, the same as the scheduled one.
- From another pushed branch, or with `dry_run` ticked: a trial run. It does everything up to and
  including `ci`, `smoke` and `verify`, and pushes `release/next`. It does not run `promote`,
  `publish` or `release`: no `main`, tag, crates.io or GitHub Release changes. Read the run summary
  for the chosen version, its reasons and the notes.

The branch must be pushed, and the bot never changes `.github/workflows/`: `GITHUB_TOKEN` cannot
push a commit whose workflow files differ from every branch tip. Runs share the concurrency group
`release` and GitHub keeps only one pending run in it, so a dry run queued behind a running release
cancels a pending scheduled run (cancelled runs send no failure email).

## How the version is chosen

All crates share one version. `next-version.sh` compares the regenerated tree with the last release
and picks a minor (`0.x` -> `0.(x+1)`) if any of these holds, otherwise a patch:

- `cargo-semver-checks` finds a breaking change in a crate (against its published version);
- `rust-version` in the root `Cargo.toml` differs from the last release;
- a crate that was in the last release is gone (its folder left cloudapi);
- the non-`yc-sdk*` normal dependencies of a crate changed (name or version requirement).

New fields in messages and new enum values in the protos are not breaking: they ship in patches,
which is why README tells users to build messages with `..Default::default()` and to keep a `_` arm
when matching enums. A failure of `cargo-semver-checks` itself fails the run; it never turns into a
minor.

To raise the MSRV, open a PR that changes `rust-version` in all four places listed in `CLAUDE.md`;
the next release then becomes a minor on its own.

## New crate

Trusted Publishing cannot create a crate, so when cloudapi gains a service folder, `prepare` fails
and the run summary lists the new crates and points here. Reserve each name once, locally:

1. On crates.io create a token with the scopes `publish-new` and `trusted-publishing`, crate
   pattern `yc-sdk*`, expiry 1 day.
2. Run:

   ```sh
   CARGO_REGISTRY_TOKEN=<token> sh .github/scripts/reserve.sh yc-sdk-<name> ...
   ```

   For each crate it publishes an empty placeholder `0.0.0` (the real crate depends on the next
   release of `yc-sdk`, which is not on crates.io yet; nobody resolves `0.0.0` over a real
   release), creates the Trusted Publishing configuration for `release.yml` and sets
   `trustpub_only`. It prints `exists`, `ok` or `FAILED` per crate and is safe to repeat. Try it
   first with `--dry-run` (no token needed).
3. Revoke the token on crates.io.
4. Run the workflow again (Actions -> Release -> Run workflow), not "Re-run": a re-run reuses the old commit.

## When a run fails

GitHub emails the failure of a scheduled run to whoever last edited the `cron` line, that is the
owner.

| Failed | State | What to do |
| --- | --- | --- |
| `prepare` (probe gate, semver-checks, new crate, no tag `v<current>`) | Nothing, maybe `release/next` | Read the summary; fix in a PR, then Run workflow (a re-run reuses the old commit and never sees the fix) or wait a week |
| `prepare`: probe gate (summary says "harvest failed") | Nothing | The gate fails only for a service that stopped resolving or that the harvest moved to an address without it; a service missing at an unchanged or new address (usually protos published before the service) is a `WARN … missing` line. The failing services are in the `prepare` step log (the gate names `overrides.json` `prefixes`/`unreachable`); add them to `tools/codegen/endpoints/overrides.json` in a PR, then Run workflow |
| `prepare`: "`<crate>` has no `<V>` on crates.io" | An earlier release is half published | Finish it: Re-run failed jobs on that release run, then Run workflow |
| `prepare`: cargo-semver-checks error about the rustdoc format | Nothing | A new stable Rust changed the rustdoc JSON; merge the pending `taiki-e/install-action` Dependabot PR (newer cargo-semver-checks), then Run workflow |
| `ci`, `smoke`, `verify` | `main` untouched | Fix in a PR; the next run rebuilds. A one-off hiccup while `main` has not moved: a manual Re-run failed jobs is fine |
| `promote` (`main` moved) | Nothing | Nothing; the next run starts from the new `main` |
| `publish` midway | `main` and the tag are at the new version, some crates published | Re-run failed jobs: published crates are skipped |
| `release` | Everything published | Re-run failed jobs |

There are no automatic retries of `ci` or `smoke`: a Yandex Cloud hiccup looks like a real failure,
and retries hide flaky tests. A published version cannot be republished: fix a bug in a released
version with a new version (yank by hand if needed).

GitHub disables a `schedule` after 60 days without commits in a public repo. The pipeline commits
nearly every week, so this happens only if cloudapi stays quiet that long; re-enable it in Actions.

## Leaked networks

If a smoke run is killed in the middle of `operations`, a network stays behind. Find it and delete it:

```sh
yc vpc network list --folder-id <id>   # label yc-sdk-example, name prefix yc-sdk-example-
yc vpc network delete <network id>
```
