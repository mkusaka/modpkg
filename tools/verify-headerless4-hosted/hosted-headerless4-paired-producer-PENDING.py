#!/usr/bin/env python3
"""PRIVATE EXACT HEADERLESS4 BEHAVIORAL-ONLY 1.101.0 SOURCE-ONLY DRAFT, deliberately held.
Fresh private official stable 1.101.0 same-host behavioral debug pair, no local/P0 ELF equivalence. Final helper activation requires exact
source manifest, independent review and separate root authorization.
"""
import base64, hashlib, json, os, pathlib, re, runpy, shutil, signal, stat, subprocess, sys, tarfile, time
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
TOOLCHAIN_INPUT_NAME='private-official-rust101-toolchain-setup-PENDING.py'
TOOLCHAIN_INPUT_SHA='b930b038a5ada11843334afda87785a162fdfcabbb8ef8579aabe72a51239d1c'
RESOURCE_NAME='proven-cgroup2-resource-route-source-only.py'
RESOURCE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
_resource_module=None
_toolchain_module=None
SUBJECTS={
    'parent':('3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09','c52daf13dd3acc76f136bbe8df2eaa50b39fbe1bd0afc152a3aa00463d25d006','206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16'),
    'candidate':('88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d','1cbdf930510137a31dce6a8a078fc4fbba8fbdf592ea1881c371b8c963a44516','3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09')
}
STOCK_COMMIT='7acc37758c66bd6c7fb04d80e21b61c2e886a71a'
STOCK_TREE='6937d5f894820189f8803d52e896e0ebf419dccf'
STOCK_PRUNER='workspaces/arborist/test/arborist/pruner.js'
STOCK_BLOB='208acc1d2a05e609f2fb7f95e02cadf7df88487b'
STOCK_SOURCE_SHA='33d88397ecf56ef584fa3eca193d712b6f86e16f1039741b9e9bf7afe0734b05'
NAMED_COMMIT='c165d65cb5a89f7ff9e6a019e40809122af0d5b8220d77233d0d1e9a3c76d5a6'
NAMED_TREE='dd36d92f2c446a73ab9cf745ab0e3bfa989aa72cfc11c0b181825c0e9edefcc0'
NAMED_PATH='crates/cli/tests/prune_scope.rs'
NAMED_SHA='da5d9c2b264a0c5adf1d6f0495022a7aa3fd541297518c8621c331f4d08cd122'
LOCK_SHA='f6fe580c1a3652c604d1ede19a89cea53642856e1671bc94229b5ae6eb32ea92'
NODE_SHA='33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f'
NODE_BYTES=126954960
NPM_URL='https://registry.npmjs.org/npm/-/npm-12.2.3.tgz'
NPM_BYTES=3072353
NPM_SHA='fa0711dd513fa1386bbad3962a292cb813461cb57dedf07d6eb7efe76dffe897'
NPM_SHA1='89b6df9d73dd53916e4a0ccbc01d6f9ce8837933'
NPM_SRI='ovmNRRe76Jvcp1E6iOePQ6H9Zr4XMOrqgfaeGNhtRvP3XSl2Lo/a9C1N5/jRlLLrsqCem/omgGdZHpZ5a6yn1Q=='
NPM_FILES={
 'package.json':'3505d44ebff0d0a0eac3372a0b3bd61d7278e4dab0b5af84c310fe23a8c627cd',
 'bin/npm-cli.js':'8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7',
 'lib/commands/prune.js':'8323ba0d5b92813087ea7215b55a51442c622abe7f5a9a1bde310a0389521889',
 'node_modules/@npmcli/arborist/lib/arborist/build-ideal-tree.js':'d94ec6e38ba5ab6e5fa63e4c7d46ad8145bcce27a41e759ff7509a259196ae56',
 'node_modules/@npmcli/arborist/lib/arborist/reify.js':'d43747975102489ed4f7579e779e68c099688f16192b4f8b9599eaf647112766'
}
# Actual distinct fresh private official stable 1.101 setup is required.
# No inherited local ELF or P0 historical release/performance claim.
COPY_CAP=96_000_000
ARCHIVE_CAP=240_000_000
WORK_DISK_FLOOR=400_000_000
SHM_FLOOR=750_000_000
ACTIVE_RAM=1_400_000_000
ADMISSION_RAM=2_000_000_000
BUILD=['taskset','-c','0','cargo','+1.101.0','build','--workspace','--locked','--offline','-j1']
LOCKED_FETCH=['taskset','-c','0','cargo','+1.101.0','fetch','--locked']
CHANGED={'crates/arborist/src/arborist/prune.rs','crates/cli/src/commands/prune.rs','crates/cli/tests/prune.rs'}
# Final helper allowed paths and guard SHA must be independently frozen;
# never accept an arbitrary caller-provided helper manifest.
HELPER_ALLOWED=('.github/workflows/verify-prune-headerless4-runtime.yml', 'tools/verify-headerless4-hosted/hosted-headerless4-independent-producer-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-independent-runtime-raw-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-paired-producer-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-pre-runtime-adverse-summary-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-producer-adverse-restore-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-producer-adverse-seal-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-runtime-evidence-seal-PENDING.py', 'tools/verify-headerless4-hosted/hosted-headerless4-seal-producer-pair-PENDING.py', 'tools/verify-headerless4-hosted/hosted-resource-guard-source-only.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-exact-headerless4-scope-readonly-v1.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-adjudicate-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-controller-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-pins-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-headerless4-runtime-stage-PENDING.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-hidden12-collection-pending.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-hidden-observations.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-named-independent-safety.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-named-prune.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-original-prune-workspace.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/portable-synthetic-projections.py', 'tools/verify-headerless4-hosted/portable-synthetic-fixture-proposal/synthetic-only-historical-expected-fingerprints-v3-current3850-headerless4.json', 'tools/verify-headerless4-hosted/private-official-rust101-toolchain-setup-PENDING.py', 'tools/verify-headerless4-hosted/proven-cgroup2-resource-route-source-only.py')
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
GUARD=P(__file__).resolve().parent/'hosted-resource-guard-source-only.py'
def require(ok,msg):
    if not ok: raise RuntimeError(msg)
