#!/usr/bin/env python3
"""Private inactive independent first-slot producer adverse metadata restore.
Official same-run ZIP full digest, one inner canonical gzip, metadata only.
Never runs a fixture, no product/local binary/compatibility qualification.
"""
from pathlib import Path,PurePosixPath
import gzip,hashlib,io,json,math,os,re,shutil,stat,subprocess,tarfile,time,zipfile
ACTIVE=True
HELPER_ALLOWED=('.github/workflows/verify-prune-saved2-runtime.yml', 'tools/verify-saved2-hosted/behavioral-1.100.1-authenticated-cache-closure-PENDING-v2-exact-config-serde.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-bounded-xz-gnu-tar-PENDING.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-authenticated-cache-input-PENDING-v6-bounded-sampled-input.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-producer-restore-PENDING-v3-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-runtime-raw-restore-PENDING-v2-final-held-pins.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-paired-producer-PENDING-v6-bounded-route-evidence.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-pre-runtime-adverse-summary-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-restore-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-seal-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-runtime-evidence-seal-PENDING-v5-bounded-sampled-raw-digests.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-seal-producer-pair-PENDING-v4-bounded-sampled-member-digests.py', 'tools/verify-saved2-hosted/hosted-resource-guard-source-only.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-adjudicate-PENDING-v4-cpu0-replay-pins.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-controller-PENDING-v4-cpu0-replay-pin.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-pins-PENDING-v5-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-stage-PENDING.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-exact-scope-readonly-v2-explicit-original-source-rosters.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-hidden12-collection-pending.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-hidden-observations.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-independent-safety.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-prune.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-prune-workspace.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-synthetic-projections.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/synthetic-only-historical-expected-fingerprints-v2-both-actual-stock-orders.json')
C='3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09';P='206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16'
BR='refs/heads/verify/prune-saved2-runtime-3850031d-rust1001';JOB='external-saved2-exact';ART='saved2-3850031d-hosted-producer-adverse';INNER='producer-adverse.tar.gz';RESTORE='saved2-exact-hosted-producer-adverse-restore'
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
CHUNK=1<<20;CAP=40_000_000;RAW_CAP=32_000_000;ONE_CAP=4_000_000;OVERHEAD=8*CHUNK
FLOORS={'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}
def known_member_cap(n):return min(ONE_CAP,ROUTE_FILE_CAP) if n in ROUTE_NAMES else ONE_CAP
def need(c,m):
    if not c:raise RuntimeError(m)
def canon(q):return (json.dumps(q,indent=2,sort_keys=True)+'\n').encode()
def digest(b):return hashlib.sha256(b).hexdigest()
def unique(rows):
    q={}
    for k,v in rows:need(k not in q,'duplicate JSON member');q[k]=v
    return q
def load(b):return json.loads(b,object_pairs_hook=unique,parse_constant=lambda x:(_ for _ in ()).throw(ValueError('nonfinite JSON')))
def actual_identity():
    e=os.environ;need((e['GITHUB_REPOSITORY'],e['GITHUB_REPOSITORY_ID'],e['GITHUB_REF'],e['GITHUB_EVENT_NAME'],e['GITHUB_RUN_ATTEMPT'],e['GITHUB_JOB'])==('mkusaka/modpkg','1512940140',BR,'push','1',JOB),'same exact official run/ref/job')
    expected=e['GITHUB_SHA'];run=e['GITHUB_RUN_ID'];id_=e['SAVED2_ADVERSE_ARTIFACT_ID'];sha=e['SAVED2_ADVERSE_ARTIFACT_DIGEST'];need(re.fullmatch(r'[0-9a-f]{64}',expected) and re.fullmatch(r'[1-9][0-9]{0,19}',run) and re.fullmatch(r'[1-9][0-9]{0,19}',id_) and re.fullmatch(r'(?:sha256:)?[0-9a-f]{64}',sha),'official same-run artifact metadata')
    steps={k:e['SAVED2_'+k.upper()+'_STEP_OUTCOME'] for k in ('exact_toolchain_cache','producer','producer_seal','producer_upload')};need(steps['exact_toolchain_cache']=='success' and (steps['producer']=='failure' and steps['producer_seal']=='skipped' or steps['producer']=='success' and steps['producer_seal']=='failure') and steps['producer_upload']=='skipped','only genuine before successful normal producer artifact first slot')
    return {'source_helper_commit':expected,'repository':'mkusaka/modpkg','repository_id':1512940140,'ref':BR,'run_id':int(run),'run_attempt':1,'github_job_key':JOB,'official_step_outcomes':steps},int(id_),sha.removeprefix('sha256:')
def helper(run):
    root=Path(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)/'helper';need(root.is_dir() and not root.is_symlink(),'actual exact helper checkout')
    env={'PATH':'/usr/bin:/bin','LC_ALL':'C','HOME':os.environ['RUNNER_TEMP'],'GIT_TERMINAL_PROMPT':'0','GIT_NO_LAZY_FETCH':'1','GIT_OPTIONAL_LOCKS':'0'}
    def git(*args,stdin=None):return subprocess.run(['/usr/bin/git','-C',str(root),*args],input=stdin,stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env,timeout=30,check=True).stdout
    raw=git('cat-file','commit',run);head=raw.split(b'\n\n',1)[0].splitlines();need(len(head)>1 and head[0].startswith(b'tree ') and [x for x in head if x.startswith(b'parent ')]==[b'parent '+C.encode()] and git('rev-parse','HEAD').decode().strip()==run and git('hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==run,'exact actual direct candidate helper source')
    need(git('status','--porcelain=v1','--untracked-files=all')==b'','clean helper source');d=git('diff-tree','--no-commit-id','-r','--name-status','HEAD^','HEAD').decode().splitlines();need(HELPER_ALLOWED and sorted(d)==sorted('A\t'+x for x in HELPER_ALLOWED),'exact frozen helper allowlist')
    return {'parent':C,'tree':head[0].decode().split()[1],'raw_commit_sha256':digest(raw),'added_paths':sorted(d)}
def cgroup():return resource_module()['route_proof']()
def check_sample(x,start=False,reserve=0):
    need(set(FLOORS)|{'epoch'}<=set(x) and math.isfinite(x['epoch']),'resource sample schema')
    for k,v in FLOORS.items():need(type(x[k]) is int and x[k]>=(2_000_000_000 if start and k=='effectiveRam' else v)+(reserve if k=='tmp' else 0),'unchanged resource floor '+k)
def admission(v,reserve):
    need(len(v)==3,'three positives');[check_sample(x,True,reserve) for x in v];need(all(b['epoch']-a['epoch']>=8 for a,b in zip(v,v[1:])),'exact eight-second spacing')
class Resource:
    def __init__(self,work):self.work=work;self.minima=None;self.n=0
    def take(self,start=False,reserve=0):
        d={'epoch':time.time(),**resource_module()['sample'](self.work)};check_sample(d,start,reserve);self.n+=1;self.minima={k:min(d[k],self.minima[k]) for k in FLOORS} if self.minima else {k:d[k] for k in FLOORS};return d
    def admit(self,reserve):
        z=[]
        for i in range(3):
            z.append(self.take(True,reserve))
            if i!=2:time.sleep(8)
        admission(z,reserve);return z
def identity(s):return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,'size':s.st_size,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns}
def directory(p,dev):
    s=p.lstat();need(stat.S_ISDIR(s.st_mode) and s.st_uid==os.getuid() and stat.S_IMODE(s.st_mode)==0o700 and s.st_dev==dev,'private owned same device directory')
def inspect(p,cap,res,mode=0o600):
    s=anchored_stat(p);need(stat.S_ISREG(s.st_mode) and s.st_uid==os.getuid() and s.st_nlink==1 and 0<=s.st_size<=cap and (mode is None or stat.S_IMODE(s.st_mode)==mode),'exact bounded regular owned evidence');a=identity(s);h=hashlib.sha256()
    with os.fdopen(anchored_open(p),'rb') as f:
        need(identity(os.fstat(f.fileno()))==a,'nofollow actual source identity');left=s.st_size
        while left:
            res.take();b=f.read(min(CHUNK,left));need(b and len(b)<=left,'bounded exact read');left-=len(b);h.update(b)
        need(f.read(1)==b'' and identity(os.fstat(f.fileno()))==a==identity(anchored_stat(p)),'original exact identity');res.take()
    return {'bytes':s.st_size,'sha256':h.hexdigest(),'source_stat':a}
def open_read(p,st):
    f=os.fdopen(anchored_open(p),'rb')
    try:need(identity(os.fstat(f.fileno()))==st==identity(anchored_stat(p)),'actual nofollow source identity');return f
    except BaseException:f.close();raise
def read_small(p,cap,res):
    a=inspect(p,cap,res)
    with open_read(p,a['source_stat']) as f:
        res.take();b=f.read(a['bytes']+1);need(len(b)==a['bytes'] and f.read(1)==b'' and digest(b)==a['sha256'] and identity(os.fstat(f.fileno()))==a['source_stat']==identity(anchored_stat(p)),'exact raw small source');res.take();return b

def copy(dst,input,size,sha,res,original=None,ostamp=None):
    h=hashlib.sha256();n=0;other=open_read(original,ostamp) if original is not None else None
    try:
        fd=os.open(dst,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC,0o600)
        try:
            while n<size:
                res.take();b=input.read(min(CHUNK,size-n));need(b and len(b)<=size-n,'bounded exact independent restore read')
                if other is not None:need(other.read(len(b))==b,'full original-restored bytes differ')
                h.update(b);v=memoryview(b)
                while v:
                    res.take();k=os.write(fd,v);need(0<k<=len(v),'bounded restore write');n+=k;v=v[k:];res.take()
            need(n==size and h.hexdigest()==sha,'exact restored full bytes');res.take();os.fsync(fd);res.take()
            if other is not None:need(other.read(1)==b'' and identity(os.fstat(other.fileno()))==ostamp==identity(anchored_stat(original)),'unchanged exact original source')
        finally:os.close(fd)
    finally:
        if other is not None:other.close()
    a=inspect(dst,size,res);need(a['bytes']==size and a['sha256']==sha,'independent complete readback')
    if ostamp is not None:need((a['source_stat']['dev'],a['source_stat']['ino'])!=(ostamp['dev'],ostamp['ino']),'distinct new inode')
    return a

def header(n,size):
    t=tarfile.TarInfo(n);t.type=tarfile.REGTYPE;t.mode=0o600;t.size=size;t.uid=t.gid=t.mtime=0;t.uname=t.gname='';return t.tobuf(format=tarfile.USTAR_FORMAT,encoding='utf-8',errors='strict')
def save(p,v,res):
    b=canon(v);need(len(b)<=ONE_CAP,'bounded adverse receipt');res.take()
    with p.open('xb') as f:need(f.write(b)==len(b),'receipt exact write');f.flush();os.fsync(f.fileno())
    res.take()
def main():
    need(ACTIVE,'private held source only');os.umask(0o077);run,art_id,outer_sha=actual_identity();hs=helper(run['source_helper_commit']);cg=cgroup();rt=Path(os.environ['RUNNER_TEMP']).resolve(strict=True);work=rt/'saved2-exact-hosted-output';download=rt/RESTORE;directory(work,rt.stat().st_dev);directory(download,rt.stat().st_dev);r=Resource(work);r.take(True)
    original=work/INNER;verified=work/'producer-adverse-restore-exact';out=work/'producer-adverse-restore-verified.json';need(not any(os.path.lexists(p) for p in (verified,out,work/'producer-restore-verified.json')),'fresh adverse first slot only')
    sealbytes=read_small(work/'producer-adverse-seal.json',ONE_CAP,r);seal=load(sealbytes);need(seal['kind']=='ADVERSE_FIRST_SLOT_METADATA_SEALED_AWAITING_OFFICIAL_RESTORE_NO_QUALIFICATION','exact generated sealer proof');m=seal['manifest'];mb=canon(m);need(0<len(mb)<=ONE_CAP and digest(mb)==seal['manifest_sha256'],'independently reconstructed manifest')
    need(m['kind']=='ACTUAL_PRE_RUNTIME_ADVERSE_KNOWN_GENERATED_METADATA_ONLY_NONQUALIFYING' and m['basis']==BASIS and m['exact_flattened_public_proof_name_map']==PROOF_MAP and m['exact_known_producer_route_names']==sorted(ROUTE_NAMES) and m['route_file_raw_disposition_only_no_complete_route_claim'] is True and m['source_pair']=={'parent':P,'candidate':C} and m['run']==run and m['helper']==hs and m['cgroup']==cg and m['artifact_name']==ART and m['artifact_inner']==INNER and m['work_preexisted'] is True and m['no_raw_ELF_unknown_paths_or_fixture_runtime'] is True and m['no_qualification'] is True,'exact adverse-only source/run/official outcomes')
    members=m['members'];absent=m['absent_known_names'];excluded=m['excluded_known_size_cap'];need(len(NAMES)==len(set(NAMES))==119 and len(ROUTE_NAMES)==15 and m['full_known_names']==sorted(NAMES) and absent==sorted(set(absent)) and set(members)|set(absent)|set(excluded)==set(NAMES) and len(members)+len(absent) +len(excluded)==119,'known-only disjoint exact disposition')
    rawsize=0
    for n in NAMES:
        p=known_path(work,n)
        if n in members:
            e=members[n];need(inspect(p,known_member_cap(n),r)==e and rawsize+e['bytes']<=RAW_CAP,'exact original known generated raw');rawsize+=e['bytes']
        elif n in absent:need(not known_present(work,n),'actual known absence')
        else:
            s=anchored_stat(p);e=excluded[n];need(e['status']=='NOT_READ_EXCEEDS_FIXED_METADATA_CAP' and stat.S_ISREG(s.st_mode) and s.st_uid==os.getuid() and s.st_nlink==1 and stat.S_IMODE(s.st_mode)==0o600 and identity(s)==e['source_stat'] and (s.st_size>known_member_cap(n) or rawsize+s.st_size>RAW_CAP),'exact excluded known file cap not read')
    a=inspect(original,CAP,r);need(a==seal['archive'] and a['bytes']>0,'exact original archive');admission(seal['preflight'],4*CAP+rawsize+4*OVERHEAD);expanded=rawsize+len(mb);upper=a['bytes']+OVERHEAD;reserve=2*upper+a['bytes']+expanded+OVERHEAD;need(seal['transfer_reserve']=={'actual_inner_bytes':a['bytes'],'outer_upper':upper,'expanded_bytes':expanded,'reserve':reserve},'exact full transfer reserve');admission(seal['transfer_preflight'],reserve);need(type(seal['actual_samples']) is int and seal['actual_samples']>0 and all(type(seal['actual_minima'][k]) is int and seal['actual_minima'][k]>=v for k,v in FLOORS.items()),'actual source sealer active minima')
    outer=download/(ART+'.zip');need({n.name for n in download.iterdir()}=={outer.name},'only official expected raw ZIP filename');zstate=inspect(outer,upper,r,None);need(zstate['bytes']>0 and zstate['sha256']==outer_sha,'exact actual outer artifact digest')
    remaining=a['bytes']+expanded+OVERHEAD;pre=r.admit(remaining);verified.mkdir(mode=0o700);directory(verified,work.stat().st_dev)
    try:
        restored=verified/INNER
        with open_read(outer,zstate['source_stat']) as f:
            with zipfile.ZipFile(f) as z:
                infos=z.infolist();need(len(infos)==1,'only exact outer member');zi=infos[0];need(zi.filename==INNER and not zi.is_dir() and stat.S_IFMT(zi.external_attr>>16) in (0,stat.S_IFREG) and not (zi.external_attr&16) and not (zi.flag_bits&1) and zi.file_size==a['bytes'] and 0<zi.compress_size<=zstate['bytes'],'exact one regular expected archive member')
                with z.open(zi) as entry:inner=copy(restored,entry,a['bytes'],a['sha256'],r,original,a['source_stat']);need(entry.read(1)==b'','complete ZIP CRC and no excess')
            need(identity(os.fstat(f.fileno()))==zstate['source_stat']==identity(outer.lstat()),'outer exact stamps preserved')
        root=verified/'members';root.mkdir(mode=0o700);directory(root,work.stat().st_dev);rs={};tar_bytes=0
        with open_read(restored,inner['source_stat']) as f:
            with gzip.GzipFile(fileobj=f,mode='rb') as g:
                for n in sorted(members)+['producer-adverse-manifest.json']:
                    data=members.get(n);size=len(mb) if data is None else data['bytes'];r.take();need(g.read(512)==header(n,size),'exact canonical ordinary USTAR member and order')
                    if data is None:
                        raw=g.read(size);need(raw==mb,'exact archived adverse manifest');rs[n]=copy(root/n,io.BytesIO(raw),size,digest(mb),r)
                    else:rs[n]=copy(root/n,g,size,data['sha256'],r,known_path(work,n),data['source_stat'])
                    pad=(-size)%512;need(g.read(pad)==b'\0'*pad,'exact USTAR member padding');tar_bytes+=512+size+pad
                tail=1024+(-(tar_bytes+1024))%tarfile.RECORDSIZE;need(g.read(tail)==b'\0'*tail and g.read(1)==b'','exact archive terminator and full gzip CRC no extra')
            need(identity(os.fstat(f.fileno()))==inner['source_stat']==identity(restored.lstat()),'restored inner exact identity')
        need(set(rs)==set(members)|{'producer-adverse-manifest.json'} and len({(v['source_stat']['dev'],v['source_stat']['ino']) for v in rs.values()})==len(rs),'all restored metadata exact distinct inodes')
        for n,e in members.items():need(inspect(known_path(work,n),known_member_cap(n),r)==e,'original actual raw unchanged')
        for n,e in rs.items():need(inspect(root/n,known_member_cap(n),r)==e,'restored actual raw unchanged')
        need(all(not known_present(work,n) for n in absent) and all(identity(anchored_stat(known_path(work,n)))==e['source_stat'] for n,e in excluded.items()),'all known actual disposition unchanged after restore')
        need(inspect(original,CAP,r)==a and inspect(restored,CAP,r)==inner and inspect(outer,upper,r,None)==zstate and digest(read_small(work/'producer-adverse-seal.json',ONE_CAP,r))==digest(sealbytes) and cgroup()==cg,'all actual original/restore/host evidence preserved')
        save(out,{'kind':'ACTUAL_EXACT_SAME_RUN_PRODUCER_ADVERSE_METADATA_RESTORED_NONQUALIFYING','basis':BASIS,'source_pair':{'parent':P,'candidate':C},'run':run,'helper':hs,'artifact_id':art_id,'artifact_name':ART,'outer_sha256':outer_sha,'outer_bytes':zstate['bytes'],'outer_single_regular_member':INNER,'outer_member_crc32':zi.CRC,'inner_sha256':a['sha256'],'inner_bytes':a['bytes'],'manifest_sha256':digest(mb),'seal_sha256':digest(sealbytes),'independent_restored_member_count':len(rs),'actual_original_metadata_count':len(members),'absent_known_names':absent,'excluded_known_size_cap_names':sorted(excluded),'all_included_original_restored_bytes_exact':True,'independent_new_inodes':True,'restore_admission':pre,'restore_remaining_reserve':remaining,'actual_active_minima':r.minima,'actual_samples':r.n,'no_raw_ELF_or_qualification_or_runtime':True},r)
        marker={'kind':'ACTUAL_EXACT_SAME_RUN_PRODUCER_ADVERSE_RESTORED_NONQUALIFYING','basis':BASIS,'run_id':run['run_id'],'helper_commit':run['source_helper_commit'],'artifact_id':art_id,'artifact_name':ART,'outer_sha256':outer_sha,'outer_bytes':zstate['bytes'],'inner_sha256':a['sha256'],'inner_bytes':a['bytes'],'restored_metadata_members':len(rs),'actual_original_metadata_count':len(members),'receipt_sha256':digest(read_small(out,ONE_CAP,r)),'qualified':False}
        print('SAVED2_PRE_RUNTIME_ADVERSE_RESTORED',json.dumps(marker,sort_keys=True,separators=(',',':')),flush=True)
    except BaseException:
        stop=work/'producer-adverse-restore-stop.json'
        if not os.path.lexists(stop):
            try:save(stop,{'kind':'STOP_PRESERVE_OWNED_ADVERSE_PARTIAL_NO_RETRY','qualified':False,'runtime_allowed':False},r)
            except BaseException:pass
        raise
if __name__=='__main__':main()
