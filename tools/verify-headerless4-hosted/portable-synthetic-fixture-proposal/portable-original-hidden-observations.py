#!/usr/bin/env python3
"""Exact original synthetic hidden observation functions, pending hosted activation."""
import base64,hashlib,json,os,pathlib,re,shutil,stat,subprocess
NODE=NPM=ELF=None # set only by reviewed exact paired producer/custody controller
LOCKS={'package-lock.json','node_modules/.package-lock.json'}
MODE_FLAGS=[('ordinary',()),('dry',('--dry-run',)),('no-save',('--no-save',)),('no-package-lock',('--no-package-lock',)),('lock-only',('--package-lock-only',)),('lock-only-dry',('--package-lock-only','--dry-run'))]
CASES=tuple((omit,kind,flags) for omit in ('dev','optional') for kind,flags in MODE_FLAGS)
COMMON_ARGV=['prune','--offline','--ignore-scripts','--no-audit','--json','--loglevel=error','--fund']
BOUNDARY_TYPED_CODES={'EUSAGE','ENOTCACHED','EINVALIDLOCK','ELOCKFILEVERSION','EINVALIDPACKAGEDATA','EINVALIDLOCATION','ELOCKVERIFY','EWORKSPACES','ENOENT'}
def sha(p):
 with p.open('rb') as f:return hashlib.file_digest(f,'sha256').hexdigest()

def need(cond,description):
 if not cond: raise AssertionError(description)

def raw(data):
 try: text=data.decode('utf-8')
 except UnicodeDecodeError: text=None
 return {'b64':base64.b64encode(data).decode('ascii'),'sha256':hashlib.sha256(data).hexdigest(),'bytes':len(data),'utf8':text}

def snap(project):
 # Record every object including root and both relevant directory mtimes.
 out={}
 for path in (project,*sorted(project.rglob('*'))):
  rel='.' if path==project else path.relative_to(project).as_posix();m=path.lstat();typ='dir' if stat.S_ISDIR(m.st_mode) else ('regular' if stat.S_ISREG(m.st_mode) else ('link' if stat.S_ISLNK(m.st_mode) else 'unsupported'))
  need(typ!='unsupported','unsupported synthetic file type');body=raw(path.read_bytes()) if typ=='regular' else (raw(os.readlink(path).encode('utf-8')) if typ=='link' else None)
  out[rel]={'type':typ,'mode':m.st_mode,'dev':m.st_dev,'ino':m.st_ino,'mtimeNs':m.st_mtime_ns,'body':body}
 return out

def portable(s):return {k:[v['mode'],None if v['body'] is None else v['body']['sha256']] for k,v in s.items() if k!='.'}

def nonlock(s):return {k:v for k,v in portable(s).items() if k not in LOCKS}

def locks(s):return {k:s[k]['body'] for k in sorted(LOCKS) if k in s}

def typed_boundary_refusal(row):
 # Only an observed typed command refusal, not a crash/timeout, qualifies.
 if row['timedOut'] or row['status']!=1 or row['before']!=row['after']:return None
 err=row['stderr']['utf8'];out=row['parsedReport'];codes=set()
 if err is not None:
  codes.update(re.findall(r'(?m)^(?:npm|mod) error (?:code )?(E[A-Z0-9_]+)(?=[:\s]|$)',err))
 if isinstance(out,dict) and isinstance(out.get('error'),dict) and isinstance(out['error'].get('code'),str):codes.add(out['error']['code'])
 return next(iter(codes)) if len(codes)==1 and codes<=BOUNDARY_TYPED_CODES else None