def filehash(p):
    with P(p).open('rb') as f: return hashlib.file_digest(f,'sha256').hexdigest()
def sha(b): return hashlib.sha256(b).hexdigest()
def write(path,data):
    b=(json.dumps(data,sort_keys=True,indent=2)+'\n').encode()
    with P(path).open('xb') as f: f.write(b)
def rawfile(path,b):
    with P(path).open('xb') as f: f.write(b)
def tool_module():
    global _toolchain_module
    if _toolchain_module is None:
        p=P(__file__).resolve().parent/TOOLCHAIN_INPUT_NAME
        require(filehash(p)==TOOLCHAIN_INPUT_SHA,'exact reviewed private official toolchain source')
        _toolchain_module=runpy.run_path(str(p))
        require(_toolchain_module['ACTIVE'] is True and _toolchain_module['BASIS']==BASIS,'exact reviewed active private official behavioral basis')
    return _toolchain_module
def probe_active():
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);work=rt/'headerless4-exact-hosted-output'
    return active(work if work.is_dir() and not work.is_symlink() else rt)
def command(argv,cwd=None,env=None,timeout=60):
    # Only exact short Node/npm version and readelf probes; no network/product.
    e=env if env is not None else {'PATH':os.environ['PATH'],'LC_ALL':'C.UTF-8','PYTHONDONTWRITEBYTECODE':'1'}
    out,err=tool_module()['bounded_owned'](argv,e,probe_active,timeout,(65536,65536),cwd=cwd)
    require(not err,'exact bounded short probe stderr');return out
def git(root,*args,stdin=None):
    # Exact no-lazy/read-only Git tree/source probes and framed raw commit
    # hash-object stdin (no -w). Input and both streams bounded before capture.
    e={'PATH':os.environ['PATH'],'LC_ALL':'C.UTF-8','GIT_OPTIONAL_LOCKS':'0','GIT_NO_LAZY_FETCH':'1','GIT_TERMINAL_PROMPT':'0'}
    out,err=tool_module()['bounded_owned'](['git','-C',str(root),*args],e,probe_active,60,(1_048_576,65536),stdin=stdin)
    require(not err,'exact bounded Git probe stderr');return out
def path_state(p):
    def ident(s):
        return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns,'size':s.st_size}
    p=P(p); s=p.lstat()
    require(stat.S_ISREG(s.st_mode),'regular file required')
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW)
    try:
        b=os.fstat(fd); require(ident(s)==ident(b) and stat.S_ISREG(b.st_mode),'nofollow file identity')
        h=hashlib.sha256()
        while chunk:=os.read(fd,1<<20): h.update(chunk)
        require(ident(os.fstat(fd))==ident(s) and ident(p.lstat())==ident(s),'file stamps preserved')
    finally: os.close(fd)
    return {**ident(s),'sha256':h.hexdigest()}
