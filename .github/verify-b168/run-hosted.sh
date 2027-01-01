#!/usr/bin/env bash
set -euo pipefail
ROOT="$RUNNER_TEMP/modpkg-b168-runtime"; T="$ROOT/tools"; dir="$ROOT/receipts"; R="$GITHUB_WORKSPACE"
head=b16870d627344b67e92b3078c60d33c9a266870e3a0a260bf2eddc6865aeb911
tree=7e8f6b22ddf262156283bb5036b9c485b693e5fcd2a2b34b003576c4dd3af7c2
cd "$R"
test "$(git rev-parse HEAD)" = "$head"
test "$(git rev-parse HEAD^{tree})" = "$tree"
test -z "$(git status --porcelain)"
test "$GITHUB_REPOSITORY" = mkusaka/modpkg
test "$GITHUB_REF" = refs/heads/verify/pkg-order-hosted-official-node-b16870d6
test "$GITHUB_EVENT_NAME" = push
test "$(sha256sum "$T/recovered-w14l-admission.py"|cut -d' ' -f1)" = 561e56a9c3cd11f338934ebe8a43fac1c19aaa1bd65ea70b1b3130b243937b29
bin="$ROOT/executable/mod"
hash="$(sha256sum "$bin"|cut -d' ' -f1)"
python3 -B - "$dir/artifact-verification.json" "$bin" "$hash" <<'INNER'
import json,pathlib,stat,sys
p=pathlib.Path(sys.argv[2]);m=json.loads(pathlib.Path(sys.argv[1]).read_text());s=p.lstat()
assert m['status']=='HOSTED_ORIGINAL_ARTIFACT_VERIFIED_NOT_EXECUTED' and m['candidate_execution'] is False
assert m['source_commit']=='b16870d627344b67e92b3078c60d33c9a266870e3a0a260bf2eddc6865aeb911' and m['producer_run']==53080776553 and m['producer_job']==164369766454 and m['artifact_id']==18377477404
assert m['archive_sha256']=='9f2a7935da004bba080afa89744277b0cf4def2439bf51ab75a536fac49d290d' and m['archive_bytes']==17596963
assert str(p)==m['elf_path'] and sys.argv[3]==m['elf_sha256'] and s.st_size==m['elf_bytes'] and s.st_mtime_ns==m['elf_mtime_ns'] and stat.S_IMODE(s.st_mode)==0o500 and s.st_nlink==1
INNER
export MODPKG_NPM_ORACLE="$RUNNER_TEMP/oracle/node_modules/npm/bin/npm-cli.js"
export PATH="$(dirname "$(command -v node)"):/usr/bin:/bin"
export TMPDIR=/tmp/modpkg-cont-20261231/fixtures
# No token or inherited npm configuration is supplied to the fixture processes.
test "$(sha256sum "$(command -v node)"|cut -d' ' -f1)" = 33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f
test "$(sha256sum "$MODPKG_NPM_ORACLE"|cut -d' ' -f1)" = 8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7
printf '%s  %s\n' "$hash" "$bin" > "$dir/hosted-binary.sha256"
guard(){ local label=$1;shift;python3 -B "$T/recovered-w14l-admission.py" "$dir/$label.resource.json" "$label" "$@"; }
U=$T
test "$(sha256sum "$U/guarded-pkg-order.py"|cut -d' ' -f1)" = 9f6fba67a71799b266e133c50e8e06a1b2e69eb0e25e6435cac10adc62fa2341
test "$(sha256sum "$U/pkg-dependency-order.py"|cut -d' ' -f1)" = 483fbfb9a8988079fc1f81539bd41ccd7e8a2f8a2efe66b605977e585ae06cf4
# Original small fixture owns a separate process group and ongoing guard.
# Three consecutive admission samples here; no nested process supervisor.
guard seven-admission
w="/dev/shm/modpkg-pkg-order-b16870d6-$(date +%s%N)";test ! -e "$w"
printf '%s\n' "$w" > "$dir/standalone-seven-path.txt"
set +e
taskset -c 0 python3 -B "$U/guarded-pkg-order.py" --out "$w" --source-commit "$head" --native "$bin" --native-sha256 "$hash" --node "$(command -v node)" --npm-cli "$MODPKG_NPM_ORACLE" > "$dir/standalone-seven.log" 2>&1; seven=$?
set -e
# Preserve exact synthetic raw fixture receipts, even on an actual failed/deferred row.
for rel in supervision.json stdout.log stderr.log fixture/summary.json; do
  if [[ -f "$w/$rel" && ! -L "$w/$rel" ]]; then
    test "$(stat -c %s "$w/$rel")" -le 10485760
    cp -- "$w/$rel" "$dir/seven-${rel##*/}"
  fi
