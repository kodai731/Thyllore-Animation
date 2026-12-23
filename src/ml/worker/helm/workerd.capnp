using Workerd = import "/workerd/workerd.capnp";

# Runs the real src/index.mjs in a local workerd instance. The R2 bucket and the
# rate limiter have no local counterpart in workerd, so local/ stands in for
# both: stored objects land under LOCAL_STATE_DIRECTORY.
#
# Started by ../run_local.sh; the socket address and the directory are substituted there.

const config :Workerd.Config = (
  services = [
    (name = "main", worker = .mainWorker),
    (name = "stored-turns", disk = (path = "LOCAL_STATE_DIRECTORY", writable = true)),
  ],
  sockets = [ (name = "http", address = "SOCKET_ADDRESS", http = (), service = "main") ],
  extensions = [ .localBindings ],
);

const localBindings :Workerd.Extension = (
  modules = [
    (name = "thyllore-local:bucket", esModule = embed "local/bucket.mjs", internal = true),
    (name = "thyllore-local:rate-limiter", esModule = embed "local/rate_limiter.mjs", internal = true),
  ],
);

const mainWorker :Workerd.Worker = (
  modules = [ (name = "index.mjs", esModule = embed "src/index.mjs") ],
  compatibilityDate = "2026-07-01",
  bindings = [
    (name = "INGEST_TOKEN", fromEnvironment = "INGEST_TOKEN"),
    (name = "MAX_BODY_BYTES", text = "65536"),
    (name = "MAX_DECODED_BYTES", text = "262144"),
    (name = "MAX_LINES", text = "200"),
    (name = "MAX_UTTERANCE_BYTES", text = "512"),
    (name = "MAX_FIELD_BYTES", text = "256"),
    (
      name = "TURN_BUCKET",
      wrapped = (
        moduleName = "thyllore-local:bucket",
        innerBindings = [ (name = "storage", service = "stored-turns") ],
      ),
    ),
    (
      name = "RATE_LIMITER",
      wrapped = (
        moduleName = "thyllore-local:rate-limiter",
        innerBindings = [ (name = "limit", json = "10"), (name = "periodSeconds", json = "60") ],
      ),
    ),
  ],
);
