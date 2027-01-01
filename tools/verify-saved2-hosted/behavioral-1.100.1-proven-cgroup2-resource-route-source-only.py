#!/usr/bin/env python3
"""Source-only pure host resource admission probe for future behavioral variant.
Uses the original root-cgroup/meminfo semantics only after actual cgroup-v2
mount, membership, and all effective visible ancestors are proven. No writes.
"""
import hashlib,os,pathlib,re,shutil,stat
P=pathlib.Path
CG=P('/sys/fs/cgroup')
RAM_ADMISSION=2_000_000_000
RAM_ACTIVE=1_400_000_000
TMP_FLOOR=400_000_000
SHM_FLOOR=750_000_000
def need(c,m):
    if not c:raise RuntimeError(m)
def read_small_at(fd,name,cap=65536,optional=False):
    try:f=os.open(name,os.O_RDONLY|os.O_NOFOLLOW,dir_fd=fd)
    except FileNotFoundError:
        if optional:return None
        raise
    try:
        st=os.fstat(f);need(stat.S_ISREG(st.st_mode),'exact cgroup scalar regular file')
        b=bytearray()
        while x:=os.read(f,min(4096,cap+1-len(b))):
            b.extend(x);need(len(b)<=cap,'bounded cgroup scalar')
        return bytes(b).decode('ascii').strip()
    finally:os.close(f)
def cgroup_membership(path):
    b=P(path).read_bytes();need(len(b)<=65536,'bounded cgroup membership')
    rows=b.decode('utf-8').splitlines();need(len(rows)==1 and rows[0].startswith('0::/'),'actual single unified cgroup-v2 membership')
    q=rows[0][3:];relative=q.lstrip('/')
    need(q=='/' or (relative and not any(x in ('','.','..') for x in relative.split('/')) and '\0' not in relative),'canonical actual cgroup membership')
    return q,[] if q=='/' else relative.split('/')
def route_proof():
    # Verify genuine cgroup2 mount at the original guard's exact root and
    # unambiguous visible hierarchy root. A different/v1 route is not admitted.
    mi=P('/proc/self/mountinfo').read_bytes();need(len(mi)<=4*1024*1024,'bounded actual mountinfo')
    rows=[]
    for raw in mi.decode('utf-8').splitlines():
        left,sep,right=raw.partition(' - ')
        if not sep:continue
        a=left.split();b=right.split()
        if len(a)>=6 and a[4]=='/sys/fs/cgroup':rows.append((raw,a,b))
    need(len(rows)==1,'one actual cgroup mount')
    line,pre,post=rows[0]
    need(pre[3]=='/' and post and post[0]=='cgroup2','exact visible full cgroup-v2 root (no alternate bind/v1)')
    need(CG.resolve(strict=True)==CG and CG.is_dir() and not CG.is_symlink(),'actual cgroup2 root')
    membership,parts=cgroup_membership('/proc/self/cgroup')
    # Compare actual namespace with PID 1 in this runner. If unavailable,
    # no assumption about hidden ancestor caps or untrusted alternate route.
    own_ns=P('/proc/self/ns/cgroup').stat();init_ns=P('/proc/1/ns/cgroup').stat()
    need((own_ns.st_dev,own_ns.st_ino)==(init_ns.st_dev,init_ns.st_ino),'same actual runner root cgroup namespace as PID1')
    init_membership,_=cgroup_membership('/proc/1/cgroup')
    fd=os.open(CG,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
    ancestors=[];cur=fd
    try:
        controller=read_small_at(fd,'cgroup.controllers')
        root_limit=read_small_at(fd,'memory.max',optional=True)
        need(root_limit is None or root_limit=='max' or re.fullmatch(r'[0-9]+',root_limit),'actual root memory.max scalar')
        if root_limit not in (None,'max'):
            current=read_small_at(fd,'memory.current')
            need(re.fullmatch(r'[0-9]+',current),'root finite cap has original monitor current')
        ancestors.append({'relative':'/','memory_max':root_limit})
        prefix=[]
        for item in parts:
            nxt=os.open(item,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW,dir_fd=cur)
            if cur!=fd:os.close(cur)
            cur=nxt;prefix.append(item)
            limit=read_small_at(cur,'memory.max',optional=True)
            need(limit in (None,'max'),'finite/unverifiable unmonitored nested memory cap; no fallback')
            ancestors.append({'relative':'/'+'/'.join(prefix),'memory_max':limit})
    finally:
        if cur!=fd:os.close(cur)
        os.close(fd)
    return {'kind':'ACTUAL_PROVEN_ORIGINAL_GUARD_CGROUP2_ROUTE','mountinfo_line_sha256':hashlib.sha256(line.encode()).hexdigest(),'mount_root':'/','mount_type':'cgroup2','mount_path':'/sys/fs/cgroup','actual_root_controllers':controller.split(),'actual_self_membership':membership,'actual_pid1_membership':init_membership,'actual_cgroup_namespace_device_inode':[own_ns.st_dev,own_ns.st_ino],'same_runner_pid1_namespace':True,'actual_effective_ancestors':ancestors,'root_memory_max':root_limit,'no_finite_unmonitored_nested_ancestor':True,'original_root_monitor_or_memavailable_fallback':'finite_root_exact_min' if root_limit not in (None,'max') else 'memavailable_only_after_actual_unlimited_or_absent_root_and_all_nested_proven'}
def sample(work):
    route=route_proof()
    ram=int(next(x.split()[1] for x in P('/proc/meminfo').read_text().splitlines() if x.startswith('MemAvailable:')))*1024
    limit=route['root_memory_max']
    if limit not in (None,'max'):
        fd=os.open(CG,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
        try:
            actual=read_small_at(fd,'memory.max');current=read_small_at(fd,'memory.current')
            need(actual==limit and re.fullmatch(r'[0-9]+',current),'unchanged finite root original monitor')
            ram=min(ram,int(actual)-int(current))
        finally:os.close(fd)
    # Original exact floor keys, no lowering any value.
    return {'effectiveRam':ram,'tmp':shutil.disk_usage(work).free,'shm':shutil.disk_usage('/dev/shm').free}
if __name__=='__main__':raise SystemExit(75)
