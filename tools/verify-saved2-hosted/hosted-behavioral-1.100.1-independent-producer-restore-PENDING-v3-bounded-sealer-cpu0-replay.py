#!/usr/bin/env python3
"""PRIVATE separate behavioral-only authenticated cached Rust 1.100.1 draft.
Independent same-run producer restore and fresh official archive-to-cache replay.
No network, installer, cache mutation, fixture, local ELF, or performance claim.
All execution remains blocked pending separately reviewed exact activation.
"""
import base64, gzip, hashlib, json, math, os, pathlib, re, runpy, shutil, stat, subprocess, sys, tarfile, time, tomllib, zipfile
P = pathlib.Path
ACTIVE = True
ROUTE_ROSTER_FROZEN = True
# Exact allowlist must be frozen during separately authorized final activation.
HELPER_ALLOWED = ('.github/workflows/verify-prune-saved2-runtime.yml', 'tools/verify-saved2-hosted/behavioral-1.100.1-authenticated-cache-closure-PENDING-v2-exact-config-serde.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-bounded-xz-gnu-tar-PENDING.py', 'tools/verify-saved2-hosted/behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-authenticated-cache-input-PENDING-v6-bounded-sampled-input.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-producer-restore-PENDING-v3-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-independent-runtime-raw-restore-PENDING-v2-final-held-pins.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-paired-producer-PENDING-v6-bounded-route-evidence.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-pre-runtime-adverse-summary-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-restore-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-producer-adverse-seal-PENDING-v2-route119.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-runtime-evidence-seal-PENDING-v5-bounded-sampled-raw-digests.py', 'tools/verify-saved2-hosted/hosted-behavioral-1.100.1-seal-producer-pair-PENDING-v4-bounded-sampled-member-digests.py', 'tools/verify-saved2-hosted/hosted-resource-guard-source-only.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-adjudicate-PENDING-v4-cpu0-replay-pins.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-controller-PENDING-v4-cpu0-replay-pin.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-pins-PENDING-v5-bounded-sealer-cpu0-replay.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-behavioral-1.100.1-runtime-stage-PENDING.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-exact-scope-readonly-v2-explicit-original-source-rosters.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-hidden12-collection-pending.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-hidden-observations.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-independent-safety.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-named-prune.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-original-prune-workspace.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/portable-synthetic-projections.py', 'tools/verify-saved2-hosted/portable-synthetic-fixture-proposal/synthetic-only-historical-expected-fingerprints-v2-both-actual-stock-orders.json')
SUBJECTS = {
    'parent': ('206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16',
               'd50cd5ffa45563c0be8694c9f432323b66ac785169035b962d38c49c1d2105e2',
               '6e742fe2e009490f707cee0ba98b20e14713bd28c2e697a76605f81eb54f3216'),
    'candidate': ('3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09',
                  'c52daf13dd3acc76f136bbe8df2eaa50b39fbe1bd0afc152a3aa00463d25d006',
                  '206b6bb8bd1346ce36696f7f761cd0838307260af56c5c18e96101aa804b1f16')
}
PAIR = {k: v[0] for k, v in SUBJECTS.items()}
BRANCH = 'refs/heads/verify/prune-saved2-runtime-3850031d-rust1001'
BASIS = 'HOSTED_BEHAVIORAL_ONLY_AUTHENTICATED_CACHED_STABLE_1_100_1'
PAIR_KIND = 'ACTUAL_HOSTED_BEHAVIORAL_1_100_1_STABLE_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM'
ARTIFACT = 'saved2-3850031d-exact-hosted-producers'
JOB = 'external-saved2-exact'
GUARD_SHA = '136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
INPUT_NAME='hosted-behavioral-1.100.1-authenticated-cache-input-PENDING-v6-bounded-sampled-input.py'
INPUT_SHA='1a29116ce2e31dda09a0b4157efc1a2790304b56fc92e091910dadc9fc88b079'
PRODUCER_NAME='hosted-behavioral-1.100.1-paired-producer-PENDING-v6-bounded-route-evidence.py'
PRODUCER_SHA='75cb4f7fd93d02b77e2944bf8c338e4b268fcf3b5720fb579161929bfcaa9ead'
COMPARE_NAME='behavioral-1.100.1-authenticated-cache-closure-PENDING-v2-exact-config-serde.py'
COMPARE_SHA='022d2bbde8e631f858620623476d482ae2fa46865aa61d740472fa36728ce5d3'
PARSER_NAME='behavioral-1.100.1-bounded-xz-gnu-tar-PENDING.py'
PARSER_SHA='5ce3e0ae964e0b791835e1208b388636af12028c4c08b6bc757b3826a14d9fdd'
RESOURCE_NAME='behavioral-1.100.1-proven-cgroup2-resource-route-source-only.py'
RESOURCE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
# Root-reviewed exact normal 86-member + manifest roster. All sources
# remain separately inactive; final activation rebind must preserve this order.
SEALER_NAME='hosted-behavioral-1.100.1-seal-producer-pair-PENDING-v4-bounded-sampled-member-digests.py'
SEALER_SHA='f7cbe831febd46bf3552401b5b907d6db0765e995b2655c971e204b832748b50'
RELEASE_DATE='2026-11-27'
SIGNER='108F66205EAEB0AAA8DD5E1C85AB96E6FA1BE5FE'
MANIFEST_SHA='5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273'
TARGET='x86_64-unknown-linux-gnu'
SLOT='stable-x86_64-unknown-linux-gnu'
RUSTUP_RELEASES={'1.29.3':'edbc831cec44dc2858a4a4dce768c74361d027dc','1.29.4':'373310ae71a2ec150a7f14f039c244fbfec90cb3'}
BASE='https://static.rust-lang.org/dist/2026-11-27/'
META={
 'channel-rust-1.100.1.toml':(893976,MANIFEST_SHA),
 'channel-rust-1.100.1.toml.sha256':(92,'753fc34bc4b9e3d9aae7e75e2d6fb988b37408dd29e40e6abe854d7038f7009a'),
 'channel-rust-1.100.1.toml.asc':(801,'b100f300f29edd54e4d4382497eb260f92ac4c6cc84beabceb1a6867dfa8cdca'),
 'rust-key.gpg.ascii':(5326,'e54b09a439647e006b4831eec9785cbaaf3e07ab371c3a6ee6a68e1bdb9fbc6b'),
}
COMPONENTS={
 'rustc':('rustc-1.100.1-x86_64-unknown-linux-gnu.tar.xz',84930740,'e8e8f0a79da23a7526aea34f2da59e96ea8f51e4ef5e5a3831f71f41e63a495e','1.100.1 (20ddd0171 2026-11-25)'),
 'cargo':('cargo-1.100.1-x86_64-unknown-linux-gnu.tar.xz',10932160,'f0a81f7ea2e3238e85fadb3b9f5bc03111ed368697a04dd350567f6ed836d638','0.101.0 (3acc79c0c 2026-11-05)'),
 'rust-std':('rust-std-1.100.1-x86_64-unknown-linux-gnu.tar.xz',31378852,'27c6ff8ce7d6a968dc98c74e0c214a92a1e7b61d7c2b027189040bc649a4bdc1','1.100.1 (20ddd0171 2026-11-25)'),
 'clippy-preview':('clippy-1.100.1-x86_64-unknown-linux-gnu.tar.xz',5352208,'b52b5e99cefde12a46f861c39f335a4fc441e5c56bddf1f4884536ebf29a6fd7','0.1.100'),
 'rustfmt-preview':('rustfmt-1.100.1-x86_64-unknown-linux-gnu.tar.xz',2524940,'26c96dbf9253c9be9c340233d91ca9e385095335fd8a97a2698373e188620461','1.11.0'),
}
HERE=P(__file__).resolve().parent
_RESOURCE=None
CACHE_CAP=8*1024*1024
LOCK_SHA = 'f6fe580c1a3652c604d1ede19a89cea53642856e1671bc94229b5ae6eb32ea92'
STOCK = ('7acc37758c66bd6c7fb04d80e21b61c2e886a71a', '6937d5f894820189f8803d52e896e0ebf419dccf')
STOCK_PATH = 'workspaces/arborist/test/arborist/pruner.js'
STOCK_BLOB = '208acc1d2a05e609f2fb7f95e02cadf7df88487b'
STOCK_SHA = '33d88397ecf56ef584fa3eca193d712b6f86e16f1039741b9e9bf7afe0734b05'
NAMED = ('c165d65cb5a89f7ff9e6a019e40809122af0d5b8220d77233d0d1e9a3c76d5a6',
         'dd36d92f2c446a73ab9cf745ab0e3bfa989aa72cfc11c0b181825c0e9edefcc0')
