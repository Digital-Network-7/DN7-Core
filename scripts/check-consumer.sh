#!/bin/sh
# Run from the consumer root *after* the caller verifies the complete checkout.
# Check the canonical Cargo declarations. This is not a general TOML parser.
set -eu
fail() { printf 'Core: %s\n' "$*" >&2; exit 1; }
[ "$#" -ge 5 ] || fail "expected revision, checkout, manifest, dependency table and crates"
revision=$1
core=$2
manifest=$3
table=$4
shift 4
case "$revision" in *[!0-9a-f]*) fail "invalid revision" ;; esac
[ "${#revision}" -eq 64 ] && [ "$core" = ".deps/DN7-Core-$(printf '%.12s' "$revision")" ] ||
    fail "dependency directory does not match the policy revision"
[ -f "$manifest" ] && [ ! -L "$manifest" ] || fail "invalid manifest"
case "$manifest" in
    Cargo.toml)
        grep -Fxq "exclude = [\"$core\"]" "$manifest" || fail "workspace exclusion differs from Core revision"
        prefix= ;;
    tools/*/Cargo.toml) prefix=../../ ;;
    *) fail "unsupported manifest depth" ;;
esac
for crate in "$@"; do
    transport=0
    case "$crate" in
        dn7-policy+identity+accept) crate=dn7-policy; transport=1 ;;
        dn7-protocol|dn7-types|dn7-policy) ;;
        *) fail "unknown shared crate" ;;
    esac
    declaration="$crate = { path = \"$prefix$core/crates/$crate\""
    # Require one declaration in the intended dependency table. Inherited
    # workspace dependencies belong to the consumer, not to the path table.
    awk -v section="[$table]" -v name="$crate" -v path="$declaration" -v transport="$transport" '
        /^\[/ { active = ($0 == section) }
        active && $1 == name {
            count++
            if (transport) {
                if ($0 == path ", features = [\"identity\", \"accept\"] }") matches++
            } else if ($0 == path " }" ||
                (name == "dn7-policy" && $0 == path ", features = [\"identity\"] }")) matches++
        }
        END { exit !(count == 1 && matches == 1) }
    ' "$manifest" || fail "$crate path does not match the verified Core checkout in $manifest"
done
