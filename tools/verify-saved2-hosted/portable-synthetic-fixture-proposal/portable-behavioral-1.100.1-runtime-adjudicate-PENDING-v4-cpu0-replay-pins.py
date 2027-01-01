#!/usr/bin/env python3
"""Held independent full actual synthetic raw adjudication (no fixture execution)."""
import hashlib,json,os,pathlib,runpy,stat,sys
P=pathlib.Path;HERE=P(__file__).resolve().parent;SUPER=HERE.parent
ACTIVE=True
PINS_NAME='portable-behavioral-1.100.1-runtime-pins-PENDING-v5-bounded-sealer-cpu0-replay.py';PINS_SHA='2fc3d681583449ecde61ea7b4185f0174c1a7c45b3b511fc70a5a1e2bf472ffb'
STAGE_NAME='portable-behavioral-1.100.1-runtime-stage-PENDING.py';STAGE_SHA='e4091ffdc07867513ae5da04f0d7a2dc37ba806e04eb450a1fb9209ea840cdbe'
CONTROLLER_NAME='portable-behavioral-1.100.1-runtime-controller-PENDING-v4-cpu0-replay-pin.py';CONTROLLER_SHA='bb852b9bd462bde2277b17bb6a5fe9c0ce4d3f0601e31f7267d35767f1eb6758'
SCOPE_NAME='portable-exact-scope-readonly-v2-explicit-original-source-rosters.py';SCOPE_SHA='3b36f66856b9e72fd3e262ded4c95304d4fe8579240f881b72ef59651242339f'
NAMED_NAME='portable-original-named-prune.py';NAMED_SHA='97532507500d36ba06d95d14e25bd57e76be0d9e807f718d091bd3ff69367017'
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
STAGES=(('hidden12',0,12),('metadata',1,36),('actions',1,18),('funding',1,18),('named-baseline',0,12),('named',0,12))
CASES=tuple(omit+'-'+mode+'-'+client+'.json' for omit in ('dev','optional') for mode in ('ordinary','dry','no-save','no-package-lock','lock-only','lock-only-dry') for client in ('npm','parent','candidate'))
MEMBERS={'input-binding.json','source-before.json','source-after.json','controller-terminal.json','hidden12/candidate.json'}|{'hidden12/'+k for k in CASES}|{n+s for n,_,_ in STAGES for s in ('.resource.json','.log','.rc','.cgroup.jsonl')}|{k+'.json' for k,_,_ in STAGES if k!='hidden12'}
def need(x,m):
 if not x:raise RuntimeError(m)
def sha(b):return hashlib.sha256(b).hexdigest()
def raw(path,cap=4_000_000):
 p=P(path);s=p.lstat();need(stat.S_ISREG(s.st_mode) and s.st_nlink==1 and s.st_size<=cap and p.resolve(strict=True)==p,'exact bounded regular raw member');return p.read_bytes()
def read(path,cap=4_000_000):return json.loads(raw(path,cap))
def module(name,digest):
 p=HERE/name;need(sha(raw(p))==digest,'exact reviewed helper '+name);return runpy.run_path(str(p))
def exact_members(root):
 found=set()
 for d,sub,files in os.walk(root,followlinks=False):
  p=P(d);need(p.resolve(strict=True)==p and stat.S_ISDIR(p.lstat().st_mode),'exact raw directory')
  for k in sub:need(not (p/k).is_symlink() and (p/k).is_dir(),'no raw symlink directory')
  for k in files:
   f=p/k;need(stat.S_ISREG(f.lstat().st_mode) and not f.is_symlink(),'regular raw file');found.add(f.relative_to(root).as_posix())
 need(len(MEMBERS)==70 and found==MEMBERS,'exact full 70 before independent qualification, no unknown members')
