// Independent Node 24 contract reader. It receives original UTF-8 bytes.
import assert from "node:assert/strict";
import { readFileSync, readdirSync, mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { isIPv4, isIPv6 } from "node:net";
import { join } from "node:path";
import { test } from "node:test";

// Reuse the locked UTS #46 implementation from the terminal contract suite.
// Only the dependency is shared. The canonical Transfer V1 syntax is stricter.
const tr46 = createRequire(new URL("../../v1/package.json", import.meta.url))("tr46");

function validateOrigin(url: URL) {
  assert(url.protocol === "https:" && url.port !== "0");
  const host = url.hostname;
  if (isIPv4(host)) return;
  if (host.startsWith("[")) {
    assert(host.endsWith("]") && isIPv6(host.slice(1, -1)));
    // The caller has already required a canonical URL. In that form the
    // IPv4-mapped prefix has exactly two trailing 16-bit words. Other IPv6
    // addresses can share the text prefix without belonging to ::ffff:0:0/96.
    assert(!/^\[::ffff:[a-f0-9]{1,4}:[a-f0-9]{1,4}\]$/.test(host));
    return;
  }
  // A URL parser alone accepts names that fail strict DNS and IDNA checks.
  // Reject numeric suffixes that could be interpreted as abbreviated IPv4.
  assert(/^[a-z0-9.-]+$/.test(host) && !host.endsWith("."));
  assert(!/^(?:[0-9]+|0x[0-9a-f]*)$/.test(host.split(".").at(-1)!));
  assert.equal(tr46.toASCII(host, {
    useSTD3ASCIIRules: true,
    checkHyphens: true,
    checkBidi: true,
    checkJoiners: true,
    verifyDNSLength: true,
  }), host);
}

type Row = Record<string, unknown>;
type Rule = (value: unknown) => boolean;
type Shape = Record<string,Rule>;
const object = (v: unknown): v is Row => v !== null && typeof v === "object" && !Array.isArray(v);
const text = (v: unknown): v is string => typeof v === "string";
const rules = (fields: Shape): Rule => v => object(v) && Object.keys(v).length === Object.keys(fields).length
  && Object.entries(fields).every(([k,f]) => Object.hasOwn(v,k) && f(v[k]));
const one = (...items: string[]): Rule => v => text(v) && items.includes(v);
const id: Rule = v => text(v) && /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(v);
const u64: Rule = v => text(v) && /^(0|[1-9]\d{0,19})$/.test(v) && BigInt(v) < 2n ** 64n;
const positive: Rule = v => u64(v) && v !== "0";
const token: Rule = v => text(v) && /^[a-zA-Z0-9._:-]{1,128}$/.test(v) && v !== "." && v !== "..";
const ticket: Rule = v => text(v) && /^dn7f1_[\w-]{42}[AEIMQUYcgkosw048]$/.test(v);
const bool: Rule = v => typeof v === "boolean";
const duration: Rule = v => typeof v === "number" && Number.isInteger(v) && v > 0 && v < 2**32;
const utc: Rule = v => text(v) && v.length === 24 && Number.isFinite(Date.parse(v)) && new Date(v).toISOString() === v;
const operation = one("upload","download","list");
const phase = one("pending","streaming","committing","uncertain","failed","succeeded","cancelled");
const component: Rule = v => text(v) && v.length !== 0 && Buffer.byteLength(v) <= 255 &&
  !v.startsWith(".dn7-upload-") && v !== ".." && v !== "." && !/[\\/\p{Cc}\u202a-\u202e\u2066-\u2069\ufeff]/u.test(v);
const path: Rule = v => text(v) && Buffer.byteLength(v) <= 1024 &&
  (v === "" || (v.split("/").length <= 32 && v.split("/").every(component)));
const identifiers = {device_id:id,identity_id:id};
const lease = {transfer_id:id,lease_id:id};
const progress = {phase,confirmed_bytes:u64,sequence:u64,cleanup_pending:bool};
const report: Rule = v => object(v) && rules({...lease,...progress})(v) && v.phase !== "pending" && v.sequence !== "0";
const grant: Rule = v => object(v) && rules({...lease,...identifiers,lease_ttl_ms:duration,identity_version:positive,
  device_version:positive,root_ref:token,operation,path,max_bytes:u64,budget_ref:token})(v)
  && (v.operation === "list" ? v.max_bytes === "0" : v.path !== "");
const control: Record<string,Shape> = {
  up: {
    "transfer.redeem":rules({transfer_id:id,operation,ticket}),
    "transfer.report":report,
    "transfer.renew":rules({...lease,renewal_sequence:positive})
  },
  down: {
    "transfer.granted":grant,
    "transfer.denied":rules({transfer_id:id}),
    "transfer.recorded":report,
    "transfer.renewed":rules({...lease,renewal_sequence:positive,lease_ttl_ms:duration}),
    "transfer.revoked":rules(lease)
  }
};

function decode(role: string, bytes: Uint8Array): Row {
  assert(bytes.length <= (role === "listing" ? 256 : 16)*1024);
  const raw = new TextDecoder("utf-8",{fatal:true,ignoreBOM:true}).decode(bytes);
  let members = 0;
  const v:unknown = JSON.parse(raw,(key:string,value:unknown,ctx:{source?:string})=>{
    assert(key.isWellFormed() && value !== null);
    if (text(value)) assert(value.isWellFormed());
    if (typeof value === "number") assert(/^(0|[1-9]\d*)$/.test(ctx.source ?? ""));
    if (object(value)) members += Object.keys(value).length;
    return value;
  });
  // Compare property tokens to parsed member counts to detect duplicate keys.
  assert.equal([...raw.matchAll(/"(?:[^"\\]|\\.)*"\s*(:)?/g)].filter(m=>m[1]).length,members);
  assert(object(v));
  switch(role) {
    case "create": {
      const input = {...identifiers,operation,path};
      assert(rules(v.operation==="upload"?{...input,upload_bytes:u64}:input)(v));
      assert(v.path!=="" || v.operation==="list");
      break;
    }
    case "issued": {
      assert(rules({transfer_id:id,operation,relay_url:text,ticket,expires_at:utc})(v));
      const url = new URL(String(v.relay_url));
      assert(url.origin + "/transfer/v1/" + v.operation + "/" + v.transfer_id === v.relay_url);
      validateOrigin(url);
      break;
    }
    case "listing": {
      assert(rules({transfer_id:id,entries:Array.isArray})(v));
      assert(Array.isArray(v.entries) && v.entries.length<=1024);
      const names = new Set<string>();
      for(const item of v.entries) {
        assert(object(item) && text(item.name));
        const base = {name:component,kind:one("directory","link","file","other")};
        assert(rules(item.kind==="file"?{...base,bytes:u64}:base)(item));
        assert(!names.has(item.name));
        names.add(item.name);
      }
      break;
    }
    case "status": {
      assert(rules({transfer_id:id,operation,...progress})(v));
      const seq=BigInt(v.sequence as string);
      if(v.operation!=="upload") assert(!v.cleanup_pending && !one("committing","uncertain")(v.phase));
      if(v.operation==="list") assert(v.confirmed_bytes==="0");
      if(v.phase==="pending") assert(seq===0n);
      if(seq===0n) assert(one("pending","failed","cancelled")(v.phase) && v.confirmed_bytes==="0" && !v.cleanup_pending);
      if(seq<=1n) assert(v.confirmed_bytes==="0");
      if(seq===1n && v.phase==="streaming") assert(v.confirmed_bytes==="0" && !v.cleanup_pending);
      if(one("committing","uncertain","succeeded")(v.phase)) assert(seq>=2n);
      if(v.phase==="succeeded" && v.operation==="upload") assert(seq>=3n);
      break;
    }
    default: {
      assert(Object.hasOwn(control,role) && text(v.type) && Object.hasOwn(control[role],v.type));
      const fields:Shape={v:n=>n===1,type:text,payload:control[role][v.type]};
      assert(rules(v.type==="transfer.revoked"?fields:{...fields,request_id:id})(v));
    }
  }
  return v;
}

const root=join(import.meta.dirname,"fixtures");
const input=process.env.DN7_FILE_TS_IN;
const output=process.env.DN7_FILE_TS_OUT;

test("all HTTP and control types validate in isolation and round-trip with Rust",()=>{
  if(output) mkdirSync(output,{recursive:true});
  const names=readdirSync(join(root,"valid"));
  assert(names.length>=22);
  for (const file of names) {
    const role=file.split(".")[0];
    const raw=readFileSync(join(root,"valid",file));
    const v=decode(role,raw);
    if(input) assert.deepEqual(decode(role,readFileSync(join(input,file))),v,file);
    for(const other of ["create","issued","status","listing","up","down"]) {
      if(other!==role) assert.throws(()=>decode(other,raw),file);
    }
    // Deliberately send the fields in reverse order.
    const serialized=Buffer.from(JSON.stringify(Object.fromEntries(Object.entries(v).reverse())));
    assert.deepEqual(decode(role,serialized),v);
    if(output) writeFileSync(join(output,file),serialized);
  }
});
test("malformed values, ambiguous paths and role confusion are rejected",()=>{
  const names=readdirSync(join(root,"invalid"));
  assert(names.length>=64);
  for (const file of names) {
    const raw=readFileSync(join(root,"invalid",file));
    assert.throws(()=>decode(file.split(".")[0],raw),file);
  }
});
