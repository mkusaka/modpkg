#!/usr/bin/env python3
"""Private source-only held verification-only official Rust cache input controller.
Separate hosted behavioral 1.100.1 basis; never install, update, or extract.
Only read-only manager/version/metadata probes before authenticated cache verification; no build or product execution.
"""
import hashlib,json,os,pathlib,re,runpy,selectors,shutil,signal,stat,subprocess,sys,time,tomllib
P=pathlib.Path
HERE=P(__file__).resolve().parent
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_AUTHENTICATED_CACHED_STABLE_1_100_1'
REPO='mkusaka/modpkg';REPO_ID='1512940140'
SLOT='stable-x86_64-unknown-linux-gnu'
TARGET='x86_64-unknown-linux-gnu'
RUST_COMMIT='20ddd01716a87c0fcf06ae4752d85a4abc15bcdf'
CARGO_COMMIT='3acc79c0c841844675bc53a605922dbfc441e750'
RELEASE_DATE='2026-11-27'
SIGNER='108F66205EAEB0AAA8DD5E1C85AB96E6FA1BE5FE'
MANIFEST_SHA='5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273'
# Exact source installer semantics for these two predeclared versions;
# future actual route/source comparison must be independently reviewed.
RUSTUP_RELEASES={'1.29.3':'edbc831cec44dc2858a4a4dce768c74361d027dc','1.29.4':'373310ae71a2ec150a7f14f039c244fbfec90cb3'}
META={
 'channel-rust-1.100.1.toml':('https://static.rust-lang.org/dist/channel-rust-1.100.1.toml',893976,MANIFEST_SHA),
 'channel-rust-1.100.1.toml.sha256':('https://static.rust-lang.org/dist/channel-rust-1.100.1.toml.sha256',92,'753fc34bc4b9e3d9aae7e75e2d6fb988b37408dd29e40e6abe854d7038f7009a'),
 'channel-rust-1.100.1.toml.asc':('https://static.rust-lang.org/dist/channel-rust-1.100.1.toml.asc',801,'b100f300f29edd54e4d4382497eb260f92ac4c6cc84beabceb1a6867dfa8cdca'),
 'rust-key.gpg.ascii':('https://static.rust-lang.org/rust-key.gpg.ascii',5326,'e54b09a439647e006b4831eec9785cbaaf3e07ab371c3a6ee6a68e1bdb9fbc6b')
}
COMPONENTS={
 'rustc':('rustc-1.100.1-x86_64-unknown-linux-gnu.tar.xz',84930740,'e8e8f0a79da23a7526aea34f2da59e96ea8f51e4ef5e5a3831f71f41e63a495e','1.100.1 (20ddd0171 2026-11-25)'),
 'cargo':('cargo-1.100.1-x86_64-unknown-linux-gnu.tar.xz',10932160,'f0a81f7ea2e3238e85fadb3b9f5bc03111ed368697a04dd350567f6ed836d638','0.101.0 (3acc79c0c 2026-11-05)'),
 'rust-std':('rust-std-1.100.1-x86_64-unknown-linux-gnu.tar.xz',31378852,'27c6ff8ce7d6a968dc98c74e0c214a92a1e7b61d7c2b027189040bc649a4bdc1','1.100.1 (20ddd0171 2026-11-25)'),
 'clippy-preview':('clippy-1.100.1-x86_64-unknown-linux-gnu.tar.xz',5352208,'b52b5e99cefde12a46f861c39f335a4fc441e5c56bddf1f4884536ebf29a6fd7','0.1.100'),
 'rustfmt-preview':('rustfmt-1.100.1-x86_64-unknown-linux-gnu.tar.xz',2524940,'26c96dbf9253c9be9c340233d91ca9e385095335fd8a97a2698373e188620461','1.11.0')
}
BASE='https://static.rust-lang.org/dist/2026-11-27/'
TOTAL=135_118_900
RAW_METADATA_CAP=32*1024*1024
TRANSFER_OVERHEAD=16*1024*1024
CLOSURE_RECEIPT_CAP=8*1024*1024
RESERVE=TOTAL+RAW_METADATA_CAP+TRANSFER_OVERHEAD
WORK_FLOOR=400_000_000;SHM_FLOOR=750_000_000
RAM_ADMISSION=2_000_000_000;RAM_ACTIVE=1_400_000_000
STAGES=('parent-before','parent-after','candidate-before','candidate-after')
# Final separately reviewed implementation hashes are mandatory before any
# activation; never allow a caller to substitute an arbitrary parser/verifier.
CACHE_COMPARE_NAME='behavioral-1.100.1-authenticated-cache-closure-PENDING-v2-exact-config-serde.py'
CACHE_COMPARE_SHA='022d2bbde8e631f858620623476d482ae2fa46865aa61d740472fa36728ce5d3'
PARSER_NAME='behavioral-1.100.1-bounded-xz-gnu-tar-PENDING.py'
PARSER_SHA='5ce3e0ae964e0b791835e1208b388636af12028c4c08b6bc757b3826a14d9fdd'
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
RESOURCE_NAME='behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py'
RESOURCE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
_resource_module=None
def need(c,m):
    if not c:raise RuntimeError(m)