def guard(root,tag,want,cmd,binding):
 rp=root/(tag+'.resource.json');lp=root/(tag+'.log');rcp=root/(tag+'.rc')
 gr=read(rp,1_000_000);log=raw(lp);rc=raw(rcp,20)
 need(rc==f'{want}\n'.encode() and gr['command']==cmd and gr['label']=='saved2-runtime-'+tag and gr['status']==('FAILED' if want else 'PASS') and gr['exit']==want and gr['guard_stop'] is None and gr['owned_leader_exited'],'actual original guard rc/command/status')
 pre=gr['preflight'];need(len(pre)==3 and all(s['effectiveRam']>=2_000_000_000 and s['tmp']>=400_000_000 and s['shm']>=750_000_000 for s in pre) and all(b['epoch']-a['epoch']>=8 for a,b in zip(pre,pre[1:])) and all(gr['minima'][k]>=n for k,n in {'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}.items()),'actual original resource floors')
 ln=log.splitlines();a=[json.loads(x[len(b'RESOURCE_ADMISSION '):]) for x in ln if x.startswith(b'RESOURCE_ADMISSION ')];b=[json.loads(x[len(b'RESOURCE_RECEIPT '):]) for x in ln if x.startswith(b'RESOURCE_RECEIPT ')];need(a==pre and b==[gr],'exact inline raw original guard and admission')
 route=raw(root/(tag+'.cgroup.jsonl'),131072);label='saved2-runtime-'+tag;proof=binding['actual_resource_route']
 need(route.endswith(b'\n') and [json.loads(x) for x in route.splitlines()]==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':proof},{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':proof,'guard_outer_rc':want}],'exact before/after actual route and guard terminal rc')
 path=root/'hidden12/candidate.json' if tag=='hidden12' else root/(tag+'.json');r=read(path)
 return {'label':tag,'actualExpectedOriginalExit':want,'guard_sha256':sha(raw(rp)),'log_sha256':sha(log),'rc_sha256':sha(rc),'command':cmd,'minima':gr['minima'],'start':pre[0]['epoch'],'end':pre[-1]['epoch']+gr['elapsed_s'],'actual_cgroup_route_sibling_sha256':sha(route),'actual_cgroup_route_before_after_equal':True,'raw_relative_path':path.relative_to(root).as_posix(),'sha256':sha(raw(path)),'rows':len(r['rows'])},r
def qualify():
 need(ACTIVE,'held exact reviewed runtime raw qualification source only')
 need(len(sys.argv)==1,'no caller-controlled arbitrary raw input')
 need(sha(raw(HERE/STAGE_NAME))==STAGE_SHA and sha(raw(HERE/CONTROLLER_NAME))==CONTROLLER_SHA,'exact held controller/stage source')
 pins=module(PINS_NAME,PINS_SHA);binding=pins['verify_inputs']();rt,ws,work,root,restore,fixtures=pins['runtime_layout']()
 need(root.is_dir() and not root.is_symlink() and stat.S_IMODE(root.lstat().st_mode)==0o700,'exact private actual raw directory')
 output=root/'qualification.json';need(not output.exists() and not output.is_symlink(),'new independent qualification only')
 try:
  exact_members(root)
  bp=root/'input-binding.json';bh=sha(raw(bp));need(read(bp)==binding and read(root/'source-before.json')==read(root/'source-after.json')==binding,'actual runtime source/producers/custody preserved')
  terminal=read(root/'controller-terminal.json');need(terminal['kind']=='ACTUAL_SAVED2_SIX_ORIGINAL_GUARDED_STAGES_COLLECTION_ONLY' and terminal['status']=='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION' and terminal['source_before_after_exact'] and terminal['input_binding_sha256']==bh and terminal['original_exact_guard_sha256']==GUARD_SHA and terminal['failed_or_inflight_stage'] is None and terminal['exception_type'] is None and terminal['postcheck_exception_type'] is None and terminal['no_qualification_pass_claim'],'actual full collector terminal')
  prior=0;g=[];docs={}
  for tag,want,count in STAGES:
   cmd=['taskset','-c','0','bash','-c','umask 022;exec "$@"','bash',sys.executable,'-B',str(HERE/STAGE_NAME),tag,bh]
   x,r=guard(root,tag,want,cmd,binding);need(x['start']>=prior and x['rows']==count,'six actual serial original guards complete');prior=x['end'];g.append(x);docs[tag]=r
  need(g==terminal['completed_stages'],'all raw original guard/row hashes joined controller')
  names=set()
  for row in docs['hidden12']['rows']:
   for k in ('npm','parent','candidate'):
    f=row['label'].replace('/','-')+'-'+k+'.json';p=root/'hidden12'/f;b=raw(p);arm=dict(row[k]);arm.pop('physicalChecks')
    need(f not in names and sha(b)==row['rawCaptureSHA256'][k] and json.loads(b)==arm,'actual hidden raw arm equality')
    names.add(f)
  need(names==set(CASES) and len(names)==36,'exact complete original hidden12 36 raw captures')
  s=module(SCOPE_NAME,SCOPE_SHA);n=module(NAMED_NAME,NAMED_SHA)
  result=s['qualify_all'](binding,docs,str(fixtures),n)
  need(pins['verify_inputs']()==binding,'actual source and producer custody after independent raw read')
  record={'kind':'ACTUAL_HOSTED_SAVED2_INDEPENDENT_SYNTHETIC_RAW_ADJUDICATION','status':'PASS_EXACT_HOSTED_SAVED2_SYNTHETIC_SCOPE','exact_input_binding_sha256':bh,'actual_producer_restore_verified_sha256':binding['producer_restore_verified_sha256'],'actual_current_run':binding['run_id'],'actual_run_attempt':binding['run_attempt'],'actual_job':binding['job'],'actual_source_pair':binding['actual_source_pair'],'actual_toolchain_basis':binding['actual_toolchain_basis'],'behavioral_toolchain_release':binding['behavioral_toolchain_release'],'actual_behavioral_toolchain_identity':binding['actual_behavioral_toolchain_identity'],'actual_parent_sha256':binding['parent_sha256'],'actual_candidate_sha256':binding['candidate_sha256'],'all_six_original_guards':g,'actual_scope':result,'exact_runtime_raw_members_before_qualification':{k:sha(raw(root/k)) for k in sorted(MEMBERS)},'no_local_elf_or_source312_credit':True,'no_universal_parity_claim':True}
 except Exception as ex:
  record={'kind':'ACTUAL_HOSTED_SAVED2_INDEPENDENT_SYNTHETIC_RAW_ADJUDICATION','status':'REFUSED_NO_QUALIFICATION','exception_type':type(ex).__name__,'no_local_elf_or_source312_credit':True,'no_universal_parity_claim':True}
 with output.open('x') as f:json.dump(record,f,sort_keys=True,indent=2);f.write('\n')
 return 0 if record['status']=='PASS_EXACT_HOSTED_SAVED2_SYNTHETIC_SCOPE' else 1
if __name__=='__main__':raise SystemExit(qualify())
