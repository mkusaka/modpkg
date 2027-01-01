#!/usr/bin/env python3
"""Held dispatcher for one exact original fixture, never a new comparator."""
import hashlib,json,os,pathlib,runpy,stat,sys
P=pathlib.Path;HERE=P(__file__).resolve().parent
ACTIVE=True
FILES={
 'broad':('portable-original-prune-workspace.py','1496a4d7709e2a540800b9938ea74f4fabbf956b53c7bae799f55de4d7606839'),
 'named':('portable-original-named-prune.py','97532507500d36ba06d95d14e25bd57e76be0d9e807f718d091bd3ff69367017'),
 'hidden12':('portable-hidden12-collection-pending.py','a5b1ff2623ad28b0102cff16b1d6031af4ba941113e68aa9acc4a45fddb6710c')}
def need(x,m):
 if not x:raise RuntimeError(m)
def sha(p):
 with P(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def main():
 need(ACTIVE,'held exact verified workflow/source activation required')
 need(len(sys.argv)==3 and sys.argv[1] in ('hidden12','metadata','actions','funding','named-baseline','named'),'exact single guarded stage')
 stage,expected_input=sys.argv[1:];need(len(expected_input)==64,'exact generated input binding hash')
 rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);ws=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)
 work=rt/'headerless4-exact-hosted-output';out=work/'runtime';fixture=rt/'saved2-synthetic-fixtures';binding=out/'input-binding.json'
 need(sha(binding)==expected_input and not binding.is_symlink() and stat.S_IMODE(out.stat().st_mode)==0o700 and stat.S_IMODE(fixture.stat().st_mode)==0o700,'same exact generated input binding and private roots')
 d=json.loads(binding.read_bytes());need(d['kind']=='ACTUAL_EXACT_HOSTED_HEADERLESS4_RUNTIME_INPUT_BINDING' and d['behavioral_toolchain_release']=='1.101.0' and d['actual_toolchain_basis']=='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0' and d['actual_behavioral_toolchain_identity']['actual_independent_live_private_toolchain_identity_reverified'] is True and d['source_identity_verified'] and d['official_exact_binary_custody_verified'] and d['producer_restore_verified_sha256']==sha(work/'producer-restore-verified.json') and d['producer_pair_sha256']==sha(work/'producer-pair.json'),'original actual verified pre-runtime producer custody')
 parent=work/'immutable/parent-mod';candidate=work/'immutable/candidate-mod';npm=work/'stock/package/bin/npm-cli.js';need(str(parent)==d['parent_elf'] and str(candidate)==d['candidate_elf'] and str(npm)==d['npm'] and sha(parent)==d['parent_sha256'] and sha(candidate)==d['candidate_sha256'],'exact distinct original immutable pair')
 # All source/receipt inputs come from the reviewed parent controller. This
 # process is launched only by its original resource guard, with child022.
 kind='hidden12' if stage=='hidden12' else 'broad' if stage in ('metadata','actions','funding') else 'named'
 name,digest=FILES[kind];path=HERE/name;need(sha(path)==digest,'exact original portable fixture source')
 m=runpy.run_path(str(path))
 if stage=='hidden12':
  directory=out/'hidden12';need(directory.is_dir() and not directory.is_symlink(),'exact private raw directory')
  return m['collect'](d,ws/'stock-source',fixture,directory)
 output=out/(stage+'.json');need(not output.exists() and not output.is_symlink(),'no runtime output overwrite')
 if kind=='broad':
  # Original main() exact options and receipt semantics; no standalone
  # direct entrypoint in the portable copy. Disabled original mode unchanged.
  sys.argv=[str(path),'--mode',stage,'--fixtures',str(ws/'stock-source'),'--npm-js',str(npm),'--native',str(candidate),'--baseline',str(parent),'--receipt',str(output)]
 else:
  binary=parent if stage=='named-baseline' else candidate;key='parent_sha256' if stage=='named-baseline' else 'candidate_sha256'
  sys.argv=[str(path),'--source-repo',str(ws/'named-source'),'--npm-js',str(npm),'--native',str(binary),'--native-sha256',d[key],'--receipt',str(output)]
 return m['main']()
if __name__=='__main__':raise SystemExit(main())
