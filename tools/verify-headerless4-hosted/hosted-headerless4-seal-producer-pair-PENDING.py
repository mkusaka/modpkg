#!/usr/bin/env python3
"""PRIVATE held separate fresh private official Rust 1.101.0 behavioral producer-pair sealer.
No runtime/transfer; activation only after exact review and separate root GO.
"""
import hashlib,io,json,os,pathlib,shutil,stat,tarfile,time,runpy,sys
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
PAIR_KIND='ACTUAL_HOSTED_HEADERLESS4_1_101_OFFICIAL_PRIVATE_TOOLCHAIN_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM'
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
META_CAP=4_000_000
ROUTE_CAP=131072
RAW_VERSIONS={'rustc': 'e582bc0c85af96820a08c387aa34d86f27326eb54e3679012f364798ec954770', 'cargo': 'bd2b130b42ec14ace9f1fc99d33bd1602a77d7148d1929a519959bc702b42aa3'}
BINARIES={'rustc': (646312, 'f7e796f38a878f4be6f05a8cea03f77e5eee535c0a0746589d6f93d1a534526b'), 'cargo': (36719680, '94932ba64f36893d35c9045b92e0e2412dd99f2d088af9398e5e44bbb347278b')}
ENV_KEYS=('PATH', 'RUSTC', 'RUSTDOC', 'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR', 'HOME', 'TMPDIR', 'TMP', 'TEMP', 'LC_ALL', 'CARGO_BUILD_JOBS', 'CARGO_INCREMENTAL', 'CARGO_PROFILE_DEV_DEBUG', 'CARGO_PROFILE_TEST_DEBUG')
BUILD=['taskset', '-c', '0', 'cargo', '+1.101.0', 'build', '--workspace', '--locked', '--offline', '-j1']
FETCH=['taskset', '-c', '0', 'cargo', '+1.101.0', 'fetch', '--locked']
INSTALL=['rustup', 'toolchain', 'install', '1.101.0', '--profile', 'minimal', '--no-self-update']
CAP=240_000_000
ELF_CAP=96_000_000
RAW_CAP=32_000_000
FLOORS={'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}
ADMISSION_RAM=2_000_000_000
OVERHEAD=8*1024*1024
SUBJECTS={'parent':'3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09','candidate':'88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d'}
LABELS=('toolchain-install', 'stock-npm-fetch', 'parent-locked-cargo-fetch', 'candidate-locked-cargo-fetch', 'parent-stable-build', 'candidate-stable-build')
RECHECKS=('parent-before', 'parent-after', 'candidate-before', 'candidate-after')
ORIGINAL_NAMES=('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json')+tuple(k+s for k in LABELS for s in ('.resource.json','.log','.rc'))+('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','immutable/parent-mod','immutable/candidate-mod')
EXTRA_NAMES=('early-route-preflight.json','toolchain-identity.json')+tuple('toolchain-recheck-'+k+'.json' for k in RECHECKS)
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS)
NAMES=ORIGINAL_NAMES+EXTRA_NAMES+ROUTE_NAMES
ORDER=LABELS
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
    for n in range(3):
        s=active(work,reserve);need(s['effectiveRam']>=ADMISSION_RAM,'unchanged admission RAM')
        rows.append(s)
        if n!=2:time.sleep(8)
    return rows
def digest(p,work,cap):
    active(work);s=p.lstat()
    need(p.resolve(strict=True)==p and stat.S_ISREG(s.st_mode) and s.st_nlink==1 and 0<=s.st_size<=cap,'exact bounded digest source')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        need(state(os.fstat(fd))==state(s),'exact digest source identity')
        h=hashlib.sha256();left=s.st_size
        while left:
            active(work);b=os.read(fd,min(1<<20,left));need(0<len(b)<=left,'actual digest source truncated')
            h.update(b);left-=len(b);active(work)
        active(work);need(os.read(fd,1)==b'','exact sampled digest EOF');active(work)
        need(state(os.fstat(fd))==state(s)==state(p.lstat()),'exact digest source unchanged')
        return h.hexdigest()
    finally:os.close(fd)
