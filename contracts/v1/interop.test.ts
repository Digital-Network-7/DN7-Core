// Independent checks for the M1.3 examples. Run with Node 24, without npm.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { isIP, isIPv6 } from "node:net";
import { join } from "node:path";
import test from "node:test";

type Fields = Record<string, unknown>;
type Check = (value: unknown) => boolean;
const object = (x: unknown): x is Fields => typeof x === "object" && x !== null && !Array.isArray(x);
const shape = (fields: Record<string, Check>): Check => x =>
  object(x) && Object.keys(x).length === Object.keys(fields).length &&
  Object.entries(fields).every(([key, check]) => Object.hasOwn(x, key) && check(x[key]));
const oneOf = (...choices: unknown[]): Check => x => choices.includes(x);
const integer = (min: number, max: number): Check => x =>
  typeof x === "number" && Number.isInteger(x) && x >= min && x <= max;
const uuid: Check = x => typeof x === "string" && x !== "00000000-0000-0000-0000-000000000000" &&
  /^[\da-f]{8}-[\da-f]{4}-4[\da-f]{3}-[89ab][\da-f]{3}-[\da-f]{12}$/.test(x);
const u64: Check = x => typeof x === "string" && /^(0|[1-9]\d{0,19})$/.test(x) && BigInt(x) < 2n ** 64n;

const token: Check = x => typeof x === "string" && /^[!-~]+$/.test(x);
const port = integer(1, 65535);
const host: Check = x => {
  if (typeof x !== "string" || x.length > 253 || x.includes("%")) return false;
  if (isIP(x)) return true;
  const labels = x.split(".");
  // A numeric final label can cause URL parsers to attempt shorthand IPv4.
  if (/^(?:[0-9]+|0x[0-9a-f]*)$/i.test(labels.at(-1)!)) return false;
  return labels.every(label => /^[a-z0-9-]{1,63}$/i.test(label) && !label.startsWith("-") && !label.endsWith("-"));
};
const relayUrl: Check = x => {
  if (typeof x !== "string") return false;
  // Inspect the raw authority before any URL normalization can erase an empty port.
  const parts = /^wss:\/\/(?:\[([0-9a-fA-F:.]+)\]|([a-zA-Z0-9.-]+))(?::([0-9]+))?\/ws\/v1\/terminal$/.exec(x);
  if (!parts) return false;
  const [, ipv6, name, rawPort] = parts;
  return (ipv6 ? isIPv6(ipv6) : host(name)) && (rawPort === undefined || port(Number(rawPort)));
};
const timestamp: Check = x => typeof x === "string" && x.length === 24 &&
  Number.isFinite(Date.parse(x)) && new Date(x).toISOString() === x;
const dimensions = { cols: integer(1, 1000), rows: integer(1, 500) };
const request = { device_id: uuid, identity_id: uuid, purpose: oneOf("terminal"), terminal: shape(dimensions) };
const ticket = {
  session_id: uuid,
  ticket: (v: unknown) => typeof v === "string" && v.length > 0 && Buffer.byteLength(JSON.stringify(v)) <= 4096,
};
const lease = { session_id: uuid, session_lease_id: uuid };
const progress = { ...lease, state: oneOf("connecting", "ready", "closing", "closed", "failed"), seq: u64 };
const renewal = { ...lease, renew_seq: u64 };
const ttl = integer(1, 0xffffffff);
const reason = oneOf("user", "revoked", "exit", "timeout", "disconnected", "error");
const bool = oneOf(true, false);
const knownErrorCodes = new Set([
  "protocol.unsupported_version", "protocol.unknown_type", "protocol.invalid_state",
  "auth.invalid_grant", "relay.unavailable", "agent.route_pending", "agent.route_changed",
  "agent.offline", "ssh.host_key_unknown", "ssh.host_key_changed", "ssh.authentication_failed",
  "terminal.slow_consumer",
]);
const unknownError = Symbol("unknown error");
const error = shape({ code: x => typeof x === "string", fatal: bool, retryable: bool });
const payloads: Record<string, Check> = {
  "client/session.attach": shape(ticket),
  "client/terminal.ack": shape({ consumed_bytes: u64 }),
  "client/terminal.resize": shape(dimensions),
  "client/session.close": shape({ reason }),
  "relay/session.ready": shape({ session_id: uuid, ...dimensions, output_window_bytes: oneOf(262144) }),
  "relay/session.closed": x => shape({ reason })(x) || shape({ reason, exit_code: integer(0, 0xffffffff) })(x),
  "relay/error": error,
  "upstream/grant.redeem": shape(ticket),
  "upstream/session.progress": shape(progress),
  "upstream/lease.renew": shape(renewal),
  "downstream/grant.accepted": shape({
    ...request, ...lease, config_version: u64, lease_ttl_ms: ttl, budget_ref: token,
    target: shape({ kind: oneOf("public_ssh"), host, port }),
    host_key_policy: x => shape({ kind: oneOf("unknown") })(x) ||
      shape({ kind: oneOf("pinned"), algorithm: token, fingerprint: token })(x),
  }),
  "downstream/session.progressed": shape(progress),
  "downstream/lease.renewed": shape({ ...renewal, lease_ttl_ms: ttl }),
  "downstream/lease.revoked": shape({ ...lease, reason }),
  "downstream/error": error,
};
const events = new Set(["terminal.ack", "terminal.resize", "session.close", "session.closed", "lease.revoked"]);

