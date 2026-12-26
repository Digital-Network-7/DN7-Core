import assert from "node:assert/strict";
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { withinListingLimits } from "./transfer-v1.ts";

const valid = join(import.meta.dirname, "../transfer/v1/fixtures/valid");
const work = process.env.DN7_LIMITS_OUT;

test("listing preflight and the original decoder share an exact-limit body", () => {
  const name = "listing.json";
  const original = readFileSync(join(valid, name), "utf8");
  const at = original.indexOf("{", original.indexOf("["));
  const end = original.indexOf("}", at);
  const pad = 16384 - Buffer.byteLength(original.slice(at, end + 1));
  assert(pad > 0);
  const body = original.slice(0, end) + " ".repeat(pad) + original.slice(end);
  const exact = Buffer.from(body + " ".repeat(262144 - Buffer.byteLength(body)));
  assert.equal(exact.length, 262144);
  assert(withinListingLimits(exact));
  assert(!withinListingLimits(Buffer.concat([exact, Buffer.from(" ")])));
  const over = Buffer.from(original.slice(0, end) + " ".repeat(pad + 1) + original.slice(end));
  assert(!withinListingLimits(over));
  assert.deepEqual(JSON.parse(over.toString()), JSON.parse(original));
  if (work) {
    const input = join(work, "valid");
    cpSync(valid, input, {recursive: true});
    writeFileSync(join(input, name), exact);
    writeFileSync(join(work, "oversize.json"), over);
  }
});

test("only unquoted braces count and all entries are bounded", () => {
  const raw = (n: number) => Buffer.from(JSON.stringify({
    transfer_id: "3b2c96cd-5d27-41bb-b47e-f91c146a0d09",
    entries: Array.from({length:n}, (_,i) => ({name:'"}{目录' + i, kind:"directory"})),
  }));
  assert(withinListingLimits(raw(1024)));
  assert(!withinListingLimits(raw(1025)));
  assert(withinListingLimits(Buffer.from('{"entries":[' + " ".repeat(18000) + '{}]}')));
  assert(!withinListingLimits(Buffer.from('{"entries":[{},{"name":"}","kind":"link"' +
    " ".repeat(16384) + '}]}')));
});
