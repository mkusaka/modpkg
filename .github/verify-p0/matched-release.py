"""Verification-only same-host exact P0 release pair; not a product command."""
import argparse
import base64
import hashlib
import itertools
import io
import json
import math
import os
from pathlib import Path
import platform
import re
import selectors
import runpy
import shutil
import signal
import stat
import statistics
import subprocess
import sys
import tempfile
import time
import zipfile

PARENT = '0a03c62a4aaabe1a42c194db601da21956bf2b790d9dac9878afaa95372551da'
PARENT_TREE = '0d1a9bb35efa54bae3a084b2d0c343230868f47fc88ce1d35a1241174d19b1e3'
CANDIDATE = '6fc504be14526376c5f3354dd61d8c8a30ae9a1122f33eb6658c97bff55f035a'
CANDIDATE_TREE = '97535c39c7706333191a599416647b490e21db8b94d126fe2a5882a6460093b3'
LOCK = 'f6fe580c1a3652c604d1ede19a89cea53642856e1671bc94229b5ae6eb32ea92'
RUST = '1.101.0'
RUST_COMMIT = '4fe83d837d4fb63f0c49e9bf5c74ea07cb8ced25'
BRANCH = 'refs/heads/codex/verify-p0-matched-release-6fc504be'
REV = '6a6a4398d6c9ee72459491d89c81b818fc26e949'
NODE_SHA = '33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f'
NODE_SIZE = 126954960
NPM_PIN = 'sha512-ovmNRRe76Jvcp1E6iOePQ6H9Zr4XMOrqgfaeGNhtRvP3XSl2Lo/a9C1N5/jRlLLrsqCem/omgGdZHpZ5a6yn1Q=='
NPM_ARCHIVE_SHA = 'fa0711dd513fa1386bbad3962a292cb813461cb57dedf07d6eb7efe76dffe897'
NPM_ARCHIVE_SHA1 = '89b6df9d73dd53916e4a0ccbc01d6f9ce8837933'
NPM_ENTRY_SHA = '8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7'
NPM_PACKAGE_SHA = '3505d44ebff0d0a0eac3372a0b3bd61d7278e4dab0b5af84c310fe23a8c627cd'
HELPERS = {
    'tools/measure-command.py': '056ea5385dfaebc4755702eb0296d26fb1d98dffdc1e3e1688a61c40aade370d',
    'tools/bench-project.py': '3c470866214a95bcb61005678a761acbd972b8ab305ea36b5f9e8329de623003',
    'tools/tree-parity.py': 'f4226e51792b79cbe18970bf54231acec08efa8582eb07c1e1439cbf619c8e8a',
    'tools/check-project-leaf-removal.py': 'e3d7a9fef17df22995c687a2c23c833abaecbbb4ba46edea83c4ef73fb0ccd16',
    'tools/projects.txt': 'e6a6ba0e0afe86072f388c1590ab5ed79f8b542142d5d73a675227a290070634',
}
TINY_PINS = {'package.json': '5e3d417995d176263269821574d658ba74340f06e375c8f4a7e6fb7f7ea0b9ad',
             'package-lock.json': '7bc360db502236e0715b35bd95a9cf3a5edb47c4edc463d477050990d28fea04'}
PLAN_SHA = '5b443c269547dcb88ae73e45883ac2131085755538e8dd3a55c4322f15bcfbc1'
TOOLS = ('npm', 'parent', 'candidate')
ORDERS = [('npm','parent','candidate'),('parent','candidate','npm'),('candidate','npm','parent'),
          ('candidate','parent','npm'),('npm','candidate','parent'),('parent','npm','candidate')]
FLAGS = ['--offline','--ignore-scripts','--no-audit','--no-fund']
HIDDEN = 'node_modules/.package-lock.json'
ERROR = {'code':'ENOTCACHED','detail':'','summary':"request to https://registry.npmjs.org/husky failed: cache mode is 'only-if-cached' but no cached response is available."}
EXPECTED = {
 'tiny': {'initial_entries':31,'initial_tree':'5c1177fa49989a4f67da0cf2e3990dad621946565e78f1e0614c430ca5551499', 'after_entries':22,'survivors':14,
          'after_tree':'d7b9ba3c83cabcba76d97748144177bb40bda280f66825772f077939056bbaf1','reverse_tree':'af1b4327cf33eb50200a680f3bbc9f5ac24758c00b0077413630a8899229b28d',
          'public':'237cf552da20a30d5a9b8d706a6972818bceb2ca9b70f1e1fd1e366dd4989d3c','hidden':'a6d86af8bf430fe8d1e90ce58eac40716267b59f7fd605743ee0f4cb261c7d8d'},
 'lowdb': {'initial_entries':819,'initial_tree':None,'after_entries':810,'survivors':749,
           'after_tree':'68bd9b35d8435743006dbf892e29a2815a07a9f6fcdc992b452981f5e8b75148','reverse_tree':'8ac9ea4b3f778bd312488989a8785947d67e2689a316a664972c407eae9c4058',
           'public':'09d00f9b993b14ccbf0103688e1878993d5014f89c4eb0479a03128921068295','hidden':'d2c6631f4b5e488fa27f92babf9e5be859def851edafeeee8b1cc6cb84a607e3'},
}
# Prospective stricter producer floors; root must freeze these or a stricter
# recovered original floor before any launch. Runtime floors are unchanged.
RELEASE = (5_100_000_000,4_300_000_000,3_000_000_000,3_200_000_000)
RUNTIME = (2_000_000_000,1_400_000_000,400_000_000,750_000_000)
JOB_SECONDS = 70*60
EVIDENCE_CAP = 16*1024*1024
RAW_CAP = 128*1024*1024
RAW_FILE_CAP = 8*1024*1024
COMMAND_STREAM_CAP = 2*1024*1024
NETWORK_PROOF_CAP = 16*1024
FAILURE_RESERVE = 4*1024*1024
COMPACT_FAILURE_CAP = 256*1024
EVIDENCE_ROOT = None
MEMBER_BYTES = {}
RAW_WRITTEN = 0
HERE = Path(__file__).resolve().parent


class LingeringGroup(RuntimeError): pass
class EvidenceLimit(RuntimeError): pass


def need(ok, why):
    if not ok:
        raise ValueError(why)


def digest(p, algo='sha256'):
    with Path(p).open('rb') as f:
        return hashlib.file_digest(f,algo).hexdigest()


def jbytes(x): return (json.dumps(x,indent=2,sort_keys=True)+'\n').encode()


def allowed_names():
    names = {'negative-controls.json','official-node-preflight.json','oracle.json','tiny-input-proof.json','lowdb-input-proof.json',
             'toolchain.json','host.json','parent-producer.json','candidate-producer.json','result.json','failure.json'}
    admissions = ('network-isolation-preflight','toolchain','parent-release','candidate-release','tiny-trials','lowdb-trials')
    names.update(x+'.admission.json' for x in admissions)
    commands = {'network-isolation-preflight-command','lowdb-git-init','lowdb-fetch','oracle-install','toolchain-install',
                'parent-locked-fetch','candidate-locked-fetch','parent-release-build','candidate-release-build'}
    commands.update(f'public-seed-{i:02}' for i in range(10))
    offline = {'network-isolation-preflight-command'}
    for fixture in ('tiny','lowdb'):
        for i in range(7):
            names.add(f'{fixture}-{i}-pair.json')
            for runner in TOOLS:
                prefix=f'{fixture}-{i}-{runner}';names.add(prefix+'.raw.json')
                for step in ('ci','timed-install','failed-inverse'):offline.add(prefix+'-'+step)
    commands.update(offline)
    for label in commands:names.update(label+'.'+x for x in ('stdout','stderr','guard.json'))
    names.update(x+'.network.json' for x in offline)
    return frozenset(names)