function decode(direction: string, bytes: Buffer): Fields {
  assert(bytes.length <= 16 * 1024);
  const raw = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  let members = 0;
  const value: unknown = JSON.parse(raw, (key: string, v: unknown, context: { source?: string }) => {
    assert(!Array.isArray(v));
    assert(key.isWellFormed());
    if (typeof v === "string") assert(v.isWellFormed());
    if (typeof v === "number") assert.match(context.source!, /^(0|[1-9]\d*)$/);
    if (object(v)) members += Object.keys(v).length;
    return v;
  });
  // Count key tokens before JSON.parse collapses duplicate names, including escaped aliases.
  const strings = raw.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g);
  assert.equal([...strings].filter(match => match[1]).length, members, "duplicate key");
  assert(object(value));
  if (direction === "request") {
    assert(shape(request)(value));
  } else if (direction === "issued") {
    assert(shape({ ...ticket, relay_url: relayUrl, expires_at: timestamp })(value));
  } else {
    const type = value.type;
    assert(typeof type === "string");
    const payload = payloads[direction + "/" + type];
    assert(payload, "unknown type or direction");
    const envelope = { v: oneOf(1), type: oneOf(type), payload };
    const event = events.has(type) || (type === "error" && !Object.hasOwn(value, "request_id"));
    assert(shape(event ? envelope : { ...envelope, request_id: uuid })(value));
    if (type === "error") {
      const failure = value.payload;
      assert(object(failure) && typeof failure.code === "string");
      if (!knownErrorCodes.has(failure.code)) {
        failure.code = unknownError;
        failure.retryable = false;
      }
    }
  }
  return value;
}

function encode(value: Fields): Buffer {
  if (value.type === "error") {
    const failure = value.payload;
    assert(object(failure) && typeof failure.code === "string" && knownErrorCodes.has(failure.code),
      "unknown error codes are receive-only");
  }
  return Buffer.from(JSON.stringify(value));
}

const root = join(import.meta.dirname, "fixtures");
function* readCases(dir: string) {
  for (const direction of readdirSync(dir)) {
    if (direction.startsWith(".")) continue;
    assert(["request", "issued", "client", "relay", "upstream", "downstream"].includes(direction));
    for (const file of readdirSync(join(dir, direction))) {
      if (file.startsWith(".")) continue;
      assert(file.endsWith(".json"));
      const name = join(direction, file);
      yield { direction, name, bytes: readFileSync(join(dir, name)) };
    }
  }
}

const samples = new Map<string, Fields>();
for (const { direction, name, bytes } of readCases(join(root, "valid"))) {
  const value = decode(direction, bytes);
  samples.set(name, value);
  test("accept and re-encode " + name, () => {
    assert.deepEqual(decode(direction, encode(value)), value);
  });
}
for (const { direction, name, bytes } of readCases(join(root, "invalid"))) {
  test("reject " + name, () => assert.throws(() => decode(direction, bytes)));
}

