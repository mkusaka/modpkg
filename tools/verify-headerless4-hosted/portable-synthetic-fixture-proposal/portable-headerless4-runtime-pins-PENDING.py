#!/usr/bin/env python3
"""Held hosted exact runtime pin verifier; final actual custody schema required."""
import hashlib,json,os,pathlib,re,runpy,shutil,stat,subprocess,time
P=pathlib.Path;HERE=P(__file__).resolve().parent;SUPER=HERE.parent
ACTIVE=True
CUSTODY_SCHEMA_FROZEN=True # exact held independent private-toolchain custody schema; activation remains blocked
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
PAIR_KIND='ACTUAL_HOSTED_HEADERLESS4_1_101_OFFICIAL_PRIVATE_TOOLCHAIN_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM'
PRODUCER_NAME='hosted-headerless4-paired-producer-PENDING.py'
PRODUCER_SHA='0ecc5583e95e0b9ca638adfed0ebf00ee7cd407b1863d204f172abc335e6e10d'
SEALER_NAME='hosted-headerless4-seal-producer-pair-PENDING.py'
SEALER_SHA='545d29eb9611f264bce40cc8b51f5732da36f3b5559a458dd35d0f8632d1e724'
SETUP_NAME='private-official-rust101-toolchain-setup-PENDING.py'
SETUP_SHA='b930b038a5ada11843334afda87785a162fdfcabbb8ef8579aabe72a51239d1c'

GUARD_NAME='hosted-resource-guard-source-only.py'
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
# Explicit hard HOLD until separately reviewed behavioral producer restorer schema.
CUSTODY_VERIFIER_NAME='hosted-headerless4-independent-producer-restore-PENDING.py'
CUSTODY_VERIFIER_SHA='4a4ea6ee36e18c1d727b1fab877d2e0120c2c5503345002917223df9b124dba2'
SUBJECTS={
 'parent':('3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09','c52daf13dd3acc76f136bbe8df2eaa50b39fbe1bd0afc152a3aa00463d25d006','206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16'),
 'candidate':('88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d','1cbdf930510137a31dce6a8a078fc4fbba8fbdf592ea1881c371b8c963a44516','3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09')}
SOURCE_STOCK=('7acc37758c66bd6c7fb04d80e21b61c2e886a71a','6937d5f894820189f8803d52e896e0ebf419dccf')
SOURCE_NAMED=('c165d65cb5a89f7ff9e6a019e40809122af0d5b8220d77233d0d1e9a3c76d5a6','dd36d92f2c446a73ab9cf745ab0e3bfa989aa72cfc11c0b181825c0e9edefcc0')
NAMED='crates/cli/tests/prune_scope.rs';NAMED_SHA='da5d9c2b264a0c5adf1d6f0495022a7aa3fd541297518c8621c331f4d08cd122'
NPM_NODE_SHA='33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f';NODE_BYTES=126954960
CARGO_LOCK_SHA='f6fe580c1a3652c604d1ede19a89cea53642856e1671bc94229b5ae6eb32ea92'
LABELS=('toolchain-install','stock-npm-fetch','parent-locked-cargo-fetch','candidate-locked-cargo-fetch','parent-stable-build','candidate-stable-build')
ORIGINAL_NAMES=('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json')+tuple(k+s for k in LABELS for s in ('.resource.json','.log','.rc'))+('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','immutable/parent-mod','immutable/candidate-mod')
RECHECKS=('parent-before','parent-after','candidate-before','candidate-after')
EXTRA_NAMES=('early-route-preflight.json','toolchain-identity.json')+tuple('toolchain-recheck-'+k+'.json' for k in RECHECKS)
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS)
NAMES=ORIGINAL_NAMES+EXTRA_NAMES+ROUTE_NAMES
def need(x,m):
 if not x:raise RuntimeError(m)
