/**
 * Helm feedback ingest (Cloudflare Worker + R2).
 *
 * POST /v1/turns  gzip JSONL batch of helm_feedback/v1 turns; 204 once stored.
 *
 * The address and the key of this Worker can be read out of a distributed
 * build, so every request is treated as untrusted: frequency, size and shape
 * are checked here, and nothing about the sender (IP, User-Agent) is stored.
 *
 * Secret: INGEST_TOKEN (see wrangler.toml).
 */

const TURN_SCHEMA = "helm_feedback/v1";
const TURNS_PATH = "/v1/turns";
const ENVELOPE_KEYS = [
  "turn_id",
  "session_id",
  "seq",
  "day",
  "bundle",
  "engine_version",
  "settings",
  "submitter_id",
];
const KEYS_BY_KIND = {
  input: ["utterance", "decision", "response", "result"],
  correction: ["target_turn", "route", "result"],
  forget_reading: ["target_turn"],
};

class Rejection extends Error {
  constructor(status, reason) {
    super(reason);
    this.status = status;
  }
}

export default {
  async fetch(request, env) {
    try {
      return await storeTurns(request, env);
    } catch (error) {
      if (error instanceof Rejection) {
        return new Response(error.message, { status: error.status });
      }
      throw error;
    }
  },
};

async function storeTurns(request, env) {
  if (!isBearerAuthorized(request, env.INGEST_TOKEN)) {
    throw new Rejection(401, "unauthorized");
  }
  if (new URL(request.url).pathname !== TURNS_PATH) {
    throw new Rejection(404, "not found");
  }
  if (request.method !== "POST") {
    throw new Rejection(405, "method not allowed");
  }
  await consumeRateBudget(request, env.RATE_LIMITER);

  const body = await readStreamWithLimit(request.body, Number(env.MAX_BODY_BYTES));
  const text = await decodeGzipWithLimit(body, Number(env.MAX_DECODED_BYTES));
  const lines = text.split("\n").filter((line) => line.trim().length > 0);
  validateTurnLines(lines, env);

  await env.TURN_BUCKET.put(turnObjectKey(), lines.join("\n"));
  return new Response(null, { status: 204 });
}

function isBearerAuthorized(request, expectedToken) {
  const header = request.headers.get("Authorization") ?? "";
  return typeof expectedToken === "string"
    && expectedToken.length > 0
    && header === `Bearer ${expectedToken}`;
}

async function consumeRateBudget(request, rateLimiter) {
  const sender = request.headers.get("CF-Connecting-IP") ?? "unknown";
  const { success } = await rateLimiter.limit({ key: sender });
  if (!success) {
    throw new Rejection(429, "too many requests");
  }
}

async function readStreamWithLimit(stream, maxBytes) {
  if (stream === null) {
    throw new Rejection(400, "missing body");
  }

  const chunks = [];
  let byteLength = 0;
  for await (const chunk of stream) {
    byteLength += chunk.byteLength;
    if (byteLength > maxBytes) {
      throw new Rejection(413, "body too large");
    }
    chunks.push(chunk);
  }
  return new Blob(chunks);
}

async function decodeGzipWithLimit(body, maxDecodedBytes) {
  const decoded = body.stream().pipeThrough(new DecompressionStream("gzip"));

  let blob;
  try {
    blob = await readStreamWithLimit(decoded, maxDecodedBytes);
  } catch (error) {
    if (error instanceof Rejection) {
      throw error;
    }
    throw new Rejection(400, "bad encoding");
  }
  return blob.text();
}

function validateTurnLines(lines, env) {
  if (lines.length === 0) {
    throw new Rejection(400, "no turns");
  }
  if (lines.length > Number(env.MAX_LINES)) {
    throw new Rejection(400, "too many turns");
  }

  const limits = {
    utterance: Number(env.MAX_UTTERANCE_BYTES),
    field: Number(env.MAX_FIELD_BYTES),
  };
  for (const line of lines) {
    validateTurn(parseJsonObject(line), limits);
  }
}

function parseJsonObject(line) {
  let value;
  try {
    value = JSON.parse(line);
  } catch {
    throw new Rejection(400, "invalid json");
  }
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new Rejection(400, "a turn is not an object");
  }
  return value;
}

function validateTurn(turn, limits) {
  if (turn.schema !== TURN_SCHEMA) {
    throw new Rejection(400, "unknown schema");
  }
  const kind = turn.kind ?? "input";
  if (!Object.hasOwn(KEYS_BY_KIND, kind)) {
    throw new Rejection(400, "unknown kind");
  }
  if (![...ENVELOPE_KEYS, ...KEYS_BY_KIND[kind]].every((key) => key in turn)) {
    throw new Rejection(400, "missing key");
  }

  const { utterance, ...otherFields } = turn;
  if (utterance !== undefined && !isStringWithin(utterance, limits.utterance)) {
    throw new Rejection(400, "utterance too long");
  }
  if (!everyStringIsWithin(otherFields, limits.field)) {
    throw new Rejection(400, "field too long");
  }
}

function isStringWithin(value, maxBytes) {
  return typeof value === "string" && new TextEncoder().encode(value).byteLength <= maxBytes;
}

function everyStringIsWithin(value, maxBytes) {
  if (typeof value === "string") {
    return isStringWithin(value, maxBytes);
  }
  if (value === null || typeof value !== "object") {
    return true;
  }
  return Object.entries(value).every(
    ([key, child]) => isStringWithin(key, maxBytes) && everyStringIsWithin(child, maxBytes)
  );
}

function turnObjectKey() {
  const day = new Date().toISOString().slice(0, 10).replaceAll("-", "");
  return `turns/${day}/${crypto.randomUUID()}.jsonl`;
}