def canon(x):return (json.dumps(x,sort_keys=True,indent=2)+'\n').encode()
def sha(b):return hashlib.sha256(b).hexdigest()
def state(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns,'size':s.st_size}
def regular(p,cap,check=None):
    p=P(p);s=p.lstat();need(stat.S_ISREG(s.st_mode) and 0<=s.st_size<=cap,'bounded regular input')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        need(state(os.fstat(fd))==state(s),'actual nofollow file identity')
        h=hashlib.sha256();n=0;remaining=s.st_size
        while remaining:
            if check:check('regular_input_before_bounded_hash_chunk')
            b=os.read(fd,min(1<<20,remaining));need(0<len(b)<=remaining,'actual regular input not truncated')
            h.update(b);n+=len(b);remaining-=len(b)
            if check:check('regular_input_hash_chunk')
        if check:check('regular_input_before_exact_eof')
        need(os.read(fd,1)==b'','actual regular input did not grow beyond sampled size')
        if check:check('regular_input_after_exact_eof')
        need(n==s.st_size and state(os.fstat(fd))==state(s) and state(p.lstat())==state(s),'full exact stable file')
    finally:os.close(fd)
    return {'bytes':n,'sha256':h.hexdigest(),'source_stat':state(s)}
def small(p,cap):
    p=P(p);s=p.lstat();need(stat.S_ISREG(s.st_mode) and 0<=s.st_size<=cap,'bounded raw metadata')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        need(state(os.fstat(fd))==state(s),'exact nofollow metadata identity')
        out=bytearray()
        while b:=os.read(fd,min(1<<20,cap+1-len(out))):
            out.extend(b);need(len(out)<=cap,'actual raw metadata size cap')
        need(len(out)==s.st_size and state(os.fstat(fd))==state(s) and state(p.lstat())==state(s),'exact stable raw metadata')
    finally:os.close(fd)
    return bytes(out)
def save(path,d,cap=4_000_000):
    b=canon(d);need(len(b)<=cap,'bounded actual metadata')
    with P(path).open('xb') as f:f.write(b);f.flush();os.fsync(f.fileno())
    return sha(b)
def resource_module():
    global _resource_module
    if _resource_module is None:
        p=HERE/RESOURCE_NAME;need(regular(p,1_000_000)['sha256']==RESOURCE_SHA,'exact reviewed source-only cgroup2 route adapter')
        _resource_module=runpy.run_path(str(p))
    return _resource_module
def sample(work):
    return {'epoch':time.time(),**resource_module()['sample'](work)}
class Active:
    def __init__(self,work,max_seconds):
        self.work=work;self.start=time.monotonic();self.limit=max_seconds
        self.minimum={'effectiveRam':2**63,'tmp':2**63,'shm':2**63};self.count=0;self.begin=None
        self.route=resource_module()['route_proof']()
    def check(self,stage):
        need(time.monotonic()-self.start<=self.limit,'exact toolchain verification elapsed cap; no retry')
        s=sample(self.work);need(s['effectiveRam']>=RAM_ACTIVE and s['tmp']>=WORK_FLOOR and s['shm']>=SHM_FLOOR,'unchanged active floors')
        for k in self.minimum:self.minimum[k]=min(self.minimum[k],s[k])
        self.count+=1
        if self.begin is None:self.begin=s
        return s
    def receipt(self,stage):
        end=self.check(stage);after=resource_module()['route_proof']()
        need(after==self.route,'unchanged actual cgroup2 route and effective ancestors')
        return {'begin':self.begin,'post':end,'actual_minima':self.minimum,'actual_samples':self.count,'elapsed_s':round(time.monotonic()-self.start,6),'elapsed_cap_s':self.limit,'actual_cgroup_route_before_after':after}
