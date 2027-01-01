#!/usr/bin/env python3
"""Inactive compact diagnostic only when pre-runtime adverse outcome exists.
No raw content, secrets, artifact transfer, file writes, or qualification.
"""
from pathlib import Path
import hashlib,json,os,re,shutil,stat
ACTIVE=True
C='88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d';P='3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09';BR='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101';JOB='external-headerless4-exact'
KEYS=('exact_route_preflight','producer','producer_seal','producer_upload','producer_restore','producer_custody')
LABELS=('toolchain-install', 'stock-npm-fetch', 'parent-locked-cargo-fetch', 'candidate-locked-cargo-fetch', 'parent-stable-build', 'candidate-stable-build')
SUFFIXES=('.resource.json','.log','.rc','.log-overflow.json','.log-capture-stop.json')
NAMES=('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json')+tuple(k+s for k in LABELS for s in SUFFIXES)+('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','producer-seal.json','producer-seal-stop.json','producer-restore-stop.json','producer-adverse-seal.json','producer-adverse-seal-stop.json','producer-adverse-restore-verified.json','producer-adverse-restore-stop.json')
# Exact separate behavioral verification-only basis. No private toolchain archive,
# executable, arbitrary directory traversal or extra job.
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
TOOLCHAIN_NAMES=('early-route-preflight.json', 'toolchain-identity.json', 'toolchain-recheck-parent-before.json', 'toolchain-recheck-parent-after.json', 'toolchain-recheck-candidate-before.json', 'toolchain-recheck-candidate-after.json')
PROOF_MAP={}
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS)
ROUTE_FILE_CAP=2*65536
NAMES=NAMES+TOOLCHAIN_NAMES+ROUTE_NAMES
RESOURCE_MODULE_NAME='proven-cgroup2-resource-route-source-only.py'
RESOURCE_MODULE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
_RESOURCE_MODULE=None
def resource_module():
    global _RESOURCE_MODULE
    if _RESOURCE_MODULE is None:
        p=Path(__file__).resolve().parent/RESOURCE_MODULE_NAME
        fd=anchored_open(p)
        try:
            st=os.fstat(fd);require_safe(stat.S_ISREG(st.st_mode) and st.st_size<=65536,'fixed resource adapter source')
            raw=os.read(fd,st.st_size+1);require_safe(len(raw)==st.st_size and os.read(fd,1)==b'' and hashlib.sha256(raw).hexdigest()==RESOURCE_MODULE_SHA,'exact reviewed resource module bytes')
            require_safe(os.fstat(fd).st_ino==st.st_ino and os.fstat(fd).st_ctime_ns==st.st_ctime_ns,'resource module source unchanged')
        finally:os.close(fd)
        # Execute only exact already-pinned helper source after future activation.
        ns={'__name__':'headerless4_behavioral_resource_adapter','__file__':str(p)}
        exec(compile(raw,str(p),'exec'),ns);_RESOURCE_MODULE=ns
    return _RESOURCE_MODULE
def require_safe(ok,msg):
    if not ok:raise RuntimeError(msg)
def anchored_parent(p):
    p=Path(p);require_safe(p.is_absolute() and p.parts[0]=='/' and all(n not in ('','.','..') for n in p.parts[1:]),'exact absolute nofollow path')
    flags=os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC
    fd=os.open('/',flags)
    try:
        for n in p.parts[1:-1]:
            new=os.open(n,flags,dir_fd=fd)
            os.close(fd);fd=new
        return fd,p.name
    except BaseException:os.close(fd);raise
def anchored_stat(p):
    fd,n=anchored_parent(p)
    try:return os.stat(n,dir_fd=fd,follow_symlinks=False)
    finally:os.close(fd)
def anchored_open(p):
    fd,n=anchored_parent(p)
    try:return os.open(n,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC|os.O_NONBLOCK,dir_fd=fd)
    finally:os.close(fd)
