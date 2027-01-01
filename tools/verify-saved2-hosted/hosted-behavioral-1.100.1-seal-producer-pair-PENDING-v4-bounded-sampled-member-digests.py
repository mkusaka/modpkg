#!/usr/bin/env python3
"""PRIVATE held separate authenticated cached Rust 1.100.1 behavioral producer-pair sealer.
No runtime/transfer; activation only after exact review and separate root GO.
"""
import hashlib,io,json,os,pathlib,shutil,stat,tarfile,time,runpy,sys
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_AUTHENTICATED_CACHED_STABLE_1_100_1'
BRANCH='refs/heads/verify/prune-saved2-runtime-3850031d-rust1001'
PAIR_KIND='ACTUAL_HOSTED_BEHAVIORAL_1_100_1_STABLE_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM'
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
CACHE_CAP=8*1024*1024
META_CAP=4_000_000
ROUTE_CAP=131072
CACHE_INPUT_NAME='hosted-behavioral-1.100.1-authenticated-cache-input-PENDING-v6-bounded-sampled-input.py'
CACHE_INPUT_SHA='1a29116ce2e31dda09a0b4157efc1a2790304b56fc92e091910dadc9fc88b079'
LABELS=('stock-npm-fetch','locked-cargo-fetch','parent-stable-build','candidate-stable-build')
CACHE_NAMES=('toolchain-cache-discovery.json',)
PROOF_NAMES=('channel-rust-1.100.1.toml','channel-rust-1.100.1.toml.sha256','channel-rust-1.100.1.toml.asc','rust-key.gpg.ascii','rust-release-keyring.gpg','gpg-status.txt','gpg-stderr.txt','toolchain-release-metadata.json')
RECHECKS=('parent-before','parent-after','candidate-before','candidate-after')
TOOLCHAIN_GUARDS=('toolchain-release-metadata','toolchain-fetch-rustc','toolchain-fetch-cargo','toolchain-fetch-rust-std','toolchain-fetch-clippy-preview','toolchain-fetch-rustfmt-preview','toolchain-cache-compare')
RECHECK_GUARDS=tuple('toolchain-cache-recheck-'+k for k in RECHECKS)
CAP=240_000_000
ELF_CAP=96_000_000
RAW_CAP=32_000_000
FLOORS={'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}
ADMISSION_RAM=2_000_000_000
OVERHEAD=8*1024*1024
SUBJECTS={'parent':'206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16','candidate':'3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09'}
ORIGINAL_NAMES=('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json')+tuple(k+s for k in ('stock-npm-fetch','locked-cargo-fetch','parent-stable-build','candidate-stable-build') for s in ('.resource.json','.log','.rc'))+('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','immutable/parent-mod','immutable/candidate-mod')
EXTRA_NAMES=CACHE_NAMES+tuple('toolchain-proof/'+n for n in PROOF_NAMES)+('toolchain-cache-verified.json',)+tuple(k+'.json' for k in RECHECK_GUARDS)+tuple(k+s for k in TOOLCHAIN_GUARDS+RECHECK_GUARDS for s in ('.resource.json','.log','.rc'))
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS+TOOLCHAIN_GUARDS+RECHECK_GUARDS)
NAMES=ORIGINAL_NAMES+EXTRA_NAMES+ROUTE_NAMES
ORDER=TOOLCHAIN_GUARDS+('stock-npm-fetch','locked-cargo-fetch',RECHECK_GUARDS[0],'parent-stable-build',RECHECK_GUARDS[1],RECHECK_GUARDS[2],'candidate-stable-build',RECHECK_GUARDS[3])
def need(c,m):
    if not c:raise RuntimeError(m)