NAMED_PATH = 'crates/cli/tests/prune_scope.rs'
NAMED_SHA = 'da5d9c2b264a0c5adf1d6f0495022a7aa3fd541297518c8621c331f4d08cd122'
NODE_SHA = '33a44002e9325102d5c6b62ded489d780fa5de598991538bc3c83187718ce48f'
NODE_BYTES = 126954960
NPM_URL = 'https://registry.npmjs.org/npm/-/npm-12.2.3.tgz'
NPM_BYTES = 3072353
NPM_SHA = 'fa0711dd513fa1386bbad3962a292cb813461cb57dedf07d6eb7efe76dffe897'
NPM_SRI = 'ovmNRRe76Jvcp1E6iOePQ6H9Zr4XMOrqgfaeGNhtRvP3XSl2Lo/a9C1N5/jRlLLrsqCem/omgGdZHpZ5a6yn1Q=='
NPM_FILES = {
    'package.json': '3505d44ebff0d0a0eac3372a0b3bd61d7278e4dab0b5af84c310fe23a8c627cd',
    'bin/npm-cli.js': '8e5f6f3429f8cdbe693cdc29904e9d5a7b127a494bd15c804bd54c7403bfcbe7',
    'lib/commands/prune.js': '8323ba0d5b92813087ea7215b55a51442c622abe7f5a9a1bde310a0389521889',
    'node_modules/@npmcli/arborist/lib/arborist/build-ideal-tree.js': 'd94ec6e38ba5ab6e5fa63e4c7d46ad8145bcce27a41e759ff7509a259196ae56',
    'node_modules/@npmcli/arborist/lib/arborist/reify.js': 'd43747975102489ed4f7579e779e68c099688f16192b4f8b9599eaf647112766',
}
CHANGED = {'crates/arborist/src/arborist/prune.rs', 'crates/cli/src/commands/prune.rs', 'crates/cli/tests/prune.rs'}
LABELS = ('stock-npm-fetch', 'locked-cargo-fetch', 'parent-stable-build', 'candidate-stable-build')
ORIGINAL_NAMES = ('source-before.json','source-after.json','cargo-version.log','rustc-version.log','stock-input.json') + tuple(k+s for k in LABELS for s in ('.resource.json','.log','.rc')) + ('parent-copy.resource.json','candidate-copy.resource.json','parent-readelf.log','candidate-readelf.log','producer-pair.json','immutable/parent-mod','immutable/candidate-mod')
RECHECKS=('parent-before','parent-after','candidate-before','candidate-after')
PROOF_NAMES=tuple(META)+('rust-release-keyring.gpg','gpg-status.txt','gpg-stderr.txt','toolchain-release-metadata.json')
TOOLCHAIN_GUARDS=('toolchain-release-metadata',)+tuple('toolchain-fetch-'+k for k in COMPONENTS)+('toolchain-cache-compare',)
RECHECK_GUARDS=tuple('toolchain-cache-recheck-'+k for k in RECHECKS)
EXTRA_NAMES=('toolchain-cache-discovery.json',)+tuple('toolchain-proof/'+k for k in PROOF_NAMES)+('toolchain-cache-verified.json',)+tuple(k+'.json' for k in RECHECK_GUARDS)+tuple(k+s for k in TOOLCHAIN_GUARDS+RECHECK_GUARDS for s in ('.resource.json','.log','.rc'))
ROUTE_NAMES=tuple(k+'.cgroup.jsonl' for k in LABELS+TOOLCHAIN_GUARDS+RECHECK_GUARDS)
NAMES=ORIGINAL_NAMES+EXTRA_NAMES+ROUTE_NAMES
ORDER=TOOLCHAIN_GUARDS+('stock-npm-fetch','locked-cargo-fetch',RECHECK_GUARDS[0],'parent-stable-build',RECHECK_GUARDS[1],RECHECK_GUARDS[2],'candidate-stable-build',RECHECK_GUARDS[3])
CHUNK = 1 << 20
CAP, ELF_CAP, RAW_CAP, MANIFEST_CAP = 240_000_000, 96_000_000, 32_000_000, 1_000_000
OVERHEAD = 8 * CHUNK
FLOORS = {'effectiveRam': 1_400_000_000, 'tmp': 400_000_000, 'shm': 750_000_000}
START_RAM = 2_000_000_000

def need(ok, text):
    if not ok:
        raise RuntimeError(text)

def sha(b):
    return hashlib.sha256(b).hexdigest()

def unique(pairs):
    out = {}
    for k,v in pairs:
        need(k not in out, 'duplicate JSON member')
        out[k] = v
    return out

def loads(b):
    return json.loads(b, object_pairs_hook=unique, parse_constant=lambda v: (_ for _ in ()).throw(ValueError('nonfinite JSON')))