def known_path(work,n):
    require_safe(n in NAMES or n==globals().get('INNER'),'fixed known generated metadata name')
    if n not in PROOF_MAP:return work/n
    # The private exact proof directory can be absent on a legitimate partial.
    # No arbitrary names or unknown regular files are ever opened.
    p=work/'toolchain-proof'
    try:s=anchored_stat(p)
    except FileNotFoundError:return work/PROOF_MAP[n]
    require_safe(stat.S_ISDIR(s.st_mode) and s.st_uid==os.getuid() and stat.S_IMODE(s.st_mode)==0o700 and s.st_dev==anchored_stat(work).st_dev,'exact owned private toolchain proof directory')
    return work/PROOF_MAP[n]
def known_present(work,n):
    try:anchored_stat(known_path(work,n))
    except FileNotFoundError:return False
    return True
STATUSES={'PASS','FAILED','DEFERRED','GUARD_STOP','INTERRUPTED','ADMITTED','STOP_BOUNDED_RAW_PREFIX_NOT_QUALIFIED','STOP_CAPTURE_ERROR_PRESERVE_EXACT_KNOWN_PREFIX_NO_RETRY','PASS_EXACT_BOUNDED_COPY','STOP_PRESERVE_OWNED_PARTIAL'}
def require(v,m):
    if not v:raise RuntimeError(m)
def resource(work):return resource_module()['sample'](work)
def admissible(r):return r['effectiveRam']>=1_400_000_000 and r['tmp']>=400_000_000 and r['shm']>=750_000_000
def typed_small(p,s,work):
    # Never echo raw log/argv/environment/error strings. Only known enum and
    # numeric fields from known generated bounded guard/status JSON metadata.
    if not p.name.endswith(('.resource.json','.log-overflow.json','.log-capture-stop.json')) or s.st_size>64_000:return None
    if not admissible(resource(work)):return {'typed_read_deferred_resource_floor':True}
    fd=anchored_open(p)
    try:
        b=os.fstat(fd)
        require((b.st_dev,b.st_ino,b.st_size,b.st_ctime_ns)==(s.st_dev,s.st_ino,s.st_size,s.st_ctime_ns),'known summary metadata identity changed')
        raw=os.read(fd,s.st_size+1);require(len(raw)==s.st_size and os.read(fd,1)==b'','exact bounded summary read');require(os.fstat(fd).st_ctime_ns==s.st_ctime_ns==anchored_stat(p).st_ctime_ns,'summary source unchanged')
    finally:os.close(fd)
    try:x=json.loads(raw)
    except (UnicodeDecodeError,json.JSONDecodeError):return {'known_partial_json':True}
    if not isinstance(x,dict):return {'known_nonobject_partial_json':True}
    typed={}
    if isinstance(x.get('status'),str) and x['status'] in STATUSES:typed['status']=x['status']
    for k in ('exit','guard_terminal_rc','observed_total_pipe_bytes','retained_file_bytes','retained_exact_prefix_bytes','actual_copied_bytes','cap','actual_rc','cap_each_stream'):
        if type(x.get(k)) is int and -2**63<=x[k]<2**63:typed[k]=x[k]
    for k in ('compiler_started','owned_leader_exited','guard_sigint_sent_once','guard_started','guard_sigint_attempted_once','guard_receipt_present','capture_complete'):
        if type(x.get(k)) is bool:typed[k]=x[k]
    for name in ('minima','guard_stop'):
        v=x.get(name)
        if isinstance(v,dict) and all(type(v.get(k)) is int and -2**63<=v[k]<2**63 for k in ('effectiveRam','tmp','shm')):typed[name]={k:v[k] for k in ('effectiveRam','tmp','shm')}
    return typed