def private_work(path):
    q=P(path);need(q.is_absolute() and q.name=='saved2-exact-hosted-output' and q.resolve(strict=True)==q and q.is_dir() and not q.is_symlink() and stat.S_IMODE(q.stat().st_mode)==0o700,'exact private monitored work root')
    return q
def private_dir(p,dev):
    need(p.is_dir() and not p.is_symlink() and p.resolve(strict=True)==p and stat.S_IMODE(p.stat().st_mode)==0o700 and p.stat().st_dev==dev,'private exact monitored subroot')
def exact_command(args,env,timeout,cap=65536,check=None,want=0,failure_root=None):
    # Exact public metadata/version commands only. The subprocess has its own
    # known group; cap output before retaining, track bounded elapsed/resources,
    # and stop/wait only this owned group on parent or capture failure.
    if check:check('before_owned_metadata_command')
    def interrupted(signum,frame):raise InterruptedError('owned metadata command interrupted')
    old={k:signal.signal(k,interrupted) for k in (signal.SIGINT,signal.SIGTERM)}
    r=None;stop_attempted=False;sel=selectors.DefaultSelector();end=time.monotonic()+timeout
    result={'stdout':bytearray(),'stderr':bytearray()};observed={'stdout':0,'stderr':0};capture_complete=False
    def stop_owned():
        nonlocal stop_attempted
        if r is not None and r.poll() is None and not stop_attempted:
            stop_attempted=True
            try:
                need(os.getpgid(r.pid)==r.pid,'exact owned metadata group')
                os.killpg(r.pid,signal.SIGTERM)
                try:r.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    if r.poll() is None:
                        need(os.getpgid(r.pid)==r.pid,'exact owned group remains')
                        os.killpg(r.pid,signal.SIGKILL)
                    r.wait()
            except ProcessLookupError:r.wait()
    try:
        r=subprocess.Popen(args,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,start_new_session=True)
        for stream,name in ((r.stdout,'stdout'),(r.stderr,'stderr')):sel.register(stream,selectors.EVENT_READ,name)
        while sel.get_map():
            need(time.monotonic()<=end,'owned metadata command elapsed cap')
            if check:check('owned_metadata_command_active')
            for key,event in sel.select(timeout=0.25):
                b=os.read(key.fileobj.fileno(),1<<16)
                if not b:sel.unregister(key.fileobj);continue
                name=key.data;out=result[name];observed[name]+=len(b)
                n=min(len(b),cap-len(out))
                if n:out.extend(b[:n])
                need(n==len(b),'bounded metadata command output exceeded; preserve exact prefix')
        capture_complete=True
        remain=max(0.01,end-time.monotonic());rc=r.wait(timeout=remain)
        need(rc==want,'actual exact metadata command terminal')
        if check:check('after_owned_metadata_command')
    except BaseException as exc:
        stop_owned()
        # Public release/cache-version metadata commands only, controlled env.
        # Preserve exact bounded partial/complete captured bytes, never an
        # assumed complete result or unrelated output. First failure stops.
        receipt={'kind':'ADVERSE_EXACT_TOOLCHAIN_METADATA_COMMAND_NO_RETRY','exception_type':type(exc).__name__,'actual_rc':None if r is None else r.poll(),'capture_complete':capture_complete,'cap_each_stream':cap,'actual_observed_pipe_bytes':observed,'retained':{k:{'bytes':len(b),'sha256':sha(bytes(b))} for k,b in result.items()},'no_toolchain_or_product_qualification':True}
        written=False
        if failure_root is not None:
            root=P(failure_root)
            if root.name=='saved2-exact-hosted-output' and root.is_dir() and not root.is_symlink() and stat.S_IMODE(root.stat().st_mode)==0o700 and shutil.disk_usage(root).free>=WORK_FLOOR+262144:
                names=('toolchain-command-adverse.stdout','toolchain-command-adverse.stderr','toolchain-command-adverse.json')
                if all(not (root/n).exists() and not (root/n).is_symlink() for n in names):
                    for name,k in zip(names[:2],('stdout','stderr')):
                        with (root/name).open('xb') as f:f.write(result[k])
                    save(root/names[2],receipt);written=True
        print('ADVERSE_BOUNDED_TOOLCHAIN_METADATA_COMMAND '+json.dumps({**receipt,'exact_prefix_files_written':written},sort_keys=True),flush=True)
        raise
    finally:
        try:sel.close()
        finally:
            if r is not None:
                for f in (r.stdout,r.stderr):
                    if f is not None and not f.closed:f.close()
                if r.poll() is None:stop_owned()
                r.wait()
            for k,h in old.items():signal.signal(k,h)
    return bytes(result['stdout']),bytes(result['stderr'])
