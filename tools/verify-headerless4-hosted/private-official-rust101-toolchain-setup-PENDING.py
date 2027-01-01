#!/usr/bin/env python3
"""Held exact private official Rust 1.101.0 behavioral toolchain/source preflight.
No cached-alias fallback, installer/system/security mutation, or local ELF claim."""
import hashlib,json,os,pathlib,platform,re,runpy,selectors,shutil,signal,stat,struct,subprocess,sys,sysconfig,time
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
RELEASE='1.101.0'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
JOB='external-headerless4-exact'
CANDIDATE='88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d'
CANDIDATE_TREE='1cbdf930510137a31dce6a8a078fc4fbba8fbdf592ea1881c371b8c963a44516'
RUST_COMMIT='4fe83d837d4fb63f0c49e9bf5c74ea07cb8ced25'
RAW_CARGO_SHA='bd2b130b42ec14ace9f1fc99d33bd1602a77d7148d1929a519959bc702b42aa3'
RAW_RUSTC_SHA='e582bc0c85af96820a08c387aa34d86f27326eb54e3679012f364798ec954770'
EXACT_DIRECT_PRIVATE_RELEASE_BINS={'cargo':(36719680,'94932ba64f36893d35c9045b92e0e2412dd99f2d088af9398e5e44bbb347278b'),'rustc':(646312,'f7e796f38a878f4be6f05a8cea03f77e5eee535c0a0746589d6f93d1a534526b')}
HOST_TRIPLE='x86_64-unknown-linux-gnu'
TOOLCHAIN='1.101.0-x86_64-unknown-linux-gnu'
INSTALL=['rustup','toolchain','install','1.101.0','--profile','minimal','--no-self-update']
PY=P('/opt/hostedtoolcache/Python/3.14.11/x64/bin/python3.14')
PY_PREFIX=P('/opt/hostedtoolcache/Python/3.14.11/x64')
PY_COMPLETE=P('/opt/hostedtoolcache/Python/3.14.11/x64.complete')
RESOURCE_NAME='proven-cgroup2-resource-route-source-only.py'
RESOURCE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
HELPER_ALLOWED=('.github/workflows/verify-prune-headerless4-runtime.yml', 'tools/verify-headerless4-hosted/hosted-headerless4-independent-producer-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-independent-runtime-raw-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-paired-producer-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-pre-runtime-adverse-summary-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-producer-adverse-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-producer-adverse-seal-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-runtime-evidence-seal-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-seal-producer-pair-PENDING.py', 'tools/verify-headerless4-hosted/hosted-resource-guard-source-only.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-exact-headerless4-scope-readonly-v1.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-adjudicate-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-controller-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-pins-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-stage-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-hidden12-collection-pending.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-hidden-observations.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-named-independent-safety.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-named-prune.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-prune-workspace.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-synthetic-projections.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/synthetic-only-historical-expected-fingerprints-v3-current3850-headerless4.json', 'tools/verify-headerless4-hosted/private-official-rust101-toolchain-setup-PENDING.py', 'tools/verify-headerless4-hosted/proven-cgroup2-resource-route-source-only.py')
EARLY_NAME='headerless4-early-route-preflight.json'
RECHECK_LABELS=('parent-before','parent-after','candidate-before','candidate-after')
ENV_KEYS=('PATH','RUSTC','RUSTDOC','CARGO_HOME','RUSTUP_HOME','CARGO_TARGET_DIR','HOME','TMPDIR','TMP','TEMP','LC_ALL','CARGO_BUILD_JOBS','CARGO_INCREMENTAL','CARGO_PROFILE_DEV_DEBUG','CARGO_PROFILE_TEST_DEBUG')
PROBE_CAP=65536
FILE_CAP=512*1024*1024
_resource=None
def need(c,m):
    if not c:raise RuntimeError(m)