ALLOWED_NAMES=allowed_names()


def evidence_name(path):
    need(path.parent==EVIDENCE_ROOT and path.name in ALLOWED_NAMES,'unexpected generated evidence path')
    return path.name


def evidence_cap(name):
    if name.endswith(('.stdout','.stderr')):return COMMAND_STREAM_CAP
    if name.endswith('.network.json'):return NETWORK_PROOF_CAP
    if name=='failure.json':return 16*1024
    return RAW_FILE_CAP


def open_member(path):
    name=evidence_name(path);need(name not in MEMBER_BYTES,'duplicate evidence member')
    flags=os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW|os.O_CLOEXEC
    fd=os.open(path,flags,0o600);MEMBER_BYTES[name]=0
    return os.fdopen(fd,'wb',buffering=0)


def permitted_bytes(total,used,member_cap,requested,emergency=False):
    limit=RAW_CAP if emergency else RAW_CAP-FAILURE_RESERVE
    return min(requested,max(0,min(member_cap-used,limit-total)))


def put_member(f,name,data,emergency=False):
    global RAW_WRITTEN
    # The controller alone writes evidence. Never allow a command to create
    # an unbounded raw log, or lend its file descriptor to a product child.
    n=permitted_bytes(RAW_WRITTEN,MEMBER_BYTES[name],evidence_cap(name),len(data),emergency)
    if n:
        written=f.write(data[:n]);need(written==n,'short evidence write');MEMBER_BYTES[name]+=n;RAW_WRITTEN+=n
    if n!=len(data):raise EvidenceLimit('raw evidence cap exceeded: '+name)


def emit(path,value,emergency=False):
    name=evidence_name(path)
    # Stream the JSON encoder so even a rejected large value does not first
    # allocate a second complete serialized byte buffer. A partial is kept
    # only as adverse evidence; it cannot produce a qualified result.
    enc=json.JSONEncoder(indent=2,sort_keys=True)
    with open_member(path) as f:
        buf=bytearray()
        for part in enc.iterencode(value):
            data=part.encode()
            if len(buf)+len(data)>64*1024 and buf:put_member(f,name,buf,emergency);buf.clear()
            # JSON scalar parts are still capped before writing. Normal raw
            # snapshot fields are small bounded strings; avoid per-token I/O.
            if len(data)>64*1024:put_member(f,name,data,emergency)
            else:buf.extend(data)
        buf.extend(b'\n');put_member(f,name,buf,emergency)


def evidence_fd(path,limit,expected=None):
    name=evidence_name(path)
    fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC)
    try:
        st=os.fstat(fd);ls=path.lstat()
        need(stat.S_ISREG(st.st_mode) and st.st_uid==os.getuid() and st.st_nlink==1 and (st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns,st.st_ctime_ns)==(ls.st_dev,ls.st_ino,ls.st_size,ls.st_mtime_ns,ls.st_ctime_ns),'unexpected evidence identity: '+name)
        if st.st_size>limit or (expected is not None and st.st_size!=expected):raise EvidenceLimit('evidence file size differs or exceeds cap: '+name)
        return fd,st
    except BaseException:os.close(fd);raise


def same_file(st,other):
    return (st.st_dev,st.st_ino,st.st_mode,st.st_uid,st.st_nlink,st.st_size,st.st_mtime_ns,st.st_ctime_ns)==(other.st_dev,other.st_ino,other.st_mode,other.st_uid,other.st_nlink,other.st_size,other.st_mtime_ns,other.st_ctime_ns)


def read_member(path):
    name=evidence_name(path);fd,st=evidence_fd(path,evidence_cap(name),MEMBER_BYTES[name])
    with os.fdopen(fd,'rb') as f:
        data=f.read(st.st_size+1);need(len(data)==st.st_size and same_file(st,os.fstat(f.fileno())) and same_file(st,path.lstat()),'evidence changed while reading')
    return data


def register_network_proof(path):
    global RAW_WRITTEN
    name=evidence_name(path)
    if not os.path.lexists(path):return
    need(name not in MEMBER_BYTES and name.endswith('.network.json'),'duplicate network proof')
    fd,st=evidence_fd(path,NETWORK_PROOF_CAP);os.close(fd)
    if RAW_WRITTEN+st.st_size>RAW_CAP-FAILURE_RESERVE:raise EvidenceLimit('network proof exceeds raw cumulative cap')
    MEMBER_BYTES[name]=st.st_size;RAW_WRITTEN+=st.st_size


def child_env(root):
    # Fresh owner-only home; no GitHub token, npm auth or profile overrides.
    env = {k:os.environ[k] for k in ('PATH','LANG','LC_ALL','SSL_CERT_FILE','NODE_EXTRA_CA_CERTS') if k in os.environ}
    home=root/'home';home.mkdir(parents=True,exist_ok=True)
    env.update(HOME=str(home),USERPROFILE=str(home),TMPDIR=str(home),TEMP=str(home),TMP=str(home),LC_ALL='C',
               GIT_TERMINAL_PROMPT='0',GIT_OPTIONAL_LOCKS='0',GIT_NO_LAZY_FETCH='1',
               PYTHONDONTWRITEBYTECODE='1',npm_config_registry='https://registry.npmjs.org/',
               npm_config_ignore_scripts='true',npm_config_audit='false',npm_config_fund='false',
               npm_config_fetch_retries='0',npm_config_update_notifier='false')
    for k in ('userconfig','globalconfig'):
        p=home/(k+'.npmrc');p.touch(exist_ok=True);need(p.read_bytes()==b'','nonempty npm config');env['npm_config_'+k]=str(p)
    return env


def resources(root):
    ram=int(next(x.split()[1] for x in Path('/proc/meminfo').read_text().splitlines() if x.startswith('MemAvailable:')))*1024
    # Include every applicable cgroup-v2 ancestor. Nonstandard unavailable
    # cgroup accounting is a refusal, not permission to assume infinity.
    cg=Path('/sys/fs/cgroup');lines=Path('/proc/self/cgroup').read_text().splitlines()
    unified=[x.split(':',2)[2] for x in lines if x.startswith('0::')]
    need(len(unified)==1 and unified[0].startswith('/'),'unverified cgroup memory accounting')
    current=(cg/unified[0].lstrip('/')).resolve();need(current.is_relative_to(cg),'unknown cgroup path')
    for d in (current,*current.parents):
        if not d.is_relative_to(cg):break
        if (d/'memory.max').is_file():
            v=(d/'memory.max').read_text().strip()
            if v!='max':ram=min(ram,int(v)-int((d/'memory.current').read_text()))
    return dict(epoch=time.time(),monotonic=time.monotonic(),effective_ram=ram,tmp_free=shutil.disk_usage('/tmp').free,
                shm_free=shutil.disk_usage('/dev/shm').free,work_free=shutil.disk_usage(root).free)


def floor_ok(x,policy,start):
    ram,low,disk,shm=policy
    return x['effective_ram']>=(ram if start else low) and x['tmp_free']>=disk and x['work_free']>=disk and x['shm_free']>=shm


