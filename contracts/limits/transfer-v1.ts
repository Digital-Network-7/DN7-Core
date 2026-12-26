// Preflight for the frozen Transfer V1 listing schema. This only enforces
// resource limits. The normal decoder must still validate all JSON and fields.
export function withinListingLimits(raw: Uint8Array): boolean {
  if (raw.length > 256 * 1024) return false;
  let quoted = false, depth = 0, entry = 0, count = 0;
  for (let i = 0; i < raw.length; i++) {
    const byte = raw[i];
    if (quoted && byte === 0x5c) {
      i++; // The next byte is escaped. JSON syntax is checked separately.
    } else if (byte === 0x22) {
      quoted = !quoted;
    } else if (!quoted && byte === 0x7b) {
      if (++depth > 2) return false;
      if (depth === 2) {
        if (++count > 1024) return false;
        entry = i;
      }
    } else if (!quoted && byte === 0x7d) {
      if (depth === 2 && i - entry + 1 > 16 * 1024) return false;
      if (--depth < 0) return false;
    }
  }
  return !quoted && depth === 0;
}