def H(b):return hashlib.sha256(b).hexdigest()
def canonical(x):return (json.dumps(x,sort_keys=True,indent=2)+'\n').encode()
def stamp(s):
    need(stat.S_ISREG(s.st_mode),'exact regular tool input')
    return dict(dev=s.st_dev,ino=s.st_ino,mode=stat.S_IMODE(s.st_mode),nlink=s.st_nlink,mtime_ns=s.st_mtime_ns,ctime_ns=s.st_ctime_ns,size=s.st_size)
def checked_file(p,active=None,cap=FILE_CAP):
    p=P(p);need(p.resolve(strict=True)==p,'exact nonalias file')
    if active is not None:active()
    a=stamp(p.lstat());need(0<=a['size']<=cap,'bounded exact file')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
    try:
        need(stamp(os.fstat(fd))==a,'exact nofollow descriptor');h=hashlib.sha256();left=a['size']
        while left:
            if active is not None:active()
            b=os.read(fd,min(1<<20,left));need(0<len(b)<=left,'sampled file truncated');h.update(b);left-=len(b)
            if active is not None:active()
        need(os.read(fd,1)==b'','sampled file grew')
        need(stamp(os.fstat(fd))==a==stamp(p.lstat()),'exact unchanged file stamps')
    finally:os.close(fd)
    if active is not None:active()
    return {**a,'sha256':h.hexdigest()}
def read_small(p,cap=65536):
    p=P(p);a=stamp(p.lstat());need(0<=a['size']<=cap,'bounded receipt')
    with os.fdopen(os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC),'rb') as f:
        need(stamp(os.fstat(f.fileno()))==a,'receipt fd');b=f.read(a['size']+1);need(len(b)==a['size'] and stamp(os.fstat(f.fileno()))==a==stamp(p.lstat()),'receipt changed')
    return b
def write_raw(p,b):
    need(len(b)<=4_000_000,'bounded receipt output')
    fd=os.open(p,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC,0o600)
    with os.fdopen(fd,'wb') as f:need(f.write(b)==len(b),'receipt short write');f.flush();os.fsync(f.fileno())
    need(read_small(p,4_000_000)==b,'receipt readback')
def write(p,x):write_raw(p,canonical(x))
def route_module():
    global _resource
    if _resource is None:
        p=P(__file__).resolve().parent/RESOURCE_NAME;need(checked_file(p,cap=65536)['sha256']==RESOURCE_SHA,'reviewed original strict cgroup module')
        _resource=runpy.run_path(str(p))
    return _resource
def route():return route_module()['route_proof']()
def sample(work):return route_module()['sample'](work)
def normal(work):
    x=sample(work);need(x['effectiveRam']>=2_000_000_000 and x['tmp']>=400_000_000 and x['shm']>=750_000_000,'original normal resources');return x
def context():
    e=os.environ
    need(e['GITHUB_REPOSITORY']=='mkusaka/modpkg' and e['GITHUB_REPOSITORY_ID']=='1512940140' and e['GITHUB_REF']==BRANCH and e['GITHUB_EVENT_NAME']=='push' and e['GITHUB_RUN_ATTEMPT']=='1' and e['GITHUB_JOB']==JOB and re.fullmatch(r'[1-9][0-9]{0,19}',e['GITHUB_RUN_ID']) and re.fullmatch(r'[0-9a-f]{64}',e['GITHUB_SHA']),'exact approved prospective branch/run')
    return {k:e[k] for k in ('GITHUB_REPOSITORY','GITHUB_REPOSITORY_ID','GITHUB_REF','GITHUB_EVENT_NAME','GITHUB_RUN_ATTEMPT','GITHUB_JOB','GITHUB_RUN_ID','GITHUB_SHA')}