def admit(root,evidence,label,policy,deadline):
    xs=[]
    for i in range(3):
        x=resources(root);xs.append(x)
        if not floor_ok(x,policy,True) or time.monotonic()>=deadline:
            emit(evidence/(label+'.admission.json'),{'status':'DEFERRED','policy':policy,'samples':xs});raise ValueError('admission '+label)
        if i!=2:time.sleep(8)
    need(all(b['monotonic']-a['monotonic']>=8 for a,b in zip(xs,xs[1:])),'admission spacing')
    emit(evidence/(label+'.admission.json'),{'status':'PASS','policy':policy,'samples':xs})


def group_gone(pid):
    try:os.killpg(pid,0)
    except ProcessLookupError:return True
    return False


def stop_owned(child):
    if child.poll() is None:
        try:g=os.getpgid(child.pid)
        except ProcessLookupError:g=None
        if g not in (None,child.pid):return False
        if g==child.pid:
            try:os.killpg(child.pid,signal.SIGTERM)
            except ProcessLookupError:pass
        try:child.wait(timeout=4)
        except subprocess.TimeoutExpired:
            if g!=child.pid:return False
            try:os.killpg(child.pid,signal.SIGKILL)
            except ProcessLookupError:pass
            child.wait(timeout=4)
    return group_gone(child.pid)


def command(root,evidence,label,argv,cwd,env,deadline,policy=RUNTIME,timeout=180,expected=0):
    first=resources(root);need(floor_ok(first,policy,True) and time.monotonic()<deadline,'start floor '+label)
    samples=[first];status='INCOMPLETE';stop=None;output_stop=None;child=None;drained=True;rc=None;start=time.monotonic()
    stdout=evidence/(label+'.stdout');stderr=evidence/(label+'.stderr')
    try:
        with open_member(stdout) as o,open_member(stderr) as e,selectors.DefaultSelector() as sel:
            child=subprocess.Popen([str(v) for v in argv],cwd=cwd,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,start_new_session=True,umask=0o022,bufsize=0)
            drained=False;next_sample=start
            for stream,dest,path in ((child.stdout,o,stdout),(child.stderr,e,stderr)):
                os.set_blocking(stream.fileno(),False);sel.register(stream,selectors.EVENT_READ,(dest,path.name))
            try:
                while child.poll() is None or sel.get_map():
                    now=time.monotonic()
                    if now>=next_sample:
                        sample=resources(root);samples.append(sample);next_sample=now+.25
                        if not floor_ok(sample,policy,False):stop=sample;break
                    if now-start>timeout or now>=deadline:stop=resources(root);break
                    # The only bytes ever written come from bounded 64 KiB
                    # parent reads. If a cap is crossed, retain the bounded
                    # prefix, mark the exact failure and stop the owned group.
                    for key,_ in sel.select(max(0,min(.25,next_sample-now,deadline-now,timeout-(now-start)))):
                        try:data=os.read(key.fd,64*1024)
                        except BlockingIOError:continue
                        if not data:sel.unregister(key.fileobj);key.fileobj.close();continue
                        dest,name=key.data
                        try:put_member(dest,name,data)
                        except EvidenceLimit as ex:output_stop=str(ex);break
                    if output_stop is not None:break
                if stop is not None or output_stop is not None:drained=stop_owned(child)
                else:drained=child.poll() is not None and group_gone(child.pid)
                rc=child.poll()
            finally:
                # Close only our exact pipe endpoints, never a foreign path.
                for key in list(sel.get_map().values()):sel.unregister(key.fileobj);key.fileobj.close()
        samples.append(resources(root))
        if not drained:raise LingeringGroup('owned group not drained: '+label)
        if output_stop is not None:raise EvidenceLimit(output_stop)
        need(stop is None and all(floor_ok(x,policy,False) for x in samples),'active guard '+label)
        need(rc==expected,'exit differs '+label+' '+str(rc))
        result=read_member(stdout),read_member(stderr);status='PASS';return result
    except BaseException:
        if child is not None and not drained:drained=stop_owned(child)
        if not drained:raise LingeringGroup('retaining scratch for child group '+label)
        raise
    finally:
        emit(evidence/(label+'.guard.json'),dict(status=status,argv=[str(v) for v in argv],expected=expected,actual_exit=rc,
             policy=policy,timeout=timeout,guard_stop=stop,output_cap_stop=output_stop,owned_group_drained=drained,samples=samples,
             output_caps={'stdout':COMMAND_STREAM_CAP,'stderr':COMMAND_STREAM_CAP,'raw_bytes':RAW_CAP},
             output_bytes={n:MEMBER_BYTES.get(n,0) for n in (stdout.name,stderr.name)},
             minima={k:min(x[k] for x in samples) for k in ('effective_ram','tmp_free','shm_free','work_free')}),emergency=(status!='PASS'))


def offline_command(root,evidence,label,argv,cwd,env,deadline,timeout=180,expected=0):
    exe=shutil.which('unshare',path=env['PATH']);need(exe is not None,'unprivileged network namespace tool absent')
    proof=evidence/(label+'.network.json');host=os.readlink('/proc/self/ns/net')
    wrapped=[exe,'--user','--map-current-user','--net','--',sys.executable,'-B',str(HERE/'offline-exec.py'),host,str(os.getuid()),str(os.getgid()),str(proof),'--',*argv]
    try:result=command(root,evidence,label,wrapped,cwd,env,deadline,timeout=timeout,expected=expected)
    finally:register_network_proof(proof)
    q=json.loads(read_member(proof));need(q['parent_network_namespace']==host and q['network_namespace']!=host and q['interfaces']==['lo'] and q['uid']==os.getuid() and q['gid']==os.getgid() and q['umask']=='0022' and q['argv']==[str(v) for v in argv],'missing exact network isolation proof')
    return result


def source_shape(commit,tree,lock,expected_commit,expected_tree):
    need((commit,tree,lock)==(expected_commit,expected_tree,LOCK),'source/lock stamp')


def source_identity(path,commit,tree):
    git=lambda *a:subprocess.check_output(['git','--no-optional-locks','-C',str(path),*a],env=dict(os.environ,GIT_NO_LAZY_FETCH='1',GIT_TERMINAL_PROMPT='0')).decode().strip()
    need(not git('status','--porcelain=v1'),'dirty product source')
    obj=git('cat-file','-p','HEAD').splitlines()
    source_shape(git('rev-parse','HEAD'),next(x[5:] for x in obj if x.startswith('tree ')),digest(path/'Cargo.lock'),commit,tree)
    if commit==CANDIDATE:need([x[7:] for x in obj if x.startswith('parent ')]==[PARENT],'wrong direct parent')
    need(all(digest(path/n)==h for n,h in HELPERS.items()),'comparator helper changed')
    need([x.split() for x in (path/'tools/projects.txt').read_text().splitlines() if x.split()[:1]==['typicode/lowdb']]==[['typicode/lowdb',REV]],'project pin changed')
    return {'commit':commit,'tree':tree,'lock_sha256':LOCK,'helpers':HELPERS}


def content_rel(sri):
    alg,raw=sri.split('-',1);need(alg=='sha512','public SRI type');d=base64.b64decode(raw,validate=True).hex();need(len(d)==128,'SRI length')
    return Path('content-v2',alg,d[:2],d[2:4],d[4:]),d


def index_rel(url):
    need(url.startswith('https://registry.npmjs.org/') and '?' not in url and '#' not in url and '@' not in url.split('/')[2],'public URL')
    k='make-fetch-happen:request-cache:'+url;d=hashlib.sha256(k.encode()).hexdigest();return Path('index-v5',d[:2],d[2:4],d[4:]),k


