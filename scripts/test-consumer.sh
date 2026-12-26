#!/bin/sh
set -eu
check=$(cd "$(dirname "$0")" && pwd)/check-consumer.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
rev=$(printf '%064d' 1)
core=.deps/DN7-Core-000000000000
cat >Cargo.toml <<EOF
[workspace]
exclude = ["$core"]
[workspace.dependencies]
dn7-protocol = { path = "$core/crates/dn7-protocol" }
dn7-policy = { path = "$core/crates/dn7-policy", features = ["identity"] }
[dependencies]
dn7-protocol.workspace = true
EOF
mkdir -p tools/local
printf '[dependencies]\ndn7-types = { path = "../../%s/crates/dn7-types" }\n' "$core" >tools/local/Cargo.toml
root() { sh "$check" "$rev" "$core" Cargo.toml workspace.dependencies dn7-protocol dn7-policy; }
tool() { sh "$check" "$rev" "$core" tools/local/Cargo.toml dependencies dn7-types; }
reject() {
    if "$@" 2>error; then echo 'accepted manifest mismatch' >&2; exit 1; fi
    grep -q '^Core: ' error
}
transport() {
    sh "$check" "$rev" "$core" Cargo.toml workspace.dependencies dn7-protocol dn7-policy+identity+accept
}
root
tool
cp Cargo.toml valid
reject transport
sed '/^dn7-policy/s/"identity"/"identity", "accept"/' valid >Cargo.toml
transport
reject root
cp Cargo.toml bound
for change in 's/"identity", //' 's/, "accept"//' 's/"accept"/"other"/' '/^dn7-policy/p' '/^dn7-policy/s/0000/1111/'; do
    sed "$change" bound >Cargo.toml
    reject transport
done
cp valid Cargo.toml
for change in '/^dn7-policy/s/0000/1111/' '/^exclude/s/0000/1111/' '/^dn7-protocol =/d' 's/workspace.dependencies/dev-dependencies/' '/^dn7-policy/p'; do
    sed "$change" valid >Cargo.toml
    reject root
done
cp valid Cargo.toml
core=.deps/DN7-Core-000000000001
reject root
core=.deps/DN7-Core-000000000000
mv tools/local/Cargo.toml elsewhere
ln -s ../../elsewhere tools/local/Cargo.toml
reject tool
echo 'Core consumer paths verified'
