# Helm Feedback Worker

Cloudflare Worker + R2 ingest for the helm command bar turns the engine records
with the user's consent. Design:
`${DocumentPath}/Rust_Rendering/Design/20261220_helm_feedback_collection/`.

## Endpoint

`POST /v1/turns`, body: gzip JSONL, one `helm_feedback/v1` turn per line.

| Check | Failure |
|---|---|
| `Authorization: Bearer <INGEST_TOKEN>` | 401 |
| frequency (Rate Limiting binding, per sender address) | 429 |
| body size, compressed and expanded | 413 |
| gzip, each line is a JSON object | 400 |
| `schema`, required keys, string lengths, line count | 400 |

Success is `204` with no body. One POST becomes one object,
`turns/<yyyymmdd>/<uuid>.jsonl`. Nothing about the sender (IP, User-Agent) is
stored; the submitter id is a field of each line. Duplicates are not detected
here: the training-side ingest drops a second line with the same `turn_id`.

The limits are the `[vars]` and `[[ratelimits]]` of `wrangler.toml`.

## The address and the key are not in the repository

The code only names two variables; their values live in the gitignored
`.config/helm_feedback.env` on the machine that deploys:

```
THYLLORE_HELM_FEEDBACK_ENDPOINT=https://<worker>-test.<subdomain>.workers.dev
THYLLORE_HELM_INGEST_TOKEN=<random key>
CF_API_TOKEN=<deploy token>
CF_ACCOUNT_ID=<account id>
```

`./run.sh engine` exports only the first two to the engine. An engine started
without them has no destination and keeps its turns on the machine;
`--helm-feedback-no-send` does the same for one run.

## Deploy

```bash
cd src/ml/worker
./deploy.sh helm --dry-run     # validates the config, no API call
./deploy.sh helm --env test    # helm-feedback-test worker and bucket
```

The deploy also sets the bucket to delete objects after
`WORKER_R2_RETENTION_DAYS` (`settings.sh`).

## Local checks

```bash
./test_local_e2e.sh
```

Runs this Worker and the curve copilot Worker in local workerd and checks every
row of the table above, that neither key opens the other Worker, and that turns
queued by `thyllore-ml-core` arrive in one object and leave the queue. The R2
bucket and the rate limiter are stand-ins (`local/`): objects are written under
`../.local/state/helm/`. The real bindings and the retention rule are only
exercised by a test deployment.