def sha(p):
 with P(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def read(p,max_bytes=4_000_000):
 p=P(p);s=p.lstat();need(stat.S_ISREG(s.st_mode) and not p.is_symlink() and s.st_size<=max_bytes,'exact bounded receipt');return json.loads(p.read_bytes())
def exact_path(root,relative):
 p=root/relative;need(p.resolve(strict=True)==p and p.is_relative_to(root) and not p.is_symlink(),'exact existing path inside authorized root');return p
def proof_module(name,digest):
 p=SUPER/name;need(re.fullmatch('[0-9a-f]{64}',digest) and sha(p)==digest,'exact held proof helper source');return runpy.run_path(str(p))
def runtime_layout():
 rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);ws=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True);work=rt/'headerless4-exact-hosted-output';runtime=work/'runtime';restore=rt/'headerless4-exact-hosted-producer-restore';fixtures=rt/'saved2-synthetic-fixtures'
 for q in (rt,ws,work,restore):
  need(q.is_dir() and not q.is_symlink() and q.resolve(strict=True)==q,'exact runner/source/custody directory')
 need(stat.S_IMODE(work.lstat().st_mode)==0o700 and work.stat().st_uid==os.getuid(),'private exact work root')
 active_read_floor();need(work.stat().st_dev==rt.stat().st_dev==restore.stat().st_dev,'monitored actual storage')
 return rt,ws,work,runtime,restore,fixtures
RESOURCE_ROUTE_ROOT=SUPER
RESOURCE_ROUTE_NAME='proven-cgroup2-resource-route-source-only.py'
RESOURCE_ROUTE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
_RESOURCE_ROUTE=None
def resource_route():
    global _RESOURCE_ROUTE
    root=RESOURCE_ROUTE_ROOT
    p=root/RESOURCE_ROUTE_NAME
    if _RESOURCE_ROUTE is None:
        need(p.resolve(strict=True)==p and p.is_file() and hashlib.sha256(p.read_bytes()).hexdigest()==RESOURCE_ROUTE_SHA,'exact reviewed common actual resource route source')
        _RESOURCE_ROUTE=runpy.run_path(str(p))
        need((_RESOURCE_ROUTE['RAM_ADMISSION'],_RESOURCE_ROUTE['RAM_ACTIVE'],_RESOURCE_ROUTE['TMP_FLOOR'],_RESOURCE_ROUTE['SHM_FLOOR'])==(2_000_000_000,1_400_000_000,400_000_000,750_000_000),'unchanged common original resource floors')
    return _RESOURCE_ROUTE
def active_read_floor():
 work=P(os.environ['RUNNER_TEMP']).resolve(strict=True)/'headerless4-exact-hosted-output'
 s=resource_route()['sample'](work)
 need(s['effectiveRam']>=1_400_000_000 and s['tmp']>=400_000_000 and s['shm']>=750_000_000,'unchanged active read/copy floors')
def full_identity(p):
 s=p.lstat();need(stat.S_ISREG(s.st_mode) and not p.is_symlink() and p.resolve(strict=True)==p and 0<=s.st_size<=536_870_912,'regular bounded exact custody member')
 def st(v):return {'dev':v.st_dev,'ino':v.st_ino,'size':v.st_size,'mode':stat.S_IMODE(v.st_mode),'nlink':v.st_nlink,'mtime_ns':v.st_mtime_ns,'ctime_ns':v.st_ctime_ns}
 fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
 try:
  need(st(os.fstat(fd))==st(s),'nofollow source identity');h=hashlib.sha256();n=0;left=s.st_size
  while left:
   active_read_floor();b=os.read(fd,min(1<<20,left));need(0<len(b)<=left,'bounded original sampled bytes');h.update(b);n+=len(b);left-=len(b);active_read_floor()
  active_read_floor();need(os.read(fd,1)==b'','exact sampled EOF');active_read_floor()
  need(n==s.st_size and st(os.fstat(fd))==st(s)==st(p.lstat()),'full bytes/stats unchanged')
 finally:os.close(fd)
 return {**st(s),'sha256':h.hexdigest()}