def no_install_discover(env,work,check):
    # Only the specifically declared stable slot of this SEPARATE variant.
    # No compiler version fallback or use of other registered slots.
    rustup=P(shutil.which('rustup',path=env['PATH']) or '').resolve(strict=True)
    rustup_state=regular(rustup,128*1024*1024,check)
    # Prove the specifically declared selected slot is already installed
    # before any manager version probe that might consult an active toolchain.
    listings,ls_err=exact_command([str(rustup),'toolchain','list'],env,20,check=check,failure_root=work)
    names=[x.split()[0] for x in listings.decode().splitlines() if x.split()]
    need(names.count(SLOT)==1,'declared stable slot absent or ambiguous; no install/fallback')
    probe_env={**env,'RUSTUP_TOOLCHAIN':SLOT}
    v,ve=exact_command([str(rustup),'--version'],probe_env,20,check=check,failure_root=work)
    m=re.search(rb'^rustup (1\.29\.[34]) \(([0-9a-f]{7,40}) [0-9]{4}-[0-9]{2}-[0-9]{2}\)',v)
    need(m is not None and RUSTUP_RELEASES[m.group(1).decode()].startswith(m.group(2).decode()),'exact reviewed installed rustup route/version')
    version=m.group(1).decode()
    rhome=P(env['RUSTUP_HOME']);need(rhome.is_absolute() and rhome.resolve(strict=True)==rhome and rhome.is_dir() and not rhome.is_symlink(),'exact actual registered rustup home')
    cache=rhome/'toolchains'/SLOT;need(cache.resolve(strict=True)==cache and cache.is_dir() and not cache.is_symlink(),'exact selected cache root, no symlink escape')
    resolved={}
    for k in ('rustc','cargo','rustdoc'):
        out,err=exact_command([str(rustup),'which','--toolchain','stable',k],env,20,check=check,failure_root=work)
        q=P(out.decode().strip());expected=cache/'bin'/k
        need(q==expected and q.resolve(strict=True)==q and q.is_file() and not q.is_symlink() and q.stat().st_mode&0o111,'actual resolved exact cache binary')
        resolved[k]={'path':str(q),'preverification_stat':state(q.lstat())}
    # Reject a different cached release before any component archive body.
    # Generated installed TOML is not asserted byte-identical to the signed
    # official raw manifest. Selected package records must match exactly.
    dist=cache/'lib/rustlib/multirust-channel-manifest.toml'
    need(dist.resolve(strict=True)==dist,'exact selected cache metadata path without ancestor alias')
    db=small(dist,8*1024*1024);j=tomllib.loads(db.decode())
    need(j['date']==RELEASE_DATE and j['manifest-version']=='2','actual installed channel release')
    for k,(fn,n,h,vv) in COMPONENTS.items():
        z=j['pkg'][k];x=z['target'][TARGET]
        need(z['version']==vv and x['available'] and x['xz_url']==BASE+fn and x['xz_hash']==h,'installed selected signed package metadata')
    return {'basis':BASIS,'rustup_route_version':version,'rustup_full_source_commit':RUSTUP_RELEASES[version],'actual_rustup_path':str(rustup),'actual_rustup_executable':rustup_state,'actual_rustup_version_stdout':v.decode(),'actual_rustup_version_stderr':ve.decode(),'selected_slot':SLOT,'actual_cache_root':str(cache),'cache_root_stat':state(cache.lstat()),'resolved_preverification_binaries':resolved,'actual_generated_installed_manifest_sha256':sha(db),'actual_generated_installed_manifest_bytes':len(db),'actual_selected_component_package_metadata_equal':True,'no_install_or_update_or_fallback':True}
def expected_specs(work):
    return {k:{'path':str(work/'toolchain-archives'/fn),'bytes':n,'sha256':h,'version':v,'url':BASE+fn} for k,(fn,n,h,v) in COMPONENTS.items()}
