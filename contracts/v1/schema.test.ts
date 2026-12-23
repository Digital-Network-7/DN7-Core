// Validate parsed structure independently of both byte-level decoders.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import Ajv2020 from "ajv/dist/2020.js";

const root = import.meta.dirname;
const read = (file: string) => JSON.parse(readFileSync(file, "utf8"));
const schema = read(join(root, "schema.json"));
const ajv = new Ajv2020({ strict: true });
const anyDirection = ajv.compile(schema);
function validator(name: string) {
  const validate = ajv.getSchema(schema.$id + "#/$defs/" + name);
  assert(validate, "missing definition " + name);
  return validate;
}

// JSON.parse collapses duplicate names and integer spellings. A JS string
// can also contain an unpaired surrogate. Both wire decoders reject these.
const rawOnly = new Set([
  "client/decimal-cols.json", "client/exponent-rows.json",
  "client/duplicate-field.json", "client/duplicate-nested-key.json",
  "downstream/duplicate-escaped-key.json",
  "client/lone-surrogate.json", "relay/lone-surrogate.json",
]);
// A-label validity requires IDNA processing beyond the DNS label pattern.
const semanticOnly = new Set(["issued/idna.json", "downstream/idna.json"]);
const directions = ["request", "issued", "client", "relay", "upstream", "downstream"];
const validators = new Map(directions.map(name => [name, validator(name)]));
const exports = [process.env.DN7_INTEROP_IN, process.env.DN7_INTEROP_OUT].filter(Boolean);
const entries = (dir: string) => readdirSync(dir).filter(f => !f.startsWith("."));
const covered = new Set<string>();
for (const category of ["valid", "receive-only", "invalid"]) {
  const dir = join(root, "fixtures", category);
  for (const direction of entries(dir)) {
    const validate = validators.get(direction);
    assert(validate, "unknown direction " + direction);
    for (const file of entries(join(dir, direction))) {
      const name = direction + "/" + file;
      const msg = read(join(dir, name));
      if (category === "valid") covered.add(direction + "/" + (msg.type ?? "http"));
      test(category + "/" + name, () => {
        if (category === "invalid") {
          assert.equal(validate(msg), rawOnly.has(name) || semanticOnly.has(name),
            "unexpected validation layer for " + name);
          return;
        }
        assert(anyDirection(msg));
        for (const [candidate, check] of validators) {
          const allowed = msg.type === "error" ? ["relay", "downstream"].includes(candidate)
            : candidate === direction;
          assert.equal(check(msg), allowed, "unexpected result for " + candidate);
        }
        if (category !== "valid") return;
        for (const out of exports) {
          const encoded = read(join(out!, "json", name));
          assert(validate(encoded));
          assert.deepEqual(encoded, msg);
        }
      });
    }
  }
}

test("each message and direction has a round-trip fixture", () => {
  const operations = new Set<string>();
  for (const name of directions) {
    const choices = schema.$defs[name].oneOf;
    if (!choices) operations.add(name + "/http");
    else for (const variant of choices) operations.add(name + "/" + variant.properties.type.const);
  }
  assert.deepEqual(covered, operations);
  for (const name of [...rawOnly, ...semanticOnly]) read(join(root, "fixtures", "invalid", name));
});

test("unsigned decimal strings agree with exact BigInt comparison at every prefix", () => {
  const validate = validator("DecimalU64");
  const max = 2n ** 64n - 1n;
  for (let scale = 1n; scale <= 10n ** 20n; scale *= 10n) {
    for (const n of [max - scale, max + scale, max / scale, scale, scale - 1n]) {
      assert.equal(validate(String(n)), n >= 0n && n <= max);
    }
  }
  for (const invalid of ["", "00", "01", "+1", "-0", "1e0", "1.0", 1]) assert(!validate(invalid));
});

test("optional fields may be absent and may not be null", () => {
  const relay = validator("relay");
  const closed = read(join(root, "fixtures/valid/relay/closed.json"));
  delete closed.payload.exit_code;
  assert(relay(closed));
  for (const value of [null, -1, 2 ** 32]) {
    closed.payload.exit_code = value;
    assert(!relay(closed));
  }
  const error = read(join(root, "fixtures/valid/relay/error.json"));
  delete error.request_id;
  assert(relay(error));
  error.request_id = null;
  assert(!relay(error));
});

test("all port ranges and both legal host key policies", () => {
  const issued = validator("issued");
  const body = read(join(root, "fixtures/valid/issued/issued.json"));
  for (const port of [0, 1, 9999, 10000, 59999, 60000, 65000, 65500, 65530, 65535, 65536, 99999]) {
    body.relay_url = "wss://relay.example.invalid:" + port + "/ws/v1/terminal";
    assert.equal(issued(body), port > 0 && port <= 65535);
  }
  const grant = read(join(root, "fixtures/valid/downstream/accepted.json"));
  const control = validator("downstream");
  assert(control(grant));
  grant.payload.host_key_policy = { kind: "unknown" };
  assert(control(grant));
  grant.payload.host_key_policy.fingerprint = "EXAMPLE_ONLY";
  assert(!control(grant));
});

test("every progress state has a report and acknowledgment fixture", () => {
  const states = new Set(schema.$defs.Progress.properties.state.enum);
  for (const [direction, type] of [["upstream", "session.progress"], ["downstream", "session.progressed"]]) {
    const dir = join(root, "fixtures", "valid", direction);
    const messages = entries(dir).map(file => read(join(dir, file)));
    const reported = messages.filter(msg => msg.type === type).map(msg => msg.payload.state);
    assert.deepEqual(new Set(reported), states, type);
  }
});
