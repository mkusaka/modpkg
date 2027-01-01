#!/usr/bin/env python3
"""PRIVATE source-only draft: closed full or explicitly adverse partial raw evidence.
Never executes a fixture or claims an uncompleted run. Final activation held.
"""
import hashlib,io,json,os,pathlib,shutil,stat,tarfile,time,runpy
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
PAIR_KIND='ACTUAL_HOSTED_HEADERLESS4_1_101_OFFICIAL_PRIVATE_TOOLCHAIN_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM'
CAP=40_000_000
RAW_CAP=32_000_000
OVERHEAD=8*1024*1024
FLOORS={'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}
ADMISSION_RAM=2_000_000_000
TAGS=('hidden12','metadata','actions','funding','named-baseline','named')
MODES=('ordinary','dry','no-save','no-package-lock','lock-only','lock-only-dry')
RUNTIME_EXPECTED=('input-binding.json','source-before.json','source-after.json','controller-terminal.json')+tuple(t+s for t in TAGS for s in ('.resource.json','.log','.rc','.cgroup.jsonl'))+tuple(t+'.json' for t in TAGS[1:])+('hidden12/candidate.json',)+tuple('hidden12/'+o+'-'+m+'-'+a+'.json' for o in ('dev','optional') for m in MODES for a in ('npm','parent','candidate'))+('qualification.json',)
RUNTIME_ADVERSE_ONLY=tuple(t+s for t in TAGS for s in ('.log-overflow.json','.log-capture-stop.json'))
# Freeze exact independent producer verifier output name in final review.
PRODUCER_CUSTODY_NAME='producer-restore-verified.json'
CUSTODY_MEMBERS=('producer-pair.json','producer-seal.json',PRODUCER_CUSTODY_NAME)
SUBJECTS={'parent':'3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09','candidate':'88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d'}
def need(c,m):
    if not c:raise RuntimeError(m)
def state(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns,'size':s.st_size}
RESOURCE_ROUTE_ROOT=P(__file__).resolve().parent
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
def sample(work):
    return {'epoch':time.time(),**resource_route()['sample'](work)}
def active(work,reserve=0):
    s=sample(work);need(all(s[k]>=v+(reserve if k=='tmp' else 0) for k,v in FLOORS.items()),'unchanged active resource floor')
    return s
def admission(work,reserve):
    rows=[]
    for i in range(3):
        s=active(work,reserve);need(s['effectiveRam']>=ADMISSION_RAM,'unchanged admission RAM')
        rows.append(s)
        if i!=2:time.sleep(8)
    return rows
def exact_json(path,body):
    with path.open('xb') as f:
        f.write((json.dumps(body,sort_keys=True,indent=2)+'\n').encode());f.flush();os.fsync(f.fileno())
def inspect_file(work,n,max_size=RAW_CAP):
    p=work/n;s=p.lstat();need(stat.S_ISREG(s.st_mode) and s.st_nlink==1,'exact regular sole-link raw evidence')
    need(s.st_size<=min(max_size,131072) if n.endswith('.cgroup.jsonl') else s.st_size<=max_size,'single raw file cap')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        need(state(s)==state(os.fstat(fd)),'nofollow exact raw source identity')
        h=hashlib.sha256();count=0;left=s.st_size
        while left:
            active(work);b=os.read(fd,min(1<<20,left));need(0<len(b)<=left,'actual raw member not truncated')
            h.update(b);count+=len(b);left-=len(b);active(work)
        active(work);need(os.read(fd,1)==b'','exact sampled raw member EOF');active(work)
        need(count==s.st_size and state(os.fstat(fd))==state(s) and state(p.lstat())==state(s),'raw source preserved')
    finally:os.close(fd)
    return {'bytes':s.st_size,'sha256':h.hexdigest(),'mode':stat.S_IMODE(s.st_mode),'source_stat':state(s)}
def exact_runtime_roster(work):
    r=work/'runtime';need(r.is_dir() and not r.is_symlink() and stat.S_IMODE(r.stat().st_mode)==0o700,'actual private runtime root')
    observed=set()
    for p in r.iterdir():
        if p.name=='hidden12':
            need(p.is_dir() and not p.is_symlink(),'known hidden raw dir')
            for q in p.iterdir():
                need(q.is_file() and not q.is_symlink(),'known regular hidden raw')
                observed.add('hidden12/'+q.name)
        else:
            need(p.is_file() and not p.is_symlink(),'known regular runtime raw')
            observed.add(p.name)
    need(observed<=set(RUNTIME_EXPECTED)|set(RUNTIME_ADVERSE_ONLY),'unknown raw path, no upload')
    return observed
class Writer:
    def __init__(self,fd,work):
        self.fd=fd;self.work=work;self.count=0;self.samples=[]
    def write(self,b):
        need(self.count+len(b)<=CAP,'bounded runtime archive cap')
        s=active(self.work);n=self.fd.write(b);need(n==len(b),'archive short write')
        old=self.count;self.count+=n
        if self.count//(1<<20)>old//(1<<20):self.samples.append({'produced':self.count,**s})
        active(self.work);return n
def info(name,size,mode):
    t=tarfile.TarInfo(name);t.type=tarfile.REGTYPE;t.size=size;t.mode=mode;t.uid=t.gid=t.mtime=0;t.uname=t.gname=''
    return t
def main():
    need(ACTIVE and PRODUCER_CUSTODY_NAME!='PENDING','held source-only pending exact final schema')
    os.umask(0o077);rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);work=rt/'headerless4-exact-hosted-output'
    need(work.is_dir() and not work.is_symlink() and stat.S_IMODE(work.stat().st_mode)==0o700,'actual private monitored work')
    status=os.environ['HEADERLESS4_RUNTIME_STEP_OUTCOME'];qstatus=os.environ['HEADERLESS4_QUALIFICATION_STEP_OUTCOME']
    # Official step outcomes, not caller claims about semantic success. The
    # independent restored raw checker must separately adjudicate actual data.
    need(status in ('success','failure') and qstatus in ('success','failure','skipped'),'official actual noncancelled step scope')
    id_=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_ID'];digest=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_DIGEST']
    need(id_.isdigit() and len(digest.removeprefix('sha256:'))==64 and all(ch in '0123456789abcdef' for ch in digest.removeprefix('sha256:')),'exact official producer artifact metadata shape')
    p=work/'producer-pair.json';pair=json.loads(p.read_bytes())
    need(pair['kind']==PAIR_KIND and pair['actual_toolchain_basis']==BASIS and pair['behavioral_toolchain_release']=='1.101.0' and pair['source_pair_exact'],'actual producer source pair prereq')
    for k,oid in SUBJECTS.items():need(pair['subjects'][k]['source']['commit']==oid,'exact actual subject')
    # Actual custody receipt SHA is archived, not a user-set boolean. Final
    # independently reviewed schema joins exact same-run official ID/digest.
    custody=json.loads((work/PRODUCER_CUSTODY_NAME).read_bytes())
    need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']=='external-headerless4-exact','exact official same-run scope')
    need(custody['kind']=='EXACT_HOSTED_HEADERLESS4_PAIRED_PRODUCER_CUSTODY_VERIFIED_BEFORE_RUNTIME' and custody['source_pair']==SUBJECTS and custody['source_helper_commit']==os.environ['GITHUB_SHA'] and custody['repository']==os.environ['GITHUB_REPOSITORY'] and custody['ref']==os.environ['GITHUB_REF'] and custody['run_id']==int(os.environ['GITHUB_RUN_ID']) and custody['run_attempt']==1 and custody['github_job_key']==os.environ['GITHUB_JOB'],'exact actual same-run producer custody identity')
    need(custody['producer_artifact_id']==int(id_) and custody['producer_artifact_name']=='headerless4-88df880c-exact-hosted-producers' and custody['producer_artifact_digest_sha256']==digest.removeprefix('sha256:') and custody['producer_outer_zip_single_member']=='producers.tar.gz','exact official producer ID/name/digest binding')
    need(custody['all_original_bytes_equal_restored'] is True and custody['all_originals_preserved'] is True and custody['new_independent_restored_inodes'] is True and custody['runtime_claim'] is False and custody['local_e5c_ELF_custody'] is False and custody['hosted_original_immutable_pair_only_for_runtime'] is True,'actual independent custody scope')
    need(hashlib.sha256((work/'producer-pair.json').read_bytes()).hexdigest()==custody['producer_pair_sha256'] and hashlib.sha256((work/'producer-seal.json').read_bytes()).hexdigest()==custody['producer_seal_sha256'],'live producer proof bytes bound')
    proof=custody['behavioral_toolchain_proof'];seal_producer=json.loads((work/'producer-seal.json').read_bytes())
    need(custody['behavioral_toolchain_proof']==seal_producer['behavioral_toolchain_proof'] and
         proof['actual_toolchain_basis']==BASIS and proof['behavioral_toolchain_release']=='1.101.0' and
         proof['actual_toolchain_identity_receipt_sha256']==pair['actual_toolchain_identity_receipt_sha256'] and
         proof['actual_verified_host_toolchain_identity_sha256']==pair['actual_verified_host_toolchain_identity_sha256']==custody['actual_independent_host_toolchain_identity_sha256'] and
         proof['toolchain_recheck_sha256']=={k:v['receipt_sha256'] for k,v in sorted(pair['actual_toolchain_rechecks'].items())} and
         proof['actual_toolchain_install_guard']==pair['actual_toolchain_install_guard'] and
         proof['early_route_preflight_sha256']==pair['early_route_preflight_sha256'] and
         proof['no_local_e5c_or_p0_or_performance_equivalence_claim'] is True and
         custody['actual_independent_live_private_toolchain_identity_reverified'] is True and
         len(custody['original_members'])==42 and len(custody['restored_members'])==43 and
         set(custody['all_six_original_guards'])=={'toolchain-install','stock-npm-fetch','parent-locked-cargo-fetch','candidate-locked-cargo-fetch','parent-stable-build','candidate-stable-build'},
         'exact independently reverified private official Rust1.101 toolchain producer custody')
    observed=exact_runtime_roster(work);expected=set(RUNTIME_EXPECTED)
    need(len(RUNTIME_EXPECTED)==len(expected)==71,'fixed original full raw roster')
    missing=sorted(expected-observed)
    overflow=sorted(n for n in observed if n.endswith('.log-overflow.json'))
    capture_stop=sorted(n for n in observed if n.endswith('.log-capture-stop.json'))
    complete=not missing and not overflow and not capture_stop
    potential_pass=complete and status=='success' and qstatus=='success'
    if potential_pass:
        common_route=resource_route()['route_proof']();route_matches=True
        for tag,want in zip(TAGS,(0,1,0,0,0,0),strict=True):
            n='runtime/'+tag+'.cgroup.jsonl';p=work/n;label='headerless4-runtime-'+tag
            # A malformed but bounded known route receipt is adverse, never
            # qualify or enlarge scope; preserve allowed original raw later.
            try:
                m=inspect_file(work,n,131072)
                with os.fdopen(os.open(p,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
                    need(state(os.fstat(f.fileno()))==m['source_stat'],'exact nofollow route source')
                    b=f.read(m['bytes']+1)
                    need(len(b)==m['bytes'] and hashlib.sha256(b).hexdigest()==m['sha256'] and state(os.fstat(f.fileno()))==m['source_stat']==state(p.lstat()),'exact actual bounded route raw')
                route_matches=route_matches and b.endswith(b'\n') and [json.loads(x) for x in b.splitlines()]==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':common_route},{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':common_route,'guard_outer_rc':want}]
            except (OSError,ValueError,RuntimeError):route_matches=False
        potential_pass=route_matches and custody['actual_resource_route_before_after']==common_route
        terminal=json.loads((work/'runtime/controller-terminal.json').read_bytes())
        qualification=json.loads((work/'runtime/qualification.json').read_bytes())
        potential_pass=(potential_pass and terminal['kind']=='ACTUAL_HEADERLESS4_SIX_ORIGINAL_GUARDED_STAGES_COLLECTION_ONLY' and terminal['status']=='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION' and terminal['source_before_after_exact'] is True and qualification['kind']=='ACTUAL_HOSTED_HEADERLESS4_INDEPENDENT_SYNTHETIC_RAW_ADJUDICATION' and qualification['status']=='PASS_EXACT_HOSTED_HEADERLESS4_SYNTHETIC_SCOPE' and qualification['actual_toolchain_basis']==BASIS and qualification['behavioral_toolchain_release']=='1.101.0' and qualification['actual_behavioral_toolchain_identity']['behavioral_toolchain_proof']==proof)
    members={n:inspect_file(work,n) for n in (*CUSTODY_MEMBERS,*('runtime/'+n for n in sorted(observed)))}
    need(len(members)==len(CUSTODY_MEMBERS)+len(observed),'exact archive member scope')
    rawsize=sum(m['bytes'] for m in members.values());need(rawsize<=RAW_CAP,'combined synthetic raw cap')
    manifest={'kind':'EXACT_HOSTED_HEADERLESS4_RUNTIME_RAW_ARCHIVE','source_pair':SUBJECTS,'behavioral_toolchain_proof':proof,'official_runtime_step_outcome':status,'official_raw_checker_step_outcome':qstatus,'actual_complete_exact_raw_roster':complete,'potential_success_REQUIRES_independent_restored_raw_adjudication':potential_pass,'adverse_or_partial_do_not_qualify':not potential_pass,'expected_runtime_names':sorted(expected),'actual_runtime_names':sorted(observed),'missing_expected_runtime_names':missing,'overflow_receipts':overflow,'capture_stop_receipts':capture_stop,'producer_artifact_id':id_,'producer_artifact_digest':digest,'producer_custody_receipt_sha256':members[PRODUCER_CUSTODY_NAME]['sha256'],'members':members,'no_duplicate_raw_ELFs':True,'no_local_e5c_claim':True}
    mb=(json.dumps(manifest,sort_keys=True,indent=2)+'\n').encode();need(len(mb)<=1_000_000,'manifest cap')
    path=work/'evidence.tar.gz';seal=work/'runtime-seal.json';restore=rt/'headerless4-exact-hosted-restore'
    need(not path.exists() and not seal.exists() and not restore.exists(),'fresh raw-only archive and restore paths')
    pre=admission(work,4*CAP+rawsize+4*OVERHEAD);ok=False
    try:
        with path.open('xb') as out:
            wr=Writer(out,work)
            with tarfile.open(fileobj=wr,mode='w|gz',format=tarfile.USTAR_FORMAT) as t:
                for n in sorted(members):
                    m=members[n]
                    with os.fdopen(os.open(work/n,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
                        need(state(os.fstat(f.fileno()))==m['source_stat'],'exact raw file identity before member')
                        t.addfile(info(n,m['bytes'],m['mode']),f)
                        need(state(os.fstat(f.fileno()))==m['source_stat'],'raw file identity during member')
                    need(inspect_file(work,n)==m,'raw file full bytes after archive')
                t.addfile(info('runtime-manifest.json',len(mb),0o600),io.BytesIO(mb))
            active(work);out.flush();os.fsync(out.fileno());active(work)
        need(path.stat().st_size==wr.count and wr.count<=CAP,'exact sealed archive bound')
        with tarfile.open(path,'r:gz') as t:
            roster=t.getmembers();need(len(roster)==len(members)+1 and {i.name for i in roster}==set(members)|{'runtime-manifest.json'} and all(i.isfile() for i in roster),'closed raw-only archive')
            need(t.extractfile('runtime-manifest.json').read()==mb,'exact raw manifest')
            for n,m in members.items():
                i=t.getmember(n);need(i.size==m['bytes'] and stat.S_IMODE(i.mode)==m['mode'] and hashlib.file_digest(t.extractfile(i),'sha256').hexdigest()==m['sha256'],'exact member archived raw')
        need(exact_runtime_roster(work)==observed and all(inspect_file(work,n)==m for n,m in members.items()),'all actual raw originals preserved')
        inner=path.stat().st_size;outer=inner+OVERHEAD;expanded=rawsize+len(mb);reserve=2*outer+inner+expanded+OVERHEAD
        transfer=admission(work,reserve);restore.mkdir(mode=0o700)
        need(not any(restore.iterdir()) and restore.stat().st_dev==work.stat().st_dev,'exact fresh private raw restore')
        m=inspect_file(work,'evidence.tar.gz',CAP)
        exact_json(seal,{'kind':'EXACT_HOSTED_RUNTIME_RAW_SEALED_AWAITING_OFFICIAL_RESTORE','archive_bytes':inner,'archive_sha256':m['sha256'],'manifest_sha256':hashlib.sha256(mb).hexdigest(),'archive_members':len(members)+1,'source_pair':SUBJECTS,'behavioral_toolchain_proof':proof,'potential_success_requires_independent_restored_raw_checker':potential_pass,'actual_complete_exact_raw_roster':complete,'missing_expected_runtime_names':missing,'overflow_receipts':overflow,'capture_stop_receipts':capture_stop,'preflight':pre,'bounded_writer_samples':wr.samples,'transfer_preflight':transfer,'transfer_reserve':{'actual_inner_bytes':inner,'each_raw_outer_upper_bound':outer,'expanded_all_members_and_manifest':expanded,'additional_overhead':OVERHEAD,'required_free_above_original_floor':reserve},'original_members':members,'originals_preserved':True})
        ok=True
    finally:
        if not ok:
            stop=work/'runtime-seal-stop.json'
            if not stop.exists():exact_json(stop,{'kind':'STOP_PRESERVE_OWNED_RAW_OR_PARTIAL_NO_RETRY','archive_created':path.exists(),'actual_partial_bytes':path.stat().st_size if path.exists() else 0,'qualified':False})
if __name__=='__main__':main()