def verify_index(line,row):
    checksum,sep,body=line.partition(b'\t');need(sep and hashlib.sha1(body).hexdigest().encode()==checksum,'bad URL index checksum')
    q=json.loads(body);_,key=index_rel(row['url']);need(q['key']==key and q['integrity']==row['sri'] and q['size']==row['bytes'] and q['metadata']['url']==row['url'],'wrong tarball URL index')
    for n in ('reqHeaders','resHeaders'):
        for h in (q['metadata'].get(n) or {}):need(h.lower() not in ('authorization','proxy-authorization','cookie','set-cookie') and not any(x in h.lower() for x in ('token','secret','credential')),'private header in public seed')
    return q


def seed_record(seed,row):
    rel,d=content_rel(row['sri']);idx,_=index_rel(row['url']);p=seed/rel;q=seed/idx
    need(p.is_file() and not p.is_symlink() and p.stat().st_size==row['bytes'] and digest(p,'sha512')==d,'wrong public tarball '+row['name'])
    need(q.is_file() and not q.is_symlink(),'missing exact index '+row['name'])
    lines=[l for l in q.read_bytes().splitlines() if l];need(lines,'empty index')
    for line in lines:verify_index(line,row)
    return rel,idx,b'\n'+lines[-1]


def seed_manifest(seed,rows):
    paths=set()
    for row in rows:
        rel,idx,_=seed_record(seed,row);paths.update((rel,idx))
    actual=set();dirs=set()
    for p in seed.rglob('*'):
        st=p.lstat();rel=p.relative_to(seed)
        if stat.S_ISDIR(st.st_mode):dirs.add(rel)
        else:need(stat.S_ISREG(st.st_mode) and st.st_nlink==1,'nonregular or aliased seed file');actual.add(rel)
    expected_dirs={q for p in paths for q in p.parents if q!=Path('.')}
    need(paths==actual and dirs==expected_dirs and len(paths)==2*len(rows),'unexpected metadata or aliased seed')
    return {str(p):{'bytes':(seed/p).stat().st_size,'sha256':digest(seed/p)} for p in sorted(actual)}


def verify_official_node(env):
    node=Path(shutil.which('node',path=env['PATH']) or '').resolve(strict=True)
    need(node.is_file() and not node.is_symlink() and node.stat().st_size==NODE_SIZE and digest(node)==NODE_SHA,'official Node x64 release bytes differ')
    need(subprocess.check_output([str(node),'--version'],env=env,text=True).strip()=='v24.24.0','wrong official Node version')
    return node


def fixture_setup(root,evidence,parent,candidate,env,deadline):
    plan_path=HERE/'public-inputs.json';need(digest(plan_path)==PLAN_SHA,'public pin file changed');plan=json.loads(plan_path.read_bytes());rows=plan['entries']
    need(plan['revision']==REV and len(rows)==10 and sum(r['bytes'] for r in rows)==24248622,'wrong public fixture scope')
    low=root/'lowdb-inputs';low.mkdir();repo=root/'lowdb-source';repo.mkdir()
    command(root,evidence,'lowdb-git-init',['git','init','--bare',str(repo)],root,env,deadline)
    command(root,evidence,'lowdb-fetch',['git','-C',str(repo),'fetch','--depth=1','https://github.com/typicode/lowdb.git',REV],root,env,deadline,timeout=180)
    got=subprocess.check_output(['git','-C',str(repo),'rev-parse','FETCH_HEAD'],env=env,text=True).strip();need(got==REV,'wrong lowdb commit')
    for name,h in [('package.json',plan['manifest_sha256']),('package-lock.json',plan['lock_sha256'])]:
        data=subprocess.check_output(['git','-C',str(repo),'show',REV+':'+name],env=env);(low/name).write_bytes(data);need(digest(low/name)==h,'lowdb root input')
    tiny=root/'tiny-inputs';tiny.mkdir()
    for name,h in TINY_PINS.items():
        orig=HERE/('tiny-'+name);need(digest(orig)==h,'tiny root input');shutil.copyfile(orig,tiny/name)
    lock=json.loads((low/'package-lock.json').read_bytes())['packages'];tinylock=json.loads((tiny/'package-lock.json').read_bytes())['packages']
    for r in rows:
        q=lock['node_modules/'+r['name']];need(q['version']==r['version'] and q['resolved']==r['url'] and q['integrity']==r['sri'],'public pin not in original lock')
    tinyrows=[r for r in rows if r['name'] in ('tinypool','husky')];need(len(tinyrows)==2 and sum(r['bytes'] for r in tinyrows)==16731,'tiny seed scope')
    for r in tinyrows:need(tinylock['node_modules/'+r['name']]==lock['node_modules/'+r['name']],'tiny lock record differs')
    # Official npm distribution is installed with scripts disabled, as the
    # prior held actual hosted oracle was. Verify exact cached tar and entry.
    node=verify_official_node(env);npm_boot=Path(shutil.which('npm',path=env['PATH']) or '').resolve(strict=True)
    oracle=root/'oracle';oracle.mkdir();ocache=oracle/'cache'
    command(root,evidence,'oracle-install',[str(npm_boot),'install','--prefix',str(oracle),'--ignore-scripts','--no-audit','--no-fund','--cache',str(ocache),'npm@12.2.3'],root,env,deadline,timeout=180)
    archive=ocache/'_cacache'/content_rel(NPM_PIN)[0];need(archive.is_file() and archive.stat().st_size==3072353 and digest(archive)==NPM_ARCHIVE_SHA and digest(archive,'sha1')==NPM_ARCHIVE_SHA1 and digest(archive,'sha512')==content_rel(NPM_PIN)[1],'official npm distribution pin')
    npm=oracle/'node_modules/npm/bin/npm-cli.js';need(digest(npm)==NPM_ENTRY_SHA and digest(npm.parents[1]/'package.json')==NPM_PACKAGE_SHA and subprocess.check_output([str(node),str(npm),'--version'],env=env,text=True).strip()=='12.2.3','npm oracle pin')
    emit(evidence/'oracle.json',{'node_version':'v24.24.0','node_sha256':digest(node),'node_bytes':node.stat().st_size,'npm_version':'12.2.3','npm_entry_sha256':digest(npm),'npm_package_sha256':NPM_PACKAGE_SHA,'npm_archive_sha256':NPM_ARCHIVE_SHA,'npm_archive_sha1':NPM_ARCHIVE_SHA1,'npm_archive_sri':NPM_PIN})
    origin=root/'public-origin';origin.mkdir()
    for i,r in enumerate(rows):
        command(root,evidence,f'public-seed-{i:02}',[str(node),str(npm),'cache','add',r['name']+'@'+r['version'],'--ignore-scripts','--no-audit','--no-fund','--cache',str(origin)],root,env,deadline,timeout=90)
        seed_record(origin/'_cacache',r)
    out={}
    for name,inp,selected in (('tiny',tiny,tinyrows),('lowdb',low,rows)):
        seed=root/(name+'-sealed-seed');mask=os.umask(0o022)
        try:
            seed.mkdir()
            for r in selected:
                rel,idx,line=seed_record(origin/'_cacache',r)
                for p in (rel,idx):(seed/p).parent.mkdir(parents=True,exist_ok=True)
                shutil.copyfile(origin/'_cacache'/rel,seed/rel);need((seed/rel).stat().st_ino!=(origin/'_cacache'/rel).stat().st_ino,'seed alias')
                (seed/idx).write_bytes(line)
        finally:os.umask(mask)
        pins=seed_manifest(seed,selected);out[name]={'inputs':inp,'seed':seed,'rows':selected,'seed_manifest':pins,'root_files':{n:digest(inp/n) for n in ('package.json','package-lock.json')}}
        emit(evidence/(name+'-input-proof.json'),{'root_files':out[name]['root_files'],'seed_files':pins,'archives':selected,'fresh_index_bytes':True})
    return node,npm,out