def verify_public_manifest(work,check):
    proof=work/'toolchain-proof';private_dir(proof,work.stat().st_dev)
    actual={}
    for n,(u,count,digest) in META.items():
        m=regular(proof/n,count,check);need(m['bytes']==count and m['sha256']==digest,'exact official public signed manifest input')
        actual[n]=m
    a=tomllib.loads(small(proof/'channel-rust-1.100.1.toml',META['channel-rust-1.100.1.toml'][1]).decode())
    need(a['manifest-version']=='2' and a['date']==RELEASE_DATE,'official exact signed release manifest')
    for k,(fn,n,h,vv) in COMPONENTS.items():
        z=a['pkg'][k];x=z['target'][TARGET]
        need(z['version']==vv and x['available'] and x['xz_url']==BASE+fn and x['xz_hash']==h,'exact all five official signed archive inputs')
    check('before_verified_manifest_return');return actual
def metadata_child(work,env):
    act=Active(work,240);check=act.check
    proof=work/'toolchain-proof';need(not proof.exists(),'new official metadata only');proof.mkdir(mode=0o700)
    private_dir(proof,work.stat().st_dev)
    for n,(url,count,digest) in META.items():
        check('before_exact_public_metadata_fetch');dst=proof/n;need(not dst.exists(),'no official metadata overwrite')
        exact_command(['curl','--fail','--silent','--show-error','--proto','=https','--proto-redir','=https','--max-time','45','--max-filesize',str(count),'--output',str(dst),url],env,60,check=check,failure_root=work)
        m=regular(dst,count,check);need(m['bytes']==count and m['sha256']==digest,'exact public metadata bytes')
    actual=verify_public_manifest(work,check)
    gpg=P(shutil.which('gpg',path=env['PATH']) or '').resolve(strict=True)
    need(gpg.is_file() and not gpg.is_symlink(),'actual installed GPG verifier required, no install/fallback')
    home=proof/'gnupg';home.mkdir(mode=0o700)
    keyring=proof/'rust-release-keyring.gpg'
    exact_command([str(gpg),'--batch','--no-options','--no-default-keyring','--no-autostart','--homedir',str(home),'--dearmor','--output',str(keyring),str(proof/'rust-key.gpg.ascii')],env,30,check=check,failure_root=work)
    st,err=exact_command([str(gpg),'--batch','--no-options','--no-default-keyring','--no-autostart','--homedir',str(home),'--keyring',str(keyring),'--status-fd','1','--verify',str(proof/'channel-rust-1.100.1.toml.asc'),str(proof/'channel-rust-1.100.1.toml')],env,30,check=check,failure_root=work)
    status=st.decode().splitlines();valid=[x.split() for x in status if x.startswith('[GNUPG:] VALIDSIG ')]
    need(len(valid)==1 and valid[0][2]==SIGNER and valid[0][-1]==SIGNER and valid[0][3]==RELEASE_DATE and any(x.startswith('[GNUPG:] GOODSIG ') for x in status) and not any(re.search(r' (BADSIG|EXPKEYSIG|REVKEYSIG|ERRSIG) ',x) for x in status),'actual official pinned GPG signature and primary fingerprint')
    for name,b in (('gpg-status.txt',st),('gpg-stderr.txt',err)):
        with (proof/name).open('xb') as f:f.write(b)
    meta={'basis':BASIS,'official_forge_published_key_url':META['rust-key.gpg.ascii'][0],'actual_gpg_validsig':valid[0],'actual_gpg_path':str(gpg),'actual_gpg_executable':regular(gpg,64*1024*1024,check),'actual_raw_input_files':actual,'actual_keyring':regular(keyring,65536,check),'actual_status':regular(proof/'gpg-status.txt',65536,check),'actual_stderr':regular(proof/'gpg-stderr.txt',65536,check),'all_five_signed_archive_pins':{k:{'url':BASE+f,'bytes':n,'sha256':h,'version':v} for k,(f,n,h,v) in COMPONENTS.items()},'actual_resources':act.receipt('metadata_complete'),'no_system_keyring_mutation_or_install':True}
    save(proof/'toolchain-release-metadata.json',meta)
    print('EXACT_AUTHENTICATED_RUST_RELEASE_METADATA '+json.dumps({'basis':BASIS,'manifest_sha256':MANIFEST_SHA,'fingerprint':SIGNER,'component_count':5,'metadata_receipt_sha256':sha(canon(meta))},sort_keys=True),flush=True)
