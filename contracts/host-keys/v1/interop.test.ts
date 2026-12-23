// Independent Node 24 verifier for the original HTTP entity bytes.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { isIP } from "node:net";
import { join } from "node:path";
import test from "node:test";
import { domainToASCII } from "node:url";

type Fields = Record<string, unknown>;
const object = (value: unknown): value is Fields =>
  value !== null && typeof value === "object" && !Array.isArray(value);
const text = (x: unknown): x is string => typeof x === "string";
const id = (x: unknown) => text(x) &&
  /^[0-9a-f]{8}-[a-f0-9]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[a-f0-9]{12}$/.test(x);
const positive = (x: unknown, high = Number.MAX_SAFE_INTEGER) =>
  typeof x === "number" && Number.isSafeInteger(x) && x > 0 && x <= high;
function fields(value: unknown, keys: string[]): asserts value is Fields {
  assert(object(value));
  assert.deepEqual(Object.keys(value).sort(), [...keys].sort());
}

function canonicalHost(host: unknown) {
  if (!text(host) || !host.length || host.length > 253) return false;
  if (isIP(host) === 4) return true;
  if (isIP(host) === 6) {
    if (host.includes("%")) return false;
    if (host.startsWith("::ffff:") && isIP(host.slice(7)) === 4) return true;
    const canonical = new URL("http://[" + host + "]/").hostname;
    return !/^\[::ffff:[0-9a-f]+:[0-9a-f]+\]$/.test(canonical) &&
      canonical === "[" + host + "]";
  }
  return !/(^|\.)(?:[0-9]+|0x[0-9a-f]*)$/.test(host) && host.split(".").every(label =>
    /^[a-z0-9-]{1,63}$/.test(label) && !label.startsWith("-") && !label.endsWith("-")) &&
    domainToASCII(host) === host;
}

function profile(value: unknown): asserts value is Fields {
  fields(value, ["device_id", "identity_id", "device_version", "identity_version",
    "host", "port", "algorithm", "fingerprint"]);
  assert(id(value.device_id) && id(value.identity_id));
  assert(positive(value.device_version) && positive(value.identity_version));
  assert(canonicalHost(value.host) && positive(value.port, 65535));
  assert.equal(value.algorithm, "ssh-ed25519");
  assert(text(value.fingerprint) && value.fingerprint.startsWith("SHA256:"));
  const digest = Buffer.from(value.fingerprint.slice(7), "base64");
  assert.equal(digest.length, 32);
  assert.equal(value.fingerprint, "SHA256:" + digest.toString("base64").replace(/=$/, ""));
}

function decode(role: string, bytes: Uint8Array): Fields {
  assert(bytes.length <= 4096);
  const raw = new TextDecoder("utf-8", {fatal: true, ignoreBOM: true}).decode(bytes);
  let members = 0;
  const data: unknown = JSON.parse(raw, (key: string, item: unknown, ctx: {source?: string}) => {
    assert(key.isWellFormed() && !Array.isArray(item));
    if (text(item)) assert(item.isWellFormed());
    if (typeof item === "number") assert(/^[1-9]\d*$/.test(ctx.source ?? ""));
    if (object(item)) members += Object.keys(item).length;
    return item;
  });
  // Count keys in the original bytes. Duplicate names, including equivalent
  // escapes, collapse to a single property when materializing a JS object.
  const tokens = raw.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g);
  assert.equal([...tokens].filter(t => t[1]).length, members);
  if (role === "review") {
    fields(data, ["version","source","state","target","previous"]);
    assert.equal(data.source, "operator");
    assert(positive(data.version));
    profile(data.target);
    if (data.state === "changed") {
      profile(data.previous);
      assert.equal(data.target.device_id, data.previous.device_id);
      assert.notDeepEqual(data.previous, data.target);
    } else {
      assert(["pending","revoked","trusted"].some(state => state === data.state));
      assert.equal(data.previous, null);
    }
  } else {
    assert.equal(role, "decision");
    fields(data, ["action", "target"]);
    assert(data.action === "confirm" || data.action === "revoke");
    profile(data.target);
  }
  return data;
}

const fixtures = join(import.meta.dirname, "fixtures");
const rust = process.env.DN7_KEYS_TS_IN;
const output = process.env.DN7_KEYS_TS_OUT;
test("review and decision agree on exact original bytes and reject cross-role inputs", () => {
  if (output) mkdirSync(output, { recursive: true });
  const approved = readdirSync(join(fixtures, "valid"));
  const rejected = readdirSync(join(fixtures, "invalid"));
  assert.equal(approved.length, 11);
  assert.equal(rejected.length, 83);
  for (const name of approved) {
    const role = name.split(".")[0];
    const original = readFileSync(join(fixtures, "valid", name));
    const value = decode(role, original);
    assert.throws(() => decode(role === "review" ? "decision" : "review", original));
    const second = rust ? decode(role, readFileSync(join(rust, name))) : value;
    assert.deepEqual(second, value, name);
    const encoded = Buffer.from(JSON.stringify(second));
    assert.deepEqual(decode(role, encoded), value);
    if (output) writeFileSync(join(output, name), encoded);
  }
  for (const name of rejected) {
    const body = readFileSync(join(fixtures, "invalid", name));
    for (const role of ["review", "decision"]) assert.throws(() => decode(role, body), name);
  }
});

test("size boundary, broken UTF-8 and byte order marks", () => {
  const raw = readFileSync(join(fixtures, "valid", "review.pending.json"));
  const full = Buffer.concat([raw, Buffer.alloc(4096 - raw.length, 32)]);
  decode("review", full);
  assert.throws(() => decode("review", Buffer.concat([full, Buffer.from(" ")])));
  assert.throws(() => decode("review", Buffer.concat([Buffer.from([239,187,191]), raw])));
  const broken = Buffer.from(raw);
  broken[broken.indexOf("pending")] = 0xff;
  assert.throws(() => decode("review", broken));
});
