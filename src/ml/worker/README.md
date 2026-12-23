# Cloudflare Workers

One directory per Worker. The Workers share no code and no secret: each has its
own script, bucket and ingest key, and the key of one does not open another.

| Directory | Worker | Receives |
|---|---|---|
| [curve_copilot/](curve_copilot/README.md) | `curve-copilot-feedback` | curve copilot correction pairs and messages; signs full tokens |
| [helm/](helm/README.md) | `helm-feedback` | helm command bar turns (`helm_feedback/v1`) |

Every Cloudflare interaction is done with **curl + jq only** — no npm, no
wrangler, no Node.js. A Worker module has zero imports and uses only Workers
runtime built-ins.

## Shared scripts

The scripts here take the Worker's directory name; nothing is copied per Worker.

| Script | Use |
|---|---|
| `deploy.sh <worker> [--env prod\|test] [--dry-run] [--skip-bucket]` | upload the module, bindings and secrets through the REST API |
| `run_local.sh <worker> [--port N]` | serve the real module in a local workerd (pinned by SHA256) |
| `lib_e2e.sh` | helpers sourced by each `<worker>/test_local_e2e.sh` |

What only one Worker needs lives in its directory:

| File | Contents |
|---|---|
| `wrangler.toml` | name, bucket, rate limit and plain-text vars: the config source of truth |
| `settings.sh` | the gitignored env file to load, the secret bindings, the local run environment |
| `workerd.capnp` | the local workerd config, with stand-ins for bindings workerd cannot provide |
| `test_local_e2e.sh` | the Worker's local checks |

`deploy.sh --env test` appends `-test` to the Worker and bucket names, so test
data never lands in a production bucket.
