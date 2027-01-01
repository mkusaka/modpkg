#!/usr/bin/env python3
"""Private inactive source-only first-slot producer/seal adverse metadata sealer.
No ELF, unknown path, product action, or fixture execution. Never qualifies.
"""
import hashlib,io,json,os,pathlib,re,shutil,stat,subprocess,tarfile,time
P=pathlib.Path
Path=P
ACTIVE=True
HELPER_ALLOWED=('.github/workflows/verify-prune-saved2-runtime.yml', 'tools/verify-saved2-hosted/behavioral-1.100.1-authenticated-cache-closure-PENDING-v2-exact-config-serde.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-bounded-xz-gnu-tar-PENDING.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-authenticated-cache-input-PENDING-v6-bounded-sampled-input.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-producer-restore-PENDING-v3-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-runtime-raw-restore-PENDING-v2-final-held-pins.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-paired-producer-PENDING-v6-bounded-route-evidence.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-pre-runtime-adverse-summary-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-restore-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-seal-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-runtime-evidence-seal-PENDING-v5-bounded-sampled-raw-digests.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-seal-producer-pair-PENDING-v4-bounded-sampled-member-digests.py', 'tools/verify-saved2-hosted/hosted-resource-guard-source-only.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-adjudicate-PENDING-v4-cpu0-replay-pins.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-controller-PENDING-v4-cpu0-replay-pin.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-pins-PENDING-v5-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-stage-PENDING.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-exact-scope-readonly-v2-explicit-original-source-rosters.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-hidden12-collection-pending.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-hidden-observations.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-independent-safety.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-prune.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-prune-workspace.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-synthetic-projections.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/synthetic-only-historical-expected-fingerprints-v2-both-actual-stock-orders.json')
C='3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09'
PARENT='206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16'
BR='refs/heads/verify/prune-saved2-runtime-3850031d-rust1001';JOB='external-saved2-exact'
ART='saved2-3850031d-hosted-producer-adverse';INNER='producer-adverse.tar.gz';RESTORE='saved2-exact-hosted-producer-adverse-restore'
LABELS=('stock-npm-fetch','locked-cargo-fetch','parent-stable-build','candidate-stable-build')
NAMES=('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json')+tuple(k+s for k in LABELS for s in ('.resource.json','.log','.rc','.log-overflow.json','.log-capture-stop.json'))+('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','producer-seal.json','producer-seal-stop.json')
# Exact separate behavioral verification-only basis. No installed cache or XZ
# archive, no raw ELF, GnuPG home, arbitrary directory traversal or extra job.
BASIS='HOSTED_BEHAVIORAL_ONLY_AUTHENTICATED_CACHED_STABLE_1_100_1'
TOOLCHAIN_LABELS=('toolchain-release-metadata','toolchain-fetch-rustc','toolchain-fetch-cargo','toolchain-fetch-rust-std','toolchain-fetch-clippy-preview','toolchain-fetch-rustfmt-preview','toolchain-cache-compare','toolchain-cache-recheck-parent-before','toolchain-cache-recheck-parent-after','toolchain-cache-recheck-candidate-before','toolchain-cache-recheck-candidate-after')
TOOLCHAIN_SUFFIXES=('.resource.json','.log','.rc','.log-overflow.json','.log-capture-stop.json')
TOOLCHAIN_NAMES=('toolchain-cache-discovery.json','toolchain-cache-verified.json','toolchain-cache-recheck-parent-before.json','toolchain-cache-recheck-parent-after.json','toolchain-cache-recheck-candidate-before.json','toolchain-cache-recheck-candidate-after.json','toolchain-command-adverse.stdout','toolchain-command-adverse.stderr','toolchain-command-adverse.json')
PROOF_NAMES=('channel-rust-1.100.1.toml','channel-rust-1.100.1.toml.sha256','channel-rust-1.100.1.toml.asc','rust-key.gpg.ascii','rust-release-keyring.gpg','gpg-status.txt','gpg-stderr.txt','toolchain-release-metadata.json')
PROOF_MAP={'toolchain-proof--'+n:'toolchain-proof/'+n for n in PROOF_NAMES}
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS+TOOLCHAIN_LABELS)
ROUTE_FILE_CAP=2*65536
NAMES=NAMES+tuple(k+s for k in TOOLCHAIN_LABELS for s in TOOLCHAIN_SUFFIXES)+TOOLCHAIN_NAMES+tuple(PROOF_MAP)+ROUTE_NAMES
RESOURCE_MODULE_NAME='behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py'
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
        ns={'__name__':'saved2_behavioral_resource_adapter','__file__':str(p)}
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
CAP=40_000_000;RAW_CAP=32_000_000;ONE_CAP=4_000_000;OVERHEAD=8*(1<<20);CHUNK=1<<20
FLOORS={'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}
def known_member_cap(n):return min(ONE_CAP,ROUTE_FILE_CAP) if n in ROUTE_NAMES else ONE_CAP
def need(ok,why):
    if not ok:raise RuntimeError(why)
def canon(o):return (json.dumps(o,sort_keys=True,indent=2)+'\n').encode()
def stamp(x):return dict(dev=x.st_dev,ino=x.st_ino,mode=stat.S_IMODE(x.st_mode),nlink=x.st_nlink,size=x.st_size,mtime_ns=x.st_mtime_ns,ctime_ns=x.st_ctime_ns)
def same(a,b):return stamp(a)==stamp(b)
def official():
    e=os.environ
    need(e['GITHUB_REPOSITORY']=='mkusaka/modpkg' and e['GITHUB_REPOSITORY_ID']=='1512940140' and e['GITHUB_REF']==BR and e['GITHUB_EVENT_NAME']=='push' and e['GITHUB_RUN_ATTEMPT']=='1' and e['GITHUB_JOB']==JOB,'exact workflow scope')
    need(re.fullmatch(r'[0-9a-f]{64}',e['GITHUB_SHA']) and re.fullmatch(r'[1-9][0-9]{0,19}',e['GITHUB_RUN_ID']),'exact run identity')
    out={k:e['SAVED2_'+k.upper()+'_STEP_OUTCOME'] for k in ('exact_toolchain_cache','producer','producer_seal','producer_upload')}
    need(out['exact_toolchain_cache']=='success' and (out['producer']=='failure' and out['producer_seal']=='skipped' or out['producer']=='success' and out['producer_seal']=='failure') and out['producer_upload']=='skipped','first producer slot only before any successful producer artifact')
    return {'source_helper_commit':e['GITHUB_SHA'],'repository':'mkusaka/modpkg','repository_id':1512940140,'ref':BR,'run_id':int(e['GITHUB_RUN_ID']),'run_attempt':1,'github_job_key':JOB,'official_step_outcomes':out}
def helper_identity(run):
    root=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)/'helper';need(root.is_dir() and not root.is_symlink(),'exact helper checkout')
    env={'PATH':'/usr/bin:/bin','LC_ALL':'C','HOME':os.environ['RUNNER_TEMP'],'GIT_TERMINAL_PROMPT':'0','GIT_NO_LAZY_FETCH':'1','GIT_OPTIONAL_LOCKS':'0'}
    def git(*args,stdin=None):return subprocess.run(['/usr/bin/git','-C',str(root),*args],input=stdin,stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env,timeout=30,check=True).stdout
    raw=git('cat-file','commit',run);head=raw.split(b'\n\n',1)[0].splitlines();need(git('rev-parse','HEAD').decode().strip()==run and git('hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==run and [x for x in head if x.startswith(b'parent ')]==[b'parent '+C.encode()],'actual raw direct candidate helper commit')
    need(git('status','--porcelain=v1','--untracked-files=all')==b'','clean helper source')
    dif=git('diff-tree','--no-commit-id','-r','--name-status','HEAD^','HEAD').decode().splitlines();need(HELPER_ALLOWED and sorted(dif)==sorted('A\t'+p for p in HELPER_ALLOWED),'exact helper allowed paths')
    return {'parent':C,'tree':head[0].decode().split()[1],'raw_commit_sha256':hashlib.sha256(raw).hexdigest(),'added_paths':sorted(dif)}
class Resource:
    def __init__(self,work):self.work=work;self.minima=None;self.samples=0
    def sample(self,start=False,reserve=0):
        x={'epoch':time.time(),**resource_module()['sample'](self.work)}
        need(all(x[k]>=(2_000_000_000 if start and k=='effectiveRam' else v)+(reserve if k=='tmp' else 0) for k,v in FLOORS.items()),'unchanged resource floor')
        self.samples+=1;self.minima={k:min(x[k],self.minima[k]) for k in FLOORS} if self.minima else {k:x[k] for k in FLOORS};return x
    def admit(self,reserve):
        z=[]
        for k in range(3):
            z.append(self.sample(True,reserve))
            if k!=2:time.sleep(8)
        need(all(b['epoch']-a['epoch']>=8 for a,b in zip(z,z[1:])),'exact guard spacing');return z
def cgroup():return resource_module()['route_proof']()
def private(p,dev):
    a=p.lstat();need(stat.S_ISDIR(a.st_mode) and a.st_uid==os.getuid() and stat.S_IMODE(a.st_mode)==0o700 and a.st_dev==dev,'owned private same-device directory')
def inspect(work,n,res,limit=ONE_CAP):
    p=known_path(work,n);limit=min(limit,known_member_cap(n)) if n in NAMES else limit;res.sample();s=anchored_stat(p);need(stat.S_ISREG(s.st_mode) and s.st_uid==os.getuid() and s.st_nlink==1 and stat.S_IMODE(s.st_mode)==0o600 and 0<=s.st_size<=limit,'known generated regular private raw only');h=hashlib.sha256();fd=anchored_open(p)
    try:
        need(same(s,os.fstat(fd)),'exact nofollow source');left=s.st_size
        while left:
            res.sample();data=os.read(fd,min(CHUNK,left));need(data and len(data)<=left,'truncated exact metadata');left-=len(data);h.update(data)
        need(os.read(fd,1)==b'' and same(s,os.fstat(fd)) and same(s,anchored_stat(p)),'source bytes/stamps unchanged')
    finally:os.close(fd)
    return {'bytes':s.st_size,'sha256':h.hexdigest(),'source_stat':stamp(s)}
def json_file(p,v,res):
    b=canon(v);need(len(b)<=ONE_CAP,'bounded metadata receipt');res.sample()
    with p.open('xb') as f:need(f.write(b)==len(b),'receipt short write');f.flush();os.fsync(f.fileno())
    res.sample()
class Writer:
    def __init__(self,f,res):self.f=f;self.res=res;self.total=0
    def write(self,b):
        need(self.total+len(b)<=CAP,'hard compressed archive cap');self.res.sample();n=self.f.write(b);need(n==len(b),'short archive write');self.total+=n;self.res.sample();return n
def info(n,size):
    x=tarfile.TarInfo(n);x.type=tarfile.REGTYPE;x.mode=0o600;x.size=size;x.uid=x.gid=x.mtime=0;x.uname=x.gname='';return x
def main():
    need(ACTIVE,'source-only held');os.umask(0o077);run=official();helper=helper_identity(run['source_helper_commit']);cg=cgroup()
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);work=rt/'saved2-exact-hosted-output';root_exists=os.path.lexists(work);res0=Resource(rt);res0.sample(True)
    need(root_exists,'no actual generated producer work directory; bounded normal diagnostics only')
    private(work,rt.stat().st_dev);res=Resource(work);res.sample(True)
    archive=work/INNER;seal=work/'producer-adverse-seal.json';restore=rt/RESTORE
    need(not any(os.path.lexists(p) for p in (archive,seal,restore,work/'producer-restore-verified.json')),'fresh first slot, no producer custody already succeeded')
    need(len(NAMES)==len(set(NAMES))==119 and len(ROUTE_NAMES)==15 and all('/' not in n for n in NAMES),'closed metadata only roster')
    members={};absent=[];excluded={};rawsize=0
    for n in NAMES:
        p=known_path(work,n)
        if not known_present(work,n):absent.append(n);continue
        st=anchored_stat(p);need(stat.S_ISREG(st.st_mode) and st.st_uid==os.getuid() and stat.S_IMODE(st.st_mode)==0o600 and st.st_nlink==1,'no unknown nonregular or linked raw')
        if st.st_size>known_member_cap(n) or rawsize+st.st_size>RAW_CAP:
            excluded[n]={'status':'NOT_READ_EXCEEDS_FIXED_METADATA_CAP','source_stat':stamp(st)};continue
        d=inspect(work,n,res);members[n]=d;rawsize+=d['bytes']
    need(set(members)|set(absent)|set(excluded)==set(NAMES),'exact known observation disposition')
    manifest={'kind':'ACTUAL_PRE_RUNTIME_ADVERSE_KNOWN_GENERATED_METADATA_ONLY_NONQUALIFYING','basis':BASIS,'exact_flattened_public_proof_name_map':PROOF_MAP,'exact_known_producer_route_names':sorted(ROUTE_NAMES),'route_file_raw_disposition_only_no_complete_route_claim':True,'source_pair':{'parent':PARENT,'candidate':C},'run':run,'helper':helper,'cgroup':cg,'artifact_name':ART,'artifact_inner':INNER,'work_preexisted':root_exists,'members':members,'absent_known_names':sorted(absent),'excluded_known_size_cap':excluded,'full_known_names':sorted(NAMES),'no_raw_ELF_unknown_paths_or_fixture_runtime':True,'no_qualification':True}
    mb=canon(manifest);need(len(mb)<=ONE_CAP,'bounded manifest');pre=res.admit(4*CAP+rawsize+4*OVERHEAD)
    ok=False
    try:
        with archive.open('xb') as f:
            wr=Writer(f,res)
            with tarfile.open(fileobj=wr,mode='w|gz',format=tarfile.USTAR_FORMAT) as t:
                for n,d in sorted(members.items()):
                    p=known_path(work,n);fd=anchored_open(p)
                    with os.fdopen(fd,'rb') as q:
                        need(stamp(os.fstat(q.fileno()))==d['source_stat'],'source before archive');t.addfile(info(n,d['bytes']),q);need(stamp(os.fstat(q.fileno()))==d['source_stat'],'source during archive')
                    need(inspect(work,n,res)==d,'source after archive')
                t.addfile(info('producer-adverse-manifest.json',len(mb)),io.BytesIO(mb))
            res.sample();f.flush();os.fsync(f.fileno());res.sample()
        a=inspect(work,INNER,res,CAP);need(a['bytes']==wr.total,'bounded raw archive')
        with tarfile.open(archive,'r:gz') as t:
            roster=t.getmembers();need(len(roster)==len(members)+1 and [x.name for x in roster]==sorted(members)+['producer-adverse-manifest.json'] and all(x.type==tarfile.REGTYPE and stat.S_IMODE(x.mode)==0o600 for x in roster),'closed exact metadata only archive')
            need(t.extractfile('producer-adverse-manifest.json').read()==mb,'exact adverse manifest')
            for n,d in members.items():need(t.getmember(n).size==d['bytes'] and hashlib.file_digest(t.extractfile(n),'sha256').hexdigest()==d['sha256'],'all actual metadata bytes archived')
        need(all(inspect(work,n,res)==d for n,d in members.items()) and all(not known_present(work,n) for n in absent) and all(stamp(anchored_stat(known_path(work,n)))==d['source_stat'] for n,d in excluded.items()),'observation disposition preserved')
        upper=a['bytes']+OVERHEAD;expanded=rawsize+len(mb);reserve=2*upper+a['bytes']+expanded+OVERHEAD;transfer=res.admit(reserve)
        restore.mkdir(mode=0o700);private(restore,work.stat().st_dev);need(not any(restore.iterdir()),'fresh empty restore only')
        need(cgroup()==cg,'same actual proven cgroup2 route before and after sealer')
        json_file(seal,{'kind':'ADVERSE_FIRST_SLOT_METADATA_SEALED_AWAITING_OFFICIAL_RESTORE_NO_QUALIFICATION','manifest':manifest,'manifest_sha256':hashlib.sha256(mb).hexdigest(),'archive':a,'preflight':pre,'transfer_preflight':transfer,'transfer_reserve':{'actual_inner_bytes':a['bytes'],'outer_upper':upper,'expanded_bytes':expanded,'reserve':reserve},'actual_minima':res.minima,'actual_samples':res.samples},res);ok=True
    finally:
        if not ok:
            stop=work/'producer-adverse-seal-stop.json'
            if not os.path.lexists(stop):
                try:json_file(stop,{'kind':'STOP_PRESERVE_OWNED_ADVERSE_PARTIAL_NO_RETRY','qualified':False,'archive_created':os.path.lexists(archive)},res)
                except BaseException:pass
if __name__=='__main__':main()
