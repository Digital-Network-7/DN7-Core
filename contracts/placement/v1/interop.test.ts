// Independent Node 24 placement reader. Validate raw members before round-tripping.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

type RecordValue = Record<string, unknown>;
function exact(value: unknown, keys: string): asserts value is RecordValue {
  assert(value !== null && typeof value === "object" && !Array.isArray(value));
  assert.deepEqual(Object.keys(value).sort(), keys.split(" ").sort());
}
function id(value: unknown) {
  assert(typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value));
}
function integer(value: unknown, low: number, high: number): asserts value is number {
  assert(typeof value === "number" && Number.isSafeInteger(value) && value >= low && value <= high);
}
function control(value: unknown) {
  exact(value, "binding boot_id control_id");
  exact(value.binding, "device_id agent_id");
  id(value.boot_id);
  id(value.control_id);
  id(value.binding.agent_id);
  id(value.binding.device_id);
  return value.binding.device_id;
}
function node(value: unknown) {
  exact(value,"relay expires_at");
  id(value.relay);
  const expires = value.expires_at;
  if (expires !== null) integer(expires,1,253402300799);
  return { relay: value.relay, expires };
}
function decode(up: boolean, raw: Uint8Array) {
  assert(raw.length <= 2048);
  const text = new TextDecoder("utf-8",{fatal:true,ignoreBOM:true}).decode(raw);
  let count = 0;
  const data: unknown = JSON.parse(text,(key:string,value:unknown,ctx:{source?:string})=>{
    assert(!Array.isArray(value) && key.isWellFormed());
    if (typeof value === "number") assert(/^(0|[1-9]\d*)$/.test(ctx.source ?? ""));
    if (value !== null && typeof value === "object") count += Object.keys(value).length;
    return value;
  });
  const names = [...text.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g)].filter(m=>m[1]);
  assert.equal(names.length,count);
  exact(data, "v type request_id payload");
  assert.equal(data.v,1);
  assert.equal(data.type,up ? "placement.read" : "placement.state");
  id(data.request_id);
  if (up) control(data.payload);
  else {
    exact(data.payload, "control observed_ms binding");
    const device = control(data.payload.control);
    integer(data.payload.observed_ms,1000,253402300799999);
    const plan = data.payload.binding;
    if (plan !== null) {
      exact(plan, "device revision current successor");
      assert.equal(plan.device,device);
      integer(plan.revision,1,Number.MAX_SAFE_INTEGER);
      const current = node(plan.current);
      if (plan.successor !== null) {
        const next = node(plan.successor);
        assert.notEqual(current.relay,next.relay);
        assert(current.expires !== null && (next.expires === null || next.expires > current.expires));
      }
    }
  }
  return data;
}

const root = join(import.meta.dirname,"fixtures");
test("validate both directions and compare with Rust",()=>{
  const valid = readdirSync(join(root,"valid"));
  const invalid = readdirSync(join(root,"invalid"));
  assert.equal(valid.length,5);
  assert.equal(invalid.length,21);
  const input = process.env.DN7_PLACEMENT_TS_IN;
  const output = process.env.DN7_PLACEMENT_TS_OUT;
  if (output) mkdirSync(output,{recursive:true});
  for (const name of valid) {
    const up = name.startsWith("agent-up.");
    const bytes = readFileSync(join(root,"valid",name));
    const value = decode(up,bytes);
    assert.throws(()=>decode(!up,bytes),name);
    if (input) assert.deepEqual(decode(up,readFileSync(join(input,name))),value);
    const encoded = Buffer.from(JSON.stringify(value));
    assert.deepEqual(decode(up,encoded),value);
    if (output) writeFileSync(join(output,name),encoded);
  }
  for (const name of invalid) {
    const bytes = readFileSync(join(root,"invalid",name));
    assert.throws(()=>decode(name.startsWith("agent-up."),bytes),name);
  }
});
test("byte bounds and fatal UTF-8",()=>{
  const raw = readFileSync(join(root,"valid","agent-up.read.json"));
  const exact = Buffer.concat([raw,Buffer.alloc(2048-raw.length,32)]);
  decode(true,exact);
  assert.throws(()=>decode(true,Buffer.concat([exact,Buffer.from(" ")])));
  exact[2] = 0xff;
  assert.throws(()=>decode(true,exact));
});