def inspect(work,n):
    p=work/n
    need(n in NAMES,'fixed archive member only')
    if '/' in n:
        parent=p.parent
        need(parent==work/'immutable' and parent.is_dir() and not parent.is_symlink() and parent.resolve(strict=True)==parent and parent.lstat().st_dev==work.lstat().st_dev and stat.S_IMODE(parent.lstat().st_mode)==0o700,'exact private fixed member parent')
    s=p.lstat();cap=ELF_CAP if n.startswith('immutable/') else ROUTE_CAP if n.endswith('.cgroup.jsonl') else META_CAP
    mode=0o500 if n.startswith('immutable/') else 0o600
    need(p.resolve(strict=True)==p and stat.S_ISREG(s.st_mode) and s.st_nlink==1 and s.st_dev==work.lstat().st_dev and stat.S_IMODE(s.st_mode)==mode and 0<=s.st_size<=cap,'exact bounded regular sole-link evidence')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        need(state(s)==state(os.fstat(fd)),'nofollow source identity')
        h=hashlib.sha256();count=0;left=s.st_size
        while left:
            active(work);b=os.read(fd,min(1<<20,left));need(0<len(b)<=left,'actual member not truncated')
            h.update(b);count+=len(b);left-=len(b);active(work)
        active(work);need(os.read(fd,1)==b'','exact sampled member EOF');active(work)
        need(count==s.st_size and state(os.fstat(fd))==state(s) and state(p.lstat())==state(s),'exact source full bytes/stamps')
    finally:os.close(fd)
    return {'bytes':s.st_size,'sha256':h.hexdigest(),'mode':stat.S_IMODE(s.st_mode),'source_stat':state(s)}