def python_identity(active=None):
    need(__debug__ and sys.flags.optimize==0 and not any(os.environ.get(k) for k in ('PYTHONHOME','PYTHONPATH','PYTHONOPTIMIZE')),'cached assertions and environment')
    need(os.environ['RUNNER_TOOL_CACHE']=='/opt/hostedtoolcache' and os.environ['RUNNER_OS']=='Linux' and os.environ['RUNNER_ARCH']=='X64','exact runner tool cache')
    need(sys.platform=='linux' and platform.machine()=='x86_64' and struct.calcsize('P')==8 and sys.implementation.name=='cpython' and tuple(sys.version_info)==(3,14,11,'final',0),'actual exact CPython version')
    need(sys.executable==str(PY) and PY.resolve(strict=True)==PY and sys.prefix==sys.base_prefix==str(PY_PREFIX) and PY_PREFIX.resolve(strict=True)==PY_PREFIX,'exact cached executable/prefix')
    need(P(shutil.which('python3') or '').resolve(strict=True)==PY and sysconfig.get_config_var('Py_GIL_DISABLED') in (None,0) and sys._is_gil_enabled() is True and callable(hashlib.file_digest),'ordinary cached CPython')
    need(os.getuid()==os.geteuid()!=0 and os.getgid()==os.getegid(),'unprivileged same user')
    release=dict(l.split('=',1) for l in P('/etc/os-release').read_text().splitlines() if '=' in l and not l.startswith('#'))
    need(release['ID'].strip('"')=='ubuntu' and release['VERSION_ID'].strip('"')=='22.04','exact standard Ubuntu22.04')
    exe=checked_file(PY,active,64*1024*1024);marker=checked_file(PY_COMPLETE,active,65536)
    need(exe['size']>0 and exe['mode']&0o111,'actual executable')
    return dict(toolcache='/opt/hostedtoolcache',executable=str(PY),prefix=str(PY_PREFIX),complete=str(PY_COMPLETE),implementation='cpython',version='3.14.11',release_level='final',architecture='x86_64',pointer_bytes=8,os='Linux',distribution='ubuntu',distribution_version='22.04',free_threaded=False,gil_enabled=True,file_digest=True,assertions_enabled=True,executable_file=exe,complete_file=marker)