def state(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns,'size':s.st_size}
RESOURCE_ROUTE_ROOT=P(__file__).resolve().parent
RESOURCE_ROUTE_NAME='behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py'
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
        need(parent in (work/'immutable',work/'toolchain-proof') and parent.is_dir() and not parent.is_symlink() and parent.resolve(strict=True)==parent and parent.lstat().st_dev==work.lstat().st_dev and stat.S_IMODE(parent.lstat().st_mode)==0o700,'exact private fixed member parent')
    s=p.lstat();cap=ELF_CAP if n.startswith('immutable/') else CACHE_CAP if n=='toolchain-cache-verified.json' else ROUTE_CAP if n.endswith('.cgroup.jsonl') else META_CAP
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
    p=work/n;m=members[n];need(m['bytes']<=(CACHE_CAP if n=='toolchain-cache-verified.json' else ROUTE_CAP if n.endswith('.cgroup.jsonl') else META_CAP),'actual already-capped metadata')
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
def validate_behavioral_pair(work,pair,members):
    need(pair['kind']==PAIR_KIND and pair['behavioral_toolchain_release']=='1.100.1' and pair['actual_toolchain_basis']==BASIS and pair['source_pair_exact'] is True and pair['guard_sha256']==GUARD_SHA and pair['producer_archive_restore_REQUIRED_BEFORE_RUNTIME'] is True and pair['no_local_1_101_or_e5c_or_p0_or_performance_equivalence_claim'] is True and set(pair['subjects'])==set(SUBJECTS),'actual separately declared pair/source basis')
    cache=json_record(work,'toolchain-cache-verified.json',members)
    closure=cache['actual_authenticated_cache_closure'];identity=cache['actual_verified_host_toolchain_identity'];actual=identity['actual_cached_binaries'];host_sha=hashlib.sha256((json.dumps(identity,sort_keys=True,indent=2)+'\n').encode()).hexdigest()
    cache_sha=members['toolchain-cache-verified.json']['sha256'];closure_sha=closure['closure_sha256']
    need(hashlib.sha256(json.dumps(closure['cache_closure'],sort_keys=True,separators=(',',':'),ensure_ascii=True).encode()).hexdigest()==closure_sha,'exact canonical stable closure digest')
    need(cache['kind']=='ACTUAL_AUTHENTICATED_HOSTED_BEHAVIORAL_1_100_1_CACHE_VERIFICATION' and cache['basis']==identity['basis']==closure['basis']==BASIS and closure['all_authenticated_runtime_bearing_cache_files_exact'] is True and cache['actual_compiler_component_archive_bodies_retained_private_not_artifact'] is True and cache['no_installer_or_cache_write'] is True and cache['no_local_1_101_or_p0_or_performance_claim'] is True,'actual full authenticated selected cache proof')
    need(pair['actual_cache_verification_sha256']==cache_sha and pair['actual_cache_closure_sha256']==closure_sha and pair['actual_verified_host_toolchain_identity_sha256']==host_sha and cache['actual_discovery_sha256']==members['toolchain-cache-discovery.json']['sha256'] and cache['actual_official_metadata_sha256']==members['toolchain-proof/toolchain-release-metadata.json']['sha256'],'exact actual proof references')
    need(set(actual)=={'cargo','rustc','rustdoc'} and all(P(actual[k]['path'])==P(identity['actual_sysroot'])/'bin'/k and P(actual[k]['path']).is_absolute() for k in actual),'exact distinct absolute cached compiler paths')
    cmd=['taskset','-c','0',actual['cargo']['path'],'build','--workspace','--locked','--offline','-j1']
    env=pair['actual_controlled_compiler_environment']
    need(pair['actual_direct_build_command']==cmd and env['RUSTC']==actual['rustc']['path'] and env['RUSTDOC']==actual['rustdoc']['path'] and env['PATH'].split(os.pathsep)[0]==str(P(identity['actual_sysroot'])/'bin') and all(env[k]==v for k,v in {'CARGO_BUILD_JOBS':'1','CARGO_INCREMENTAL':'0','CARGO_PROFILE_DEV_DEBUG':'0','CARGO_PROFILE_TEST_DEBUG':'0'}.items()),'same actual verified direct compiler/workspace profile')
    need(raw_record(work,'cargo-version.log',members)==actual['cargo']['raw_version_stdout'].encode() and raw_record(work,'rustc-version.log',members)==actual['rustc']['raw_version_stdout'].encode(),'exact actual direct compiler raw version bytes')
    guards=pair['actual_toolchain_guard_stages'];rechecks=pair['actual_toolchain_rechecks']
    need(set(guards)==set(TOOLCHAIN_GUARDS) and set(rechecks)==set(RECHECKS),'exact 7 prep + four cache recheck groups')
    all_guards={**guards,**{'toolchain-cache-recheck-'+k:v['guard'] for k,v in rechecks.items()},'locked-cargo-fetch':pair['locked_prep'],**{k+'-stable-build':v['guard'] for k,v in pair['subjects'].items()}}
    need(set(ORDER)==set(LABELS+TOOLCHAIN_GUARDS+RECHECK_GUARDS) and len(ORDER)==15 and set(all_guards)==set(ORDER)-{'stock-npm-fetch'},'exact all fifteen guarded producer stages')
    route=resource_route()['route_proof']();need(json_record(work,'source-before.json',members)['cgroup']==route,'actual before/live cgroup2 route')
    input_path=P(__file__).resolve().parent/CACHE_INPUT_NAME
    need(input_path.resolve(strict=True)==input_path and digest(input_path,work,1_000_000)==CACHE_INPUT_SHA,'exact separate source-only cached input helper')
    cache_input=runpy.run_path(str(input_path));need(cache_input['BASIS']==BASIS and cache_input['GUARD_SHA']==GUARD_SHA,'actual exact cache input basis/guard')
    py=['taskset','-c','0',sys.executable,'-B',str(input_path)]
    commands={'toolchain-release-metadata':py+['metadata',str(work)],'toolchain-cache-compare':py+['compare',str(work)],
              **{'toolchain-cache-recheck-'+k:py+['recheck',str(work),k] for k in RECHECKS},
              **{'toolchain-fetch-'+k:['taskset','-c','0','curl','--fail','--silent','--show-error','--proto','=https','--proto-redir','=https','--max-time','180','--max-filesize',str(n),'--output',str(work/'toolchain-archives'/fn),cache_input['BASE']+fn] for k,(fn,n,h,v) in cache_input['COMPONENTS'].items()},
              'stock-npm-fetch':['taskset','-c','0','curl','--fail','--silent','--show-error','--location','--proto','=https','--proto-redir','=https','--max-time','120','--max-filesize','3072353','--output',str(work/'npm-12.2.3.tgz'),'https://registry.npmjs.org/npm/-/npm-12.2.3.tgz'],
              'locked-cargo-fetch':['taskset','-c','0',actual['cargo']['path'],'fetch','--locked'],'parent-stable-build':cmd,'candidate-stable-build':cmd}
    need(set(commands)==set(ORDER),'exact independently reconstructed 15 commands')
    prior=0
    for label in ORDER:
        raw=json_record(work,label+'.resource.json',members);log=raw_record(work,label+'.log',members);route_raw=raw_record(work,label+'.cgroup.jsonl',members)
        need(raw_record(work,label+'.rc',members)==b'0\n' and raw['kind']=='post-reset recovered gate' and raw['label']==label and raw['command']==commands[label] and raw['exit']==0 and raw['status']=='PASS' and raw['guard_stop'] is None and raw['owned_leader_exited'] is True and raw['compiler_started'] is True,'exact original guard command/terminal')
        pre=raw['preflight'];need(len(pre)==3 and all(v['effectiveRam']>=ADMISSION_RAM and v['tmp']>=FLOORS['tmp'] and v['shm']>=FLOORS['shm'] for v in pre) and all(b['epoch']-a['epoch']>=8 for a,b in zip(pre,pre[1:])) and all(raw['minima'][k]>=v for k,v in FLOORS.items()),'unchanged actual guard floors')
        need(pre[0]['epoch']>=prior and raw['elapsed_s']>0,'actual exact serial producer guards');prior=pre[-1]['epoch']+raw['elapsed_s']
        lines=log.splitlines();need([json.loads(x[len(b'RESOURCE_ADMISSION '):]) for x in lines if x.startswith(b'RESOURCE_ADMISSION ')]==pre and [json.loads(x[len(b'RESOURCE_RECEIPT '):]) for x in lines if x.startswith(b'RESOURCE_RECEIPT ')]==[raw],'actual raw original guard log equality')
        need(route_raw.endswith(b'\n') and [json.loads(x) for x in route_raw.splitlines()]==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':route},{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':route,'guard_outer_rc':0}],'exact independently archived actual before/after cgroup2 route')
        if label in all_guards:
            g=all_guards[label];need(g=={'guard_sha256':members[label+'.resource.json']['sha256'],'log_sha256':members[label+'.log']['sha256'],'rc':0,'minima':raw['minima'],'actual_elapsed_s_not_performance_claim':raw['elapsed_s'],'actual_cgroup_route_sibling_sha256':members[label+'.cgroup.jsonl']['sha256'],'actual_cgroup_route_before_after_equal':True},'exact producer pair raw guard/route references')
    need(resource_route()['route_proof']()==route,'actual live cgroup2 route preserved through read-only producer sealing validation')
    for k,v in rechecks.items():
        n='toolchain-cache-recheck-'+k+'.json';r=json_record(work,n,members);q=r['closure_recheck']
        need(v['receipt_sha256']==members[n]['sha256'] and r['kind']=='ACTUAL_FULL_AUTHENTICATED_CACHE_CLOSURE_RECHECK' and r['basis']==BASIS and r['stage']==k and r['initial_cache_verification_sha256']==cache_sha and r['actual_same_host_toolchain_identity_sha256']==host_sha and r['no_cache_mutation_or_install'] is True and q['closure_sha256']==closure_sha and q['source_stamps_unchanged'] is True and q['all_authenticated_runtime_bearing_cache_files_exact'] is True,'actual same full cache and toolchain recheck')
    return {'actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.100.1','actual_cache_verification_sha256':cache_sha,'actual_cache_closure_sha256':closure_sha,'actual_verified_host_toolchain_identity_sha256':host_sha,'toolchain_recheck_sha256':{k:v['receipt_sha256'] for k,v in sorted(rechecks.items())},'no_local_1_101_or_e5c_or_p0_or_performance_equivalence_claim':True}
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
    need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']=='external-saved2-exact','exact separate official run scope')
    os.umask(0o077)
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True)
    work=rt/'saved2-exact-hosted-output'; restore=rt/'saved2-exact-hosted-producer-restore'
    need(work.is_dir() and not work.is_symlink() and stat.S_IMODE(work.stat().st_mode)==0o700 and work.stat().st_dev==rt.stat().st_dev,'actual monitored private work root')
    need(not restore.exists(),'restore path already exists')
    path=work/'producers.tar.gz'; summary=work/'producer-seal.json'
    need(not path.exists() and not summary.exists(),'no overwrite')
    need(len(ORIGINAL_NAMES)==24 and len(EXTRA_NAMES)==47 and len(ROUTE_NAMES)==15 and len(NAMES)==len(set(NAMES))==86,'exact fixed new metadata-only member scope')
    members={n:inspect(work,n) for n in NAMES}
    pair=json_record(work,'producer-pair.json',members)
    proof=validate_behavioral_pair(work,pair,members)
    need(sum(members[n]['bytes'] for n in NAMES if not n.startswith('immutable/'))<=RAW_CAP,'metadata cap')
    for k in SUBJECTS:
        n='immutable/'+k+'-mod';m=members[n];actual=pair['subjects'][k]
        need(actual['source']['commit']==SUBJECTS[k] and actual['immutable_relative_path']==n,'source pair actual')
        need(m['bytes']<=ELF_CAP and m['bytes']>0 and m['sha256']==actual['immutable']['sha256'] and m['source_stat']=={x:actual['immutable'][x] for x in m['source_stat']} and m['mode']==0o500,'exact immutable member')
    need(members['immutable/parent-mod']['sha256']!=members['immutable/candidate-mod']['sha256'],'distinct source producer bytes')
    expanded_member_bytes=sum(m['bytes'] for m in members.values())
    pre=admission(work,4*CAP+expanded_member_bytes+4*OVERHEAD)
    manifest={'kind':'EXACT_HOSTED_SAVED2_PRODUCER_PAIR_ARCHIVE_BEFORE_RUNTIME','source_pair':SUBJECTS,'members':members,'no_fixture_runtime_claim':True,'not_local_e5c_ELF_custody':True,'behavioral_toolchain_proof':proof,'no_duplicate_component_archive_bodies':True}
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
            roster=t.getmembers();need(len(roster)==87 and {x.name for x in roster}==set(NAMES)|{'producer-manifest.json'} and all(x.isfile() for x in roster),'exact closed regular archive')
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
        exact_json_file(summary,{'kind':'EXACT_HOSTED_PRODUCER_PAIR_SEALED_PRE_RUNTIME_AWAITING_OFFICIAL_SAME_RUN_RESTORE','archive_relative':'producers.tar.gz','archive_bytes':path.stat().st_size,'archive_sha256':digest(path,work,CAP),'manifest_sha256':hashlib.sha256(mb).hexdigest(),'archive_members':87,'all_exact_member_bytes':True,'source_pair':SUBJECTS,'preflight':pre,'bounded_writer_samples':bw.samples,'transfer_preflight':transfer,'transfer_reserve':{'actual_inner_bytes':inner_bytes,'each_raw_outer_upper_bound':raw_outer_upper,'expanded_all_members_and_manifest':expanded_actual,'additional_overhead':OVERHEAD,'required_free_above_original_floor':transfer_reserve},'original_members':members,'originals_preserved':True,'behavioral_toolchain_proof':proof,'no_duplicate_component_archive_bodies':True,'runtime_blocked_until_independent_official_restore':True})
        ok=True
    finally:
        if not ok:
            stop=work/'producer-seal-stop.json'
            if not stop.exists():exact_json_file(stop,{'kind':'STOP_PRESERVE_OWNED_PARTIAL_NO_RETRY','archive_created':path.exists(),'actual_partial_bytes':path.stat().st_size if path.exists() else 0,'runtime_allowed':False})
if __name__=='__main__':main()