def st(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'nlink':s.st_nlink,
            'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns,'size':s.st_size}

def stamp(path, cap, mode=None, one_link=True, owned=True):
    x = path.lstat()
    need(stat.S_ISREG(x.st_mode) and (not owned or x.st_uid == os.getuid()) and (not one_link or x.st_nlink == 1),
         'expected owned regular file')
    need(0 <= x.st_size <= cap and (mode is None or stat.S_IMODE(x.st_mode)==mode), 'file size/mode bound')
    return st(x)

def private_dir(path, dev=None):
    x=path.lstat()
    need(stat.S_ISDIR(x.st_mode) and x.st_uid==os.getuid() and stat.S_IMODE(x.st_mode)==0o700
         and (dev is None or x.st_dev==dev),'private ordinary directory')

def open_read(path, expected):
    f=os.fdopen(os.open(path, os.O_RDONLY|os.O_NOFOLLOW),'rb')
    try:
        need(st(os.fstat(f.fileno()))==expected and st(path.lstat())==expected,'nofollow read identity')
        return f
    except BaseException:
        f.close()
        raise

def intact(path, f, expected):
    need(st(os.fstat(f.fileno()))==expected and st(path.lstat())==expected,'source unchanged across read')

def floors(row, start=False, reserve=0):
    need(set(FLOORS)|{'epoch'} <= set(row) and math.isfinite(row['epoch']), 'actual resource row schema')
    for k,v in FLOORS.items():
        minimum = START_RAM if k=='effectiveRam' and start else v
        minimum += reserve if k=='tmp' else 0
        need(type(row[k]) is int and row[k]>=minimum, 'unchanged resource floor '+k)

def admission_rows(rows, reserve=0):
    need(len(rows)==3,'exact three admission samples')
    for row in rows:
        floors(row, True, reserve)
    need(all(b['epoch']-a['epoch']>=8 for a,b in zip(rows,rows[1:])), 'exact eight-second admission spacing')

def resource_module():
    global _RESOURCE
    if _RESOURCE is None:
        p=HERE/RESOURCE_NAME
        need(p.resolve(strict=True)==p and p.is_file() and 0<p.stat().st_size<=1_000_000 and sha(p.read_bytes())==RESOURCE_SHA,'exact reviewed resource route source')
        _RESOURCE=runpy.run_path(str(p))
        need(tuple(_RESOURCE[k] for k in ('RAM_ADMISSION','RAM_ACTIVE','TMP_FLOOR','SHM_FLOOR'))==(START_RAM,FLOORS['effectiveRam'],FLOORS['tmp'],FLOORS['shm']),'unchanged original floors')
    return _RESOURCE

def cgroup():
    return resource_module()['route_proof']()

class Resources:
    def __init__(self, work):
        self.work=work
        self.minimum=None
        self.counts={}
    def sample(self, stage, start=False, reserve=0):
        s={'epoch':time.time(),**resource_module()['sample'](self.work)}
        floors(s,start,reserve)
        self.counts[stage]=self.counts.get(stage,0)+1
        self.minimum={k:min(s[k],self.minimum[k]) for k in FLOORS} if self.minimum else {k:s[k] for k in FLOORS}
        return s
    def admit(self,reserve):
        rows=[]
        for n in range(3):
            rows.append(self.sample('admit_remaining_restore',True,reserve))
            if n!=2: time.sleep(8)
        admission_rows(rows,reserve)
        return rows

def inspect(path, cap, res, mode=None, one_link=True, owned=True):
    a=stamp(path,cap,mode,one_link,owned)
    h=hashlib.sha256(); left=a['size']
    with open_read(path,a) as f:
        while left:
            res.sample('read_digest')
            data=f.read(min(CHUNK,left))
            need(data and len(data)<=left,'truncated digest read')
            h.update(data);left-=len(data)
        need(f.read(1)==b'','excess digest data')
        intact(path,f,a);res.sample('after_digest')
    return {'bytes':a['size'],'sha256':h.hexdigest(),'mode':a['mode'],'source_stat':a}

def read_small(path, cap, res):
    a=stamp(path,cap)
    with open_read(path,a) as f:
        res.sample('before_small_read')
        pieces=[];left=a['size']
        while left:
            res.sample('bounded_small_read_chunk')
            q=f.read(min(CHUNK,left));need(q and len(q)<=left,'exact small read chunk');pieces.append(q);left-=len(q)
        b=b''.join(pieces)
        need(len(b)==a['size'] and f.read(1)==b'','exact small file bytes')
        intact(path,f,a);res.sample('after_small_read')
    return b

def write_exact(path, source, size, expected_sha, mode, res, equal_path=None, equal_stamp=None):
    # Each copied chunk bounded; exact independent physical bytes, not just hashes.
    h=hashlib.sha256(); count=0
    other=open_read(equal_path,equal_stamp) if equal_path is not None else None
    try:
        fd=os.open(path,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
        try:
            while count<size:
                res.sample('before_restore_read')
                data=source.read(min(CHUNK,size-count))
                need(data and len(data)<=size-count,'truncated exact restore')
                if other is not None:
                    need(other.read(len(data))==data,'original/restored full bytes differ')
                h.update(data); view=memoryview(data)
                while view:
                    res.sample('before_restore_write')
                    n=os.write(fd,view)
                    need(0<n<=len(view),'bounded restore write')
                    count+=n; view=view[n:]
                    res.sample('after_restore_write')
            if other is not None:
                need(other.read(1)==b'','original excess byte');intact(equal_path,other,equal_stamp)
            need(count==size and h.hexdigest()==expected_sha,'restored exact declared bytes/digest')
            res.sample('before_restore_fsync');os.fsync(fd);os.fchmod(fd,mode);os.fsync(fd);res.sample('after_restore_fsync')
        finally:
            os.close(fd)
    finally:
        if other is not None:
            other.close()
    result=inspect(path,size,res,mode)
    need(result['sha256']==expected_sha and result['bytes']==size,'restored independent full readback')
    if equal_stamp is not None:
        need((result['source_stat']['dev'],result['source_stat']['ino'])!=(equal_stamp['dev'],equal_stamp['ino']),
             'restored copy must be distinct original inode')
    return result

def canon(m):
    return (json.dumps(m,sort_keys=True,indent=2)+'\n').encode()

def save(path,data,res):
    b=canon(data);need(len(b)<=4_000_000,'bounded receipt')
    res.sample('before_receipt')
    with path.open('xb') as f:
        need(f.write(b)==len(b),'receipt short write');f.flush();os.fsync(f.fileno())
    res.sample('after_receipt')

def git(root,work,*args,stdin=None):
    env={'PATH':'/usr/bin:/bin','HOME':str(work/'home'),'LC_ALL':'C',
         'GIT_OPTIONAL_LOCKS':'0','GIT_NO_LAZY_FETCH':'1','GIT_TERMINAL_PROMPT':'0'}
    return subprocess.run(['/usr/bin/git','-C',str(root),*args],input=stdin,stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE,check=True,timeout=60,env=env).stdout

def source(root,work,oid,tree,parent=None):
    need(root.is_dir() and not root.is_symlink(),'ordinary checkout directory')
    raw=git(root,work,'cat-file','commit',oid)
    lines=raw.split(b'\n\n',1)[0].splitlines()
    parents=[z[7:].decode() for z in lines if z.startswith(b'parent ')]
    need(lines[0]==b'tree '+tree.encode() and (parent is None or parents==[parent]),'exact raw direct commit')
    need(git(root,work,'hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==oid,'raw commit framing')
    need(git(root,work,'rev-parse','HEAD').decode().strip()==oid and
         git(root,work,'rev-parse','HEAD^{tree}').decode().strip()==tree and
         git(root,work,'status','--porcelain=v1','--untracked-files=all')==b'','live source clean exact')
    return {'commit':oid,'tree':tree,'parents':parents,'raw_commit_sha256':sha(raw),'raw_commit_bytes':len(raw),'clean':True}

def tree_rows(root,work):
    rows={}
    for q in git(root,work,'ls-tree','-rz','HEAD').split(b'\0'):
        if not q:continue
        meta,name=q.split(b'\t',1)
        mode,kind,oid=meta.decode().split()
        name=name.decode()
        need(kind=='blob' and name not in rows,'exact unique tree blob row')
        rows[name]=(mode,oid)
    return rows

def verify_sources(checkout,work,before,after,run_sha,res):
    expected={k:source(checkout/k,work,*v) for k,v in SUBJECTS.items()}
    need(before['subjects']==after==expected,'archived/live exact subject sources before/after')
    pa,ca=(tree_rows(checkout/k,work) for k in SUBJECTS)
    need(set(pa)==set(ca) and {x for x in pa if pa[x]!=ca[x]}==CHANGED and
         all(pa[x][0]==ca[x][0]=='100644' for x in CHANGED),'only exact three product paths')
    for k in SUBJECTS:
        need(inspect(checkout/k/'Cargo.lock',16_000_000,res)['sha256']==LOCK_SHA,'exact lock bytes')
        need(inspect(checkout/k/NAMED_PATH,2_000_000,res)['sha256']==NAMED_SHA,'unchanged named source')
    need(before['stock']==source(checkout/'stock-source',work,*STOCK),'exact pinned stock source')
    need(git(checkout/'stock-source',work,'rev-parse','HEAD:'+STOCK_PATH).decode().strip()==STOCK_BLOB and
         inspect(checkout/'stock-source'/STOCK_PATH,2_000_000,res)['sha256']==STOCK_SHA,'exact stock fixture body')
    need(before['named']==source(checkout/'named-source',work,*NAMED) and
         inspect(checkout/'named-source'/NAMED_PATH,2_000_000,res)['sha256']==NAMED_SHA,'exact pinned named fixture')
    h=checkout/'helper'; raw=git(h,work,'cat-file','commit',run_sha)
    need([x for x in raw.split(b'\n\n',1)[0].splitlines() if x.startswith(b'parent ')]==[b'parent '+PAIR['candidate'].encode()] and
         git(h,work,'rev-parse','HEAD').decode().strip()==run_sha and
         git(h,work,'hash-object','-t','commit','--stdin',stdin=raw).decode().strip()==run_sha and
         git(h,work,'status','--porcelain=v1','--untracked-files=all')==b'','exact live helper only')
    diff=git(h,work,'diff-tree','--no-commit-id','-r','--name-status','HEAD^','HEAD').decode().splitlines()
    need(HELPER_ALLOWED and sorted(diff)==sorted('A\t'+x for x in HELPER_ALLOWED)
         and before['helper_added_paths']==diff and before['helper_commit']==run_sha,'exact helper scope')
    need(before['cgroup']==cgroup() and before['affinity']==sorted(os.sched_getaffinity(0))
         and 0 in before['affinity'],'same measured host cgroup and CPU0')
    need(inspect(P(__file__).resolve().parent/'hosted-resource-guard-source-only.py',16000,res)['sha256']==GUARD_SHA,'exact guard code')
    return expected

def check_guard(work, restored, label, argv, res):
    rb=read_small(restored/(label+'.resource.json'),4_000_000,res)
    lb=read_small(restored/(label+'.log'),4_000_000,res)
    rc=read_small(restored/(label+'.rc'),16,res)
    g=loads(rb)
    need(rc==b'0\n' and g['kind']=='post-reset recovered gate' and g['label']==label and g['command']==argv and
         g['status']=='PASS' and g['exit']==0 and g['compiler_started'] is True and
         g['owned_leader_exited'] is True and g['guard_stop'] is None,'exact original guard terminal')
    admission_rows(g['preflight']); floors(g['minima'])
    need(type(g['elapsed_s']) in (int,float) and math.isfinite(g['elapsed_s']) and g['elapsed_s']>0,'actual elapsed field')
    lines=lb.decode('utf-8').splitlines()
    ads=[loads(x[len('RESOURCE_ADMISSION '):]) for x in lines if x.startswith('RESOURCE_ADMISSION ')]
    final=[loads(x[len('RESOURCE_RECEIPT '):]) for x in lines if x.startswith('RESOURCE_RECEIPT ')]
    need(ads==g['preflight'] and final==[g],'independent raw/log guard receipt join')
    if label.endswith('-stable-build'):
        need(any(re.search(r'Finished `dev` profile \[unoptimized\] target\(s\)',x) for x in lines),'actual stable debug build terminal')
    route_raw=read_small(restored/(label+'.cgroup.jsonl'),131072,res)
    route_rows=[loads(x) for x in route_raw.splitlines()]
    route=cgroup()
    need(route_raw.endswith(b'\n') and route_rows==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':route},
                      {'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':route,'guard_outer_rc':0}], 'actual archived before/after same route and guard terminal')
    return {'guard_sha256':sha(rb),'log_sha256':sha(lb),'rc':0,'minima':g['minima'],'actual_elapsed_s_not_performance_claim':g['elapsed_s'],
            'actual_cgroup_route_sibling_sha256':sha(route_raw),'actual_cgroup_route_before_after_equal':True}

def verify_copy(row, target, guard, actual_member):
    need(row['status']=='PASS_EXACT_BOUNDED_COPY' and row['actual_copied_bytes']==target['size']
         and row['source']['size']==target['size'] and row['source']['sha256']==target['sha256'] and
         (row['source']['dev'],row['source']['ino'])!=(target['dev'],target['ino']),'exact producer copy evidence')
    need(actual_member['bytes']==target['size'] and actual_member['sha256']==target['sha256']
         and actual_member['source_stat']=={k:target[k] for k in actual_member['source_stat']},'copy/seal exact original inode')
    floors(row['preflight'],True,2*CAP+2*ELF_CAP+target['size'])
    samples=row['samples'];need(0<len(samples)<=20000,'copy sample cap')
    size=target['size'];offset=0;i=0
    def take(stage,copied):
        nonlocal i
        need(i<len(samples) and samples[i]['stage']==stage and samples[i]['copied']==copied,'exact copy sampled stage')
        floors(samples[i])
        if i:need(samples[i]['epoch']>=samples[i-1]['epoch'],'copy sample chronology')
        i+=1
    while offset<size:
        take('before_chunk_read',offset);start=offset;end=min(size,offset+CHUNK)
        while i<len(samples) and samples[i]['stage']=='before_chunk_write':
            take('before_chunk_write',offset)
            need(i<len(samples) and offset<samples[i]['copied']<=end,'bounded copy partial write')
            offset=samples[i]['copied'];take('after_chunk_write',offset)
        need(start<offset<=end,'bounded positive actual read')
    for x in ('before_fsync','after_fsync','before_metadata_fsync','after_metadata_fsync'):
        take(x,size)
    count=0
    while i<len(samples):
        take('before_full_copy_compare_read',size);count+=1
    need(count>=(size+CHUNK-1)//CHUNK+1 and i==len(samples),'complete copy sample sequence')

def load_exact_module(name,expected,res):
    p=HERE/name
    need(re.fullmatch(r'[0-9a-f]{64}',expected) and p.resolve(strict=True)==p,'exact helper path and reviewed pin')
    need(inspect(p,1_000_000,res,one_link=False,owned=False)['sha256']==expected,'exact reviewed helper source bytes')
    return runpy.run_path(str(p))

def original_record(q,m):
    return q=={k:m[k] for k in ('bytes','sha256','source_stat')}

def validate_child_resources(q,seconds,route):
    need(q['actual_cgroup_route_before_after']==route and q['elapsed_cap_s']==seconds and
         type(q['actual_samples']) is int and q['actual_samples']>1 and
         type(q['elapsed_s']) in (int,float) and math.isfinite(q['elapsed_s']) and 0<q['elapsed_s']<=seconds,
         'actual child resource proof scope')
    floors(q['begin']);floors(q['post'])
    need(q['begin']['epoch']<=q['post']['epoch'],'actual positive child chronology')
    for k,v in FLOORS.items():
        m=q['actual_minima'][k];need(type(m) is int and v<=m<=min(q['begin'][k],q['post'][k]),'actual child active floor '+k)

def validate_signature_status(raw):
    lines=raw.decode('utf-8','strict').splitlines()
    valid=[x.split() for x in lines if x.startswith('[GNUPG:] VALIDSIG ')]
    need(len(valid)==1 and valid[0][2]==SIGNER and valid[0][-1]==SIGNER and valid[0][3]==RELEASE_DATE and
         any(x.startswith('[GNUPG:] GOODSIG ') for x in lines) and
         not any(re.search(r' (BADSIG|EXPKEYSIG|REVKEYSIG|ERRSIG) ',x) for x in lines),'actual pinned official GPG signature')
    return valid[0]

def independent_toolchain(checkout,work,root,verified,members,pair,res):
    rd=lambda n:read_small(root/n,CACHE_CAP if n=='toolchain-cache-verified.json' else 4_000_000,res)
    route=cgroup();replay_admission=res.admit(0);need(cgroup()==route,'same actual resource route across replay admission')
    start=time.monotonic()
    def active(stage):
        need(time.monotonic()-start<=900,'bounded independent cache replay; no retry')
        return res.sample('independent_toolchain_replay')
    # Recompute proof from retained original and independently restored bytes;
    # no reliance on a producer/sealer boolean alone. Root and route are
    # immutable input identities; the compiler bodies themselves are not
    # transferred again and never installed or extracted.
    inputmod=load_exact_module(INPUT_NAME,INPUT_SHA,res)
    comparator=load_exact_module(COMPARE_NAME,COMPARE_SHA,res)
    parser=load_exact_module(PARSER_NAME,PARSER_SHA,res)['scan_xz']
    for name,digest in ((PRODUCER_NAME,PRODUCER_SHA),(SEALER_NAME,SEALER_SHA)):
        need(inspect(HERE/name,1_000_000,res,one_link=False,owned=False)['sha256']==digest,'exact reviewed producer/sealer source')
    need(inputmod['BASIS']==comparator['BASIS']==BASIS and inputmod['CACHE_COMPARE_NAME']==COMPARE_NAME and
         inputmod['CACHE_COMPARE_SHA']==COMPARE_SHA and inputmod['PARSER_NAME']==PARSER_NAME and
         inputmod['PARSER_SHA']==PARSER_SHA and inputmod['RESOURCE_NAME']==RESOURCE_NAME and
         inputmod['RESOURCE_SHA']==RESOURCE_SHA and inputmod['COMPONENTS']==comparator['COMPONENTS']==COMPONENTS,
         'exact separately reviewed cache input/comparator/parser contract')
    proofdir=root/'toolchain-proof'
    prefix='toolchain-proof/'
    signed={}
    for name,(count,digest) in META.items():
        raw=rd(prefix+name)
        need(len(raw)==count and sha(raw)==digest,'exact independently restored official signed input')
        signed[name]=raw
    need(signed['channel-rust-1.100.1.toml.sha256'].decode('ascii').split()==[MANIFEST_SHA,'channel-rust-1.100.1.toml'],'exact official release digest file')
    doc=tomllib.loads(signed['channel-rust-1.100.1.toml'].decode('utf-8','strict'))
    need(doc['manifest-version']=='2' and doc['date']==RELEASE_DATE,'exact selected signed release')
    pins={}
    spec={}
    for k,(fn,n,h,v) in COMPONENTS.items():
        p=doc['pkg'][k];x=p['target'][TARGET]
        need(p['version']==v and x['available'] is True and x['xz_url']==BASE+fn and x['xz_hash']==h,'exact official selected archive pin')
        pins[k]={'url':BASE+fn,'bytes':n,'sha256':h,'version':v}
        spec[k]={'path':str(work/'toolchain-archives'/fn),**pins[k]}
    need(sum(x['bytes'] for x in pins.values())==135_118_900,'actual signed five archive roster bytes')
    need(set(x.name for x in (work/'toolchain-archives').iterdir())=={v[0] for v in COMPONENTS.values()},'closed exact retained private five archive inputs')
    meta=loads(rd(prefix+'toolchain-release-metadata.json'));discovery=loads(rd('toolchain-cache-discovery.json'))
    cache_raw=rd('toolchain-cache-verified.json');prior=loads(cache_raw)
    identity=prior['actual_verified_host_toolchain_identity'];frozen=prior['actual_authenticated_cache_closure']
    host_sha=sha(canon(identity));cache_sha=sha(cache_raw);closure_sha=frozen['closure_sha256']
    need(meta['basis']==discovery['basis']==prior['basis']==identity['basis']==frozen['basis']==BASIS and
         meta['official_forge_published_key_url']=='https://static.rust-lang.org/rust-key.gpg.ascii' and
         meta['all_five_signed_archive_pins']==pins and meta['no_system_keyring_mutation_or_install'] is True,
         'exact original signed metadata receipt basis/pins')
    need(set(meta['actual_raw_input_files'])==set(META) and all(original_record(q,members[prefix+n]) for n,q in meta['actual_raw_input_files'].items()),'exact original official raw files stamped in metadata receipt')
    for field,name in (('actual_keyring','rust-release-keyring.gpg'),('actual_status','gpg-status.txt'),('actual_stderr','gpg-stderr.txt')):
        need(original_record(meta[field],members[prefix+name]),'exact original GPG raw evidence '+name)
    old_valid=validate_signature_status(rd(prefix+'gpg-status.txt'))
    need(old_valid==meta['actual_gpg_validsig'],'exact raw original signature status and metadata join')
    validate_child_resources(meta['actual_resources'],240,route)
    need(prior['kind']=='ACTUAL_AUTHENTICATED_HOSTED_BEHAVIORAL_1_100_1_CACHE_VERIFICATION' and
         prior['actual_discovery_sha256']==members['toolchain-cache-discovery.json']['sha256'] and
         prior['actual_official_metadata_sha256']==members[prefix+'toolchain-release-metadata.json']['sha256'] and
         prior['actual_compiler_component_archive_bodies_retained_private_not_artifact'] is True and
         prior['no_installer_or_cache_write'] is True and prior['no_local_1_101_or_p0_or_performance_claim'] is True and
         frozen['all_authenticated_runtime_bearing_cache_files_exact'] is True and
         pair['actual_cache_verification_sha256']==cache_sha and pair['actual_cache_closure_sha256']==closure_sha and
         pair['actual_verified_host_toolchain_identity_sha256']==host_sha,
         'exact original authenticated cache/identity/sealed pair cross-references')
    validate_child_resources(prior['actual_resources'],900,route)
    ca=P(discovery['actual_cache_root'])
    need(ca.is_absolute() and ca.name==SLOT and ca.parent.name=='toolchains' and ca.resolve(strict=True)==ca and
         discovery['rustup_route_version'] in RUSTUP_RELEASES and discovery['rustup_full_source_commit']==RUSTUP_RELEASES[discovery['rustup_route_version']] and
         discovery['selected_slot']==SLOT and discovery['no_install_or_update_or_fallback'] is True and
         discovery['actual_selected_component_package_metadata_equal'] is True and identity['actual_sysroot']==str(ca),
         'exact selected stable cache root and supported actual manager route')
    manager=P(discovery['actual_rustup_path'])
    need(manager.is_absolute() and manager.resolve(strict=True)==manager and manager.name=='rustup' and
         original_record(discovery['actual_rustup_executable'],inspect(manager,128*1024*1024,res,one_link=False,owned=False)),'same actual rustup executable bytes')
    node=P(shutil.which('node') or '').resolve(strict=True)
    actual=identity['actual_cached_binaries']
    need(set(actual)=={'cargo','rustc','rustdoc'} and all(actual[k]['path']==str(ca/'bin'/k) for k in actual),'exact direct cached compiler paths')
    env={'PATH':os.pathsep.join((str(ca/'bin'),str(node.parent),str(manager.parent),'/usr/bin','/bin')),
         'RUSTC':str(ca/'bin/rustc'),'RUSTDOC':str(ca/'bin/rustdoc'),'CARGO_HOME':str(work/'cargo'),
         'RUSTUP_HOME':str(ca.parent.parent),'CARGO_TARGET_DIR':str(work/'target'),'HOME':str(work/'home'),'LC_ALL':'C.UTF-8',
         'CARGO_BUILD_JOBS':'1','CARGO_INCREMENTAL':'0','CARGO_PROFILE_DEV_DEBUG':'0','CARGO_PROFILE_TEST_DEBUG':'0'}
    need(pair['actual_controlled_compiler_environment']==env,'exact actual direct profile and isolated controlled environment')
    for path in (work/'home',work/'cargo',work/'target'):private_dir(path,work.stat().st_dev)
    need(identity['actual_cgroup_route']==route and identity['machine']=='x86_64' and identity['affinity']==[0] and 0 in os.sched_getaffinity(0) and identity['kernel']==os.uname().release and identity['no_local_1_101_or_p0_or_performance_equivalence'] is True,'same actual host identity')
    need(rd('cargo-version.log')==actual['cargo']['raw_version_stdout'].encode() and rd('rustc-version.log')==actual['rustc']['raw_version_stdout'].encode(),'exact archived direct compiler version bytes')
    # A second GPG verification, independent of original status text, uses the
    # restored exact ASCII key and detached signature in a fresh private home.
    # No key retrieval/import in the system or user keyring, no network.
    gpg=P(shutil.which('gpg',path=env['PATH']) or '').resolve(strict=True)
    need(str(gpg)==meta['actual_gpg_path'] and original_record(meta['actual_gpg_executable'],inspect(gpg,64*1024*1024,res,one_link=False,owned=False)),'same actual GPG verifier bytes')
    ghome=verified/'gpg-independent';ghome.mkdir(mode=0o700);private_dir(ghome,work.stat().st_dev)
    key=ghome/'release-keyring.gpg'
    gbase=[str(gpg),'--batch','--no-options','--no-default-keyring','--no-autostart','--no-auto-key-retrieve','--homedir',str(ghome)]
    probe_env={k:env[k] for k in ('PATH','HOME','RUSTUP_HOME','CARGO_HOME','CARGO_TARGET_DIR','LC_ALL')}
    cmd=inputmod['exact_command']
    cmd(gbase+['--dearmor','--output',str(key),str(proofdir/'rust-key.gpg.ascii')],probe_env,30,check=active)
    keybytes=read_small(key,65536,res)
    need(keybytes==rd(prefix+'rust-release-keyring.gpg'),'fresh independently dearmored exact same pinned public key bytes')
    sg,se=cmd(gbase+['--keyring',str(key),'--status-fd','1','--verify',str(proofdir/'channel-rust-1.100.1.toml.asc'),str(proofdir/'channel-rust-1.100.1.toml')],probe_env,30,check=active)
    need(validate_signature_status(sg)==old_valid,'fresh exact independent detached signature verification')
    # The fresh full streamed official archive -> actual cache proof is run
    # again with its own 2GiB shared parser budget; no payload materialized.
    # Bind complete original closure, all file/dir/metadata stamps and each
    # retained XZ archive identity, not just equal SHA string or a boolean.
    actual_cache=comparator['verify_cache'](ca,spec,work,discovery['rustup_route_version'],active,parser)
    need(actual_cache==frozen and actual_cache['closure_sha256']==closure_sha,'fresh full independently replayed archive-to-cache closure and scan receipts exact')
    # Re-run read-only installed slot discovery and direct version/host probes
    # under the exact already authenticated cache. No install/update/fallback.
    need(inputmod['no_install_discover'](probe_env,work,active)==discovery,'same complete actual registered toolchain route')
    # Archived compare and all four rechecks execute under taskset -c 0.
    # The outer source-before affinity is a separate exact whole-runner
    # observation. Reproduce the archived direct-version probe affinity
    # in this process only and restore the exact outer set even on failure.
    outer_affinity=sorted(os.sched_getaffinity(0))
    need(0 in outer_affinity and identity['affinity']==[0],'exact original archived CPU0 probe scope')
    active('before_independent_owned_cpu0_probe')
    try:
        os.sched_setaffinity(0,{0})
        probe_affinity=sorted(os.sched_getaffinity(0))
        need(probe_affinity==[0],'actual own-process CPU0 replay')
        actual_identity=inputmod['actual_host_and_versions'](discovery,probe_env,work,active)
        need(sorted(os.sched_getaffinity(0))==probe_affinity,'owned CPU0 affinity preserved across direct probe')
    finally:
        os.sched_setaffinity(0,set(outer_affinity))
        need(sorted(os.sched_getaffinity(0))==outer_affinity,'exact original outer affinity restored')
    active('after_independent_owned_cpu0_probe_restore')
    need(actual_identity==identity and sha(canon(actual_identity))==host_sha,'fresh independent exact direct compiler/sysroot and linker identity')
    final_cache=comparator['recheck_cache'](ca,frozen,active)
    need(final_cache['closure_sha256']==closure_sha and final_cache['source_stamps_unchanged'] is True and
         final_cache['all_authenticated_runtime_bearing_cache_files_exact'] is True,'full post-replay selected cache bytes unchanged')
    need(cgroup()==route,'same actual measured host route after replay')
    proof={'actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.100.1','actual_cache_verification_sha256':cache_sha,
           'actual_cache_closure_sha256':closure_sha,'actual_verified_host_toolchain_identity_sha256':host_sha,
           'toolchain_recheck_sha256':{},'no_local_1_101_or_e5c_or_p0_or_performance_equivalence_claim':True}
    # Actual guard receipts and raw per-arm rechecks independently reconstructed.
    rechecks=pair['actual_toolchain_rechecks']
    need(set(rechecks)==set(RECHECKS),'exact four real per-arm cache rechecks')
    frozen_stable=frozen['cache_closure']
    old=frozen_stable['actual_inventory']
    expected_inventory={**old,'bytes_rehashed':sum(x['bytes'] for x in frozen_stable['file_records'].values())+sum(x['bytes'] for x in frozen_stable['bookkeeping_records'].values())}
    need(final_cache['actual_cache_inventory']==expected_inventory,'fresh actual full rehash count/bytes')
    for k in RECHECKS:
        n='toolchain-cache-recheck-'+k+'.json';b=rd(n);z=loads(b);q=z['closure_recheck']
        need(rechecks[k]['receipt_sha256']==sha(b)==members[n]['sha256'] and
             z['kind']=='ACTUAL_FULL_AUTHENTICATED_CACHE_CLOSURE_RECHECK' and z['basis']==BASIS and z['stage']==k and
             z['initial_cache_verification_sha256']==cache_sha and z['actual_same_host_toolchain_identity_sha256']==host_sha and
             z['no_cache_mutation_or_install'] is True and q==final_cache,
             'all four actual original per-arm rechecks agree fresh full cache bytes/count/namespace')
        validate_child_resources(z['actual_resource_proof'],360,route)
        proof['toolchain_recheck_sha256'][k]=sha(b)
    need(cgroup()==route,'original same actual route at end of toolchain adjudication')
    replay={'actual_release_manifest_sha256':MANIFEST_SHA,'actual_gpg_fingerprint':SIGNER,
            'actual_independent_gpg_status_sha256':sha(sg),'actual_independent_gpg_stderr_sha256':sha(se),
            'actual_independent_gpg_status':sg.decode('utf-8','strict'),'actual_independent_gpg_stderr':se.decode('utf-8','strict'),
            'actual_independent_gpg_keyring_sha256':sha(keybytes),'actual_independent_validsig':old_valid,
            'actual_independent_cache_closure_sha256':closure_sha,'actual_independent_host_toolchain_identity_sha256':host_sha,
            'actual_independent_archive_scans':actual_cache['archive_scans'],'actual_independent_archive_sweep_budget':actual_cache['archive_sweep_budget'],
            'actual_independent_full_post_cache_recheck':final_cache,'actual_cgroup_route_before_after':route,
            'actual_independent_replay_admission':replay_admission,
            'actual_independent_direct_probe_affinity':probe_affinity,'actual_outer_affinity_before_after':outer_affinity,
            'actual_elapsed_s_not_performance_claim':round(time.monotonic()-start,6),
            'no_network_compiler_install_or_component_extraction':True}
    return proof,replay,actual,spec

def verify_producer(checkout, work, restored, members, res, run_sha, verified):
    rd=lambda n:read_small(restored/n,CACHE_CAP if n=='toolchain-cache-verified.json' else 4_000_000,res)
    before=loads(rd('source-before.json')); after=loads(rd('source-after.json'))
    sources=verify_sources(checkout,work,before,after,run_sha,res)
    pair_raw=rd('producer-pair.json');pair=loads(pair_raw)
    need(pair['kind']==PAIR_KIND and pair['behavioral_toolchain_release']=='1.100.1' and pair['actual_toolchain_basis']==BASIS and
         pair['source_pair_exact'] is True and pair['producer_archive_restore_REQUIRED_BEFORE_RUNTIME'] is True and
         pair['no_local_1_101_or_e5c_or_p0_or_performance_equivalence_claim'] is True and pair['guard_sha256']==GUARD_SHA and
         set(pair['subjects'])==set(SUBJECTS),'exact distinct hosted behavioral producer scope')
    proof,replay,actual,spec=independent_toolchain(checkout,work,restored,verified,members,pair,res)
    stock=loads(rd('stock-input.json')); need(stock['official_node_bytes']==NODE_BYTES and stock['official_node_sha256']==NODE_SHA,'exact signed distribution Node pin')
    node=P(shutil.which('node') or '').resolve(strict=True)
    n=inspect(node,NODE_BYTES,res,one_link=False,owned=False)
    need(n['bytes']==NODE_BYTES and n['sha256']==NODE_SHA,'actual preserved approved Node bytes')
    npm=stock['npm']
    need(npm['tar_bytes']==NPM_BYTES and npm['tar_sha256']==NPM_SHA and npm['stock_files']==NPM_FILES
         and npm['npm_version']=='12.2.3' and npm['extracted_regular_member_count']==1943
         and npm['extracted_payload_bytes']==12_467_986,'exact official npm input')
    tar=read_small(work/'npm-12.2.3.tgz',NPM_BYTES,res);need(len(tar)==NPM_BYTES and sha(tar)==NPM_SHA and base64.b64encode(hashlib.sha512(tar).digest()).decode()==NPM_SRI,'exact live npm tar')
    for path,expected in NPM_FILES.items():
        need(inspect(work/'stock/package'/path,8_000_000,res)['sha256']==expected,'exact extracted npm file bytes')
    build=['taskset','-c','0',actual['cargo']['path'],'build','--workspace','--locked','--offline','-j1']
    need(pair['actual_direct_build_command']==build,'exact same direct verified compiler build argv')
    command=['taskset','-c','0',sys.executable,'-B',str(HERE/INPUT_NAME)]
    commands={
        'stock-npm-fetch':['taskset','-c','0','curl','--fail','--silent','--show-error','--location','--proto','=https','--proto-redir','=https','--max-time','120','--max-filesize',str(NPM_BYTES),'--output',str(work/'npm-12.2.3.tgz'),NPM_URL],
        'locked-cargo-fetch':['taskset','-c','0',actual['cargo']['path'],'fetch','--locked'],
        'parent-stable-build':build,'candidate-stable-build':build,
        'toolchain-release-metadata':command+['metadata',str(work)],
        'toolchain-cache-compare':command+['compare',str(work)],
        **{'toolchain-fetch-'+k:['taskset','-c','0','curl','--fail','--silent','--show-error','--proto','=https','--proto-redir','=https','--max-time','180','--max-filesize',str(z['bytes']),'--output',z['path'],z['url']] for k,z in spec.items()},
        **{'toolchain-cache-recheck-'+k:command+['recheck',str(work),k] for k in RECHECKS},
    }
    need(set(commands)==set(ORDER) and len(ORDER)==15,'exact 15 guarded stage roster/order')
    all_guards={k:check_guard(work,restored,k,v,res) for k,v in commands.items()}
    # Resource rows prove actual admission sequence, not just declared labels.
    # The original child monitor stores wall admission times + monotonic elapsed.
    # Allow only the original millisecond quantization at prior terminal join.
    last=None
    for label in ORDER:
        g=loads(rd(label+'.resource.json'));a=g['preflight']
        if last is not None:need(a[0]['epoch']>=last-0.001,'actual producer guard-stage chronology')
        last=a[-1]['epoch']+g['elapsed_s']
    guards={k:all_guards[k] for k in LABELS}
    tcguards={k:all_guards[k] for k in TOOLCHAIN_GUARDS+RECHECK_GUARDS}
    need(pair['locked_prep']==guards['locked-cargo-fetch'] and
         pair['actual_toolchain_guard_stages']=={k:tcguards[k] for k in TOOLCHAIN_GUARDS} and
         all(pair['actual_toolchain_rechecks'][k]['guard']==tcguards['toolchain-cache-recheck-'+k] for k in RECHECKS),
         'all eleven actual toolchain guard and four original stage joins')
    floors(pair['actual_resource_post'],False,2*CAP)
    subjects={}
    for k in SUBJECTS:
        q=pair['subjects'][k];name='immutable/'+k+'-mod';original=q['immutable']
        need(q['source']==sources[k] and q['guard']==guards[k+'-stable-build']
             and q['immutable_relative_path']==name and q['copy_receipt_sha256']==sha(rd(k+'-copy.resource.json')) and
             original['mode']==0o500 and original['nlink']==1,'exact producer source/profile/copy binding')
        verify_copy(loads(rd(k+'-copy.resource.json')),original,q['guard'],members[name])
        readelf=rd(k+'-readelf.log')
        need(all(s in readelf for s in (b'ELF64',b'Advanced Micro Devices X86-64',b'DYN (Position-Independent Executable file)')),'actual original ELF header')
        # Static inspection only. Never execute restored ELF.
        res.sample('before_static_readelf')
        observed=subprocess.run(['/usr/bin/readelf','-h',str(restored/name)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,check=True,timeout=25,env={'PATH':'/usr/bin:/bin','LC_ALL':'C'}).stdout
        need(observed==readelf,'restored independently inspected ELF header identical');res.sample('after_static_readelf')
        subjects[k]={'source':sources[k],'guard':q['guard'],'immutable_relative_path':name,
                     'original_immutable':original,'restored_immutable':inspect(restored/name,ELF_CAP,res,0o500),
                     'copy_receipt_sha256':q['copy_receipt_sha256'],'static_readelf_sha256':sha(readelf)}
    need(subjects['parent']['original_immutable']['sha256']!=subjects['candidate']['original_immutable']['sha256'],'distinct source producer bytes')
    return subjects,sha(pair_raw),guards,tcguards,proof,replay

def tar_header(name,size,mode):
    # Independent canonical header reconstruction for exact sealer USTAR format.
    x=tarfile.TarInfo(name);x.type=tarfile.REGTYPE;x.size=size;x.mode=mode
    x.uid=x.gid=x.mtime=0;x.uname=x.gname=''
    return x.tobuf(format=tarfile.USTAR_FORMAT,encoding='utf-8',errors='strict')

def restore_tar(inner,afterstat,work,verified,members,mb,res):
    root=verified/'members';root.mkdir(mode=0o700)
    (root/'immutable').mkdir(mode=0o700)
    (root/'toolchain-proof').mkdir(mode=0o700)
    out={};tar_bytes=0
    with open_read(inner,afterstat) as compressed:
        # gzip.GzipFile consumes CRC/trailer; no extractall, no path derived
        # from archive headers. Fixed roster, order, canonical USTAR headers.
        with gzip.GzipFile(fileobj=compressed,mode='rb') as g:
            for name in NAMES+('producer-manifest.json',):
                original=members.get(name);size=len(mb) if original is None else original['bytes']
                mode=0o600 if original is None else original['mode']
                res.sample('before_tar_header')
                need(g.read(512)==tar_header(name,size,mode),'exact closed USTAR member order/header')
                if original is None:
                    payload=g.read(size);need(payload==mb,'exact canonical archived manifest bytes')
                    import io
                    out[name]=write_exact(root/name,io.BytesIO(payload),size,sha(mb),mode,res)
                else:
                    out[name]=write_exact(root/name,g,size,original['sha256'],mode,res,work/name,original['source_stat'])
                padding=(-size)%512
                need(g.read(padding)==b'\0'*padding,'exact member padding')
                tar_bytes+=512+size+padding
            # TarFile.close emits two zero blocks then pads to RECORDSIZE.
            tail_len=1024+(-(tar_bytes+1024))%tarfile.RECORDSIZE
            need(g.read(tail_len)==b'\0'*tail_len and g.read(1)==b'','exact tar end/CRC and no extra members')
        intact(inner,compressed,afterstat)
    return root,out

def main():
    need(ACTIVE and ROUTE_ROSTER_FROZEN,'source-only pending exact reviewed activation and final route roster; no execution')
    os.umask(0o077)
    need(os.uname().sysname=='Linux' and os.uname().machine=='x86_64' and 0 in os.sched_getaffinity(0),'exact Linux x64 CPU0')
    need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and os.environ['GITHUB_REF']==BRANCH and
         os.environ['GITHUB_EVENT_NAME']=='push' and os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']==JOB,'exact same-run workflow identity')
    run=os.environ['GITHUB_RUN_ID'];run_sha=os.environ['GITHUB_SHA'];artifact_id=os.environ['SAVED2_PRODUCER_ARTIFACT_ID']
    digest=os.environ['SAVED2_PRODUCER_ARTIFACT_DIGEST']
    need(re.fullmatch(r'[1-9][0-9]{0,19}',run) and re.fullmatch(r'[0-9a-f]{64}',run_sha) and
         re.fullmatch(r'[1-9][0-9]{0,19}',artifact_id) and re.fullmatch(r'(?:sha256:)?[0-9a-f]{64}',digest),'official run and exact artifact outputs')
    digest=digest.removeprefix('sha256:')
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);checkout=P(os.environ['GITHUB_WORKSPACE']).resolve(strict=True)
    work=rt/'saved2-exact-hosted-output';download=rt/'saved2-exact-hosted-producer-restore'
    verified=work/'producer-restore-exact'
    private_dir(work,rt.stat().st_dev);private_dir(download,work.stat().st_dev);private_dir(work/'immutable',work.stat().st_dev)
    private_dir(work/'toolchain-proof',work.stat().st_dev);private_dir(work/'toolchain-archives',work.stat().st_dev)
    need(not verified.exists() and not (work/'producer-restore-verified.json').exists(),'fresh independent restore only')
    res=Resources(work);res.sample('initial',True); cg=cgroup()
    seal_raw=read_small(work/'producer-seal.json',4_000_000,res);seal=loads(seal_raw)
    need(seal['kind']=='EXACT_HOSTED_PRODUCER_PAIR_SEALED_PRE_RUNTIME_AWAITING_OFFICIAL_SAME_RUN_RESTORE'
         and seal['source_pair']==PAIR and seal['archive_relative']=='producers.tar.gz' and seal['archive_members']==87 and seal['no_duplicate_component_archive_bodies'] is True
         and seal['all_exact_member_bytes'] is True and seal['originals_preserved'] is True
         and seal['runtime_blocked_until_independent_official_restore'] is True,'exact pre-runtime sealer receipt')
    members=seal['original_members'];need(set(members)==set(NAMES) and len(ORIGINAL_NAMES)==24 and len(EXTRA_NAMES)==47 and len(ROUTE_NAMES)==15 and len(NAMES)==86,'closed original member set')
    for name in NAMES:
        m=members[name];elf=name.startswith('immutable/');limit=ELF_CAP if elf else CACHE_CAP if name=='toolchain-cache-verified.json' else 131072 if name in ROUTE_NAMES else 4_000_000
        need(inspect(work/name,limit,res,0o500 if elf else 0o600)==m,'live original exact member bytes/mode/stamp')
    total_raw=sum(m['bytes'] for m in members.values())
    need(sum(m['bytes'] for n,m in members.items() if not n.startswith('immutable/'))<=RAW_CAP,'bounded raw metadata')
    mb=canon({'kind':'EXACT_HOSTED_SAVED2_PRODUCER_PAIR_ARCHIVE_BEFORE_RUNTIME','source_pair':PAIR,'members':members,
              'no_fixture_runtime_claim':True,'not_local_e5c_ELF_custody':True,'behavioral_toolchain_proof':seal['behavioral_toolchain_proof'],'no_duplicate_component_archive_bodies':True})
    need(0<len(mb)<=MANIFEST_CAP and sha(mb)==seal['manifest_sha256'],'manifest reconstructed independently')
    archive=work/'producers.tar.gz';orig=inspect(archive,CAP,res,0o600)
    need(0<orig['bytes']==seal['archive_bytes'] and orig['sha256']==seal['archive_sha256'],'original sealed archive')
    admission_rows(seal['preflight'],4*CAP+total_raw+4*OVERHEAD)
    outer_upper=orig['bytes']+OVERHEAD
    expanded_actual=total_raw+len(mb)
    transfer_reserve=2*outer_upper+orig['bytes']+expanded_actual+OVERHEAD
    need(seal['transfer_reserve']=={'actual_inner_bytes':orig['bytes'],'each_raw_outer_upper_bound':outer_upper,'expanded_all_members_and_manifest':expanded_actual,'additional_overhead':OVERHEAD,'required_free_above_original_floor':transfer_reserve},'exact full transfer/expansion reserve')
    admission_rows(seal['transfer_preflight'],transfer_reserve)
    # Prior actual pinned action skip-decompress route emitted <artifact-name>.zip.
    # Exactly one expected filename in this fresh dedicated action directory.
    outer=download/(ARTIFACT+'.zip')
    need(set(x.name for x in download.iterdir())=={outer.name},'exact one downloaded raw ZIP filename')
    actual_outer=inspect(outer,orig['bytes']+OVERHEAD,res)
    need(actual_outer['bytes']>0 and actual_outer['sha256']==digest,'actual rehashed outer artifact digest from action')
    reserve=orig['bytes']+total_raw+len(mb)+OVERHEAD
    admission=res.admit(reserve)
    verified.mkdir(mode=0o700)
    try:
        inner=verified/'producers.tar.gz'
        with open_read(outer,actual_outer['source_stat']) as outerfile:
            with zipfile.ZipFile(outerfile) as z:
                infos=z.infolist();need(len(infos)==1,'exact one outer ZIP member')
                zi=infos[0];mode=zi.external_attr>>16
                need(zi.filename=='producers.tar.gz' and not zi.is_dir() and stat.S_IFMT(mode) in (0,stat.S_IFREG)
                     and not (zi.external_attr&16) and not (zi.flag_bits&1)
                     and zi.file_size==orig['bytes'] and 0<zi.compress_size<=actual_outer['bytes'],'exact bounded regular outer ZIP member')
                with z.open(zi) as entry:
                    restored_archive=write_exact(inner,entry,orig['bytes'],orig['sha256'],0o600,res,archive,orig['source_stat'])
                    need(entry.read(1)==b'','complete ZIP member/CRC and no excess data')
            intact(outer,outerfile,actual_outer['source_stat'])
        root,restored_members=restore_tar(inner,restored_archive['source_stat'],work,verified,members,mb,res)
        need(set(restored_members)==set(NAMES)|{'producer-manifest.json'},'exact restored 87-member closure')
        need(set(x.name for x in root.iterdir())=={n for n in NAMES if '/' not in n}|{'immutable','toolchain-proof','producer-manifest.json'} and
             all(set(x.name for x in (root/d).iterdir())=={P(n).name for n in NAMES if n.startswith(d+'/')} for d in ('immutable','toolchain-proof')),'actual physical closed restored member namespace')
        need(not ({(q['source_stat']['dev'],q['source_stat']['ino']) for q in restored_members.values()} & {(q['source_stat']['dev'],q['source_stat']['ino']) for q in members.values()}),'all restored member inodes distinct from all originals')
        need(len({(q['source_stat']['dev'],q['source_stat']['ino']) for q in restored_members.values()})==87,'all restored members distinct')
        subjects,pair_sha,guards,toolchain_guards,proof,replay=verify_producer(checkout,work,root,members,res,run_sha,verified)
        need(proof==seal['behavioral_toolchain_proof'],'independently reconstructed behavioral proof matches sealed manifest')
        # Independent whole-file final rehash/stamp of every original and restored member.
        for name in NAMES:
            q=members[name];need(inspect(work/name,q['bytes'],res,q['mode'])==q,'originals unchanged after full verify')
        for name,q in restored_members.items():
            need(inspect(root/name,q['bytes'],res,q['mode'])==q,'restored verified members unchanged')
        need(inspect(archive,CAP,res,0o600)==orig and inspect(inner,CAP,res,0o600)==restored_archive and
             inspect(outer,orig['bytes']+OVERHEAD,res)==actual_outer,'both archives and outer action bytes unchanged')
        need(sha(read_small(work/'producer-seal.json',4_000_000,res))==sha(seal_raw) and cgroup()==cg,'seal and actual host unchanged')
        post=res.sample('final')
        save(work/'producer-restore-verified.json',{
            'kind':'EXACT_HOSTED_SAVED2_PAIRED_PRODUCER_CUSTODY_VERIFIED_BEFORE_RUNTIME',
            'source_pair':PAIR,'source_helper_commit':run_sha,'repository':'mkusaka/modpkg','ref':BRANCH,
            'run_id':int(run),'run_attempt':1,'github_job_key':JOB,'producer_artifact_id':int(artifact_id),
            'producer_artifact_name':ARTIFACT,'producer_artifact_digest_sha256':digest,
            'producer_outer_zip_bytes':actual_outer['bytes'],'producer_outer_zip_stat':actual_outer['source_stat'],
            'producer_outer_zip_single_member':'producers.tar.gz','producer_outer_zip_member_crc32':zi.CRC,
            'producer_pair_sha256':pair_sha,'producer_seal_sha256':sha(seal_raw),
            'producer_archive_sha256':orig['sha256'],'producer_archive_bytes':orig['bytes'],
            'producer_manifest_sha256':sha(mb),'producer_archive_original':orig,'producer_archive_restored':restored_archive,
            'restored_root_relative':'producer-restore-exact/members','original_members':members,'restored_members':restored_members,
            'subjects':subjects,'all_four_original_guards':guards,'all_eleven_toolchain_guards':toolchain_guards,
            'behavioral_toolchain_proof':proof,'actual_independent_cache_closure_sha256':proof['actual_cache_closure_sha256'],
            'actual_independent_host_toolchain_identity_sha256':proof['actual_verified_host_toolchain_identity_sha256'],
            'actual_independent_authenticated_cache_replay':True,'actual_independent_toolchain_replay':replay,
            'actual_resource_route_before_after':cg,'all_original_bytes_equal_restored':True,
            'all_originals_preserved':True,'new_independent_restored_inodes':True,
            'restore_admission':admission,'restore_required_reserve_bytes':reserve,
            'restore_active_minima':res.minimum,'restore_active_sample_counts':res.counts,'restore_post':post,
            'runtime_claim':False,'local_e5c_ELF_custody':False,'hosted_original_immutable_pair_only_for_runtime':True,
        },res)
        # Compact actual same-run custody proof only after full saved receipt
        # and exact independent readback; no raw payload or executable encoding.
        saved=read_small(work/'producer-restore-verified.json',4_000_000,res)
        receipt=loads(saved)
        need(receipt['subjects']==subjects and receipt['producer_artifact_id']==int(artifact_id)
             and receipt['producer_artifact_digest_sha256']==actual_outer['sha256']
             and receipt['producer_archive_sha256']==orig['sha256']
             and receipt['producer_manifest_sha256']==sha(mb) and receipt['behavioral_toolchain_proof']==proof
             and receipt['actual_independent_toolchain_replay']==replay,'actual saved producer custody proof unchanged')
        scope={k:{'sha256':v['original_immutable']['sha256'],'bytes':v['original_immutable']['size']} for k,v in subjects.items()}
        print('SAVED2_RESTORED_PRODUCER_CUSTODY '+json.dumps({
            'status':'PASS_EXACT_HOSTED_PRODUCER_CUSTODY_BEFORE_RUNTIME','run_id':int(run),'run_attempt':1,
            'github_job_key':JOB,'source_helper_commit':run_sha,'source_pair':PAIR,
            'producer_artifact_id':int(artifact_id),'producer_artifact_name':ARTIFACT,
            'producer_outer_sha256':actual_outer['sha256'],'producer_outer_bytes':actual_outer['bytes'],
            'producer_inner_sha256':orig['sha256'],'producer_inner_bytes':orig['bytes'],
            'producer_manifest_sha256':sha(mb),'producer_custody_receipt_sha256':sha(saved),
            'original_members':len(members),'restored_members':len(restored_members),
            'hosted_immutable_ELFs':scope,'behavioral_toolchain_proof':proof,'actual_independent_authenticated_cache_replay':True,
            'no_runtime_or_local_e5c_claim':True,'no_local_1_101_or_p0_or_performance_equivalence_claim':True
        },sort_keys=True,separators=(',',':')),flush=True)
    except BaseException:
        # No retry, no cleanup, and no pass receipt from a partial restore.
        stop=work/'producer-restore-stop.json'
        if not stop.exists():
            with stop.open('xb') as f:
                f.write(canon({'kind':'STOP_PRESERVE_OWNED_PARTIAL','runtime_allowed':False,'no_retry':True}))
        raise

if __name__=='__main__':
    main()