def bounded_owned(argv,env,active,timeout,caps,stdin=None,cwd=None):
    # Retain the exact owned child PID until both pipes finish and the leader
    # has been observed exited without reaping. During an adverse drain this
    # anchors the new session/group ID even if its leader already exited.
    # Never signal a reaped/reused PGID or claim universal detached descendants.
    need(stdin is None or (type(stdin) is bytes and len(stdin)<=65536),'exact bounded owned probe input')
    active()
    p=subprocess.Popen(argv,cwd=cwd,env=env,stdin=subprocess.DEVNULL if stdin is None else subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,start_new_session=True)
    sel=selectors.DefaultSelector();buf=[bytearray(),bytearray()];start=time.monotonic();rc=None;input_off=0
    def exited():
        x=os.waitid(os.P_PID,p.pid,os.WEXITED|os.WNOHANG|os.WNOWAIT)
        return x is not None and x.si_pid==p.pid
    def owned_signal(sig):
        # Confirm exact waitable child identity; no poll()/wait() reaped it.
        os.waitid(os.P_PID,p.pid,os.WEXITED|os.WNOHANG|os.WNOWAIT)
        try:os.killpg(p.pid,sig)
        except ProcessLookupError:pass
    def close_input():
        if p.stdin is not None and not p.stdin.closed:
            if p.stdin.fileno() in sel.get_map():sel.unregister(p.stdin)
            p.stdin.close()
    def consume(key,retain):
        nonlocal input_off
        if key.data==2:
            if not retain:close_input();return
            try:n=os.write(key.fileobj.fileno(),stdin[input_off:input_off+4096])
            except BlockingIOError:return
            need(n>0,'exact bounded owned probe input write');input_off+=n
            if input_off==len(stdin):close_input()
            return
        try:b=os.read(key.fileobj.fileno(),4096)
        except BlockingIOError:return
        if not b:sel.unregister(key.fileobj);return
        i=key.data
        if retain:
            need(len(buf[i])+len(b)<=caps[i],'bounded owned probe output')
            buf[i].extend(b)
    try:
        for i,f in enumerate((p.stdout,p.stderr)):
            os.set_blocking(f.fileno(),False);sel.register(f,selectors.EVENT_READ,i)
        if p.stdin is not None:
            if stdin:os.set_blocking(p.stdin.fileno(),False);sel.register(p.stdin,selectors.EVENT_WRITE,2)
            else:close_input()
        while sel.get_map() or not exited():
            active();need(time.monotonic()-start<timeout,'exact owned probe timeout')
            for key,_ in sel.select(.1):
                consume(key,True);active()
    except BaseException:
        # Retain the anchored ownership until the bounded drain and escalation
        # end, even if the leader is already a zombie. No unrelated signals.
        close_input();stop=time.monotonic();killed=False;anchored=True
        try:owned_signal(signal.SIGTERM)
        except ChildProcessError:anchored=False
        for i,f in enumerate((p.stdout,p.stderr)):
            if f is None or f.closed:continue
            try:
                os.set_blocking(f.fileno(),False)
                if f.fileno() not in sel.get_map():sel.register(f,selectors.EVENT_READ,i)
            except (OSError,ValueError):pass
        try:
            while (sel.get_map() or not exited()) and time.monotonic()-stop<7:
                if anchored and not killed and time.monotonic()-stop>=3:
                    owned_signal(signal.SIGKILL);killed=True
                for key,_ in sel.select(.1):consume(key,False)
        finally:
            if sel.get_map() or not exited():
                if anchored and not killed:owned_signal(signal.SIGKILL)
            try:p.wait(timeout=2)
            except subprocess.TimeoutExpired:raise RuntimeError('owned probe leader not reaped: no successor')
        raise
    else:
        # The leader is observed exited and both pipes reached EOF; reap once.
        rc=p.wait()
    finally:
        close_input();sel.close();p.stdout.close();p.stderr.close()
    need(stdin is None or input_off==len(stdin),'exact complete owned probe input')
    need(rc==0,'exact owned probe rc');active();return bytes(buf[0]),bytes(buf[1])
def git(root,*args,stdin=None):
    need(stdin is None,'no caller data in exact read-only Git probes')
    env={'PATH':os.environ['PATH'],'LC_ALL':'C.UTF-8','GIT_OPTIONAL_LOCKS':'0','GIT_NO_LAZY_FETCH':'1','GIT_TERMINAL_PROMPT':'0'}
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True)
    out,err=bounded_owned(['git','-C',str(root),*args],env,lambda:normal(rt),30,(1_048_576,PROBE_CAP))
    need(not err,'exact Git probe stderr')
    return out
def tree_rows(root,oid):
    rows={}
    for x in git(root,'ls-tree','-rz',oid).split(b'\0'):
        if not x:continue
        meta,path=x.split(b'\t',1);mode,typ,h=meta.decode().split();name=path.decode()
        need(typ=='blob' and name not in rows,'exact Git tree row');rows[name]=[mode,h]
    return rows