def main():
    require(ACTIVE,'source-only held');e=os.environ;require((e['GITHUB_REPOSITORY'],e['GITHUB_REPOSITORY_ID'],e['GITHUB_REF'],e['GITHUB_EVENT_NAME'],e['GITHUB_RUN_ATTEMPT'],e['GITHUB_JOB'])==('mkusaka/modpkg','1512940140',BR,'push','1',JOB),'exact official pre-runtime source scope');require(re.fullmatch(r'[0-9a-f]{64}',e['GITHUB_SHA']) and re.fullmatch(r'[1-9][0-9]{0,19}',e['GITHUB_RUN_ID']),'actual official run identity')
    outcomes={k:e['HEADERLESS4_'+k.upper()+'_STEP_OUTCOME'] for k in KEYS};require(all(x in ('success','failure','skipped','cancelled') for x in outcomes.values()),'actual official step outcomes');preflight=outcomes['exact_route_preflight'];normal={k:x for k,x in outcomes.items() if k!='exact_route_preflight'};require(preflight=='failure' and all(x=='skipped' for x in normal.values()) or preflight=='success' and any(x=='failure' for x in normal.values()),'genuine route-preflight-only or post-preflight adverse step only')
    rt=Path(e['RUNNER_TEMP']).resolve(strict=True);w=rt/'headerless4-exact-hosted-output';observed={};status='NO_ACTUAL_WORK_DIR';capacity=None;route=None;route_unchanged=False
    if os.path.lexists(w):
        s=w.lstat();require(stat.S_ISDIR(s.st_mode) and s.st_uid==os.getuid() and stat.S_IMODE(s.st_mode)==0o700 and s.st_dev==rt.stat().st_dev,'no unowned evidence traversal')
        status='ACTUAL_KNOWN_METADATA_ONLY'
        try:
            route=resource_module()['route_proof']();capacity=resource(w)
        except (OSError,ValueError,StopIteration,RuntimeError):capacity=None
        for n in NAMES:
            try:
                if not known_present(w,n):continue
                p=known_path(w,n);s=anchored_stat(p)
            except (OSError,RuntimeError):observed[n]={'not_read_nonconforming_known_path':True};continue
            if not (stat.S_ISREG(s.st_mode) and s.st_uid==os.getuid() and s.st_nlink==1 and stat.S_IMODE(s.st_mode)==0o600):observed[n]={'not_read_nonconforming_known_path':True};continue
            q={'bytes':s.st_size}
            if capacity is not None and admissible(capacity):
                try:t=typed_small(p,s,w)
                except (OSError,RuntimeError):t={'typed_read_failed':True}
                if t is not None:q['typed_status']=t
            observed[n]=q
    if route is not None:
        try:route_unchanged=resource_module()['route_proof']()==route
        except (OSError,ValueError,StopIteration,RuntimeError):route_unchanged=False
    output={'kind':'ACTUAL_PRE_RUNTIME_ADVERSE_DIAGNOSTIC_SUMMARY_ONLY_NO_QUALIFICATION','basis':BASIS,'source_pair':{'parent':P,'candidate':C},'helper_commit':e['GITHUB_SHA'],'run_id':int(e['GITHUB_RUN_ID']),'run_attempt':1,'repository_id':1512940140,'official_step_outcomes':outcomes,'status':status,'actual_resources_if_observed':capacity,'actual_proven_cgroup_route_observed_unchanged':route_unchanged,'known_generated_metadata':observed,'route_file_raw_presence_and_size_only':True,'raw_content_not_printed_and_no_elf_read':True,'no_runtime_or_extra_artifact_or_retry':True}
    b=json.dumps(output,sort_keys=True,separators=(',',':')).encode()
    if len(b)>16_384:
        # Full literal known-name presence/size disposition retained. Typed
        # details alone may exceed the fixed compact log limit.
        output['known_generated_metadata']={n:{k:v for k,v in q.items() if k!='typed_status'} for n,q in observed.items()}
        output['typed_details_omitted_due_to_fixed_compact_cap']=True
        b=json.dumps(output,sort_keys=True,separators=(',',':')).encode()
    require(len(b)<=16_384,'hard compact diagnostics bound');print('HEADERLESS4_PRE_RUNTIME_ADVERSE_SUMMARY',b.decode(),flush=True)
if __name__=='__main__':main()