def load_compare():
    need(CACHE_COMPARE_NAME!='PENDING' and CACHE_COMPARE_SHA!='PENDING','pending exact independent cache verifier source')
    p=HERE/CACHE_COMPARE_NAME;need(regular(p,1_000_000)['sha256']==CACHE_COMPARE_SHA,'exact reviewed cache comparator source')
    return runpy.run_path(str(p))
def load_parser():
    p=HERE/PARSER_NAME;need(regular(p,1_000_000)['sha256']==PARSER_SHA,'exact reviewed bounded archive parser source')
    return runpy.run_path(str(p))['scan_xz']
def actual_host_and_versions(discovery,env,work,check):
    cache=P(discovery['actual_cache_root']);actual={}
    for name in ('rustc','cargo','rustdoc'):
        binary=cache/'bin'/name;need(str(binary)==discovery['resolved_preverification_binaries'][name]['path'] and binary.resolve(strict=True)==binary,'exact verified absolute compiler route')
        st=regular(binary,512*1024*1024,check)
        a,e=exact_command([str(binary),'-Vv'],env,30,check=check,failure_root=work)
        lines=a.decode().splitlines();first=lines[0] if lines else ''
        if name in ('rustc','rustdoc'):
            need(first.startswith(name+' 1.100.1 (20ddd0171 2026-11-25)') and 'commit-hash: '+RUST_COMMIT in lines and 'host: '+TARGET in lines and 'release: 1.100.1' in lines,'actual exact authenticated compiler version/source/host')
        else:
            need(first=='cargo 1.100.1 (3acc79c0c 2026-11-05)' and 'commit-hash: '+CARGO_COMMIT in lines and 'host: '+TARGET in lines and 'release: 1.100.1' in lines,'actual exact authenticated Cargo version/source/host')
        actual[name]={'path':str(binary),'file':st,'raw_version_stdout':a.decode(),'raw_version_stderr':e.decode()}
    sysroot,se=exact_command([actual['rustc']['path'],'--print','sysroot'],env,30,check=check,failure_root=work)
    need(sysroot.decode().strip()==str(cache),'actual exact compiler sysroot')
    host={}
    for name in ('cc','ld','as'):
        path=P(shutil.which(name,path=env['PATH']) or '').resolve(strict=True);need(path.is_file() and not path.is_symlink() and path.stat().st_mode&0o111,'actual resolved host executable')
        a,e=exact_command([str(path),'--version'],env,30,check=check,failure_root=work)
        host[name]={'path':str(path),'file':regular(path,256*1024*1024,check),'raw_version_stdout':a.decode(),'raw_version_stderr':e.decode()}
    return {'basis':BASIS,'actual_cached_binaries':actual,'actual_sysroot':sysroot.decode().strip(),'raw_sysroot_stderr':se.decode(),'actual_host_linker_tools':host,'actual_cgroup_route':resource_module()['route_proof'](),'machine':os.uname().machine,'kernel':os.uname().release,'affinity':sorted(os.sched_getaffinity(0)),'no_local_1_101_or_p0_or_performance_equivalence':True}
def compare_child(work,env):
    act=Active(work,900);check=act.check
    discovery=json.loads(small(work/'toolchain-cache-discovery.json',4_000_000));need(discovery['basis']==BASIS,'actual cache discovery')
    verify_public_manifest(work,check)
    spec=expected_specs(work);private_dir(work/'toolchain-archives',work.stat().st_dev)
    for k,r in spec.items():
        m=regular(P(r['path']),r['bytes'],check);need(m['bytes']==r['bytes'] and m['sha256']==r['sha256'],'actual exact authenticated archive bytes')
    mod=load_compare()
    # Pending final independently reviewed module API. Must return stable
    # complete closure identity plus actual bounded archive-to-cache proof.
    closure=mod['verify_cache'](P(discovery['actual_cache_root']),spec,work,discovery['rustup_route_version'],check,load_parser())
    need(closure['all_authenticated_runtime_bearing_cache_files_exact'] is True,'full actual authenticated closure')
    identity=actual_host_and_versions(discovery,env,work,check)
    rec={'kind':'ACTUAL_AUTHENTICATED_HOSTED_BEHAVIORAL_1_100_1_CACHE_VERIFICATION','basis':BASIS,'actual_discovery_sha256':regular(work/'toolchain-cache-discovery.json',4_000_000,check)['sha256'],'actual_official_metadata_sha256':regular(work/'toolchain-proof/toolchain-release-metadata.json',4_000_000,check)['sha256'],'actual_authenticated_cache_closure':closure,'actual_verified_host_toolchain_identity':identity,'actual_resources':act.receipt('cache_compare_complete'),'actual_compiler_component_archive_bodies_retained_private_not_artifact':True,'no_installer_or_cache_write':True,'no_local_1_101_or_p0_or_performance_claim':True}
    save(work/'toolchain-cache-verified.json',rec,CLOSURE_RECEIPT_CAP)
    print('EXACT_AUTHENTICATED_CACHED_TOOLCHAIN '+json.dumps({'basis':BASIS,'cache_verification_receipt_sha256':sha(canon(rec)),'manifest_sha256':MANIFEST_SHA},sort_keys=True),flush=True)