def helper_identity():
    root=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)/'helper'
    ctx=context();need(root.is_dir() and not root.is_symlink(),'exact helper checkout')
    oid=git(root,'rev-parse','HEAD').decode().strip();raw=git(root,'cat-file','commit',oid);headers=raw.split(b'\n\n',1)[0].splitlines();tree=git(root,'rev-parse','HEAD^{tree}').decode().strip()
    need(oid==ctx['GITHUB_SHA'] and H(b'commit '+str(len(raw)).encode()+b'\0'+raw)==oid and headers[0]==b'tree '+tree.encode() and [x for x in headers if x.startswith(b'parent ')]==[b'parent '+CANDIDATE.encode()],'genuine helper direct candidate')
    need(git(root,'rev-parse','HEAD^^{tree}').decode().strip()==CANDIDATE_TREE and git(root,'status','--porcelain=v1','--untracked-files=all')==b'','exact candidate parent tree and clean helper')
    a,z=tree_rows(root,'HEAD^'),tree_rows(root,'HEAD')
    need(len(a)==2058 and set(a).issubset(z) and all(a[k]==z[k] for k in a) and HELPER_ALLOWED and set(z)-set(a)==set(HELPER_ALLOWED) and all(z[k][0]=='100644' for k in HELPER_ALLOWED),'exact product closure and reviewed helper ADD only')
    diff=git(root,'diff-tree','--no-commit-id','-r','--name-status','HEAD^','HEAD').decode().splitlines()
    need(sorted(diff)==sorted('A\t'+p for p in HELPER_ALLOWED),'exact reviewed helper path delta')
    return dict(commit=oid,tree=tree,direct_parent=CANDIDATE,direct_parent_tree=CANDIDATE_TREE,raw_commit_sha256=H(raw),raw_commit_bytes=len(raw),added_paths=diff,unchanged_product_leaf_count=2058,total_leaf_count=len(z))
def early():
    need(ACTIVE,'held exact early source only');os.umask(0o077);ctx=context()
    # P0 actual cached Python proof then unchanged d593 strict route BEFORE any
    # private toolchain, Node, or public oracle/source acquisition.
    py=python_identity();cg=route();rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);s=normal(rt);helper=helper_identity();need(route()==cg and python_identity()==py,'early source/route/Python drift')
    write(rt/EARLY_NAME,{'kind':'ACTUAL_HEADERLESS4_EARLY_STRICT_CGROUP2_ROUTE_PREFLIGHT','basis':BASIS,'release':RELEASE,'run':ctx,'helper':helper,'python_identity':py,'route':cg,'initial':s,'before_any_toolchain_or_node_or_fixture_checkout':True})
    print('HEADERLESS4_EARLY_ROUTE_PREFLIGHT',H(read_small(rt/EARLY_NAME,4_000_000)),flush=True)
def consume_early(work,active):
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);raw=read_small(rt/EARLY_NAME,4_000_000);x=json.loads(raw)
    need(x['kind']=='ACTUAL_HEADERLESS4_EARLY_STRICT_CGROUP2_ROUTE_PREFLIGHT' and x['basis']==BASIS and x['release']==RELEASE and x['run']==context() and x['helper']==helper_identity() and x['python_identity']==python_identity(active) and x['route']==route() and x['before_any_toolchain_or_node_or_fixture_checkout'] is True,'actual early immutable preflight binding')
    write_raw(work/'early-route-preflight.json',raw);return x,H(raw)
def probe(argv,env,active,timeout=30):
    return bounded_owned(argv,env,active,timeout,(PROBE_CAP,PROBE_CAP))
def probe_noerr(argv,env,active):
    out,err=probe(argv,env,active);need(not err,'unexpected probe stderr');return out
def private_dir(p,work):
    p=P(p);need(p.parent==work and p.resolve(strict=True)==p and not p.is_symlink(),'exact private directory')
    s=p.lstat();need(stat.S_ISDIR(s.st_mode) and stat.S_IMODE(s.st_mode)==0o700 and s.st_uid==os.getuid() and s.st_dev==work.stat().st_dev,'private directory identity')
