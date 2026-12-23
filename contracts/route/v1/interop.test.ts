// Independent Node 24 reader for original route wire bytes, without Rust or Schema helpers.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

type Fields = Record<string, unknown>;
type Check = (value: unknown) => boolean;
type Checks = Record<string, Check>;
const object = (x: unknown): x is Fields =>
  x !== null && typeof x === "object" && !Array.isArray(x);
const shape = (required: Checks, optional: Checks = {}): Check => value =>
  object(value) &&
  Object.entries(required).every(([key, accept]) => Object.hasOwn(value, key) && accept(value[key])) &&
  Object.keys(value).every(key => Object.hasOwn(required, key) ||
    (Object.hasOwn(optional, key) && optional[key](value[key])));
const string = (x: unknown): x is string => typeof x === "string";
const integer = (low: number, high: number): Check => x =>
  typeof x === "number" && Number.isInteger(x) && x >= low && x <= high;
const duration = integer(1, 0xffffffff);
const uuid: Check = x => string(x) &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(x);
const count: Check = x => string(x) && /^(0|[1-9]\d{0,19})$/.test(x) && BigInt(x) < 2n ** 64n;
const positive: Check = x => count(x) && x !== "0";
const utc: Check = x => string(x) && x.length === 24 && Number.isFinite(Date.parse(x)) &&
  new Date(x).toISOString() === x;

const binding = shape({ device_id: uuid, agent_id: uuid });
const control = shape({ binding, boot_id: uuid, control_id: uuid });
const route = shape({
  control, route_id: uuid, route_epoch: positive,
  relay_id: uuid, instance_id: uuid, relay_control_id: uuid, peer_id: uuid,
});
const credential = (prefix: string): Check => value => {
  if (!string(value) || !value.startsWith(prefix)) return false;
  const encoded = value.slice(prefix.length);
  const raw = Buffer.from(encoded, "base64url");
  return raw.length === 32 && raw.toString("base64url") === encoded;
};
const ticket = credential("dn7r1_");
const challenge = credential("dn7c1_");
const endpoint: Check = value => {
  if (!string(value)) return false;
  const address = /^wss:\/\/(?:127\.0\.0\.1|\[::1\]):([1-9]\d{0,4})\/agent\/v1\/standby$/.exec(value);
  return address !== null && Number(address[1]) <= 65535;
};
const ttl_ms = integer(1, 60_000);
const assignment: Check = value => object(value) && shape({
  route, relay_url: endpoint, ttl_ms, expires_at: utc, ticket,
  ticket_ttl_ms: integer(1, 10_000), ticket_expires_at: utc,
})(value) &&
  (value.ticket_ttl_ms as number) <= (value.ttl_ms as number) &&
  (value.ticket_expires_at as string) <= (value.expires_at as string);
const open = shape({ route, ticket });
const proof = shape({ route, challenge });
const renew = shape({ route, sequence: positive });
const renewed = shape({ route, sequence: positive, ttl_ms });
const roles: Record<string, Checks> = {
  "agent-up": {
    "route.allocate": control,
    "route.confirm": proof,
    "route.refresh": renew,
    "route.release": route,
  },
  "agent-down": {
    "route.assigned": assignment,
    "route.ready": route,
    "route.refreshed": renewed,
    "route.unavailable": shape({ retry_after_ms: duration }),
    "route.revoked": route,
  },
  "relay-up": {
    "route.redeem": open,
    "route.renew": renew,
    "route.lost": route,
  },
  "relay-down": {
    "route.granted": shape({ route, challenge, ttl_ms }),
    "route.renewed": renewed,
    "route.denied": route,
    "route.stop": route,
  },
  "standby-up": { "standby.open": open },
  "standby-down": { "standby.accepted": proof },
};
const events = new Set(["route.release", "route.revoked", "route.lost", "route.stop"]);

function decode(role: string, bytes: Uint8Array): Fields {
  assert(bytes.length <= 16 * 1024);
  const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  let members = 0;
  const data: unknown = JSON.parse(text, (key: string, item: unknown, ctx: {source?: string}) => {
    assert(key.isWellFormed());
    assert(item !== null && !Array.isArray(item));
    if (string(item)) assert(item.isWellFormed());
    if (typeof item === "number") assert(/^(0|[1-9]\d*)$/.test(ctx.source ?? ""));
    if (object(item)) members += Object.keys(item).length;
    return item;
  });
  // Count raw property tokens before trusting the materialized object size.
  // A duplicate, even with a Unicode escape, collapses to one parsed member.
  const tokens = text.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g);
  assert.equal([...tokens].filter(m => m[1]).length, members);
  assert(object(data) && string(data.type) && Object.hasOwn(roles, role));
  const rules = roles[role];
  assert(Object.hasOwn(rules, data.type));
  const frame = { v: (x: unknown) => x === 1, type: string, payload: rules[data.type] };
  assert((events.has(data.type) ? shape(frame) : shape({ ...frame, request_id: uuid }))(data));
  return data;
}

const fixtures = join(import.meta.dirname, "fixtures");
const rustOut = process.env.DN7_ROUTE_TS_IN;
const tsOut = process.env.DN7_ROUTE_TS_OUT;

test("all six roles agree on valid, invalid and cross-role inputs", () => {
  if (tsOut) mkdirSync(tsOut, { recursive: true });
  const examples = readdirSync(join(fixtures, "valid"));
  const rejected = readdirSync(join(fixtures, "invalid"));
  assert.equal(examples.length, 20);
  assert.equal(rejected.length, 70);
  for (const name of examples) {
    const role = name.split(".")[0];
    const raw = readFileSync(join(fixtures, "valid", name));
    const original = decode(role, raw);
    const fromRust = rustOut ? decode(role, readFileSync(join(rustOut, name))) : original;
    assert.deepEqual(fromRust, original, name);
    for (const other of Object.keys(roles)) {
      if (role !== other) assert.throws(() => decode(other, raw), name);
    }
    const emitted = Buffer.from(JSON.stringify(fromRust));
    assert.deepEqual(decode(role, emitted), original);
    if (tsOut) writeFileSync(join(tsOut, name), emitted);
  }
  for (const name of rejected) {
    const role = name.split(".")[0];
    assert(Object.hasOwn(roles, role));
    const raw = readFileSync(join(fixtures, "invalid", name));
    assert.throws(() => decode(role, raw), name);
  }
});

test("exact byte limit and malformed UTF-8", () => {
  const raw = readFileSync(join(fixtures, "valid", "agent-up.allocate.json"));
  const exact = Buffer.concat([raw, Buffer.alloc(16 * 1024 - raw.length, 32)]);
  decode("agent-up", exact);
  assert.throws(() => decode("agent-up", Buffer.concat([exact, Buffer.from(" ")])));
  const broken = Buffer.from(raw);
  broken[broken.indexOf("route.allocate")] = 0xff;
  assert.throws(() => decode("agent-up", broken));
});
