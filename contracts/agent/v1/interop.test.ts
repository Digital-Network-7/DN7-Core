// Independent Node 24 reader for original Agent wire bytes, without Rust or Schema helpers.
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
const label: Check = x => string(x) && x.length > 0 && [...x].length <= 80 &&
  !/[\p{Cc}\u202a-\u202e\u2066-\u2069]|^\p{White_Space}|\p{White_Space}$/u.test(x);
const code: Check = x => string(x) && /^[0-9]{8}$/.test(x);
const version: Check = x => string(x) && x.split(".").length === 3 &&
  x.split(".").every(n => /^(0|[1-9]\d{0,4})$/.test(n) && Number(n) <= 65535);
const binding = shape({ device_id: uuid, agent_id: uuid });
const control = shape({ binding, boot_id: uuid, control_id: uuid });
const bound = shape({ pairing_id: uuid, binding });
const failure: Check = x => object(x) &&
  shape({ code: v => v === "busy" || v === "conflict" || v === "invalid" || v === "denied" },
    { retry_after_ms: duration })(x) &&
  (x.code === "busy" || !Object.hasOwn(x, "retry_after_ms"));
const memory: Check = x => object(x) && shape({ total_bytes: positive, available_bytes: count })(x) &&
  BigInt(x.available_bytes as string) <= BigInt(x.total_bytes as string);
const root = { total_bytes: positive, available_bytes: count, used_bytes: count };
const filesystem: Check = x => object(x) && shape(root)(x) &&
  BigInt(x.available_bytes as string) + BigInt(x.used_bytes as string) <= BigInt(x.total_bytes as string);
const network = shape({ received_bytes: count, sent_bytes: count }, { receive_bps: count, send_bps: count });
const metrics = shape({ elapsed_ms: duration, memory, root_filesystem: filesystem, network },
  { cpu_busy_bp: integer(0, 10000) });
const preview = shape({ pairing_id: uuid, preview_id: uuid, device_name: label, expires_at: utc }, { replace: binding });

const roles: Record<string, Checks> = {
  "enrollment-request": {
    "pairing.start": shape({ device_name: label }),
  },
  "enrollment-reply": {
    "pairing.pending": shape({ pairing_id: uuid, code, expires_at: utc }),
    "pairing.bound": bound,
    "pairing.error": failure,
  },
  "owner-request": {
    "pairing.preview": shape({ code }, { replace: binding }),
    "pairing.confirm": shape({ pairing_id: uuid, preview_id: uuid, confirm: x => x === true }),
    "agent.revoke": binding,
  },
  "owner-reply": {
    "pairing.previewed": x => object(x) && preview(x) && x.pairing_id !== x.preview_id,
    "pairing.confirmed": bound,
    "agent.revoke_confirmed": binding,
    "owner.error": failure,
  },
  "control-request": {
    "agent.register": shape({ binding, boot_id: uuid, software_version: version, supports_metrics: x => typeof x === "boolean" }),
    "agent.heartbeat": shape({ control, seq: positive }, { metrics }),
  },
  "control-reply": {
    "agent.registered": shape({ control, heartbeat_ms: duration }),
    "agent.received": shape({ control, seq: positive }),
    "agent.revoked": control,
    "agent.error": failure,
  },
};
const events = new Set(["pairing.bound", "agent.revoked"]);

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
const rustOut = process.env.DN7_AGENT_TS_IN;
const tsOut = process.env.DN7_AGENT_TS_OUT;

test("all six roles agree on valid, invalid and cross-role inputs", () => {
  if (tsOut) mkdirSync(tsOut, { recursive: true });
  const examples = readdirSync(join(fixtures, "valid"));
  const rejected = readdirSync(join(fixtures, "invalid"));
  assert.equal(examples.length, 21);
  assert.equal(rejected.length, 66);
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
  const raw = readFileSync(join(fixtures, "valid", "enrollment-request.start.json"));
  const exact = Buffer.concat([raw, Buffer.alloc(16 * 1024 - raw.length, 32)]);
  decode("enrollment-request", exact);
  assert.throws(() => decode("enrollment-request", Buffer.concat([exact, Buffer.from(" ")])));
  const broken = Buffer.from(raw);
  broken[broken.indexOf("NAS")] = 0xff;
  assert.throws(() => decode("enrollment-request", broken));
});