def build_pair(root,evidence,parent,candidate,env,deadline):
    exact=[('parent',parent,PARENT,PARENT_TREE),('candidate',candidate,CANDIDATE,CANDIDATE_TREE)];tool_env=dict(env,RUSTUP_HOME=str(root/'rustup'),CARGO_HOME=str(root/'cargo'),CARGO_BUILD_JOBS='1',CARGO_INCREMENTAL='0')
    # The official toolchain and locked crates are acquired before offline
    # producers. No user profile/RUSTFLAGS/CARGO_PROFILE_RELEASE overrides.
    admit(root,evidence,'toolchain',RELEASE,deadline)
    command(root,evidence,'toolchain-install',['rustup','toolchain','install',RUST,'--profile','minimal','--no-self-update'],root,tool_env,deadline,policy=RELEASE,timeout=360)
    rust=subprocess.check_output(['rustc','+'+RUST,'-Vv'],env=tool_env,text=True);need('commit-hash: '+RUST_COMMIT+'\n' in rust and 'host: x86_64-unknown-linux-gnu' in rust,'wrong Rust toolchain')
    cargo=subprocess.check_output(['cargo','+'+RUST,'--version'],env=tool_env,text=True).strip()
    emit(evidence/'toolchain.json',{'rustc':rust,'cargo':cargo,'explicit_profile':'default release','target':'x86_64-unknown-linux-gnu'})
    for name,src,c,t in exact:
        source_identity(src,c,t)
        command(root,evidence,name+'-locked-fetch',['cargo','+'+RUST,'fetch','--locked'],src,tool_env,deadline,policy=RELEASE,timeout=420)
    binaries={}
    for name,src,c,t in exact:
        before=source_identity(src,c,t);target=root/(name+'-target');target.mkdir();build_env=dict(tool_env,CARGO_TARGET_DIR=str(target));argv=['cargo','+'+RUST,'build','--locked','--offline','--release','--bin','mod','-j1']
        admit(root,evidence,name+'-release',RELEASE,deadline)
        command(root,evidence,name+'-release-build',argv,src,build_env,deadline,policy=RELEASE,timeout=1100)
        need(source_identity(src,c,t)==before,'release source changed');produced=target/'release/mod';need(produced.is_file() and not produced.is_symlink(),'missing release product');dst=root/(name+'-immutable-mod');shutil.copyfile(produced,dst);dst.chmod(0o500)
        st=dst.lstat();need(st.st_nlink==1 and st.st_ino!=produced.stat().st_ino and digest(dst)==digest(produced) and not dst.is_symlink(),'immutable release copy')
        with dst.open('rb') as f:need(f.read(4)==b'\x7fELF','not ELF')
        version=subprocess.check_output([str(dst),'--version'],env=env,text=True).strip();elf=subprocess.check_output(['readelf','-h',str(dst)],env=env,text=True);need('Advanced Micro Devices X86-64' in elf,'wrong release ELF ABI')
        proof={'source':before,'command':argv,'profile':'release','rustc_commit':RUST_COMMIT,'sha256':digest(dst),'bytes':st.st_size,'mode':oct(stat.S_IMODE(st.st_mode)),'ino':st.st_ino,'dev':st.st_dev,'nlink':st.st_nlink,'version':version,'elf_header':elf}
        validate_producer(proof,c,t);emit(evidence/(name+'-producer.json'),proof);binaries[name]=(dst,proof)
    need(binaries['parent'][1]['version']==binaries['candidate'][1]['version'],'release product version differs')
    return binaries


def validate_producer(proof,commit,tree):
    need(proof['source']['commit']==commit and proof['source']['tree']==tree and proof['source']['lock_sha256']==LOCK and proof['profile']=='release' and proof['rustc_commit']==RUST_COMMIT and proof['command']==['cargo','+'+RUST,'build','--locked','--offline','--release','--bin','mod','-j1'] and re.fullmatch('[0-9a-f]{64}',proof['sha256']) and proof['bytes']>0 and proof['mode']=='0o500' and proof['nlink']==1,'unqualified release producer')


def immutable(b):
    p,q=b;st=p.lstat();need((st.st_dev,st.st_ino,st.st_nlink,stat.S_IMODE(st.st_mode),st.st_size)==(q['dev'],q['ino'],1,0o500,q['bytes']) and digest(p)==q['sha256'],'release executable changed')


def snap(tree,work):
    entries=tree['snapshot'](work);meta={}
    for p in entries:
        s=(work/p).lstat();meta[p]=[s.st_dev,s.st_ino,s.st_mode,s.st_size,s.st_mtime_ns,s.st_ctime_ns]
    raw={n:base64.b64encode((work/n).read_bytes()).decode() for n in ('package.json','package-lock.json',HIDDEN)}
    return {'tree':entries,'meta':meta,'raw':raw,'summary':tree['summary'](entries)}


def validate_arm(name,runner,x):
    exp=EXPECTED[name];a,b,c=x['initial']['summary'],x['after']['summary'],x['inverse']['summary']
    need(a['entries']==exp['initial_entries'] and (exp['initial_tree'] is None or a['tree_sha256']==exp['initial_tree']),'initial tree pin')
    need(b['entries']==c['entries']==exp['after_entries'] and b['tree_sha256']==exp['after_tree'] and c['tree_sha256']==exp['reverse_tree'],'removal/reverse tree pin')
    need(all(y['public_sha256']==exp['public'] and y['hidden_sha256']==exp['hidden'] for y in (b,c)),'lock byte pins')
    want=0 if name=='tiny' and runner=='parent' else exp['survivors'];need(x['survivors']==exp['survivors'] and x['retained']==want,'retention pin')
    if name=='tiny':need(x['empty_bin'] and x['bin_retained']==x['root_retained']==(runner!='parent'),'sole launcher dir identity')
    need(x['inverse_error']==ERROR and x['inverse_status']==1 and not x['inverse_changes'],'failed reverse changed state')
    m=x['measurement'];need(set(m)=={'elapsed_ms','max_rss_bytes','user_ms','system_ms','block_inputs','block_outputs'} and all(isinstance(t,(int,float)) and math.isfinite(t) and t>=0 for t in m.values()),'measurement fields')


def validate_pair(name,arms):
    need(set(arms)==set(TOOLS),'missing arm')
    for runner,a in arms.items():validate_arm(name,runner,a)
    stock=arms['npm']
    for runner in ('parent','candidate'):
        arm=arms[runner]
        for phase in ('initial','after','inverse'):
            need(arm[phase]['tree']==stock[phase]['tree'] and arm[phase]['raw']==stock[phase]['raw'],'complete within-round tree/lock bytes differ: '+phase)


def validate_order(orders):
    need(len(orders)==6 and set(map(tuple,orders))==set(itertools.permutations(TOOLS)),'missing/repeated order')
    for i in range(3):need(all(sum(r[i]==v for r in orders)==2 for v in TOOLS),'unbalanced order')


