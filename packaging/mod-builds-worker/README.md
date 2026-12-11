# RLMLauncher mod-build service

This Worker lets a player tap **Build** in RLMLauncher and receive an IPA with selected modern
catalog mods and archived `.hnmod` native mixins, without needing their own GitHub account. The
Worker validates both package lists, starts
the RLMLauncher GitHub Actions workflow, reports its progress, and hands the finished artifact
back to the app.

The repositories have deliberately separate responsibilities:

| Responsibility | Repository |
|---|---|
| Mod catalogue, `catalog-buildable.json`, and the checksum-pinned `registry/older.json` | `shipitandrei/Horizon-RLM` |
| RLMLauncher app, `mod-build.yml`, workflow runs and IPA artifacts | `shipitandrei/RLMLauncher` |

The Worker reads the public catalogue from Horizon-RLM. Every GitHub Actions dispatch, run lookup,
retry, cancellation, and artifact download is performed against the RLMLauncher repository.

## 1. Create the GitHub token

Create a fine-grained personal access token at
<https://github.com/settings/personal-access-tokens/new>.

- **Repository access:** only select `shipitandrei/RLMLauncher`.
- **Repository permissions:** Actions **Read and write**.
- Leave unrelated permissions disabled.

This token is used by the Worker to dispatch and monitor RLMLauncher workflows and retrieve their
artifacts. It is separate from the `HORIZON_REPO_TOKEN` Actions secret used by the RLMLauncher
workflow to check out the private Horizon engine source.

## 2. Deploy the Worker

Deploy this directory to Cloudflare Workers using the existing deployment flow. The deploy button
for this Worker is:

[Deploy to Cloudflare](https://deploy.workers.cloudflare.com/?url=https://github.com/shipitandrei/Horizon-RLM/tree/debug/force-build-user-mods-20261207/packaging/mod-builds-worker)

Set `GITHUB_TOKEN` as a Worker secret; never put it in `wrangler.toml` or commit it. The
non-secret repository settings are declared in `wrangler.toml`:

| Variable | Value |
|---|---|
| `REPO` | `shipitandrei/Horizon-RLM` |
| `CATALOG_REF` | `debug/force-build-user-mods-20261207` |
| `BUILD_REPO` | `shipitandrei/RLMLauncher` |
| `BUILD_REF` | `debug/force-build-user-mods-20261207` |

The `RATE_LIMITER` binding uses a SQLite-backed Durable Object. Wrangler provisions its namespace
on the first deploy; no KV namespace or manually supplied namespace ID is required:

```sh
npx wrangler deploy
npx wrangler secret put GITHUB_TOKEN
```

Do not manually create a second Durable Object namespace in the dashboard. If you deploy through
a Cloudflare Git integration, ensure its build command runs a current Wrangler version with this
`wrangler.toml` so it provisions the declared SQLite Durable Object. The Worker name remains
`horizon-pe-mod-builds` intentionally so its existing `workers.dev` URL does not change.

`BUILD_REPO` is the GitHub repository that owns the RLMLauncher workflow. `BUILD_REF` is the branch
that contains `.github/workflows/mod-build.yml`. The branch must exist and the workflow must be
present on it. The current integration branch is the intended build source. The app's release tag
is still validated and included in the build key, but is **not** used as the Git ref for dispatch;
this avoids requiring the RLMLauncher workflow to exist at a Horizon release tag.

`REPO` and `CATALOG_REF` identify the Horizon-RLM branch that supplies the public catalogue
metadata. Do not substitute `BUILD_REPO`/`BUILD_REF`: those select the separate RLMLauncher app
workflow. `RATE_LIMITER` is the single SQLite Durable Object that stores
short-lived build ownership, cancellation and retry state, and atomically maintains daily
per-device/global counters. Its alarm removes expired records. This removes the old KV dependency
and its manually provisioned namespace ID.

In the RLMLauncher repository, add this Actions repository variable under **Settings → Secrets and
variables → Actions → Variables**:

| Variable | Value |
|---|---|
| `HORIZON_MOD_BUILDS_URL` | The existing HTTPS URL of this Cloudflare Worker, without a trailing slash |

The `mod-build.yml` workflow validates this value and embeds it into Horizon at compile time. The
app reads it from the compiled engine; configuring only Cloudflare does not make it available to
the IPA. Keep `HORIZON_MSA_CLIENT_ID` configured separately if the app build requires it.

To check the Worker, open its address. It answers:

```json
{"service":"rlmlauncher-mod-builds","api":1}
```

## 3. Ensure the RLMLauncher Actions secret exists

In `shipitandrei/RLMLauncher`, verify **Settings → Secrets and variables → Actions** contains
`HORIZON_REPO_TOKEN`. That token must be able to read the private `shipitandrei/Horizon-RLM`
repository. The `mod-build.yml` workflow uses it to check out the engine source.

The Worker token and `HORIZON_REPO_TOKEN` serve different purposes; do not substitute one for the
other.

## Build flow

1. The app sends its release tag, selected catalog `id@version` mods, selected legacy `.hnmod` `id@version` mods, and a per-installation device ID.
2. The Worker checks catalog mods against `catalog-buildable.json` and legacy mods against the checksum-pinned `registry/older.json` at `CATALOG_REF`.
3. The Worker hashes the tag and both sorted mod lists to form a stable build key; catalog-only keys keep their existing identity.
4. It dispatches `mod-build.yml` in `BUILD_REPO` at `BUILD_REF`, passing `mods`, optional `native_mods`, and `key`.
5. For older-format-only selections, the staging job prepares a base game with replacement slots only for the selected functions, generates the patch crates, applies the mixins, and wires their installers into the iOS host. The prepared base is cached against the exact Horizon commit, tool/source inputs, and checksummed mod bundles; each build gets a fresh copy before patch wiring.
6. If a selected older-format mod cannot use function replacement, the workflow falls back to the established full-source staging and full game rebuild. Catalog mixins such as BlazeMatica also retain that full-source path.
7. It polls workflow runs and retrieves `mod-build-<key>` from that same RLMLauncher repository.
8. The IPA is returned through a short-lived GitHub artifact URL.

The Worker retains the existing API routes:

- `POST /v1/build` — start or find a build.
- `GET /v1/build/<key>` — read queued, building, ready, or failed state.
- `GET /v1/build/<key>/ipa` — redirect to the completed IPA artifact.
- `POST /v1/build/<key>/cancel` — cancel an unshared build started by that device.

Builds with the same release tag and same set of mod versions share one key and one build. The
Worker keeps expiring rate-limit, build-ownership, cancellation, and retry state in its SQLite
Durable Object; it does not keep a user account or a history of requested mods.

## Limits and retention

- 6 newly started builds per device per day.
- 300 newly started builds globally per day.
- 24 mods per build across both formats.
- Successful IPA artifacts are retained for 90 days by the workflow.
- A failed build is held for one hour before another request can retry it.
- A run GitHub never assigned a machine to is automatically retried, up to three attempts.

These limits are configured in `wrangler.toml`. The Durable Object enforces them transactionally,
so simultaneous requests cannot both pass based on a stale counter. Build and artifact lookups
paginate GitHub's API rather than silently searching only the newest 100 records (with a hard
10,000-record safety ceiling that returns an explicit error rather than a false "not found"). An IPA is
handed out only when its artifact belongs to a successful `workflow_dispatch` run for the configured
RLMLauncher branch and the exact build key.

