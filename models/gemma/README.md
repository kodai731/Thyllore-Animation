# Route encoders for helm

Sentence encoders that helm (`src/helm/`) uses to route a text command. They are trained and exported by
AnimationModelTraining's `scripts/helm_router/`; its README holds the training, export and promotion steps.

## Directories

| Directory | Role |
|---|---|
| `triplet-soup6-ruri310m-delete/` | The router model the engine loads (`ROUTER_MODEL_NAME` in `src/ecs/resource/ml/helm_state.rs`). Ruri-v3-310m trained with a batch-hard triplet loss on 3501 exemplar rows: the widened wordings, minimal pairs for every pole axis, out-of-scope requests for the reject class, and the `delete_object` route for requests to delete a named object. Weights averaged over seeds 1-6. Bundle `helm_router_20261226_triplet_soup6_delete`. |
| `triplet-soup6-ruri310m-pn2/` | The previous router model (3413 rows, deletion requests in the reject class), kept as the rollback target. Bundle `helm_router_20261226_triplet_soup6_pn2`. |
| `ruri-v3-310m-raw/` | The untrained encoder the raw gate and the label routes use; named by `raw_encoder` in a model's `encoder.json`. |
| `e5-raw/` | The raw encoder used when `encoder.json` names none. |

Only the current router model and the one before it are kept, here and under `SharedData/exports/`. When a new
bundle is adopted, the older of the two is deleted.

## What is versioned and what is not

| Tracked | Untracked (see `.gitignore`) |
|---|---|
| this README, `encoder.json`, `tokenizer_config.json`, `raw_index.*` | `onnx/model.onnx`, `tokenizer.json`, `router_index.*`, `router_parity.json` |

`encoder.json` carries the query prefix, the raw encoder name and the thresholds that belong to the model. The
engine reads the promoted copy under `SharedData/exports/<bundle>/<model>/`, not this directory.
