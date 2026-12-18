#!/bin/sh
# Runs every check: unit tests, then the real interface driven off screen.
#   ./check.sh [RECORDING.pcap]     pictures land in target/check
# Linux only for the second part; it needs a GPU driver with EGL.
set -u
cd "$(dirname "$0")"
cargo test --quiet || exit 1
[ "$(uname)" = Linux ] || exit 0
cargo build --release --features offscreen --target-dir target/offscreen || exit 1
out=target/check
mkdir -p $out
bin=target/offscreen/release/wireSHREK
for s in tour views filters live small ${1:+file}; do
    { timeout 90 $bin --offscreen $out $s ${1:+"$1"} > $out/$s.log 2>&1 || echo "FAILED: $s, see $out/$s.log"; } &
done
wait
grep -hE 'all good|FAIL' $out/*.log
! grep -q FAIL $out/*.log