def physical_checks(row,mode):
 a,b=row['before'],row['after'];dry=mode in ('dry','lock-only-dry');lockonly=mode=='lock-only';boundary=mode not in ('ordinary','dry');removed=sorted(set(a)-set(b));expected=[] if dry or lockonly else ['node_modules/roottool','node_modules/roottool/package.json']
 need(not row['timedOut'],'timed-out CLI arm is not a valid observation')
 if row['status']!=0:
  code=typed_boundary_refusal(row) if boundary else None
  need(code is not None,'unrecognized or mutating nonzero CLI arm')
  return {'removedExact':[],'retainedIdentityAndPayloadExact':True,'dryAllMetadataUnchanged':dry,'lockOnlyPhysicalUnchanged':lockonly,'boundaryTypedRefusal':code,'entireStateUnchangedOnRefusal':True}
 if boundary:
  # Successful boundary arms may differ in behavior; only these exact paired
  # removals or no removal, with retained objects unchanged, are admitted.
  need(removed in ([],expected),'unexpected boundary removal shape')
 else:
  need(row['parsedReport'] is not None and removed==expected,'ordinary native/stock typed success and removal shape')
 need(set(b)-set(a)<=LOCKS,'unexpected created pathname')
 need(all(b[p]['type']=='regular' for p in LOCKS & set(b)), 'unexpected nonregular lock metadata path')
 # Parent directory mtimes may reflect the approved lock writes/removal; all
 # retained payload files/dirs and existing root/module inode/mode stay exact.
 if dry:need(a==b,'dry-run changed any project inode/mtime/byte')
 else:
  for p in set(a)&set(b)-LOCKS:
   q,v=dict(a[p]),dict(b[p]);
   if p in ('.','node_modules'):q.pop('mtimeNs');v.pop('mtimeNs')
   need(q==v,'retained physical object changed: '+p)
 if lockonly:need(nonlock(a)==nonlock(b),'lock-only physical write')
 if mode in ('no-save','no-package-lock'):need('package-lock.json' not in b,'no-public-save constraint')
 return {'removedExact':removed,'retainedIdentityAndPayloadExact':True,'dryAllMetadataUnchanged':dry,'lockOnlyPhysicalUnchanged':lockonly,'boundaryTypedRefusal':None,'entireStateUnchangedOnRefusal':False}

def run_arm(fix,source,home,project,omit,mode,flags,which,capture):
 if project.exists():shutil.rmtree(project)
 fix.setup(source,project,'funding','plain-root',False,omit);before=snap(project)
 need(not (LOCKS & set(before)),'fixture initially locked');argv=COMMON_ARGV+['--omit='+omit]+list(flags);cmd=[str(NODE),str(NPM)] if which=='npm' else [str(ELF)]
 # Independent per-arm private cache and npm config path, no network authority.
 cache=home/'cache';need(not cache.exists(),'cache reused across arms')
 env={'PATH':os.environ['PATH'],'HOME':str(home),'LC_ALL':'C.UTF-8','npm_config_userconfig':str(home/'user'),'npm_config_globalconfig':str(home/'global'),'npm_config_update_notifier':'false','npm_config_registry':'http://127.0.0.1:9','npm_config_fetch_retries':'0','npm_config_cache':str(cache)}
 # Announce actual arm start; earlier completed arm bytes remain durable if guard stops.
 print(omit,mode,which,'START',flush=True)
 status=None;stdout=b'';stderr=b'';timed_out=False
 try:
  out=subprocess.run(cmd+argv,cwd=project,env=env,capture_output=True,timeout=35,check=False);status=out.returncode;stdout=out.stdout;stderr=out.stderr
 except subprocess.TimeoutExpired as ex:
  timed_out=True;stdout=ex.stdout or b'';stderr=ex.stderr or b''
 after=snap(project)
 if cache.exists():shutil.rmtree(cache)
 text=raw(stdout);err=raw(stderr)
 try:report=json.loads(text['utf8'])
 except (ValueError,TypeError):report=None
 row={'client':which,'command':cmd+argv,'argv':argv,'status':status,'timedOut':timed_out,'stdout':text,'stderr':err,'parsedReport':report,'before':before,'after':after,'locks':locks(after)}
 # Capture before asserting any product equality; raw remains on first refusal.
 with capture.open('x') as f:json.dump(row,f,sort_keys=True,indent=2);f.write('\n')
 print(omit,mode,which,'CAPTURED',sha(capture),flush=True)
 return row

if __name__=='__main__':raise SystemExit(75) # pending exact hosted activation