def actual_paths(work,env,active):
    for k,name in (('HOME','home'),('CARGO_HOME','cargo'),('RUSTUP_HOME','rustup'),('CARGO_TARGET_DIR','target')):
        need(env[k]==str(work/name),'exact private compiler homes');private_dir(work/name,work)
    manager_req=P(shutil.which('rustup',path=env['PATH']) or '');manager=manager_req.resolve(strict=True)
    need(manager.is_file() and manager.parent==manager_req.parent.resolve(strict=True),'exact resolved rustup manager')
    sysroot=work/'rustup'/'toolchains'/TOOLCHAIN
    found=probe_noerr([str(manager),'toolchain','list'],env,active).decode().splitlines()
    need(len(found)==1 and found[0].split()[0]==TOOLCHAIN,'sole exact fresh private toolchain, no fallback')
    need(sysroot.is_dir() and sysroot.resolve(strict=True)==sysroot,'exact private official toolchain root')
    binaries={}
    for k in ('cargo','rustc','rustdoc'):
        raw=probe_noerr([str(manager),'which','--toolchain',RELEASE,k],env,active).decode().strip()
        p=P(raw);need(p==sysroot/'bin'/k and p.resolve(strict=True)==p,'exact private actual compiler path')
        binaries[k]=p
    return manager_req,manager,sysroot,binaries
def identity(work,env,active):
    need(ACTIVE and os.name=='posix' and os.uname().sysname=='Linux' and os.uname().machine=='x86_64' and 0 in os.sched_getaffinity(0),'exact hosted debug identity scope')
    py=python_identity(active);cg=route();manager_req,manager,sysroot,bins=actual_paths(work,env,active)
    need(all(env[k]==str(work/'home') for k in ('TMPDIR','TMP','TEMP')),'private same monitored temporary root')
    need(env['RUSTC']==str(bins['rustc']) and env['RUSTDOC']==str(bins['rustdoc']) and all(env[k]=='0' for k in ('CARGO_INCREMENTAL','CARGO_PROFILE_DEV_DEBUG','CARGO_PROFILE_TEST_DEBUG')) and env['CARGO_BUILD_JOBS']=='1','same exact private profile/compiler env')
    need(not ({'RUSTFLAGS','CARGO_ENCODED_RUSTFLAGS','RUSTUP_TOOLCHAIN','CI','GITHUB_TOKEN'}&set(env)),'no inherited compilation/credential overrides')
    m=checked_file(manager,active);mo,me=probe([str(manager),'--version'],env,active);need(checked_file(manager,active)==m and mo.startswith(b'rustup '),'actual rustup manager changing')
    actual={}
    for k,direct in bins.items():
        arg=['--version'] if k=='cargo' else ['-Vv'];f=checked_file(direct,active);o=probe_noerr([str(direct),*arg],env,active)
        req=P(shutil.which(k,path=env['PATH']) or '');shim=req.resolve(strict=True);need(shim.is_file() and req.parent.resolve(strict=True)==manager.parent,'exact existing rustup command route')
        sf=checked_file(shim,active);so=probe_noerr([str(req),'+'+RELEASE,*arg],env,active)
        need(so==o and checked_file(direct,active)==f and checked_file(shim,active)==sf,'actual direct/shim version and bytes stable')
        if k in EXACT_DIRECT_PRIVATE_RELEASE_BINS:need((f['size'],f['sha256'])==EXACT_DIRECT_PRIVATE_RELEASE_BINS[k],'exact observed official release direct cargo/rustc file pins')
        if k=='cargo':need(H(o)==RAW_CARGO_SHA,'exact cargo release version bytes')
        elif k=='rustc':need(H(o)==RAW_RUSTC_SHA,'exact rustc commit/host/version bytes')
        else:need(('commit-hash: '+RUST_COMMIT+'\n').encode() in o and ('host: '+HOST_TRIPLE+'\n').encode() in o and ('release: '+RELEASE+'\n').encode() in o,'actual rustdoc same release')
        actual[k]={'path':str(direct),'file':f,'raw_version_stdout':o.decode('utf-8','strict'),'version_stdout_sha256':H(o),'shim_requested_path':str(req),'shim_path':str(shim),'shim_file':sf,'raw_shim_version_stdout':so.decode('utf-8','strict')}
    linker={}
    for k in ('cc','ld'):
        req=P(shutil.which(k,path=env['PATH']) or '');p=req.resolve(strict=True);need(p.is_file(),'actual same linker route');f=checked_file(p,active);o=probe_noerr([str(req),'--version'],env,active);need(o and checked_file(p,active)==f,'same linker identity');linker[k]={'requested_path':str(req),'path':str(p),'file':f,'raw_version_stdout':o.decode('utf-8','strict'),'version_stdout_sha256':H(o)}
    need(route()==cg and python_identity(active)==py,'host/route/Python identity changed during direct probes')
    return {'kind':'ACTUAL_PRIVATE_OFFICIAL_RUST101_STABLE_HOST_IDENTITY','basis':BASIS,'release':RELEASE,'private_home':env['HOME'],'private_cargo_home':env['CARGO_HOME'],'private_rustup_home':env['RUSTUP_HOME'],'actual_sysroot':str(sysroot),'actual_host':{'python_identity':py,'affinity':sorted(os.sched_getaffinity(0)),'system':'Linux','machine':'x86_64'},'actual_rustup_manager':{'requested_path':str(manager_req),'path':str(manager),'file':m,'raw_version_stdout':mo.decode('utf-8','strict'),'raw_version_stderr':me.decode('utf-8','strict')},'actual_binaries':actual,'actual_linker':linker,'actual_controlled_compiler_environment':{k:env[k] for k in ENV_KEYS},'route':cg}