def source_identity(root,oid,tree,parent=None):
    require(root.is_dir() and not root.is_symlink(),'source checkout directory')
    require(git(root,'rev-parse','HEAD').decode().strip()==oid,'source HEAD')
    raw=git(root,'cat-file','commit',oid)
    head=raw.split(b'\n\n',1)[0].splitlines()
    require(head[0]==b'tree '+tree.encode(),'raw source tree')
    if parent is not None: require([x for x in head if x.startswith(b'parent ')]==[b'parent '+parent.encode()],'raw source parent')
    require(git(root,'hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==oid,'genuine commit framing')
    require(git(root,'rev-parse','HEAD^{tree}').decode().strip()==tree,'actual tree')
    require(git(root,'status','--porcelain=v1', '--untracked-files=all')==b'','source dirt')
    return {'commit':oid,'tree':tree,'parents':[x.decode()[7:] for x in head if x.startswith(b'parent ')],'raw_commit_sha256':sha(raw),'raw_commit_bytes':len(raw),'clean':True}
def source_rows(root):
    rows={}
    for row in git(root,'ls-tree','-rz','HEAD').split(b'\0'):
        if not row:continue
        m,n=row.split(b'\t',1); mode,typ,oid=m.decode().split()
        require(typ=='blob' and n.decode() not in rows,'tree row')
        rows[n.decode()]=[mode,oid]
    return rows
def resource_module():
    global _resource_module
    if _resource_module is None:
        p=P(__file__).resolve().parent/RESOURCE_NAME;require(filehash(p)==RESOURCE_SHA,'exact reviewed cgroup2 route adapter')
        _resource_module=runpy.run_path(str(p))
    return _resource_module
def cgroup_proof():
    return resource_module()['route_proof']()
def resources(root):
    return {'epoch':time.time(),**resource_module()['sample'](root)}
def active(root,reserve=0):
    s=resources(root); require(s['effectiveRam']>=ACTIVE_RAM and s['tmp']>=WORK_DISK_FLOOR+reserve and s['shm']>=SHM_FLOOR,'resource floor active')
    return s
def use_guard(work,label,cmd,cwd,env,want=0):
    require(filehash(GUARD)==GUARD_SHA,'reviewed guard source')
    rp,lp,rcp=(work/(label+s) for s in ('.resource.json','.log','.rc'))
    route_path=work/(label+'.cgroup.jsonl')
    route_before=cgroup_proof();route_initial=None;route_before_bytes=None
    def route_state():
        # Route evidence is independently bounded to two 64KiB rows.
        # No generic until-EOF hash may extend this exact metadata bound.
        def ident(st):
            return {'dev':st.st_dev,'ino':st.st_ino,'mode':stat.S_IMODE(st.st_mode),'nlink':st.st_nlink,'mtime_ns':st.st_mtime_ns,'ctime_ns':st.st_ctime_ns,'size':st.st_size}
        active(work);s=route_path.lstat()
        require(stat.S_ISREG(s.st_mode) and s.st_nlink==1 and stat.S_IMODE(s.st_mode)==0o600 and 0<s.st_size<=131072,'bounded exact private route evidence')
        fd=os.open(route_path,os.O_RDONLY|os.O_NOFOLLOW)
        try:
            require(ident(os.fstat(fd))==ident(s),'exact nofollow route identity')
            h=hashlib.sha256();remaining=s.st_size
            while remaining:
                active(work);b=os.read(fd,min(65536,remaining));require(0<len(b)<=remaining,'actual route evidence not truncated');h.update(b);remaining-=len(b);active(work)
            require(os.read(fd,1)==b'','route evidence did not grow beyond sampled size')
            require(ident(os.fstat(fd))==ident(s)==ident(route_path.lstat()),'route evidence identity preserved')
        finally:os.close(fd)
        active(work);return {**ident(s),'sha256':h.hexdigest()}
    def route_row(stage,route,rc=None):
        nonlocal route_initial,route_before_bytes
        row={'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':stage,'route':route}
        if stage=='after':row['guard_outer_rc']=rc
        b=(json.dumps(row,sort_keys=True,separators=(',',':'))+'\n').encode();require(len(b)<=65536,'bounded exact route proof row')
        active(work)
        if stage=='before':
            fd=os.open(route_path,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
        else:
            require(route_initial is not None and route_before_bytes is not None and route_state()==route_initial,'exact original owned before route proof')
            fd=os.open(route_path,os.O_WRONLY|os.O_APPEND|os.O_NOFOLLOW)
        try:
            st=os.fstat(fd);require(stat.S_ISREG(st.st_mode) and st.st_nlink==1 and stat.S_IMODE(st.st_mode)==0o600,'exact private owned route evidence')
            if stage=='after':
                require((st.st_dev,st.st_ino,st.st_size)==(route_initial['dev'],route_initial['ino'],route_initial['size']),'same exact before route inode')
            view=memoryview(b)
            while view:
                count=os.write(fd,view);require(0<count<=len(view),'exact route write');view=view[count:]
            os.fsync(fd)
        finally:os.close(fd)
        actual=route_state()
        if stage=='before':
            route_initial=actual;route_before_bytes=b
            require(route_initial['size']==len(b) and route_initial['sha256']==sha(b),'actual before route row')
        else:
            require((actual['dev'],actual['ino'])==(route_initial['dev'],route_initial['ino']) and actual['size']==len(route_before_bytes)+len(b) and actual['sha256']==sha(route_before_bytes+b),'actual complete exact before/after route rows')
        active(work)
    route_row('before',route_before)
    e={**env,'MODPKG_GUARD_WORKDIR':str(work)}
    # Keep raw unmodified when within the exact bound. Overflow is adverse:
    # interrupt the guard ONCE through its original KeyboardInterrupt branch,
    # which drains the already owned child group, continue draining its pipe,
    # retain only the exact bounded prefix, and never qualify this stage.
    # No timeout around the original owned-child guard.
    cap=4_000_000; kept=0; total=0; overflow=False; interrupted=False; signal_attempted=False; r=None; rc=None
    def interrupt_owned_guard_once():
        nonlocal interrupted,signal_attempted
        if r is not None and r.poll() is None and not signal_attempted:
            signal_attempted=True
            try:r.send_signal(signal.SIGINT);interrupted=True
            except ProcessLookupError:pass
    try:
        with lp.open('xb') as out:
            r=subprocess.Popen([sys.executable,'-B',str(GUARD),str(rp),label,*cmd],cwd=cwd,env=e,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
            while b:=os.read(r.stdout.fileno(),1<<16):
                total+=len(b); n=min(len(b),cap-kept)
                if n: require(out.write(b[:n])==n,'bounded raw log short write');kept+=n
                if total>cap and not overflow:
                    overflow=True;interrupt_owned_guard_once()
            r.stdout.close()
            rc=r.wait();out.flush();os.fsync(out.fileno())
    except BaseException as exc:
        # Exact owned guard only. On any capture/parent failure use the
        # same once-only SIGINT path, drain available pipe, close it and
        # wait for the original guard to finish its own child cleanup.
        # If drain itself fails, preserve that fact and still wait.
        drain_error=None
        if r is not None:
            interrupt_owned_guard_once()
            try:
                if r.stdout is not None and not r.stdout.closed:
                    while chunk:=os.read(r.stdout.fileno(),1<<16):total+=len(chunk)
            except BaseException as drain:drain_error=type(drain).__name__
            finally:
                try:
                    if r.stdout is not None and not r.stdout.closed:r.stdout.close()
                finally:rc=r.wait()
        if rc is not None and not rcp.exists():rawfile(rcp,(str(rc)+'\n').encode())
        write(work/(label+'.log-capture-stop.json'),{'status':'STOP_CAPTURE_ERROR_PRESERVE_EXACT_KNOWN_PREFIX_NO_RETRY','cap':cap,'observed_total_pipe_bytes':total,'retained_file_bytes':lp.stat().st_size if lp.is_file() else 0,'exception_type':type(exc).__name__,'drain_exception_type':drain_error,'guard_started':r is not None,'guard_sigint_attempted_once':signal_attempted,'guard_sigint_sent_once':interrupted,'guard_terminal_rc':rc,'guard_receipt_present':rp.is_file()})
        if rc is not None:
            try:route_row('after',cgroup_proof(),rc)
            except BaseException:pass # preserve actual before-only proof; no qualification
        raise
    rawfile(rcp,(str(rc)+'\n').encode())
    route_after=cgroup_proof();route_row('after',route_after,rc)
    require(route_after==route_before,'actual cgroup2 route/ancestor proof unchanged over guarded stage')
    if overflow:
        write(work/(label+'.log-overflow.json'),{'status':'STOP_BOUNDED_RAW_PREFIX_NOT_QUALIFIED','cap':cap,'retained_exact_prefix_bytes':kept,'observed_total_pipe_bytes':total,'guard_sigint_sent_once':interrupted,'guard_terminal_rc':rc,'guard_receipt_present':rp.is_file()})
        raise RuntimeError('exact raw log capacity exceeded, preserve partial; no retry')
    require(rp.is_file(),'guard terminal receipt missing')
    j=json.loads(rp.read_bytes()); rows=j['preflight']
    lines=lp.read_bytes().splitlines()
    actual_admit=[json.loads(x[len(b'RESOURCE_ADMISSION '):]) for x in lines if x.startswith(b'RESOURCE_ADMISSION ')]
    actual_receipt=[json.loads(x[len(b'RESOURCE_RECEIPT '):]) for x in lines if x.startswith(b'RESOURCE_RECEIPT ')]
    require(actual_admit==rows and actual_receipt==[j],'exact inline raw guard receipt/admission join')
    require(j['command']==cmd and j['label']==label and len(rows)==3,'exact guard argv/label/admission')
    require(all(s['effectiveRam']>=ADMISSION_RAM and s['tmp']>=WORK_DISK_FLOOR and s['shm']>=SHM_FLOOR for s in rows),'admission floor')
    require(all(rows[i+1]['epoch']-rows[i]['epoch']>=8 for i in range(2)),'admission spacing')
    require(j['guard_stop'] is None and j['owned_leader_exited'] and j['compiler_started'] and j['exit']==want and rc==want,'actual guard terminal')
    require(all(j['minima'][k]>=v for k,v in {'effectiveRam':ACTIVE_RAM,'tmp':WORK_DISK_FLOOR,'shm':SHM_FLOOR}.items()),'active floor')
    require(lp.stat().st_size<=4_000_000,'bounded log')
    return {'guard_sha256':filehash(rp),'log_sha256':filehash(lp),'rc':want,'minima':j['minima'],'actual_elapsed_s_not_performance_claim':j['elapsed_s'],'actual_cgroup_route_sibling_sha256':route_state()['sha256'],'actual_cgroup_route_before_after_equal':True}
def exact_copy(src,dst,work,receipt):
    # Fixed cap and reserve for both future pair archives + their restore.
    a=path_state(src); require(0<a['size']<=COPY_CAP,'exact bounded producer size')
    pre=active(work,2*ARCHIVE_CAP+2*COPY_CAP+a['size'])
    require(pre['effectiveRam']>=ADMISSION_RAM,'copy admission RAM')
    require(dst.parent.is_dir() and not dst.parent.is_symlink() and stat.S_IMODE(dst.parent.stat().st_mode)==0o700,'private immutable directory')
    fd=os.open(src,os.O_RDONLY|os.O_NOFOLLOW); out=None; copied=0; samples=[]; ok=False
    try:
        s=os.fstat(fd); require(s.st_dev==a['dev'] and s.st_ino==a['ino'] and s.st_size==a['size'] and s.st_mtime_ns==a['mtime_ns'] and s.st_ctime_ns==a['ctime_ns'],'source fd exact')
        out=os.open(dst,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
        while copied<a['size']:
            samples.append({'stage':'before_chunk_read','copied':copied,**active(work)})
            b=os.read(fd,min(1<<20,a['size']-copied));require(bool(b),'source truncated')
            v=memoryview(b)
            while v:
                samples.append({'stage':'before_chunk_write','copied':copied,**active(work)})
                n=os.write(out,v); require(0<n<=len(v),'short write invalid'); copied+=n; v=v[n:]
                samples.append({'stage':'after_chunk_write','copied':copied,**active(work)})
        require(os.read(fd,1)==b'' and copied==a['size'],'source excess byte')
        samples.append({'stage':'before_fsync','copied':copied,**active(work)}); os.fsync(out)
        samples.append({'stage':'after_fsync','copied':copied,**active(work)}); os.fchmod(out,0o500)
        samples.append({'stage':'before_metadata_fsync','copied':copied,**active(work)});os.fsync(out)
        samples.append({'stage':'after_metadata_fsync','copied':copied,**active(work)})
        require(path_state(src)==a,'source identity preserved')
        b=path_state(dst);require(b['size']==a['size'] and b['sha256']==a['sha256'] and b['nlink']==1 and b['mode']==0o500 and (b['dev'],b['ino'])!=(a['dev'],a['ino']),'immutable copy identity')
        os.lseek(fd,0,os.SEEK_SET)
        checked=os.open(dst,os.O_RDONLY|os.O_NOFOLLOW)
        try:
            st=os.fstat(checked); require((st.st_dev,st.st_ino)==(b['dev'],b['ino']),'checked immutable fd')
            while True:
                samples.append({'stage':'before_full_copy_compare_read','copied':copied,**active(work)})
                q=os.read(fd,1<<20); z=os.read(checked,1<<20);require(q==z,'full byte copy mismatch')
                if not q:break
        finally:os.close(checked)
        require(path_state(src)==a and path_state(dst)==b,'source and immutable stamps after compare')
        ok=True
    finally:
        if out is not None:os.close(out)
        os.close(fd)
        write(receipt,{'status':'PASS_EXACT_BOUNDED_COPY' if ok else 'STOP_PRESERVE_OWNED_PARTIAL','actual_copied_bytes':copied,'source':a,'preflight':pre,'samples':samples})
    return b
def prepare_npm(work,env,node):
    tgz=work/'npm-12.2.3.tgz'; unpack=work/'stock'; unpack.mkdir(mode=0o700)
    stock_guard=use_guard(work,'stock-npm-fetch',['taskset','-c','0','curl','--fail','--silent','--show-error','--location','--proto','=https','--proto-redir','=https','--max-time','120','--max-filesize',str(NPM_BYTES),'--output',str(tgz),NPM_URL],work,env)
    require(tgz.stat().st_size==NPM_BYTES and filehash(tgz)==NPM_SHA and hashlib.sha1(tgz.read_bytes()).hexdigest()==NPM_SHA1 and base64.b64encode(hashlib.sha512(tgz.read_bytes()).digest()).decode()==NPM_SRI,'npm distribution exact digest')
    # Verified official immutable archive; only extract bounded regular files
    # and directories under exact package prefix, never links or special paths.
    total=0; seen=set()
    with tarfile.open(tgz,'r:gz') as t:
        for x in t:
            p=pathlib.PurePosixPath(x.name)
            require(not p.is_absolute() and '..' not in p.parts and p.parts and p.parts[0]=='package' and x.name not in seen,'safe npm archive member')
            require(x.isfile() and x.type==tarfile.REGTYPE,'exact observed regular-only npm archive')
            seen.add(x.name);total+=x.size
            require(len(seen)<=1943 and total<=12_467_986,'exact observed bounded stock archive expanded size')
            out=unpack.joinpath(*p.parts)
            if x.isdir():out.mkdir(mode=0o700,parents=True,exist_ok=True)
            else:
                out.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
                active(work)
                with t.extractfile(x) as i,out.open('xb') as o:
                    left=x.size
                    while left:
                        active(work); data=i.read(min(1<<20,left));require(bool(data),'truncated exact npm member')
                        require(o.write(data)==len(data),'npm member short write');left-=len(data);active(work)
                    require(i.read(1)==b'','npm member exceeded exact size')
                require(out.stat().st_size==x.size,'exact extracted file size')
    require(len(seen)==1943 and total==12_467_986,'exact observed stock member roster count and bytes')
    npm=unpack/'package'; require(all(filehash(npm/k)==v for k,v in NPM_FILES.items()),'exact distribution files')
    require(command([str(node),str(npm/'bin/npm-cli.js'),'--version'],env=env).strip()==b'12.2.3','stock version')
    return {'tar_sha256':filehash(tgz),'tar_sha1':NPM_SHA1,'tar_bytes':tgz.stat().st_size,'stock_files':NPM_FILES,'extracted_regular_member_count':len(seen),'extracted_payload_bytes':total,'npm_version':'12.2.3'},stock_guard
def main():
    require(ACTIVE,'source-only pending final exact activation; no execution')
    require(os.name=='posix' and os.uname().sysname=='Linux' and os.uname().machine=='x86_64' and 0 in os.sched_getaffinity(0),'exact Linux x86_64 CPU0')
    require(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']=='external-headerless4-exact' and re.fullmatch(r'[1-9][0-9]{0,19}',os.environ['GITHUB_RUN_ID']) and re.fullmatch(r'[0-9a-f]{64}',os.environ['GITHUB_SHA']),'exact approved future behavioral-only run')
    os.umask(0o077)
    checkout=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True)
    require(checkout.is_dir() and rt.is_dir(),'actual runner paths')
    work=rt/'headerless4-exact-hosted-output'; require(not work.exists() and not work.is_symlink(),'no output overwrite')
    require(resources(rt)['effectiveRam']>=ADMISSION_RAM and resources(rt)['tmp']>=WORK_DISK_FLOOR and resources(rt)['shm']>=SHM_FLOOR,'initial original resources')
    cg=cgroup_proof()
    toolchain_module=tool_module()
    # Early workflow step must have passed strict cgroup/source/Python preflight
    # before Node/toolchain or extra subject/oracle checkouts. Never synthesize it.
    early_path=rt/toolchain_module['EARLY_NAME']
    require(early_path.is_file() and not early_path.is_symlink(),'actual early strict route receipt required')
    work.mkdir(mode=0o700);require(rt.stat().st_dev==work.stat().st_dev,'monitored actual private disk')
    active_fn=lambda:active(work)
    early,early_sha=toolchain_module['consume_early'](work,active_fn)
    require(early['route']==cg,'same actual early strict cgroup route')
    helper=checkout/'helper'; raw=git(helper,'cat-file','commit','HEAD'); lines=raw.split(b'\n\n',1)[0].splitlines()
    require([x for x in lines if x.startswith(b'parent ')]==[b'parent '+SUBJECTS['candidate'][0].encode()],'helper direct candidate only')
    helper_oid=git(helper,'rev-parse','HEAD').decode().strip();helper_tree=git(helper,'rev-parse','HEAD^{tree}').decode().strip()
    require(helper_oid==os.environ['GITHUB_SHA'] and git(helper,'hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==helper_oid and lines[0]==b'tree '+helper_tree.encode() and git(helper,'status','--porcelain=v1')==b'','helper genuine raw commit/tree current exact run checkout')
    diff=git(helper,'diff-tree','--no-commit-id','-r','--name-status','HEAD^','HEAD').decode().splitlines()
    require(HELPER_ALLOWED and sorted(diff)==sorted('A\t'+p for p in HELPER_ALLOWED) and early['helper']['commit']==helper_oid and early['helper']['tree']==helper_tree and early['helper']['added_paths']==diff,'exact reviewed added helper paths and early identity')
    before={k:source_identity(checkout/k,*v) for k,v in SUBJECTS.items()}
    a,z=(source_rows(checkout/k) for k in ('parent','candidate'))
    require(len(a)==len(z)==2058 and set(a)==set(z) and {k for k in a if a[k]!=z[k]}==CHANGED and all(a[k][0]==z[k][0]=='100644' for k in CHANGED),'exact 2058 product source closure and delta')
    require(all(filehash(checkout/k/'Cargo.lock')==LOCK_SHA and filehash(checkout/k/NAMED_PATH)==NAMED_SHA for k in SUBJECTS),'same lock and named source')
    stock=source_identity(checkout/'stock-source',STOCK_COMMIT,STOCK_TREE)
    require(git(checkout/'stock-source','rev-parse','HEAD:'+STOCK_PRUNER).decode().strip()==STOCK_BLOB and filehash(checkout/'stock-source'/STOCK_PRUNER)==STOCK_SOURCE_SHA,'exact literal stock fixture')
    named=source_identity(checkout/'named-source',NAMED_COMMIT,NAMED_TREE)
    require(filehash(checkout/'named-source'/NAMED_PATH)==NAMED_SHA,'exact historical named fixture')
    write(work/'source-before.json',{'subjects':before,'stock':stock,'named':named,'helper_commit':helper_oid,'helper_added_paths':diff,'cgroup':cg,'affinity':sorted(os.sched_getaffinity(0)),'early_route_preflight_sha256':early_sha,'helper_raw_tree_proof':early['helper'],'python_identity':early['python_identity']})
    node=P(shutil.which('node') or '').resolve(strict=True)
    require(node.is_file() and node.stat().st_size==NODE_BYTES and filehash(node)==NODE_SHA and command([str(node),'--version']).strip()==b'v24.24.0','exact official Node distribution bytes')
    # No global toolchain/cache, inherited profile overrides, GitHub credentials,
    # or foreign target; only the same-host fresh private homes, exact official
    # Rust1.101 installation, and the original debug build profile.
    private_home=work/'home';cargo_home=work/'cargo';rustup_home=work/'rustup';target=work/'target'
    for p in (private_home,cargo_home,rustup_home,target):p.mkdir(mode=0o700)
    rustup_manager=P(shutil.which('rustup') or '').resolve(strict=True)
    require(rustup_manager.is_file() and not rustup_manager.is_symlink(),'actual existing official rustup executable')
    base_path=os.pathsep.join((str(node.parent),str(rustup_manager.parent),str(P(sys.executable).parent),'/usr/bin','/bin'))
    env={'PATH':base_path,'HOME':str(private_home),'TMPDIR':str(private_home),'TMP':str(private_home),'TEMP':str(private_home),'LC_ALL':'C.UTF-8','CARGO_HOME':str(cargo_home),'RUSTUP_HOME':str(rustup_home),'CARGO_TARGET_DIR':str(target),'CARGO_BUILD_JOBS':'1','CARGO_INCREMENTAL':'0','CARGO_PROFILE_DEV_DEBUG':'0','CARGO_PROFILE_TEST_DEBUG':'0','GIT_TERMINAL_PROMPT':'0','GIT_OPTIONAL_LOCKS':'0','GIT_NO_LAZY_FETCH':'1','PYTHONDONTWRITEBYTECODE':'1'}
    require(all(p.stat().st_dev==work.stat().st_dev for p in (private_home,cargo_home,rustup_home,target)),'all private producer paths on guarded device')
    identity_receipt,identity_receipt_sha=toolchain_module['prepare_toolchain'](work,use_guard,env,active_fn)
    identity=identity_receipt['identity'];identity_sha=identity_receipt['identity_sha256'];require(identity_receipt['basis']==BASIS and identity_receipt['release']=='1.101.0' and identity['route']==cg,'actual exact approved private official toolchain')
    require(identity['actual_host']['python_identity']==early['python_identity'] and identity['actual_host']['affinity']==sorted(os.sched_getaffinity(0)),'same actual host Python and outer affinity')
    rawfile(work/'cargo-version.log',identity['actual_binaries']['cargo']['raw_version_stdout'].encode())
    rawfile(work/'rustc-version.log',identity['actual_binaries']['rustc']['raw_version_stdout'].encode())
    npm,stock_guard=prepare_npm(work,env,node)
    write(work/'stock-input.json',{'official_node_bytes':NODE_BYTES,'official_node_sha256':NODE_SHA,'npm':npm})
    locked={}
    for k in ('parent','candidate'):
        require(source_identity(checkout/k,*SUBJECTS[k])==before[k],'source before locked fetch')
        locked[k]=use_guard(work,k+'-locked-cargo-fetch',LOCKED_FETCH,checkout/k,env)
        require(source_identity(checkout/k,*SUBJECTS[k])==before[k],'source after locked fetch')
    binary=target/'debug/mod'; own=work/'immutable'; own.mkdir(mode=0o700)
    results={};toolchain_rechecks={}
    for k in ('parent','candidate'):
        require(source_identity(checkout/k,*SUBJECTS[k])==before[k],'source before build')
        toolchain_rechecks[k+'-before']=toolchain_module['recheck'](work,env,active_fn,k+'-before')
        g=use_guard(work,k+'-stable-build',BUILD,checkout/k,env)
        toolchain_rechecks[k+'-after']=toolchain_module['recheck'](work,env,active_fn,k+'-after')
        require(source_identity(checkout/k,*SUBJECTS[k])==before[k],'source after build')
        immutable=own/(k+'-mod'); s=exact_copy(binary,immutable,work,work/(k+'-copy.resource.json'))
        rawfile(work/(k+'-readelf.log'),command(['readelf','-h',str(immutable)],env=env))
        results[k]={'source':before[k],'guard':g,'immutable':s,'immutable_relative_path':'immutable/'+k+'-mod','copy_receipt_sha256':filehash(work/(k+'-copy.resource.json'))}
    require(results['parent']['immutable']['sha256']!=results['candidate']['immutable']['sha256'],'actual candidate must differ from parent binary')
    require(path_state(own/'parent-mod')==results['parent']['immutable'] and path_state(own/'candidate-mod')==results['candidate']['immutable'],'both immutable preserved')
    after={k:source_identity(checkout/k,*v) for k,v in SUBJECTS.items()};require(after==before,'both source after')
    require(toolchain_module['helper_identity']()==early['helper'] and toolchain_module['python_identity'](active_fn)==early['python_identity'] and cgroup_proof()==cg,'same exact helper/source/host route after producers')
    require(toolchain_module['identity'](work,env,active_fn)==identity,'same actual private official toolchain after all production')
    write(work/'source-after.json',after)
    require(set(toolchain_rechecks)=={'parent-before','parent-after','candidate-before','candidate-after'},'all four exact per-arm stable private toolchain rechecks')
    require(all(v['identity_sha256']==identity_sha for v in toolchain_rechecks.values()),'exact same stable identity in all recheck receipts')
    write(work/'producer-pair.json',{'kind':'ACTUAL_HOSTED_HEADERLESS4_1_101_OFFICIAL_PRIVATE_TOOLCHAIN_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM','behavioral_toolchain_release':'1.101.0','actual_toolchain_basis':BASIS,'actual_toolchain_identity_receipt_sha256':identity_receipt_sha,'actual_verified_host_toolchain_identity_sha256':identity_sha,'actual_toolchain_install_guard':identity_receipt['toolchain_install_guard'],'actual_toolchain_rechecks':toolchain_rechecks,'actual_direct_build_command':BUILD,'actual_controlled_compiler_environment':identity['actual_controlled_compiler_environment'],'subjects':results,'locked_prep':locked,'stock_fetch_guard':stock_guard,'early_route_preflight_sha256':early_sha,'source_pair_exact':True,'guard_sha256':GUARD_SHA,'actual_resource_post':active(work,2*ARCHIVE_CAP),'producer_archive_restore_REQUIRED_BEFORE_RUNTIME':True,'no_local_e5c_or_p0_or_performance_equivalence_claim':True})
if __name__=='__main__': main()
