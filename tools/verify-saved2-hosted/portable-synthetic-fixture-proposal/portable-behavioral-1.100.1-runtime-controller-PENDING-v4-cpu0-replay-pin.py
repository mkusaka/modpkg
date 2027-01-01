#!/usr/bin/env python3
"""Held six original serial guarded fixture stages; raw collector only."""
import hashlib,json,os,pathlib,runpy,signal,stat,subprocess,sys
P=pathlib.Path;HERE=P(__file__).resolve().parent;SUPER=HERE.parent
ACTIVE=True
PINS_NAME='portable-behavioral-1.100.1-runtime-pins-PENDING-v5-bounded-sealer-cpu0-replay.py';PINS_SHA='2fc3d681583449ecde61ea7b4185f0174c1a7c45b3b511fc70a5a1e2bf472ffb'
STAGE_NAME='portable-behavioral-1.100.1-runtime-stage-PENDING.py';STAGE_SHA='e4091ffdc07867513ae5da04f0d7a2dc37ba806e04eb450a1fb9209ea840cdbe'
GUARD_NAME='hosted-resource-guard-source-only.py';GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
STAGES=(('hidden12',0,12),('metadata',1,36),('actions',1,18),('funding',1,18),('named-baseline',0,12),('named',0,12))
def need(x,m):
 if not x:raise RuntimeError(m)
def sha(p):
 with P(p).open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()
def write(p,v):
 with P(p).open('x') as f:json.dump(v,f,sort_keys=True,indent=2);f.write('\n')