## Troubleshooting

| What happens | Check |
|---|---|
| Worker says it is not configured | `REPO`, `CATALOG_REF`, `BUILD_REPO`, `BUILD_REF`, `GITHUB_TOKEN`, and `RATE_LIMITER` must all be present and valid. |
| GitHub returns 401 or 403 | The Worker's `GITHUB_TOKEN` is expired or lacks Actions read/write access to `BUILD_REPO`. |
| Workflow dispatch returns 404 or 422 | Confirm `BUILD_REF` exists in `BUILD_REPO` and `.github/workflows/mod-build.yml` is present on that branch. |
| Checkout of Horizon fails in Actions | Check the RLMLauncher repository's `HORIZON_REPO_TOKEN` secret and its read access to Horizon-RLM. |
| The app says mod builds are unavailable | Set the RLMLauncher Actions variable `HORIZON_MOD_BUILDS_URL`; the workflow fails early if it is missing. |
| A catalog mod is rejected as unbuildable | The mod ID is not listed in Horizon-RLM's `packaging/ios/catalog-buildable.json`. |
| An older native mod is rejected | Its exact `id@version` is not in `packaging/ios/registry/older.json`, or its `.hnmod` fails the recorded size/SHA-256 check during staging. |
| The build fails | Open Actions in the RLMLauncher repository and inspect the `RLMLauncher mod build` run. |
| The IPA artifact is gone | Artifacts expire after 90 days; request the build again. |

## Developer tests

From this directory, run:

```sh
node --test worker.test.mjs
```

The tests use a fake GitHub API and an in-memory Durable Object. They verify the repository split,
atomic reservations, duplicate-request handling, paginated lookups, artifact provenance, retries,
cancellation, and rate limits. The Horizon-RLM repository also has Python tests for archived `.hnmod`
validation and source adaptation (`python3 -m unittest tests.test_ios_native_mods tests.test_native_mod_adapt`).
The fast-path Rust tools and the final iOS static library are compiled by the RLMLauncher Actions workflow.

A sample request is:

```sh
curl -s -X POST https://<worker-address>/v1/build \
  -H 'content-type: application/json' \
  -d '{"tag":"v1.1.0","mods":["zoom@1.0.0"],"native_mods":["viahorizon@0.8.8-dev"],"device":"0123456789abcdef0123456789abcdef"}'
```