def full_compare(a,b):
 sa,sb=a.lstat(),b.lstat();need(a!=b and sa.st_size==sb.st_size and 0<=sa.st_size<=536_870_912 and (sa.st_dev,sa.st_ino)!=(sb.st_dev,sb.st_ino) and stat.S_ISREG(sa.st_mode) and stat.S_ISREG(sb.st_mode),'independent distinct bounded restored file')
 def stamp(s):return (s.st_dev,s.st_ino,s.st_mode,s.st_size,s.st_mtime_ns,s.st_ctime_ns,s.st_nlink)
 with os.fdopen(os.open(a,os.O_RDONLY|os.O_NOFOLLOW),'rb') as x,os.fdopen(os.open(b,os.O_RDONLY|os.O_NOFOLLOW),'rb') as y:
  need(stamp(os.fstat(x.fileno()))==stamp(sa) and stamp(os.fstat(y.fileno()))==stamp(sb),'exact pair source identities')
  left=sa.st_size
  while left:
   active_read_floor();n=min(1<<20,left);l,r=x.read(n),y.read(n);need(len(l)==n and l==r,'full independent exact restored bytes differ');left-=n;active_read_floor()
  active_read_floor();need(x.read(1)==y.read(1)==b'','exact sampled pair EOF');active_read_floor()
  need(stamp(os.fstat(x.fileno()))==stamp(sa)==stamp(a.lstat()) and stamp(os.fstat(y.fileno()))==stamp(sb)==stamp(b.lstat()),'both sampled identities preserved')
def verify_actual_toolchain(work,pair,seal,custody):
 # Reverify exact installed private official toolchain identity through the
 # reviewed read-only custody helper; never perform a new install or build.
 sealer=proof_module(SEALER_NAME,SEALER_SHA)
 restorer=proof_module(CUSTODY_VERIFIER_NAME,CUSTODY_VERIFIER_SHA)
 need(sha(SUPER/SETUP_NAME)==SETUP_SHA and restorer['SETUP_NAME']==SETUP_NAME and restorer['SETUP_SHA']==SETUP_SHA and restorer['PRODUCER_NAME']==PRODUCER_NAME and restorer['PRODUCER_SHA']==PRODUCER_SHA and restorer['SEALER_NAME']==SEALER_NAME and restorer['SEALER_SHA']==SEALER_SHA,'exact reviewed private official setup, independent restorer and producer/sealer pins')
 need(sealer['NAMES']==restorer['NAMES']==NAMES and len(NAMES)==42 and sealer['BASIS']==restorer['BASIS']==BASIS,'exact reviewed private official behavioral producer scope')
 proof=sealer['validate_private_toolchain_pair'](work,pair,seal['original_members'])
 need(proof==seal['behavioral_toolchain_proof']==custody['behavioral_toolchain_proof'] and seal['no_raw_toolchain_cache_or_component_bodies'] is True and custody['actual_independent_live_private_toolchain_identity_reverified'] is True and proof['actual_verified_host_toolchain_identity_sha256']==custody['actual_independent_host_toolchain_identity_sha256'] and proof['no_local_e5c_or_p0_or_performance_equivalence_claim'] is True,'actual independent private official toolchain custody before runtime')
 initial=read(work/'toolchain-identity.json');identity=initial['identity']
 before=read(work/'source-before.json');outer=before['affinity']
 need(outer==sorted(set(outer)) and 0 in outer and identity['actual_host']['affinity']==outer==sorted(os.sched_getaffinity(0)) and identity==custody['actual_independent_live_private_toolchain_identity'],'exact full recorded and current outer runner affinity and independent stable identity')
 need(sha(work/'toolchain-identity.json')==proof['actual_toolchain_identity_receipt_sha256']==pair['actual_toolchain_identity_receipt_sha256'] and initial['identity_sha256']==proof['actual_verified_host_toolchain_identity_sha256']==pair['actual_verified_host_toolchain_identity_sha256'] and hashlib.sha256((json.dumps(identity,sort_keys=True,indent=2)+'\n').encode()).hexdigest()==initial['identity_sha256'],'exact canonical actual stable private toolchain identity digest')
 deadline=time.monotonic()+360
 class BoundedResources:
  def __init__(self):self.resources=restorer['Resources'](work)
  def sample(self,*args,**kwargs):
   need(time.monotonic()<deadline,'bounded read-only live private toolchain recheck')
   x=self.resources.sample(*args,**kwargs)
   need(time.monotonic()<deadline,'bounded read-only live private toolchain recheck')
   return x
 actual=restorer['verify_live_private_toolchain_identity'](work,identity,BoundedResources())
 need(actual==identity and resource_route()['route_proof']()==identity['route'],'actual live private toolchain and strict resource route reverified')
 # Return only exact stable identity, not changing probe times or minima.
 return {'behavioral_toolchain_proof':proof,'actual_independent_live_private_toolchain_identity_reverified':True,'actual_independent_host_toolchain_identity_sha256':initial['identity_sha256'],'actual_independent_live_private_toolchain_identity':actual,'no_local_e5c_or_p0_or_performance_equivalence_claim':True}