def recheck_child(work,env,stage):
    need(stage in STAGES,'only exact four proposed paired producer rechecks')
    act=Active(work,360);check=act.check
    discovery=json.loads(small(work/'toolchain-cache-discovery.json',4_000_000));prior=json.loads(small(work/'toolchain-cache-verified.json',CLOSURE_RECEIPT_CAP))
    need(no_install_discover(env,work,check)==discovery,'same exact actual registered cache route and installed metadata')
    mod=load_compare();closure=mod['recheck_cache'](P(discovery['actual_cache_root']),prior['actual_authenticated_cache_closure'],check)
    need(closure['all_authenticated_runtime_bearing_cache_files_exact'] is True,'full actual cache recheck exact')
    identity=actual_host_and_versions(discovery,env,work,check)
    need(identity==prior['actual_verified_host_toolchain_identity'],'exact same host/cache binary identity before/after each producer')
    record={'kind':'ACTUAL_FULL_AUTHENTICATED_CACHE_CLOSURE_RECHECK','basis':BASIS,'stage':stage,'initial_cache_verification_sha256':regular(work/'toolchain-cache-verified.json',CLOSURE_RECEIPT_CAP,check)['sha256'],'closure_recheck':closure,'actual_same_host_toolchain_identity_sha256':sha(canon(identity)),'actual_resource_proof':act.receipt('cache_recheck_complete'),'no_cache_mutation_or_install':True}
    save(work/('toolchain-cache-recheck-'+stage+'.json'),record)
def prepare_toolchain(work,guard,env):
    need(ACTIVE and CACHE_COMPARE_NAME!='PENDING','held exact final source review')
    work=private_work(work);act=Active(work,90);s=act.check('before_cache_slot_discovery')
    need(s['effectiveRam']>=RAM_ADMISSION and s['tmp']>=WORK_FLOOR+RESERVE,'exact all-five compressed archive/metadata reserve')
    discovery=no_install_discover(env,work,act.check);save(work/'toolchain-cache-discovery.json',discovery)
    archive_root=work/'toolchain-archives';need(not archive_root.exists(),'new private archive-only directory');archive_root.mkdir(mode=0o700)
    private_dir(archive_root,work.stat().st_dev)
    command=[sys.executable,'-B',str(P(__file__).resolve())]
    # The exact original external guard is the producer-owned callback,
    # with 3x8s unchanged floors and bounded raw log capture.
    proof={}
    proof['toolchain-release-metadata']=guard(work,'toolchain-release-metadata',['taskset','-c','0',*command,'metadata',str(work)],work,env)
    remain=TOTAL
    for k,(fn,n,h,v) in COMPONENTS.items():
        s=sample(work);need(s['effectiveRam']>=RAM_ADMISSION and s['tmp']>=WORK_FLOOR+remain+RAW_METADATA_CAP+TRANSFER_OVERHEAD and s['shm']>=SHM_FLOOR,'actual remaining exact compressed transfer reserve')
        dst=archive_root/fn;need(not dst.exists(),'no archive overwrite')
        label='toolchain-fetch-'+k
        proof[label]=guard(work,label,['taskset','-c','0','curl','--fail','--silent','--show-error','--proto','=https','--proto-redir','=https','--max-time','180','--max-filesize',str(n),'--output',str(dst),BASE+fn],work,env)
        postcheck=Active(work,180)
        m=regular(dst,n,postcheck.check);need(m['bytes']==n and m['sha256']==h,'actual exact official signed compressed archive after transfer')
        remain-=n
        s=sample(work);need(s['effectiveRam']>=RAM_ACTIVE and s['tmp']>=WORK_FLOOR+remain+RAW_METADATA_CAP+TRANSFER_OVERHEAD and s['shm']>=SHM_FLOOR,'actual post-transfer remaining reserve')
    need(remain==0 and sum(x[1] for x in COMPONENTS.values())==TOTAL,'exact five total compressed bytes')
    proof['toolchain-cache-compare']=guard(work,'toolchain-cache-compare',['taskset','-c','0',*command,'compare',str(work)],work,env)
    receipt=json.loads(small(work/'toolchain-cache-verified.json',CLOSURE_RECEIPT_CAP))
    need(receipt['kind']=='ACTUAL_AUTHENTICATED_HOSTED_BEHAVIORAL_1_100_1_CACHE_VERIFICATION' and receipt['basis']==BASIS,'actual exact paired cache prerequisite')
    return {'cache_verification_sha256':regular(work/'toolchain-cache-verified.json',CLOSURE_RECEIPT_CAP)['sha256'],'cache_verification':receipt,'toolchain_guard_stages':proof}