for (const { direction, name, bytes } of readCases(join(root, "receive-only"))) {
  test("preserve fatal and disable retries for " + name, () => {
    const value = decode(direction, bytes);
    const { fatal, retryable } = JSON.parse(bytes.toString()).payload;
    assert.equal(retryable, true);
    assert.deepEqual(value.payload, { code: unknownError, fatal, retryable: false });
    assert.throws(() => encode(value), /receive-only/);
  });
}

test("bound the UTF-8 JSON ticket including quotes and escapes on every hop", () => {
  for (const name of ["issued/issued", "client/attach", "upstream/redeem"]) {
    const [direction] = name.split("/");
    const message = structuredClone(samples.get(name + ".json")!);
    const body = direction === "issued" ? message : message.payload as Fields;
    for (const limit of ["x".repeat(4094), "\u{1f680}".repeat(1023) + '"']) {
      body.ticket = limit;
      decode(direction, encode(message));
      body.ticket = limit + "x";
      const oversized = Buffer.from(JSON.stringify(message));
      assert.throws(() => decode(direction, oversized));
    }
  }
});

test("follow one session through the HTTP, terminal and control exchanges", () => {
  const get = (name: string) => samples.get(name + ".json")!;
  const body = (name: string) => get(name).payload as Fields;
  const create = get("request/create"), issued = get("issued/issued");
  const grant = body("downstream/accepted"), ready = body("relay/ready");
  const requestIds = new Set<unknown>();
  function pair(request: string, response: string) {
    const id = get(request).request_id;
    assert(uuid(id) && !requestIds.has(id));
    requestIds.add(id);
    assert.equal(get(response).request_id, id);
  }
  pair("client/attach", "relay/ready");
  pair("upstream/redeem", "downstream/accepted");
  pair("upstream/renew", "downstream/renewed");
  assert.equal(get("relay/error").request_id, get("client/attach").request_id);
  assert.equal(get("downstream/error").request_id, get("upstream/redeem").request_id);
  assert.equal(body("client/attach").ticket, issued.ticket);
  assert.deepEqual(body("upstream/redeem"), body("client/attach"));
  for (const value of samples.values()) {
    const p = value.payload;
    if (object(p) && "session_id" in p) assert.equal(p.session_id, issued.session_id);
    if (object(p) && "session_lease_id" in p) assert.equal(p.session_lease_id, grant.session_lease_id);
  }
  for (const key of Object.keys(create)) assert.deepEqual(grant[key], create[key]);
  assert.deepEqual(grant.terminal, { cols: 137, rows: 43 });
  assert.deepEqual({ cols: ready.cols, rows: ready.rows }, grant.terminal);
  assert.equal(ready.output_window_bytes, 262144);
  assert.equal(grant.config_version, "1");
  assert.equal(grant.lease_ttl_ms, 60000);
  assert.equal(body("downstream/renewed").lease_ttl_ms, grant.lease_ttl_ms);
  assert.equal(body("downstream/revoked").reason, "revoked");
  assert.equal(body("client/close").reason, "user");
  assert.deepEqual(body("relay/closed"), { reason: "user", exit_code: 0 });
  assert.notDeepEqual(body("client/resize"), grant.terminal);
  assert.equal(body("client/ack").consumed_bytes, "3");
  assert.equal(body("client/ack-max").consumed_bytes, String(2n ** 64n - 1n));
  assert.equal(body("downstream/renewed").renew_seq, body("upstream/renew").renew_seq);
  for (const [i, state] of ["connecting", "ready", "closing", "closed"].entries()) {
    const suffix = state === "ready" ? "" : "-" + state;
    const report = "upstream/progress" + suffix, reply = "downstream/progressed" + suffix;
    pair(report, reply);
    assert.equal(body(report).state, state);
    assert.equal(body(report).seq, String(i + 1));
    assert.deepEqual(body(report), body(reply));
  }
});

const { DN7_INTEROP_IN: input, DN7_INTEROP_OUT: output } = process.env;
if (input || output) test("re-encode Rust exports for verification by Rust", () => {
  assert(input && output);
  const cases = [...readCases(input)];
  assert.equal(cases.length, samples.size);
  for (const { direction, name, bytes } of cases) {
    const value = decode(direction, bytes);
    assert.deepEqual(value, samples.get(name), name);
    mkdirSync(join(output, direction), { recursive: true });
    writeFileSync(join(output, name), encode(value));
  }
});