done
printf 'PKG_ORDER_ACTUAL_SEVEN=%s\n' "$seven"|tee "$dir/seven-status.txt"
python3 - "$w" "$hash" "$head" <<'INNER'
import json,pathlib,sys
p=pathlib.Path(sys.argv[1]); s=json.loads((p/'supervision.json').read_text())
assert s['native_sha256']==sys.argv[2] and s['source_commit']==sys.argv[3]
if s['status']=='DEFERRED':sys.exit(75)
assert s['status']=='PASS' and s['children_drained'] and s['rows']==s['matched']==7 and s['returncode']==0
raw=json.loads((p/'fixture/summary.json').read_text());assert raw['rows']==raw['matched']==7 and len(raw['results'])==7 and all(x['matched'] and x['npm_all_success'] and x['unrelated_state_unchanged'] for x in raw['results'])
print('Seven actual exact raw package-map comparisons passed (all writes and read-only controls)')
INNER
test "$seven" = 0
# Recheck the tracked prior actual workspace and cache callers, distinct
# from the standalone pkg operation and direct Rust regression tests.
test "$(sha256sum tools/workspace-flags.py|cut -d' ' -f1)" = 60b39c92b0d40724005b31fa8ab4d75b215e6375a786d3b9861e5d94ca86b047
test "$(sha256sum tools/cache-url-parity.py|cut -d' ' -f1)" = 0af140ccf0d9dc049aa2d275216a685ff2250badbe96468004bd896a3dd701c4
guard workspace-default taskset -c 0,1 python3 -B tools/workspace-flags.py "$bin" "$MODPKG_NPM_ORACLE" > "$dir/workspace-default.log" 2>&1
grep -F 'Matched 206 complete offline trees and public and hidden locks' "$dir/workspace-default.log"
guard workspace-joint taskset -c 0,1 python3 -B tools/workspace-flags.py "$bin" "$MODPKG_NPM_ORACLE" --joint-optional > "$dir/workspace-joint.log" 2>&1
grep -F 'Matched 64 joint optional-failure trees and both locks' "$dir/workspace-joint.log"
guard workspace-peer taskset -c 0,1 python3 -B tools/workspace-flags.py "$bin" "$MODPKG_NPM_ORACLE" --peer-aliases > "$dir/workspace-peer.log" 2>&1
grep -F 'Matched 24 fresh alias/peer workspace graph trees and both locks' "$dir/workspace-peer.log"
grep -F 'Matched 6 additional two-branch alias range/tag trees and both locks' "$dir/workspace-peer.log"
guard cache-url taskset -c 0,1 python3 -B tools/cache-url-parity.py "$bin" "$MODPKG_NPM_ORACLE" > "$dir/cache-url.log" 2>&1
test "$(grep -c 'offline ci matched the complete tree and locks' "$dir/cache-url.log")" = 4
test "$(git rev-parse HEAD^{tree})" = "$tree";test -z "$(git status --porcelain)";test "$(sha256sum "$bin"|cut -d' ' -f1)" = "$hash"
python3 -B "$T/hosted-adapter.py" final
echo PKG_ORDER_HOSTED_ORIGINAL_ARTIFACT_LIVE_SCOPE_PASSED_LOCAL_BUILDS_NOT_EXECUTED
