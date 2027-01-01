"""Post-reset reimplementation of the recorded W14L resource gate.
Original volatile script/logs unavailable. Admission floors unchanged: 2e9
effective RAM, 400e6 /tmp, 750e6 /dev/shm; three positives 8 seconds apart.
During an owned command, use the stricter 1.4e9 memory stop and same disk floors.
This process has no background loop when no command is executing.
"""
import hashlib,json,os,pathlib,resource,shutil,signal,subprocess,sys,time
p=pathlib.Path(os.environ['MODPKG_GUARD_WORKDIR'])
receipt=pathlib.Path(sys.argv[1]);label=sys.argv[2];command=sys.argv[3:]
assert receipt.parent.is_dir() and not receipt.exists()
def sample():
    ram=int(next(line.split()[1] for line in pathlib.Path('/proc/meminfo').read_text().splitlines() if line.startswith('MemAvailable:')))*1024
    c=pathlib.Path('/sys/fs/cgroup')
    try:
        limit=(c/'memory.max').read_text().strip()
        if limit!='max':ram=min(ram,int(limit)-int((c/'memory.current').read_text()))
    except FileNotFoundError:pass
    return dict(epoch=time.time(),effectiveRam=ram,tmp=shutil.disk_usage(p).free,shm=shutil.disk_usage('/dev/shm').free)
def admit(s):
    return s['effectiveRam']>=2_000_000_000 and s['tmp']>=400_000_000 and s['shm']>=750_000_000
rows=[];result={'kind':'post-reset recovered gate','label':label,'command':command,'preflight':rows}
def write(status,**kw):
    result.update(status=status,**kw)
    with receipt.open('x') as f:json.dump(result,f,indent=2)
    print('RESOURCE_RECEIPT',json.dumps(result),flush=True)
for n in range(3):
    s=sample();rows.append(s);print('RESOURCE_ADMISSION',json.dumps(s),flush=True)
    if not admit(s):write('DEFERRED',exit=75,compiler_started=False); sys.exit(75)
    if n!=2:time.sleep(8)
if not command:write('ADMITTED',exit=0,compiler_started=False);sys.exit(0)
start=time.monotonic()
child=subprocess.Popen(command,start_new_session=True);mini=rows[-1].copy();guard_stop=None;status=None
def stop():
    if child.poll() is None:
        os.killpg(child.pid,signal.SIGTERM)
        try:child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            if child.poll() is None:os.killpg(child.pid,signal.SIGKILL)
            child.wait()
try:
    while child.poll() is None:
        s=sample()
        for k in ('effectiveRam','tmp','shm'):mini[k]=min(mini[k],s[k])
        if s['effectiveRam']<1_400_000_000 or s['tmp']<400_000_000 or s['shm']<750_000_000:
            guard_stop=s;stop();break
        time.sleep(0.5)
    rc=child.wait()
except BaseException:
    stop();write('INTERRUPTED',exit=130,compiler_started=True,minima=mini);raise
status='GUARD_STOP' if guard_stop else ('PASS' if rc==0 else 'FAILED')
write(status,exit=rc,compiler_started=True,minima=mini,guard_stop=guard_stop,
      max_child_rss_kib=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
      elapsed_s=round(time.monotonic()-start,3),owned_leader_exited=child.poll() is not None)
sys.exit(75 if guard_stop else (128-rc if rc<0 else rc))