def verify_guard(work,runtime,tag,want,cmd,env,expected_route,route_module):
 guard=SUPER/GUARD_NAME;need(sha(guard)==GUARD_SHA,'original exact resource guard')
 r,l,q=(runtime/(tag+s) for s in ('.resource.json','.log','.rc'));need(not any(x.exists() or x.is_symlink() for x in (r,l,q)),'new raw exact stage only')
 label='saved2-runtime-'+tag
 route_path=runtime/(tag+'.cgroup.jsonl');route_before=route_module['route_proof']();initial=None;before_bytes=None
 need(route_before==expected_route and not route_path.exists() and not route_path.is_symlink(),'exact actual same producer route before original runtime stage')
 def route_floor():
  q=route_module['sample'](work);need(q['effectiveRam']>=1_400_000_000 and q['tmp']>=400_000_000 and q['shm']>=750_000_000,'unchanged active route evidence floor')
 def route_state():
  route_floor()
  p=route_path;s=p.lstat();need(p.resolve(strict=True)==p and stat.S_ISREG(s.st_mode) and s.st_nlink==1 and stat.S_IMODE(s.st_mode)==0o600 and 0<s.st_size<=131072,'exact bounded sole-link route metadata')
  def stamp(v):return (v.st_dev,v.st_ino,v.st_mode,v.st_size,v.st_mtime_ns,v.st_ctime_ns,v.st_nlink)
  with os.fdopen(os.open(p,os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
   need(stamp(os.fstat(f.fileno()))==stamp(s),'exact route metadata fd');b=f.read(s.st_size+1)
   need(len(b)==s.st_size and stamp(os.fstat(f.fileno()))==stamp(s)==stamp(p.lstat()),'exact route metadata bytes/stamps')
  route_floor();return stamp(s),hashlib.sha256(b).hexdigest()
 def route_row(phase,route,rc=None):
  nonlocal initial,before_bytes
  row={'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':phase,'route':route}
  if phase=='after':row['guard_outer_rc']=rc
  b=(json.dumps(row,sort_keys=True,separators=(',',':'))+'\n').encode();need(len(b)<=65536,'bounded exact route row')
  route_floor()
  if phase=='before':fd=os.open(route_path,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600)
  else:
   need(initial is not None and before_bytes is not None and route_state()==initial,'exact original owned before route proof');fd=os.open(route_path,os.O_WRONLY|os.O_APPEND|os.O_NOFOLLOW)
  try:
   st=os.fstat(fd);need(stat.S_ISREG(st.st_mode) and st.st_nlink==1 and stat.S_IMODE(st.st_mode)==0o600,'exact owned private route evidence')
   if phase=='after':need((st.st_dev,st.st_ino,st.st_size)==(initial[0][0],initial[0][1],initial[0][3]),'same exact before route inode')
   view=memoryview(b)
   while view:
    n=os.write(fd,view);need(0<n<=len(view),'exact route write');view=view[n:]
   os.fsync(fd)
  finally:os.close(fd)
  current=route_state()
  if phase=='before':
   initial=current;before_bytes=b
   need(initial[0][3]==len(b) and initial[1]==hashlib.sha256(b).hexdigest(),'actual before route row')
  else:
   need(current[0][:2]==initial[0][:2] and current[0][3]==len(before_bytes)+len(b) and current[1]==hashlib.sha256(before_bytes+b).hexdigest(),'same exact before/after route inode and combined bytes')
  route_floor()
 route_row('before',route_before)
 # Exact analogue of the reviewed paired-producer V5 owned-capture
 # exception and overflow semantics. Only the exact owned guard receives one
 # SIGINT; this controller drains pipe and waits for its own child cleanup.
 # No timeout around the original owned child guard.
 cap=4_000_000;kept=0;total=0;overflow=False;interrupted=False;signal_attempted=False;v=None;rc=None
 def interrupt_owned_once():
  nonlocal interrupted,signal_attempted
  if v is not None and v.poll() is None and not signal_attempted:
   signal_attempted=True
   try:v.send_signal(signal.SIGINT);interrupted=True
   except ProcessLookupError:pass
 try:
  with l.open('xb') as f:
   v=subprocess.Popen([sys.executable,'-B',str(guard),str(r),label,*cmd],cwd=work,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
   while data:=os.read(v.stdout.fileno(),1<<16):
    total+=len(data);n=min(len(data),cap-kept)
    if n:need(f.write(data[:n])==n,'bounded exact prefix short write');kept+=n
    if total>cap and not overflow:overflow=True;interrupt_owned_once()
   v.stdout.close();rc=v.wait();f.flush();os.fsync(f.fileno())
 except BaseException as exc:
  drain_error=None
  if v is not None:
   interrupt_owned_once()
   try:
    if v.stdout is not None and not v.stdout.closed:
     while chunk:=os.read(v.stdout.fileno(),1<<16):total+=len(chunk)
   except BaseException as drain:drain_error=type(drain).__name__
   finally:
    try:
     if v.stdout is not None and not v.stdout.closed:v.stdout.close()
    finally:rc=v.wait()
  if rc is not None and not q.exists():
   with q.open('x') as f:f.write(str(rc)+'\n')
  write(runtime/(tag+'.log-capture-stop.json'),{'status':'STOP_CAPTURE_ERROR_PRESERVE_EXACT_KNOWN_PREFIX_NO_RETRY','cap':cap,'observed_total_pipe_bytes':total,'retained_file_bytes':l.stat().st_size if l.is_file() else 0,'exception_type':type(exc).__name__,'drain_exception_type':drain_error,'guard_started':v is not None,'guard_sigint_attempted_once':signal_attempted,'guard_sigint_sent_once':interrupted,'guard_terminal_rc':rc,'guard_receipt_present':r.is_file()})
  if rc is not None:
   try:route_row('after',route_module['route_proof'](),rc)
   except BaseException:pass # before-only evidence, actual failure remains adverse
  raise
 with q.open('x') as f:f.write(str(rc)+'\n')
 route_after=route_module['route_proof']();route_row('after',route_after,rc)
 need(route_after==route_before==expected_route,'actual cgroup2 route unchanged across original runtime stage')
 if overflow:
  write(runtime/(tag+'.log-overflow.json'),{'status':'STOP_BOUNDED_RAW_PREFIX_NOT_QUALIFIED','cap':cap,'retained_exact_prefix_bytes':kept,'observed_total_pipe_bytes':total,'guard_sigint_sent_once':interrupted,'guard_terminal_rc':rc,'guard_receipt_present':r.is_file()})
  raise RuntimeError('exact bounded raw capture adverse; preserve attempted prefix; no retry')
 need(r.is_file() and not r.is_symlink() and r.stat().st_size<=1000000 and l.stat().st_size<=4_000_000,'original guard raw files')
 x=json.loads(r.read_bytes());logs=l.read_text().splitlines()
 need([json.loads(s[len('RESOURCE_ADMISSION '):]) for s in logs if s.startswith('RESOURCE_ADMISSION ')]==x['preflight'] and [json.loads(s[len('RESOURCE_RECEIPT '):]) for s in logs if s.startswith('RESOURCE_RECEIPT ')]==[x],'actual original embedded guard records')
 need(x['label']==label and x['command']==cmd and x['exit']==rc==want and x['status']==('FAILED' if want else 'PASS') and x['owned_leader_exited'] and x['guard_stop'] is None,'original guard expected status; typed comparator failures preserved')
 p=x['preflight'];need(len(p)==3 and all(s['effectiveRam']>=2_000_000_000 and s['tmp']>=400_000_000 and s['shm']>=750_000_000 for s in p) and all(b['epoch']-a['epoch']>=8 for a,b in zip(p,p[1:])) and all(x['minima'][k]>=n for k,n in {'effectiveRam':1_400_000_000,'tmp':400_000_000,'shm':750_000_000}.items()),'unchanged actual admission/active floors')
 return {'label':tag,'actualExpectedOriginalExit':want,'guard_sha256':sha(r),'log_sha256':sha(l),'rc_sha256':sha(q),'command':cmd,'minima':x['minima'],'start':p[0]['epoch'],'end':p[-1]['epoch']+x['elapsed_s'],'actual_cgroup_route_sibling_sha256':route_state()[1],'actual_cgroup_route_before_after_equal':True}
def raw_count(runtime,tag,count):
 path=runtime/'hidden12/candidate.json' if tag=='hidden12' else runtime/(tag+'.json')
 need(path.is_file() and not path.is_symlink() and path.stat().st_size<=4_000_000,'bounded original raw receipt')
 r=json.loads(path.read_bytes());need(len(r['rows'])==count and (not r['capacityAbort'] if tag!='hidden12' else not r['failures']),'original exact raw complete rows')
 if tag=='hidden12':
  root=path.parent;files=set()
  for row in r['rows']:
   for k in ('npm','parent','candidate'):
    f=root/(row['label'].replace('/','-')+'-'+k+'.json');need(f.is_file() and not f.is_symlink() and sha(f)==row['rawCaptureSHA256'][k],'actual independent raw capture before row verdict');files.add(f.name)
  need(set(x.name for x in root.iterdir())==files|{'candidate.json'} and len(files)==36,'exact original 36 raw arm census')
 return {'raw_relative_path':path.relative_to(runtime).as_posix(),'sha256':sha(path),'rows':count}
def main():
 need(ACTIVE,'held exact source-only controller, must not execute')
 need(len(sys.argv)==1,'no caller-controlled output/commands')
 need(sha(HERE/PINS_NAME)==PINS_SHA and sha(HERE/STAGE_NAME)==STAGE_SHA and sha(SUPER/GUARD_NAME)==GUARD_SHA,'exact reviewed portable helpers')
 pin=runpy.run_path(str(HERE/PINS_NAME));d=pin['verify_inputs']();rt,ws,work,runtime,restore,fixture=pin['runtime_layout']()
 need(not any(os.path.lexists(x) for x in (runtime,fixture,work/'runtime-process-home')),'new exact synthetic-only roots')
 os.umask(0o077);runtime.mkdir(mode=0o700);fixture.mkdir(mode=0o700);home=work/'runtime-process-home';home.mkdir(mode=0o700)
 need(runtime.stat().st_dev==fixture.stat().st_dev==home.stat().st_dev==work.stat().st_dev,'same monitored device')
 (runtime/'hidden12').mkdir(mode=0o700)
 write(runtime/'input-binding.json',d);binding_sha=sha(runtime/'input-binding.json');write(runtime/'source-before.json',d)
 # No inherited token/auth, user npm config, checkout write capability,
 # lifecycle config, or external registry input to controlled fixture children.
 # The original fixtures construct their own per-arm environment.
 node=P(d['node']);env={'PATH':str(node.parent)+':/usr/bin:/bin','HOME':str(home),'USERPROFILE':str(home),'TMPDIR':str(fixture),'TMP':str(fixture),'TEMP':str(fixture),'LC_ALL':'C.UTF-8','LANG':'C.UTF-8','TZ':'UTC','RUNNER_TEMP':str(rt),'GITHUB_WORKSPACE':str(ws),'GIT_OPTIONAL_LOCKS':'0','GIT_NO_LAZY_FETCH':'1','GIT_TERMINAL_PROMPT':'0','PYTHONDONTWRITEBYTECODE':'1','MODPKG_GUARD_WORKDIR':str(work)}
 completed=[];current=None;status='PARTIAL_STOP_NO_RETRY';before=d;exception=None
 try:
  previous=0
  for tag,want,count in STAGES:
   current=tag
   need(sha(runtime/'input-binding.json')==binding_sha and all(sha(P(d[k+'_elf']))==d[k+'_sha256'] for k in ('parent','candidate')),'exact producer inputs before stage')
   cmd=['taskset','-c','0','bash','-c','umask 022;exec "$@"','bash',sys.executable,'-B',str(HERE/STAGE_NAME),tag,binding_sha]
   g=verify_guard(work,runtime,tag,want,cmd,env,d['actual_resource_route'],pin['resource_route']());need(g['start']>=previous,'serial owned guard chronology');previous=g['end'];completed.append({**g,**raw_count(runtime,tag,count)})
  status='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION'
 except BaseException as ex:
  exception=type(ex).__name__
  # Preserve the attempted original raw files and no automatic retries.
  raise
 finally:
  # Always retain a precise controller terminal classification when possible.
  # A failed postcheck is adverse, not a fabricated unchanged-source proof.
  post_error=None;post_exact=False
  try:
   after=pin['verify_inputs']();post_exact=after==before
   need(post_exact,'actual source/immutable/custody changed')
   write(runtime/'source-after.json',after)
  except Exception as ex:
   post_error=type(ex).__name__;status='PARTIAL_STOP_NO_RETRY'
   if not (runtime/'source-after.json').exists():write(runtime/'source-after.json',{'kind':'ACTUAL_POSTCHECK_REFUSED_NO_UNCHANGED_SOURCE_CLAIM','exception_type':post_error})
  write(runtime/'controller-terminal.json',{'kind':'ACTUAL_SAVED2_SIX_ORIGINAL_GUARDED_STAGES_COLLECTION_ONLY','status':status,'source_before_after_exact':post_exact and post_error is None,'input_binding_sha256':binding_sha,'original_exact_guard_sha256':GUARD_SHA,'completed_stages':completed,'failed_or_inflight_stage':current if status!='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION' else None,'exception_type':exception,'postcheck_exception_type':post_error,'no_qualification_pass_claim':True})
  if post_error is not None:raise RuntimeError('actual runtime postcheck refused; preserve partial')

 return 0
if __name__=='__main__':raise SystemExit(main())