def raw_record(work,n,members):
    # Exact fixed metadata receipt only; no new toolchain action in this sealer.
    p=work/n;m=members[n];need(m['bytes']<=(ROUTE_CAP if n.endswith('.cgroup.jsonl') else META_CAP),'actual already-capped metadata')
    with os.fdopen(os.open(p,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
        need(state(os.fstat(f.fileno()))==m['source_stat'],'exact bounded recorded source')
        buf=bytearray();left=m['bytes']
        while left:
            active(work);chunk=f.read(min(1<<20,left));need(0<len(chunk)<=left,'exact recorded metadata not truncated')
            buf.extend(chunk);left-=len(chunk);active(work)
        active(work);need(f.read(1)==b'','exact sampled metadata EOF');active(work);b=bytes(buf)
        need(len(b)==m['bytes'] and hashlib.sha256(b).hexdigest()==m['sha256'] and state(os.fstat(f.fileno()))==m['source_stat']==state(p.lstat()),'exact full recorded metadata bytes')
    active(work);return b
def json_record(work,n,members):
    return json.loads(raw_record(work,n,members))
def validate_private_toolchain_pair(work,pair,members):
    need(set(members)==set(NAMES) and len(NAMES)==42,'exact original producer archive roster')
    need(pair['kind']==PAIR_KIND and pair['behavioral_toolchain_release']=='1.101.0' and pair['actual_toolchain_basis']==BASIS and pair['source_pair_exact'] is True and pair['guard_sha256']==GUARD_SHA and pair['producer_archive_restore_REQUIRED_BEFORE_RUNTIME'] is True and pair['no_local_e5c_or_p0_or_performance_equivalence_claim'] is True and set(pair['subjects'])==set(SUBJECTS),'actual separately declared source pair basis')
    early=json_record(work,'early-route-preflight.json',members)
    initial=json_record(work,'toolchain-identity.json',members);identity=initial['identity']
    route=resource_route()['route_proof']();before=json_record(work,'source-before.json',members)
    need(early['kind']=='ACTUAL_HEADERLESS4_EARLY_STRICT_CGROUP2_ROUTE_PREFLIGHT' and early['basis']==BASIS and early['release']=='1.101.0' and early['before_any_toolchain_or_node_or_fixture_checkout'] is True and early['route']==route==before['cgroup'] and early['run']=={k:os.environ[k] for k in ('GITHUB_REPOSITORY','GITHUB_REPOSITORY_ID','GITHUB_REF','GITHUB_EVENT_NAME','GITHUB_RUN_ATTEMPT','GITHUB_JOB','GITHUB_RUN_ID','GITHUB_SHA')},'actual early strict route/source preflight')
    need(early['helper']['commit']==before['helper_commit']==os.environ['GITHUB_SHA'] and early['helper']['direct_parent']==SUBJECTS['candidate'] and early['helper']['direct_parent_tree']=='1cbdf930510137a31dce6a8a078fc4fbba8fbdf592ea1881c371b8c963a44516' and early['helper']['added_paths']==before['helper_added_paths'] and early['helper']['unchanged_product_leaf_count']==2058 and early['helper']['total_leaf_count']==2058+len(before['helper_added_paths']) and before['helper_raw_tree_proof']==early['helper'] and before['early_route_preflight_sha256']==members['early-route-preflight.json']['sha256'] and before['python_identity']==early['python_identity'],'exact early helper source scope')
    need(all(type(early['initial'][k]) is int and early['initial'][k]>=v for k,v in {'effectiveRam':ADMISSION_RAM,'tmp':FLOORS['tmp'],'shm':FLOORS['shm']}.items()),'exact early original normal floor')
    identity_sha=hashlib.sha256((json.dumps(identity,sort_keys=True,indent=2)+'\n').encode()).hexdigest()
    need(initial['kind']=='ACTUAL_HOSTED_HEADERLESS4_PRIVATE_OFFICIAL_RUST101_TOOLCHAIN_IDENTITY' and initial['basis']==BASIS and initial['release']=='1.101.0' and initial['route']==identity['route']==route and initial['identity_sha256']==identity_sha==pair['actual_verified_host_toolchain_identity_sha256'],'exact initial stable installed toolchain identity')
    need(members['early-route-preflight.json']['sha256']==pair['early_route_preflight_sha256'] and members['toolchain-identity.json']['sha256']==pair['actual_toolchain_identity_receipt_sha256'],'exact early and installed identity receipt references')
    need(identity['kind']=='ACTUAL_PRIVATE_OFFICIAL_RUST101_STABLE_HOST_IDENTITY' and identity['basis']==BASIS and identity['release']=='1.101.0' and identity['actual_host']['python_identity']==early['python_identity'] and identity['actual_host']['affinity']==before['affinity'] and 0 in before['affinity'] and identity['actual_host']['system']=='Linux' and identity['actual_host']['machine']=='x86_64','actual same unprivileged runner and selected Python')
    env=identity['actual_controlled_compiler_environment'];need(env==pair['actual_controlled_compiler_environment'] and set(env)==set(ENV_KEYS),'exact stable controlled compiler environment')
    node=P(shutil.which('node') or '').resolve(strict=True)
    expected_path=os.pathsep.join((str(node.parent),str(P(identity['actual_rustup_manager']['path']).parent),str(P(sys.executable).parent),'/usr/bin','/bin'))
    need(env['PATH']==expected_path,'exact fixed original private compiler PATH')
    sysroot=work/'rustup'/'toolchains'/'1.101.0-x86_64-unknown-linux-gnu'
    need(identity['private_home']==env['HOME']==str(work/'home') and identity['private_cargo_home']==env['CARGO_HOME']==str(work/'cargo') and identity['private_rustup_home']==env['RUSTUP_HOME']==str(work/'rustup') and identity['actual_sysroot']==str(sysroot) and env['CARGO_TARGET_DIR']==str(work/'target') and all(env[k]==env['HOME'] for k in ('TMPDIR','TMP','TEMP')) and env['LC_ALL']=='C.UTF-8' and all(env[k]=='0' for k in ('CARGO_INCREMENTAL','CARGO_PROFILE_DEV_DEBUG','CARGO_PROFILE_TEST_DEBUG')) and env['CARGO_BUILD_JOBS']=='1','private homes and original stable debug profile')
    bins=identity['actual_binaries'];need(set(bins)=={'cargo','rustc','rustdoc'} and env['RUSTC']==str(sysroot/'bin/rustc') and env['RUSTDOC']==str(sysroot/'bin/rustdoc'),'exact direct verified compiler paths')
    for k,q in bins.items():
        need(q['path']==str(sysroot/'bin'/k) and q['raw_shim_version_stdout']==q['raw_version_stdout'] and hashlib.sha256(q['raw_version_stdout'].encode()).hexdigest()==q['version_stdout_sha256'],'actual shim/direct version equality and private path')
        if k in BINARIES:
            size,digest=BINARIES[k]
            need(q['file']['size']==size and q['file']['sha256']==digest and q['version_stdout_sha256']==RAW_VERSIONS[k] and hashlib.sha256(raw_record(work,k+'-version.log',members)).hexdigest()==RAW_VERSIONS[k],'exact official compiler binary and version pins')
        else:
            need(all(x in q['raw_version_stdout'] for x in ('commit-hash: 4fe83d837d4fb63f0c49e9bf5c74ea07cb8ced25\n','host: x86_64-unknown-linux-gnu\n','release: 1.101.0\n')),'same actual rustdoc release')
    commands={'toolchain-install':INSTALL,'stock-npm-fetch':['taskset','-c','0','curl','--fail','--silent','--show-error','--location','--proto','=https','--proto-redir','=https','--max-time','120','--max-filesize','3072353','--output',str(work/'npm-12.2.3.tgz'),'https://registry.npmjs.org/npm/-/npm-12.2.3.tgz'],'parent-locked-cargo-fetch':FETCH,'candidate-locked-cargo-fetch':FETCH,'parent-stable-build':BUILD,'candidate-stable-build':BUILD}
    need(pair['actual_direct_build_command']==BUILD and set(commands)==set(ORDER) and len(ORDER)==6,'exact original guarded producer commands')
    guards={'toolchain-install':pair['actual_toolchain_install_guard'],'stock-npm-fetch':pair['stock_fetch_guard'],**{k+'-locked-cargo-fetch':pair['locked_prep'][k] for k in SUBJECTS},**{k+'-stable-build':v['guard'] for k,v in pair['subjects'].items()}}
    need(initial['toolchain_install_guard']==guards['toolchain-install'] and set(pair['locked_prep'])==set(SUBJECTS),'exact initial install and locked fetch receipts')
    intervals={};prior=None
    for label in ORDER:
        raw=json_record(work,label+'.resource.json',members);log=raw_record(work,label+'.log',members);route_raw=raw_record(work,label+'.cgroup.jsonl',members)
        need(raw_record(work,label+'.rc',members)==b'0\n' and raw['kind']=='post-reset recovered gate' and raw['label']==label and raw['command']==commands[label] and raw['exit']==0 and raw['status']=='PASS' and raw['guard_stop'] is None and raw['owned_leader_exited'] is True and raw['compiler_started'] is True,'exact original guard command/terminal')
        pre=raw['preflight'];need(len(pre)==3 and all(v['effectiveRam']>=ADMISSION_RAM and v['tmp']>=FLOORS['tmp'] and v['shm']>=FLOORS['shm'] for v in pre) and all(b['epoch']-a['epoch']>=8 for a,b in zip(pre,pre[1:])) and all(raw['minima'][k]>=v for k,v in FLOORS.items()),'unchanged actual guard floors')
        need((prior is None or pre[0]['epoch']>=prior-0.001) and raw['elapsed_s']>0,'actual exact serial producer guards');prior=pre[-1]['epoch']+raw['elapsed_s'];intervals[label]=(pre[0]['epoch'],prior)
        lines=log.splitlines();need([json.loads(x[len(b'RESOURCE_ADMISSION '):]) for x in lines if x.startswith(b'RESOURCE_ADMISSION ')]==pre and [json.loads(x[len(b'RESOURCE_RECEIPT '):]) for x in lines if x.startswith(b'RESOURCE_RECEIPT ')]==[raw],'actual raw original guard log equality')
        need(route_raw.endswith(b'\n') and [json.loads(x) for x in route_raw.splitlines()]==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':route},{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':route,'guard_outer_rc':0}],'exact independently archived actual before/after cgroup2 route')
        need(guards[label]=={'guard_sha256':members[label+'.resource.json']['sha256'],'log_sha256':members[label+'.log']['sha256'],'rc':0,'minima':raw['minima'],'actual_elapsed_s_not_performance_claim':raw['elapsed_s'],'actual_cgroup_route_sibling_sha256':members[label+'.cgroup.jsonl']['sha256'],'actual_cgroup_route_before_after_equal':True},'exact producer raw guard and route references')
    rechecks=pair['actual_toolchain_rechecks'];need(set(rechecks)==set(RECHECKS),'exact four original-toolchain rechecks')
    for k in RECHECKS:
        n='toolchain-recheck-'+k+'.json';r=json_record(work,n,members)
        need(rechecks[k]=={'receipt_sha256':members[n]['sha256'],'identity_sha256':identity_sha} and r['kind']=='ACTUAL_HOSTED_HEADERLESS4_PRIVATE_RUST101_TOOLCHAIN_RECHECK' and r['basis']==BASIS and r['release']=='1.101.0' and r['label']==k and r['initial_identity_sha256']==r['identity_sha256']==identity_sha and r['identity']==identity and r['route']==route,'exact four recorded unchanged live toolchain identities')
        for q in (r['resource_before'],r['resource_after']):need(all(q[x]>=v for x,v in FLOORS.items()),'actual recheck active floor')
        a,b=r['resource_before']['epoch'],r['resource_after']['epoch'];start,end=intervals[k.split('-')[0]+'-stable-build']
        need(a<=b and (b<=start if k.endswith('-before') else a>=end-0.001),'exact recheck relative to its guarded producer')
    need(resource_route()['route_proof']()==route,'actual same live strict route during archived producer validation')
    return {'actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.101.0','actual_toolchain_identity_receipt_sha256':pair['actual_toolchain_identity_receipt_sha256'],'actual_verified_host_toolchain_identity_sha256':identity_sha,'toolchain_recheck_sha256':{k:v['receipt_sha256'] for k,v in sorted(rechecks.items())},'actual_toolchain_install_guard':guards['toolchain-install'],'early_route_preflight_sha256':pair['early_route_preflight_sha256'],'no_local_e5c_or_p0_or_performance_equivalence_claim':True}

