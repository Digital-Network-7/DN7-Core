// Independent Node 24 reader for original metering wire bytes, without Rust or Schema helpers.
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
const uuid: Check = x => string(x) &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(x);
const count: Check = x => string(x) && /^(0|[1-9]\d{0,19})$/.test(x) && BigInt(x) < 2n ** 64n;
const positive: Check = x => count(x) && x !== "0";
const utc: Check = x => string(x) && x.length === 24 && Number.isFinite(Date.parse(x)) &&
  new Date(x).toISOString() === x;


const reference: Check = x => string(x) && /^[!-~]{1,128}$/.test(x);
const open = { relay_id: uuid, instance_id: uuid };
const peer = { ...open, control_id: uuid };
const control = shape(peer);
const month = (x: unknown) => new Date(Number(x) * 1000).toISOString();
const period: Check = x => positive(x) && BigInt(x as string) < 253402300800n &&
  month(x).endsWith("-01T00:00:00.000Z");
const scope = shape({ ...peer, allocation_id: uuid, period });
const kind: Check = x => x === "terminal" || x === "upload" || x === "download";
const operation = { task_id: uuid, kind };
const full = { bps: integer(1, 0xffffffff), burst_bytes: positive };
const burst = (data: Fields) =>
  BigInt(data.burst_bytes as string) * 32n <= BigInt(data.bps as number);
const reduced: Check = x => object(x) && shape(full)(x) && burst(x);
const allocation: Check = v => {
  if (!object(v) || !shape({
    scope, budget_ref: reference, plan_revision: positive, priority: integer(1, 3),
    ...full, high_bytes: count, issued_at: utc, expires_at: utc, ttl_ms: integer(1, 60000),
  }, { overage: reduced })(v)) return false;
  const issued = Date.parse(v.issued_at as string);
  const limit = Date.parse(v.expires_at as string);
  const prefix = month((v.scope as Fields).period).slice(0, 7);
  return burst(v) && (!object(v.overage) || (v.overage.bps as number) <= (v.bps as number))
    && limit - issued === v.ttl_ms && (v.issued_at as string).startsWith(prefix)
    && new Date(limit - 1).toISOString().startsWith(prefix);
};
const fields = { up: count, down: count, high: count };
const report: Check = v => {
  if (!object(v) || !shape({
    task: shape({ scope, ...operation }), sequence: positive, ...fields,
    final: x => typeof x === "boolean", unknown_up: count, unknown_down: count, unknown_high: count,
  })(v)) return false;
  const n = (key: string) => BigInt(v[key] as string);
  const total = n("up") + n("down");
  const pending = n("unknown_up") + n("unknown_down");
  const op = (v.task as Fields).kind;
  if (n("sequence") === 2n ** 64n - 1n && (!v.final || pending !== 0n)) return false;
  return total + pending < 2n ** 64n && n("high") <= total && n("unknown_high") <= pending
    && (v.final === true || pending === 0n)
    && (op !== "upload" || n("down") + n("unknown_down") === 0n)
    && (op !== "download" || n("up") + n("unknown_up") === 0n);
};
const release: Check = v => {
  if (!object(v) || !shape({ scope, task_count: integer(0, 0xffffffff), ...fields, unused_high: count })(v))
    return false;
  const total = BigInt(v.up as string) + BigInt(v.down as string);
  const high = BigInt(v.high as string);
  return (v.task_count !== 0 || total === 0n) && total < 2n ** 64n &&
    high <= total && high + BigInt(v.unused_high as string) < 2n ** 64n;
};
const deny = new Set(["unavailable", "forbidden", "conflict", "expired", "exhausted"]);
const roles: Record<string, Checks> = {
  up: {
    "meter.open": shape(open),
    "meter.acquire": shape({ control, budget_ref: reference, ...operation }),
    "meter.renew": scope,
    "meter.report": report,
    "meter.return": release,
  },
  down: {
    "meter.ready": control,
    "meter.granted": shape({ allocation, ...operation }),
    "meter.renewed": allocation,
    "meter.recorded": report,
    "meter.returned": release,
    "meter.denied": shape({ control, code: x => string(x) && deny.has(x) }),
    "meter.stop": scope,
  },
};
const events = new Set(["meter.stop"]);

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
const rustOut = process.env.DN7_METERING_TS_IN;
const tsOut = process.env.DN7_METERING_TS_OUT;

test("both directions agree on valid, invalid and cross-role inputs", () => {
  if (tsOut) mkdirSync(tsOut, { recursive: true });
  const examples = readdirSync(join(fixtures, "valid"));
  const rejected = readdirSync(join(fixtures, "invalid"));
  assert.equal(examples.length, 22);
  assert.equal(rejected.length, 88);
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
  const raw = readFileSync(join(fixtures, "valid", "up.acquire.json"));
  const exact = Buffer.concat([raw, Buffer.alloc(16 * 1024 - raw.length, 32)]);
  decode("up", exact);
  assert.throws(() => decode("up", Buffer.concat([exact, Buffer.from(" ")])));
  const broken = Buffer.from(raw);
  broken[broken.indexOf("meter.acquire")] = 0xff;
  assert.throws(() => decode("up", broken));
});