def guarded_recheck(work,guard,env,stage):
    need(ACTIVE and stage in STAGES,'held exact paired recheck scope')
    label='toolchain-cache-recheck-'+stage
    g=guard(work,label,['taskset','-c','0',sys.executable,'-B',str(P(__file__).resolve()),'recheck',str(work),stage],work,env)
    r=work/(label+'.json');return {'guard':g,'receipt_sha256':regular(r,4_000_000)['sha256'],'receipt':json.loads(small(r,4_000_000))}
def main():
    need(ACTIVE,'held source-only no execution')
    args=sys.argv[1:]
    if args==['early']:
        # Read-only initial cache slot/metadata proof before candidate/stock
        # checkout or archive transfer. It is NEVER a cache byte verification.
        need(os.environ['GITHUB_REPOSITORY']==REPO and os.environ['GITHUB_REPOSITORY_ID']==REPO_ID and os.environ['GITHUB_REF']=='refs/heads/verify/prune-saved2-runtime-3850031d-rust1001' and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']=='external-saved2-exact','exact separately declared future official job')
        rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);need(rt.is_dir(),'actual runner temp')
        act=Active(rt,90);s=act.check('early_source_only_cache_slot_admission')
        need(s['effectiveRam']>=RAM_ADMISSION and s['tmp']>=WORK_FLOOR+RESERVE,'guarded cache verification reserve before any archive')
        home=P.home();rhome=P(os.environ.get('RUSTUP_HOME',str(home/'.rustup'))).resolve(strict=True)
        manager=P(shutil.which('rustup') or '').resolve(strict=True)
        env={'PATH':os.pathsep.join((str(manager.parent),'/usr/bin','/bin')),'HOME':str(home),'RUSTUP_HOME':str(rhome),'LC_ALL':'C.UTF-8','GIT_TERMINAL_PROMPT':'0'}
        found=no_install_discover(env,rt,act.check)
        print('EXACT_DECLARED_CACHED_STABLE_METADATA_ONLY '+json.dumps({'basis':BASIS,'selected_slot':SLOT,'actual_rustup_route_version':found['rustup_route_version'],'actual_generated_installed_manifest_sha256':found['actual_generated_installed_manifest_sha256'],'full_authenticated_cache_byte_verification_NOT_YET_PERFORMED':True},sort_keys=True),flush=True)
        return
    need(len(args) in (2,3) and args[0] in ('metadata','compare','recheck'),'exact owned guard child')
    mode=args[0];work=private_work(args[1]);need(os.environ.get('MODPKG_GUARD_WORKDIR')==str(work),'exact original monitored guard child')
    env={k:os.environ[k] for k in ('PATH','HOME','RUSTUP_HOME','CARGO_HOME','CARGO_TARGET_DIR','LC_ALL') if k in os.environ}
    need('PATH' in env and 'RUSTUP_HOME' in env and 'HOME' in env,'controlled original producer environment')
    if mode=='metadata':need(len(args)==2,'metadata exact args');metadata_child(work,env)
    elif mode=='compare':need(len(args)==2,'compare exact args');compare_child(work,env)
    else:need(len(args)==3,'exact recheck args');recheck_child(work,env,args[2])
if __name__=='__main__':main()