def validate_scored_rows(rows):
    need([r['round'] for r in rows]==list(range(1,7)) and [tuple(r['order']) for r in rows]==ORDERS and all(r['scored'] for r in rows),'missing/repeated scored index/order')
    validate_order([tuple(r['order']) for r in rows])


def verify_private_copy(seed,copy):
    originals={p.relative_to(seed):p for p in seed.rglob('*') if p.is_file()}
    copies={p.relative_to(copy):p for p in copy.rglob('*') if p.is_file()}
    need(originals.keys()==copies.keys() and all(not p.is_symlink() and (p.is_dir() or p.is_file()) for p in copy.rglob('*')),'private seed copy shape')
    for k,p in originals.items():
        q=copies[k];a,b=p.lstat(),q.lstat()
        need(stat.S_ISREG(b.st_mode) and b.st_nlink==1 and (a.st_dev,a.st_ino)!=(b.st_dev,b.st_ino) and a.st_size==b.st_size and digest(p)==digest(q),'private seed copy identity')


def arm(root,evidence,name,round_id,runner,inputs,seed,bench,tree,native,node,npm,measure,deadline):
    private=Path(tempfile.mkdtemp(prefix='arm-',dir=root));oldmask=os.umask(0o022);safe=True
    label=f'{name}-{round_id}-{runner}'
    try:
        cache,env=bench['isolated'](private/'state',seed);env['LC_ALL']='C';need(env['npm_config_offline']=='true' and env['npm_config_ignore_scripts']=='true','unsafe arm config')
        verify_private_copy(seed,cache/'_cacache')
        # Each arm exact separate copied cache/home, ordinary project modes.
        work=private/'work';work.mkdir()
        for n in ('package.json','package-lock.json'):(work/n).write_bytes((inputs/n).read_bytes())
        prefix=[str(node),str(npm)] if runner=='npm' else [str(native[runner][0])]
        def argv(op,json_error=False):return prefix+[op,*FLAGS,*(['--json'] if json_error else []),'--cache',str(cache)]
        offline_command(root,evidence,label+'-ci',argv('ci'),work,env,deadline)
        initial=snap(tree,work);manifest=json.loads((work/'package.json').read_bytes());del manifest['devDependencies']['husky'];(work/'package.json').write_text(json.dumps(manifest,indent=2,ensure_ascii=False)+'\n',encoding='utf-8')
        # The tracked fresh supervisor alone determines elapsed/RSS counters.
        # No preparation, snapshot/hash or verification lies inside its timer.
        measured,err=offline_command(root,evidence,label+'-timed-install',[sys.executable,'-B',str(measure),*argv('install')],work,env,deadline,timeout=200)
        measurement=json.loads(measured);after=snap(tree,work)
        survivors=[p for p,v in after['meta'].items() if p in initial['meta'] and p.startswith('node_modules/') and p!=HIDDEN and stat.S_ISREG(v[2])]
        if name=='tiny':need(all(p.startswith('node_modules/tinypool/') for p in survivors),'tiny survivor scope')
        kept=sum(initial['meta'][p][:2]==after['meta'][p][:2] for p in survivors);changed_bytes=sum(after['meta'][p][3] for p in survivors if initial['meta'][p][:2]!=after['meta'][p][:2]);empty=not any(p.startswith('node_modules/.bin/') for p in after['tree'])
        bin_kept=initial['meta']['node_modules/.bin'][:3]==after['meta']['node_modules/.bin'][:3];root_kept=initial['meta']['node_modules'][:3]==after['meta']['node_modules'][:3]
        (work/'package.json').write_bytes((inputs/'package.json').read_bytes());before_inverse=snap(tree,work)
        output,_=offline_command(root,evidence,label+'-failed-inverse',argv('install',True),work,env,deadline,expected=1)
        inverse=snap(tree,work);changes=sorted(p for p in before_inverse['tree'].keys()|inverse['tree'].keys() if before_inverse['tree'].get(p)!=inverse['tree'].get(p) or before_inverse['meta'].get(p)!=inverse['meta'].get(p))
        x=dict(initial=initial,after=after,before_inverse=before_inverse,inverse=inverse,survivors=len(survivors),retained=kept,logical_replaced_payload_bytes=changed_bytes,empty_bin=empty,bin_retained=bin_kept,root_retained=root_kept,inverse_status=1,inverse_error=json.loads(output)['error'],inverse_changes=changes,measurement=measurement)
        emit(evidence/(label+'.raw.json'),x);validate_arm(name,runner,x);return x
    except LingeringGroup:
        safe=False;raise
    finally:
        os.umask(oldmask)
        if safe:shutil.rmtree(private)


def selftest():
    # Test pure validators with no package execution, registry or product data.
    import copy
    def fail(fn):
        try:fn()
        except (ValueError,KeyError,TypeError,EvidenceLimit):return
        raise AssertionError('negative control accepted')
    # Bounded pure control tests: no files, processes, product or network.
    need(permitted_bytes(0,COMMAND_STREAM_CAP-2,COMMAND_STREAM_CAP,8)==2,'per-member cap negative control')
    need(permitted_bytes(RAW_CAP-FAILURE_RESERVE-1,0,COMMAND_STREAM_CAP,2)==1,'raw reserve negative control')
    need(permitted_bytes(RAW_CAP-1,0,COMMAND_STREAM_CAP,2,True)==1,'emergency reserve negative control')
    capped=CappedZipFile(io.BytesIO(),4);need(capped.write(b'1234')==4,'archive cap positive control');fail(lambda:capped.write(b'5'))
    need('tiny-0-npm-ci.stdout' in ALLOWED_NAMES and '../unknown' not in ALLOWED_NAMES and 'tiny-7-npm-ci.stdout' not in ALLOWED_NAMES,'generated member allowlist control')
    validate_order(ORDERS);fail(lambda:validate_order(ORDERS[:-1]+[ORDERS[0]]))
    source_shape(PARENT,PARENT_TREE,LOCK,PARENT,PARENT_TREE);fail(lambda:source_shape(CANDIDATE,PARENT_TREE,LOCK,PARENT,PARENT_TREE))
    z={'source':{'commit':PARENT,'tree':PARENT_TREE,'lock_sha256':LOCK},'profile':'release','rustc_commit':RUST_COMMIT,'command':['cargo','+'+RUST,'build','--locked','--offline','--release','--bin','mod','-j1'],'sha256':'a'*64,'bytes':1,'mode':'0o500','nlink':1};validate_producer(z,PARENT,PARENT_TREE);fail(lambda:validate_producer(dict(z,profile='debug'),PARENT,PARENT_TREE))
    rr=[dict(round=i,order=q,scored=True) for i,q in enumerate(ORDERS,1)];validate_scored_rows(rr);fail(lambda:validate_scored_rows(rr[:-1]+[rr[0]]))
    e=EXPECTED['tiny'];phase=lambda entries,tree:{'summary':{'entries':entries,'tree_sha256':tree,'public_sha256':e['public'],'hidden_sha256':e['hidden']},'tree':{'x':['0o100644','hash']},'raw':{'package.json':'public'}}
    row={'initial':phase(31,e['initial_tree']),'after':phase(22,e['after_tree']),'inverse':phase(22,e['reverse_tree']),'survivors':14,'retained':14,'empty_bin':True,'bin_retained':True,'root_retained':True,'inverse_status':1,'inverse_error':ERROR,'inverse_changes':[],'measurement':dict(elapsed_ms=1,max_rss_bytes=2,user_ms=1,system_ms=0,block_inputs=0,block_outputs=0)}
    arms={k:copy.deepcopy(row) for k in TOOLS};arms['parent'].update(retained=0,bin_retained=False,root_retained=False);validate_pair('tiny',arms)
    for field,value in [('retained',13),('root_retained',False),('inverse_error',{}),('inverse_changes',['x'])]:
        x=copy.deepcopy(arms);x['candidate'][field]=value;fail(lambda:validate_pair('tiny',x))
    for v in (['0o100600','hash'],['0o100644','different']):
        x=copy.deepcopy(arms);x['candidate']['after']['tree']['x']=v;fail(lambda:validate_pair('tiny',x))
    x=copy.deepcopy(arms);x['candidate']['after']['tree']['extra']=['0o100644','hash'];fail(lambda:validate_pair('tiny',x))
    x=copy.deepcopy(arms);x['candidate']['after']['raw']['package.json']='changed';fail(lambda:validate_pair('tiny',x))
    r={'url':'https://registry.npmjs.org/husky/-/husky-9.1.7.tgz','sri':'sha512-expected','bytes':1};q={'key':index_rel(r['url'])[1],'integrity':r['sri'],'size':1,'metadata':{'url':r['url'],'reqHeaders':{}}}
    def line(obj):b=json.dumps(obj).encode();return hashlib.sha1(b).hexdigest().encode()+b'\t'+b
    verify_index(line(q),r);x=copy.deepcopy(q);x['key']='make-fetch-happen:request-cache:https://registry.npmjs.org/husky';fail(lambda:verify_index(line(x),r));x=copy.deepcopy(q);x['metadata']['reqHeaders']['authorization']='not-a-real-token';fail(lambda:verify_index(line(x),r))