def exact_json_file(path,body):
    with path.open('xb') as out:
        out.write((json.dumps(body,sort_keys=True,indent=2)+'\n').encode());out.flush();os.fsync(out.fileno())
class BoundedWriter:
    def __init__(self,f,work):
        self.f=f;self.work=work;self.total=0;self.max=0;self.samples=[]
    def write(self,b):
        need(self.total+len(b)<=CAP,'producer archive cap')
        s=active(self.work)
        n=self.f.write(b);need(n==len(b),'archive short write')
        self.total+=n
        self.max=max(self.max,len(b))
        if self.total//(1<<20)>(self.total-len(b))//(1<<20):self.samples.append({'produced':self.total,**s})
        active(self.work)
        return n
def info(n,m,mode):
    x=tarfile.TarInfo(n);x.type=tarfile.REGTYPE;x.size=m;x.mode=mode;x.uid=x.gid=x.mtime=0;x.uname=x.gname=''
    return x
def main():
    need(ACTIVE,'source-only pending final reviewed activation; no execution')
    need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']=='external-headerless4-exact','exact separate official run scope')
    os.umask(0o077)
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True)
    work=rt/'headerless4-exact-hosted-output'; restore=rt/'headerless4-exact-hosted-producer-restore'
    need(work.is_dir() and not work.is_symlink() and stat.S_IMODE(work.stat().st_mode)==0o700 and work.stat().st_dev==rt.stat().st_dev,'actual monitored private work root')
    need(not restore.exists(),'restore path already exists')
    path=work/'producers.tar.gz'; summary=work/'producer-seal.json'
    need(not path.exists() and not summary.exists(),'no overwrite')
    need(len(ORIGINAL_NAMES)==30 and len(EXTRA_NAMES)==6 and len(ROUTE_NAMES)==6 and len(NAMES)==len(set(NAMES))==42,'exact fixed new metadata-only member scope')
    members={n:inspect(work,n) for n in NAMES}
    pair=json_record(work,'producer-pair.json',members)
    proof=validate_private_toolchain_pair(work,pair,members)
    need(sum(members[n]['bytes'] for n in NAMES if not n.startswith('immutable/'))<=RAW_CAP,'metadata cap')
    for k in SUBJECTS:
        n='immutable/'+k+'-mod';m=members[n];actual=pair['subjects'][k]
        need(actual['source']['commit']==SUBJECTS[k] and actual['immutable_relative_path']==n,'source pair actual')
        need(m['bytes']<=ELF_CAP and m['bytes']>0 and m['sha256']==actual['immutable']['sha256'] and m['source_stat']=={x:actual['immutable'][x] for x in m['source_stat']} and m['mode']==0o500,'exact immutable member')
    need(members['immutable/parent-mod']['sha256']!=members['immutable/candidate-mod']['sha256'],'distinct source producer bytes')
    expanded_member_bytes=sum(m['bytes'] for m in members.values())
    pre=admission(work,4*CAP+expanded_member_bytes+4*OVERHEAD)
    manifest={'kind':'EXACT_HOSTED_HEADERLESS4_PRODUCER_PAIR_ARCHIVE_BEFORE_RUNTIME','source_pair':SUBJECTS,'members':members,'no_fixture_runtime_claim':True,'not_local_e5c_ELF_custody':True,'behavioral_toolchain_proof':proof,'no_raw_toolchain_cache_or_component_bodies':True}
    mb=(json.dumps(manifest,sort_keys=True,indent=2)+'\n').encode()
    need(len(mb)<=1_000_000,'manifest cap')
    ok=False
    try:
        with path.open('xb') as out:
            bw=BoundedWriter(out,work)
            with tarfile.open(fileobj=bw,mode='w|gz',format=tarfile.USTAR_FORMAT) as t:
                for n in NAMES:
                    p=work/n; m=members[n]
                    with os.fdopen(os.open(p,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
                        need(state(os.fstat(f.fileno()))==m['source_stat'],'source exact immediately before archive member')
                        t.addfile(info(n,m['bytes'],m['mode']),f)
                        need(state(os.fstat(f.fileno()))==m['source_stat'],'source exactly preserved during member')
                    need(inspect(work,n)==m,'source exact after member')
                t.addfile(info('producer-manifest.json',len(mb),0o600),io.BytesIO(mb))
            active(work);out.flush();os.fsync(out.fileno());active(work)
        need(path.stat().st_size==bw.total and bw.total<=CAP,'sealed bounded archive exact bytes')
        with tarfile.open(path,'r:gz') as t:
            roster=t.getmembers();need(len(roster)==43 and {x.name for x in roster}==set(NAMES)|{'producer-manifest.json'} and all(x.isfile() for x in roster),'exact closed regular archive')
            need(t.extractfile('producer-manifest.json').read()==mb,'exact manifest bytes')
            for n in NAMES:
                x=t.getmember(n);m=members[n];f=t.extractfile(x)
                need(x.size==m['bytes'] and stat.S_IMODE(x.mode)==m['mode'] and hashlib.file_digest(f,'sha256').hexdigest()==m['sha256'],'exact archive member')
        need(all(inspect(work,n)==members[n] for n in NAMES),'all immutable and evidence originals preserved')
        # Fresh separate directory, transfer capacity and actual size measured
        # BEFORE the official same-run action. Never access any other artifacts.
        inner_bytes=path.stat().st_size
        raw_outer_upper=inner_bytes+OVERHEAD
        expanded_actual=expanded_member_bytes+len(mb)
        # Account independently for upload staging and downloaded outer
        # ZIPs, restored inner gzip, fully expanded all members, and extra
        # bounded overhead above the unchanged original work disk floor.
        transfer_reserve=2*raw_outer_upper+inner_bytes+expanded_actual+OVERHEAD
        transfer=admission(work,transfer_reserve)
        restore.mkdir(mode=0o700)
        need(not any(restore.iterdir()) and restore.stat().st_dev==work.stat().st_dev,'fresh private restore directory')
        exact_json_file(summary,{'kind':'EXACT_HOSTED_PRODUCER_PAIR_SEALED_PRE_RUNTIME_AWAITING_OFFICIAL_SAME_RUN_RESTORE','archive_relative':'producers.tar.gz','archive_bytes':path.stat().st_size,'archive_sha256':digest(path,work,CAP),'manifest_sha256':hashlib.sha256(mb).hexdigest(),'archive_members':43,'all_exact_member_bytes':True,'source_pair':SUBJECTS,'preflight':pre,'bounded_writer_samples':bw.samples,'transfer_preflight':transfer,'transfer_reserve':{'actual_inner_bytes':inner_bytes,'each_raw_outer_upper_bound':raw_outer_upper,'expanded_all_members_and_manifest':expanded_actual,'additional_overhead':OVERHEAD,'required_free_above_original_floor':transfer_reserve},'original_members':members,'originals_preserved':True,'behavioral_toolchain_proof':proof,'no_raw_toolchain_cache_or_component_bodies':True,'runtime_blocked_until_independent_official_restore':True})
        ok=True
    finally:
        if not ok:
            stop=work/'producer-seal-stop.json'
            if not stop.exists():exact_json_file(stop,{'kind':'STOP_PRESERVE_OWNED_PARTIAL_NO_RETRY','archive_created':path.exists(),'actual_partial_bytes':path.stat().st_size if path.exists() else 0,'runtime_allowed':False})
if __name__=='__main__':main()
