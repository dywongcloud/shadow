#!/usr/bin/env bash
# Native aarch64 fleet binary lane.
#
# scripts/build-fleet-binary.sh cross-links x86_64 with cargo-zigbuild against
# glibc 2.38/2.39; it cannot emit ARM code. CI already builds hive-cloud for
# aarch64-unknown-linux-gnu (.github/workflows/release-npm-cli.yml), so this
# lane builds the SAME workspace snapshot natively on an aarch64 Linux host.
# Run ON the aarch64 host, after ansible/roles/hive_platform has synced
# crates/, vendor/, Cargo.toml and Cargo.lock into HIVE_ARM_SRC_DIR.
#
# Witness 2026-12-01: Ubuntu 24.04 aarch64, rustc 1.100.1, release 11m58s,
# hive-cloud 151864656 bytes ELF aarch64, static cell agent with no PT_INTERP.
set -euo pipefail

SRC_DIR="${HIVE_ARM_SRC_DIR:-/root/hive}"
TARGET_DIR="${HIVE_ARM_TARGET_DIR:-/root/fc-target}"
OUT_DIR="${HIVE_ARM_OUT_DIR:-/var/lib/hive/bin}"
RUSTUP_HOME_DIR="${HIVE_ARM_RUSTUP_HOME:-/home/ubuntu/.rustup}"
CARGO_HOME_DIR="${HIVE_ARM_CARGO_HOME:-/home/ubuntu/.cargo}"
FLOOR_MIB="${HIVE_ARM_DISK_FLOOR_MIB:-8192}"
JOBS="${HIVE_ARM_BUILD_JOBS:-2}"

[ "$(uname -s)" = Linux ] || { echo "FATAL: Linux only"; exit 1; }
[ "$(uname -m)" = aarch64 ] || { echo "FATAL: aarch64 only, got $(uname -m)"; exit 1; }
for p in "$SRC_DIR/Cargo.toml" "$SRC_DIR/Cargo.lock" "$SRC_DIR/crates/hive-cloud/src/main.rs" "$SRC_DIR/vendor/iroh/Cargo.toml"; do
  [ -f "$p" ] || { echo "FATAL: missing synced input $p"; exit 1; }
done
CARGO="$CARGO_HOME_DIR/bin/cargo"
[ -x "$CARGO" ] || { echo "FATAL: no cargo at $CARGO"; exit 1; }

# df before a build: an ext4 root reserve hides ENOSPC from tenants.
AVAIL_MIB="$(df -m --output=avail "$SRC_DIR" | tail -1 | tr -d ' ')"
[ "$AVAIL_MIB" -ge "$FLOOR_MIB" ] || {
  echo "FATAL: only ${AVAIL_MIB} MiB available, floor ${FLOOR_MIB} MiB"; exit 1;
}
echo "disk_avail_mib=$AVAIL_MIB floor_mib=$FLOOR_MIB"

cd "$SRC_DIR"
export RUSTUP_HOME="$RUSTUP_HOME_DIR" CARGO_HOME="$CARGO_HOME_DIR"
export CARGO_TARGET_DIR="$TARGET_DIR" CARGO_BUILD_JOBS="$JOBS" CARGO_NET_RETRY=5

"$CARGO" +stable build --release --locked -p hive-cloud -p hive-cell-agent
"$CARGO" +stable rustc --release -p hive-cell-agent -- -C target-feature=+crt-static

CLOUD="$TARGET_DIR/release/hive-cloud"
AGENT="$TARGET_DIR/release/hive-cell-agent"
[ -s "$CLOUD" ] && [ -s "$AGENT" ] || { echo "FATAL: missing artifacts"; exit 1; }

python3 -I - "$CLOUD" "$AGENT" <<'PY'
import struct, sys
def interp(path):
    with open(path, 'rb') as f:
        h = f.read(64)
    phoff, = struct.unpack_from('<Q', h, 0x20)
    phentsize, phnum = struct.unpack_from('<HH', h, 0x36)
    with open(path, 'rb') as f:
        f.seek(phoff)
        return [struct.unpack_from('<II', f.read(phentsize))[0] for _ in range(phnum)]
def sections(path):
    with open(path, 'rb') as f:
        h = f.read(64)
    shoff, = struct.unpack_from('<Q', h, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from('<HHH', h, 0x3a)
    with open(path, 'rb') as f:
        f.seek(shoff); sh = f.read(shentsize * shnum)
    def shdr(i):
        return struct.unpack_from('<IIQQQQIIQQ', sh, i * shentsize)
    off, size = shdr(shstrndx)[4], shdr(shstrndx)[5]
    with open(path, 'rb') as f:
        f.seek(off); st = f.read(size)
    return [st[shdr(i)[0]:st.index(b'\0', shdr(i)[0])].decode() for i in range(shnum)]
for p in sys.argv[1:]:
    with open(p, 'rb') as f:
        h = f.read(64)
    assert h[:4] == b'\x7fELF' and h[4] == 2, p + ": not ELF64"
    assert struct.unpack_from('<H', h, 18)[0] == 183, p + ": not EM_AARCH64"
    assert '.symtab' in sections(p), p + ": .symtab lost"
    print(p + ": aarch64 symtab=true interp=" + str(3 in interp(p)))
assert 3 not in interp(sys.argv[2]), "cell agent is dynamic: cannot be guest PID 1"
print("cell_agent_static=true")
PY

install -d -m 0755 "$OUT_DIR"
install -m 0755 "$CLOUD" "$OUT_DIR/hive-cloud"
install -m 0755 "$AGENT" "$OUT_DIR/hive-cell-agent"
echo "artifacts:"
sha256sum "$OUT_DIR/hive-cloud" "$OUT_DIR/hive-cell-agent"

# --clean-artifacts is bounded: keep installed binaries, reclaim only Cargo
# intermediates. Refuse on an empty keep-set or a live cargo process.
if [ "${1:-}" = "--clean-artifacts" ]; then
  [ -s "$OUT_DIR/hive-cloud" ] && [ -s "$OUT_DIR/hive-cell-agent" ] || {
    echo "REFUSED: empty keep-set"; exit 1; }
  ! pgrep -x cargo >/dev/null 2>&1 || { echo "REFUSED: cargo running"; exit 1; }
  rm -rf "$TARGET_DIR/debug" "$TARGET_DIR/release/incremental" \
         "$TARGET_DIR/release/build" "$TARGET_DIR/release/deps"
  echo "reclaimed cargo intermediates; binaries retained in $OUT_DIR"
fi
echo "ARM_BUILD_DONE"