def run(args,root,evidence,deadline):
    need(sys.platform=='linux' and platform.machine()=='x86_64' and os.environ.get('GITHUB_REPOSITORY')=='mkusaka/modpkg' and os.environ.get('GITHUB_EVENT_NAME')=='push' and os.environ.get('GITHUB_REF')==BRANCH,'unexpected hosted verification scope')
    validate_order(ORDERS);selftest();emit(evidence/'negative-controls.json',{'status':'PASS','scope':'pure validator mutations, no product execution'})
    env=child_env(root/'runner-state');before=[source_identity(args.parent,PARENT,PARENT_TREE),source_identity(args.candidate,CANDIDATE,CANDIDATE_TREE)]
    admit(root,evidence,'network-isolation-preflight',RUNTIME,deadline)
    offline_command(root,evidence,'network-isolation-preflight-command',[sys.executable,'-B','-c','print("isolated")'],root,env,deadline,timeout=30)
    # Refuse a mismatched hosted Node before either costly producer, without
    # alternate binary, download or weakened identity path.
    node_preflight=verify_official_node(env)
    emit(evidence/'official-node-preflight.json',{'sha256':NODE_SHA,'bytes':NODE_SIZE,'version':'v24.24.0','verified_before_release_producers':True})
    native=build_pair(root,evidence,args.parent,args.candidate,env,deadline)
    node,npm,fixtures=fixture_setup(root,evidence,args.parent,args.candidate,env,deadline)
    need(node==node_preflight,'resolved official Node changed after preflight')
    bench=runpy.run_path(str(args.candidate/'tools/bench-project.py'));tree=bench['TREE'];measure=args.candidate/'tools/measure-command.py'
    samples=[];os_info={'system':platform.system(),'arch':platform.machine(),'kernel':platform.release(),'cpu_count':os.cpu_count(),'python':platform.python_version(),'verification_commit':os.environ.get('GITHUB_SHA'),'workspace_fs':subprocess.check_output(['stat','-f','-c','%T',str(root)],env=env,text=True).strip(),'cpu_affinity':sorted(os.sched_getaffinity(0)),'cgroup_cpu_max':Path('/sys/fs/cgroup/cpu.max').read_text().strip() if Path('/sys/fs/cgroup/cpu.max').is_file() else None,'cpu_model':next((l.split(':',1)[1].strip() for l in Path('/proc/cpuinfo').read_text().splitlines() if l.startswith('model name')),'unavailable')}
    emit(evidence/'host.json',os_info)
    for name,fx in fixtures.items():
        admit(root,evidence,name+'-trials',RUNTIME,deadline)
        for i,order in enumerate([TOOLS,*ORDERS]):
            arms={}
            for runner in order:
                for v in native.values():immutable(v)
                arms[runner]=arm(root,evidence,name,i,runner,fx['inputs'],fx['seed'],bench,tree,native,node,npm,measure,deadline)
            validate_pair(name,arms)
            need(seed_manifest(fx['seed'],fx['rows'])==fx['seed_manifest'] and {n:digest(fx['inputs']/n) for n in fx['root_files']}==fx['root_files'],'immutable fixture changed')
            row={'fixture':name,'round':i,'scored':i!=0,'order':order,'arms':{k:{'measurement':v['measurement'],'initial':v['initial']['summary'],'after':v['after']['summary'],'inverse':v['inverse']['summary'],'retained':v['retained'],'survivors':v['survivors'],'logical_replaced_payload_bytes':v['logical_replaced_payload_bytes'],'inverse_status':v['inverse_status'],'inverse_error':v['inverse_error'],'inverse_changes':v['inverse_changes']} for k,v in arms.items()}}
            emit(evidence/(f'{name}-{i}-pair.json'),row);samples.append(row)
    need([source_identity(args.parent,PARENT,PARENT_TREE),source_identity(args.candidate,CANDIDATE,CANDIDATE_TREE)]==before,'final source changed')
    for v in native.values():immutable(v)
    need(node.stat().st_size==NODE_SIZE and digest(node)==NODE_SHA and digest(npm)==NPM_ENTRY_SHA and digest(npm.parents[1]/'package.json')==NPM_PACKAGE_SHA,'oracle changed during paired run')
    need(len(samples)==14,'incomplete paired scope');summary={}
    for name in fixtures:
        rows=[r for r in samples if r['fixture']==name and r['scored']];need(len(rows)==6,'incomplete scored rounds');validate_scored_rows(rows)
        med={tool:{key:statistics.median(r['arms'][tool]['measurement'][key] for r in rows) for key in rows[0]['arms'][tool]['measurement']} for tool in TOOLS}
        dif={ref:{key:[r['arms']['candidate']['measurement'][key]-r['arms'][ref]['measurement'][key] for r in rows] for key in rows[0]['arms']['candidate']['measurement']} for ref in ('npm','parent')}
        summary[name]={'medians':med,'paired_differences':dif,'paired_difference_medians':{r:{k:statistics.median(v) for k,v in q.items()} for r,q in dif.items()}}
    result={'status':'PASS_EXACT_PAIRED_RELEASE_CONTROLLED_SCOPE','source':before,'host':os_info,'producers':{k:v[1] for k,v in native.items()},'samples':samples,'summary':summary,'no_physical_or_universal_speed_claim':True,'tiny_synthetic_causal_only':True,'lowdb_clean_nonregression_only':True,'dirty':False,'network_isolation':'same uid/gid unprivileged distinct namespace, only loopback, verified per actual command'}
    emit(evidence/'result.json',result)
    # Publish the PASS marker only after the required complete archive has
    # been constructed, streamed back, verified and atomically published.
    return result


class CappedZipFile:
    def __init__(self,raw,cap):self.raw=raw;self.cap=cap
    def write(self,data):
        if self.raw.tell()+len(data)>self.cap:raise EvidenceLimit('compressed archive cap exceeded')
        n=self.raw.write(data);need(n==len(data),'short archive write');return n
    def __getattr__(self,name):return getattr(self.raw,name)