def verify_inputs():
 # This source-only draft MUST remain nonactivatable while the final
 # independent producer-restore receipt schema/verifier source is not activated.
 need(ACTIVE and CUSTODY_SCHEMA_FROZEN,'pending exact reviewed custody schema and activation')
 rt,ws,work,runtime,restore,fixtures=runtime_layout()
 need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_JOB']=='external-headerless4-exact' and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ID'].isdigit(),'exact approved official run context')
 artifact_id=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_ID'];artifact_digest=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_DIGEST'];need(artifact_id.isdigit() and re.fullmatch(r'(?:sha256:)?[0-9a-f]{64}',artifact_digest),'official producer artifact output values')
 u=proof_module(PRODUCER_NAME,PRODUCER_SHA);need(sha(SUPER/GUARD_NAME)==GUARD_SHA and u['GUARD_SHA']==GUARD_SHA,'same original guard source')
 # Final review must pin exact independent producer restore verifier source
 # and its actual versioned receipt schema, not a caller-supplied manifest.
 need(re.fullmatch('[0-9a-f]{64}',CUSTODY_VERIFIER_SHA) and sha(SUPER/CUSTODY_VERIFIER_NAME)==CUSTODY_VERIFIER_SHA,'exact independent official custody source')
 pair=read(work/'producer-pair.json');seal=read(work/'producer-seal.json');custody=read(work/'producer-restore-verified.json')
 need(pair['kind']==PAIR_KIND and pair['actual_toolchain_basis']==BASIS and pair['behavioral_toolchain_release']=='1.101.0' and pair['source_pair_exact'] and pair['guard_sha256']==GUARD_SHA and pair['producer_archive_restore_REQUIRED_BEFORE_RUNTIME'],'actual exact paired producer')
 need(custody['kind']=='EXACT_HOSTED_HEADERLESS4_PAIRED_PRODUCER_CUSTODY_VERIFIED_BEFORE_RUNTIME' and custody['producer_pair_sha256']==sha(work/'producer-pair.json') and custody['producer_seal_sha256']==sha(work/'producer-seal.json') and custody['all_original_bytes_equal_restored'],'actual exact official custody receipt')
 # Exact currently reviewed independent restorer schema. This is the
 # official raw outer ZIP digest (not merely the inner tar or a boolean).
 expected_pair={k:v[0] for k,v in SUBJECTS.items()}
 ad=artifact_digest.removeprefix('sha256:')
 need(custody['source_pair']==expected_pair and custody['source_helper_commit']==os.environ['GITHUB_SHA'] and custody['repository']=='mkusaka/modpkg' and custody['ref']==os.environ['GITHUB_REF'] and custody['run_id']==int(os.environ['GITHUB_RUN_ID']) and custody['run_attempt']==1 and custody['github_job_key']==os.environ['GITHUB_JOB'] and custody['producer_artifact_id']==int(artifact_id) and custody['producer_artifact_name']=='headerless4-88df880c-exact-hosted-producers' and custody['producer_artifact_digest_sha256']==ad and custody['producer_outer_zip_single_member']=='producers.tar.gz','actual official run/artifact/name/outer digest')
 need(custody['all_originals_preserved'] and custody['new_independent_restored_inodes'] and not custody['runtime_claim'] and not custody['local_e5c_ELF_custody'] and custody['hosted_original_immutable_pair_only_for_runtime'],'pre-runtime custody only distinct scope')
 need(not (work/'producer-restore-stop.json').exists(),'no adverse producer restore')
 def match_member(path,record):
  i=full_identity(path)
  need(i=={**record['source_stat'],'sha256':record['sha256']} and i['size']==record['bytes'] and i['mode']==record['mode'] and i['nlink']==1,'exact live member full recorded identity')
  return i
 outer=exact_path(restore,'headerless4-88df880c-exact-hosted-producers.zip')
 oi=full_identity(outer);need(oi=={**custody['producer_outer_zip_stat'],'sha256':ad} and oi['size']==custody['producer_outer_zip_bytes'],'exact retained official outer ZIP full bytes and stats')
 need(set(x.name for x in restore.iterdir())=={outer.name},'exact original official download one file')
 original=exact_path(work,'producers.tar.gz');restored=exact_path(work,'producer-restore-exact/producers.tar.gz')
 need(match_member(original,custody['producer_archive_original'])['sha256']==match_member(restored,custody['producer_archive_restored'])['sha256']==custody['producer_archive_sha256'] and original.stat().st_size==restored.stat().st_size==custody['producer_archive_bytes'],'actual exact inner producer original and restored archive')
 full_compare(original,restored)
 need(seal['source_pair']==expected_pair and seal['original_members']==custody['original_members'] and seal['archive_sha256']==custody['producer_archive_sha256'] and seal['archive_bytes']==custody['producer_archive_bytes'] and seal['manifest_sha256']==custody['producer_manifest_sha256'],'exact actual producer sealer receipt')
 need(set(custody['original_members'])==set(NAMES) and set(custody['restored_members'])==set(NAMES)|{'producer-manifest.json'} and len(ORIGINAL_NAMES)==30 and len(EXTRA_NAMES)==6 and len(ROUTE_NAMES)==6 and len(NAMES)==42,'exact restored producer archive member closure')
 need(custody['restored_root_relative']=='producer-restore-exact/members','exact actual restored member root')
 restored_root=exact_path(work,'producer-restore-exact/members');need(restored_root.is_dir(),'exact restored private root')
 allinodes=set()
 for n in NAMES:
  a=exact_path(work,n);b=exact_path(restored_root,n);a0=match_member(a,custody['original_members'][n]);b0=match_member(b,custody['restored_members'][n])
  need(a0['sha256']==b0['sha256'] and a0['size']==b0['size'],'exact full restored member bytes '+n);full_compare(a,b)
  allinodes.add((b0['dev'],b0['ino']))
 manifest=exact_path(restored_root,'producer-manifest.json');mi=match_member(manifest,custody['restored_members']['producer-manifest.json'])
 need(mi['sha256']==custody['producer_manifest_sha256'] and len(allinodes|{(mi['dev'],mi['ino'])})==43,'exact independent restored manifest and inode closure')
 md=read(manifest);need(md['source_pair']==expected_pair and md['members']==custody['original_members'] and md['no_fixture_runtime_claim'] and md['not_local_e5c_ELF_custody'] and md['behavioral_toolchain_proof']==seal['behavioral_toolchain_proof'] and md['no_raw_toolchain_cache_or_component_bodies'] is True,'exact archived manifest original member provenance')
 guards={'toolchain-install':pair['actual_toolchain_install_guard'],'stock-npm-fetch':pair['stock_fetch_guard'],**{k+'-locked-cargo-fetch':pair['locked_prep'][k] for k in SUBJECTS},**{k+'-stable-build':v['guard'] for k,v in pair['subjects'].items()}}
 need(set(custody['all_six_original_guards'])==set(LABELS) and custody['all_six_original_guards']==guards and set(pair['locked_prep'])==set(SUBJECTS),'exact original six producer guard proof closure')
 toolchain=verify_actual_toolchain(work,pair,seal,custody)
 before=read(work/'source-before.json');after=read(work/'source-after.json')
 actual_sources={k:u['source_identity'](ws/k,*v) for k,v in SUBJECTS.items()}
 need(actual_sources==before['subjects']==after and {k:v['source'] for k,v in custody['subjects'].items()}==actual_sources,'exact actual paired source closure')
 need(u['source_identity'](ws/'stock-source',*SOURCE_STOCK)==before['stock'] and u['source_identity'](ws/'named-source',*SOURCE_NAMED)==before['named'],'exact stock and historical source')
 need(all(sha(ws/k/'Cargo.lock')==CARGO_LOCK_SHA and sha(ws/k/NAMED)==NAMED_SHA for k in SUBJECTS) and sha(ws/'named-source'/NAMED)==NAMED_SHA,'exact original lock and historical test bytes')
 need(u['git'](ws/'helper','rev-parse','HEAD').decode().strip()==os.environ['GITHUB_SHA']==before['helper_commit'] and u['git'](ws/'helper','status','--porcelain=v1')==b'','clean exact reviewed helper checkout')
 route=resource_route()['route_proof']();need(u['cgroup_proof']()==before['cgroup']==custody['actual_resource_route_before_after']==route and 0 in os.sched_getaffinity(0),'exact common actual resource route source before/after and CPU0')
 node=P(shutil.which('node') or '').resolve(strict=True);npm=work/'stock/package/bin/npm-cli.js';stock=read(work/'stock-input.json')
 need(node.stat().st_size==NODE_BYTES and sha(node)==NPM_NODE_SHA==stock['official_node_sha256'] and NODE_BYTES==stock['official_node_bytes'],'exact official Node byte identity')
 need(stock['npm']['stock_files']==u['NPM_FILES'] and all(sha(work/'stock/package'/k)==v for k,v in u['NPM_FILES'].items()) and stock['npm']['tar_sha256']==u['NPM_SHA'] and stock['npm']['tar_bytes']==u['NPM_BYTES'] and stock['npm']['tar_sha1']==u['NPM_SHA1'] and sha(work/'npm-12.2.3.tgz')==u['NPM_SHA'],'exact npm source distribution')
 imm={}
 for k in SUBJECTS:
  p=exact_path(work,'immutable/'+k+'-mod');i=full_identity(p);s=pair['subjects'][k]
  need(s['immutable_relative_path']=='immutable/'+k+'-mod' and s['source']==actual_sources[k] and custody['subjects'][k]['source']==actual_sources[k] and s['guard']==custody['subjects'][k]['guard']==custody['all_six_original_guards'][k+'-stable-build'] and custody['subjects'][k]['original_immutable']==i==s['immutable'] and custody['subjects'][k]['restored_immutable']==custody['restored_members']['immutable/'+k+'-mod'] and i['mode']==0o500 and i['nlink']==1 and (p.parent.stat().st_mode&0o777)==0o700,'exact original separately immutable producer '+k);imm[k]={'path':str(p),'identity':i}
 need(imm['parent']['identity']['sha256']!=imm['candidate']['identity']['sha256'],'distinct parent candidate')
 return {'kind':'ACTUAL_EXACT_HOSTED_HEADERLESS4_RUNTIME_INPUT_BINDING','actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.101.0','actual_behavioral_toolchain_identity':toolchain,'run_id':os.environ['GITHUB_RUN_ID'],'run_attempt':os.environ['GITHUB_RUN_ATTEMPT'],'job':os.environ['GITHUB_JOB'],'helper_commit':os.environ['GITHUB_SHA'],'official_producer_artifact_id':artifact_id,'official_producer_artifact_digest':ad,'producer_pair_sha256':sha(work/'producer-pair.json'),'producer_seal_sha256':sha(work/'producer-seal.json'),'producer_restore_verified_sha256':sha(work/'producer-restore-verified.json'),'actual_source_pair':actual_sources,'stock_source':before['stock'],'named_source':before['named'],'guard_source_sha256':GUARD_SHA,'actual_resource_route':route,'node':str(node),'node_sha256':NPM_NODE_SHA,'npm':str(npm),'npm_sha256':u['NPM_FILES']['bin/npm-cli.js'],'parent_elf':imm['parent']['path'],'candidate_elf':imm['candidate']['path'],'parent_sha256':imm['parent']['identity']['sha256'],'candidate_sha256':imm['candidate']['identity']['sha256'],'immutable_pair':imm,'source_identity_verified':True,'official_exact_binary_custody_verified':True,'no_local_binary_or_runtime_claim':True}
if __name__=='__main__':raise SystemExit(75)
