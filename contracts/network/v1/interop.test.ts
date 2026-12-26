// Independent Node reader for the invalidation channel. Not a forwarding API.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

function exact(v: unknown, names: string): asserts v is Record<string, unknown> {
  assert(v !== null && typeof v === "object" && !Array.isArray(v));
  assert.deepEqual(Object.keys(v).sort(), names.split(" ").sort());
}
function uuid(v: unknown) {
  assert(typeof v === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(v));
}
function read(up: boolean, bytes: Uint8Array) {
  assert(bytes.length <= 1024);
  const text = new TextDecoder("utf-8", {fatal: true, ignoreBOM:true}).decode(bytes);
  let members = 0;
  const frame: unknown = JSON.parse(text, (_: string,v: unknown,c: {source?:string}) => {
    assert(!Array.isArray(v));
    if (typeof v === "number") assert(Number.isSafeInteger(v) && /^[1-9]\d*$/.test(c.source ?? ""));
    if (v && typeof v === "object") members += Object.keys(v).length;
    return v;
  });
  // Count raw member names, before JSON.parse can substitute the last value.
  assert.equal([...text.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g)].filter(m => m[1]).length, members);
  exact(frame,"v type request_id payload");
  assert.equal(frame.v,1);
  uuid(frame.request_id);
  const p = frame.payload;
  exact(p, (frame.type === "network.state" || frame.type === "network.applied") ? "carrier change" : "carrier");
  exact(p.carrier,"relay_id instance_id region");
  uuid(p.carrier.relay_id);
  uuid(p.carrier.instance_id);
  assert(p.carrier.region === "mainland" || p.carrier.region === "overseas");
  if (Object.hasOwn(p, "change")) {
    assert.equal(frame.type, up ? "network.applied" : "network.state");
    exact(p.change,"network_id revision action");
    uuid(p.change.network_id);
    assert(typeof p.change.revision === "number");
    const action = p.change.action;
    assert(["freeze","withdraw","recheck"].some(a => a === action));
  } else {
    assert.equal(frame.type, up ? "network.synced" : "network.sync");
  }
  return frame;
}
const lines = (name: string) => readFileSync(join(import.meta.dirname,name+".jsonl"), "utf8").trimEnd().split("\n");
test("strict commands, receipts and independent round trips", () => {
  const source = process.env.DN7_NETWORK_TS_IN;
  const target = process.env.DN7_NETWORK_TS_OUT;
  if (target) mkdirSync(target,{recursive:true});
  for (const [i,raw] of lines("valid").entries()) {
    const cmd = read(false,Buffer.from(raw));
    assert.deepEqual(read(false,Buffer.from(raw.padEnd(1024))),cmd);
    assert.throws(() => read(false,Buffer.from(raw.padEnd(1025))));
    for (const up of [true,false]) {
      const name = i+"."+(up?"up":"down")+".json";
      const reply = up ? {...cmd,type:cmd.type === "network.state" ? "network.applied" : "network.synced"} : cmd;
      const bytes = Buffer.from(JSON.stringify(reply));
      assert.deepEqual(read(up,bytes),reply);
      assert.throws(() => read(!up,bytes));
      if (source) assert.deepEqual(read(up,readFileSync(join(source,name))),reply);
      if (target) writeFileSync(join(target,name), bytes);
    }
  }
  for (const raw of lines("invalid")) {
    for (const up of [true,false]) assert.throws(() => read(up,Buffer.from(raw)));
  }
  assert.throws(() => read(false, Buffer.from([255])));
});