def inventory(evidence):
    actual=set(os.listdir(evidence));need(actual==set(MEMBER_BYTES) and actual<=ALLOWED_NAMES,'unexpected generated evidence member set')
    need(sum(MEMBER_BYTES.values())==RAW_WRITTEN<=RAW_CAP,'raw archive cumulative cap/accounting')
    entries={}
    # Check every fixed generated name, ordinary single-link file identity
    # and size *before* any body is hashed or copied into the archive.
    for n in sorted(actual):
        fd,st=evidence_fd(evidence/n,evidence_cap(n),MEMBER_BYTES[n]);os.close(fd);entries[n]={'bytes':st.st_size,'stat':st}
    return entries


def write_complete_archive(evidence,out,qualified):
    entries=inventory(evidence);manifest={};stage=out.with_name(out.name+'.partial')
    need(not stage.exists() and not out.exists(),'evidence path already present')
    with stage.open('x+b') as raw:
        with zipfile.ZipFile(CappedZipFile(raw,EVIDENCE_CAP),'w',compression=zipfile.ZIP_DEFLATED,compresslevel=6) as z:
            for n,item in entries.items():
                fd,st=evidence_fd(evidence/n,evidence_cap(n),item['bytes']);need(same_file(st,item['stat']),'evidence changed before streaming')
                with os.fdopen(fd,'rb') as src,z.open(n,'w') as dst:
                    h=hashlib.sha256();count=0
                    while data:=src.read(256*1024):
                        count+=len(data);need(count<=item['bytes'],'evidence grew while archiving');h.update(data);dst.write(data)
                    need(count==item['bytes'] and same_file(st,os.fstat(src.fileno())) and same_file(st,(evidence/n).lstat()),'evidence changed while archiving')
                manifest[n]={'bytes':count,'sha256':h.hexdigest()}
            z.writestr('archive-manifest.json',jbytes({'scope':'Only public pinned fixture/source/actual comparator receipts; not user data or full runner environment','complete_captured_evidence_archive':True,'raw_capture_and_qualification_complete':qualified,'raw_bytes':RAW_WRITTEN,'members':manifest}))
    need(stage.stat().st_size<=EVIDENCE_CAP,'compressed archive cap exceeded')
    with zipfile.ZipFile(stage) as z:
        need(len(z.namelist())==len(manifest)+1 and set(z.namelist())==set(manifest)|{'archive-manifest.json'} and z.testzip() is None,'bad evidence ZIP')
        for n,v in manifest.items():
            info=z.getinfo(n);need(info.file_size==v['bytes'] and info.file_size<=evidence_cap(n),'stored member size changed')
            with z.open(n) as src:
                h=hashlib.sha256();count=0
                while data:=src.read(256*1024):count+=len(data);need(count<=v['bytes'],'archived member grew');h.update(data)
            need(count==v['bytes'] and h.hexdigest()==v['sha256'],'archive member changed')
    after=inventory(evidence);need(after.keys()==entries.keys() and all(same_file(after[n]['stat'],entries[n]['stat']) for n in entries),'evidence identity changed after archive')
    stage.rename(out);print('P0_EVIDENCE_ZIP',out.stat().st_size,digest(out),len(manifest)+1,flush=True)


def write_compact_failure(out,phase):
    # If full raw evidence cannot be safely archived, publish only a small
    # deterministic, explicitly nonqualifying failure receipt. Never pretend
    # the raw archive was complete, silently trim a passing sample, or open
    # unlisted/oversized member bodies. The owned raw directory is retained.
    failure={'status':'INCOMPLETE_OR_FAILED_NO_TIMING_CLAIM','phase':phase,'complete_raw_archive':False,'timing_qualified':False,
             'bounded_raw_prefix_sizes':dict(sorted(MEMBER_BYTES.items())),
             'limits':{'cumulative_raw':RAW_CAP,'individual_raw':RAW_FILE_CAP,'command_stream_each':COMMAND_STREAM_CAP,'compressed_archive':EVIDENCE_CAP},
             'full_raw_remains_in_owned_runner_scratch_only':True}
    data=jbytes(failure);need(len(data)<=COMPACT_FAILURE_CAP//2,'compact failure receipt exceeds bound')
    manifest=jbytes({'complete_raw_archive':False,'members':{'failure.json':{'bytes':len(data),'sha256':hashlib.sha256(data).hexdigest()}}})
    stage=out.with_name(out.name+'.failure.partial');need(not stage.exists() and not out.exists(),'compact failure output exists')
    with stage.open('x+b') as raw:
        with zipfile.ZipFile(CappedZipFile(raw,COMPACT_FAILURE_CAP),'w',compression=zipfile.ZIP_DEFLATED,compresslevel=6) as z:
            z.writestr('failure.json',data);z.writestr('archive-manifest.json',manifest)
    with zipfile.ZipFile(stage) as z:need(set(z.namelist())=={'failure.json','archive-manifest.json'} and z.testzip() is None and z.read('failure.json')==data and z.read('archive-manifest.json')==manifest,'compact failure verification failed')
    stage.rename(out);print('P0_COMPACT_NONQUALIFYING_EVIDENCE_ZIP',out.stat().st_size,digest(out),2,flush=True)


def main():
    global EVIDENCE_ROOT
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--parent',type=Path,required=True);p.add_argument('--candidate',type=Path,required=True);p.add_argument('--out',type=Path,required=True);a=p.parse_args()
    a.parent=a.parent.resolve(strict=True);a.candidate=a.candidate.resolve(strict=True)
    runner=Path(os.environ['RUNNER_TEMP']).resolve(strict=True);need(a.out==runner/'p0-matched-release-evidence.zip' and not a.out.exists(),'unexpected evidence path')
    os.umask(0o077);root=Path(tempfile.mkdtemp(prefix='p0-matched-release-',dir=runner));evidence=root/'evidence';evidence.mkdir();EVIDENCE_ROOT=evidence;deadline=time.monotonic()+JOB_SECONDS
    result=None;rc=1;phase='qualification_or_capture_failure';projection=None
    try:
        result=run(a,root,evidence,deadline)
        projection=json.dumps(result,sort_keys=True,separators=(',',':'));need(len(projection.encode())<=256*1024,'bounded result projection')
        rc=0;phase='qualified_scope_waiting_for_archive'
    except BaseException as ex:
        print('P0_INCOMPLETE_OR_FAILED',type(ex).__name__,str(ex)[:2000],flush=True)
        try:emit(evidence/'failure.json',{'status':'INCOMPLETE_OR_FAILED_NO_TIMING_CLAIM','type':type(ex).__name__,'reason':str(ex)[:2000]},emergency=True)
        except BaseException:phase='failure_receipt_capture_failed'
    try:
        if phase=='failure_receipt_capture_failed':raise EvidenceLimit('failure receipt could not be fully captured')
        write_complete_archive(evidence,a.out,rc==0)
    except BaseException as ex:
        rc=1;print('P0_ARCHIVE_INCOMPLETE_NO_TIMING_CLAIM',type(ex).__name__,str(ex)[:300],flush=True)
        write_compact_failure(a.out,'full_raw_archive_refused_after_'+phase)
    if rc==0:
        need(result is not None and projection is not None and a.out.is_file() and not a.out.is_symlink(),'terminal archive missing')
        print('P0_EXACT_PAIRED_RESULT '+projection,flush=True)
    return rc

if __name__=='__main__':raise SystemExit(main())