def prepare_toolchain(work,use_guard,env,active):
    need(ACTIVE,'held exact toolchain')
    for k,n in (('CARGO_HOME','cargo'),('RUSTUP_HOME','rustup'),('HOME','home')):
        need(env[k]==str(work/n),'private installation homes');private_dir(work/n,work);need(not any((work/n).iterdir()),'initial private homes empty')
    cg=route();normal(work)
    # Exact previously successful official install command, no self-update,
    # no alternate toolchain/cache, no global system configuration mutation.
    g=use_guard(work,'toolchain-install',INSTALL,work,env)
    _,_,_,bins=actual_paths(work,env,active);env['RUSTC']=str(bins['rustc']);env['RUSTDOC']=str(bins['rustdoc'])
    stable=identity(work,env,active);need(stable['route']==cg,'same strict original cgroup route after toolchain installation')
    out={'kind':'ACTUAL_HOSTED_HEADERLESS4_PRIVATE_OFFICIAL_RUST101_TOOLCHAIN_IDENTITY','basis':BASIS,'release':RELEASE,'identity':stable,'identity_sha256':H(canonical(stable)),'toolchain_install_guard':g,'route':cg}
    p=work/'toolchain-identity.json';write(p,out);return out,H(read_small(p,4_000_000))
def recheck(work,env,active,label):
    need(ACTIVE and label in RECHECK_LABELS,'exact toolchain recheck label')
    p=work/'toolchain-identity.json';initial=json.loads(read_small(p,4_000_000));need(initial['basis']==BASIS and initial['release']==RELEASE and H(canonical(initial['identity']))==initial['identity_sha256'],'exact initial stable identity')
    before=active();actual=identity(work,env,active);after=active()
    h=H(canonical(actual));need(actual==initial['identity'] and h==initial['identity_sha256'],'exact actual private toolchain unchanged')
    q=work/('toolchain-recheck-'+label+'.json');write(q,{'kind':'ACTUAL_HOSTED_HEADERLESS4_PRIVATE_RUST101_TOOLCHAIN_RECHECK','basis':BASIS,'release':RELEASE,'label':label,'initial_identity_sha256':initial['identity_sha256'],'identity':actual,'identity_sha256':h,'route':actual['route'],'resource_before':before,'resource_after':after})
    return {'receipt_sha256':H(read_small(q,4_000_000)),'identity_sha256':h}
if __name__=='__main__':
    need(sys.argv[1:]==['early'],'exact only early entrypoint');early()
