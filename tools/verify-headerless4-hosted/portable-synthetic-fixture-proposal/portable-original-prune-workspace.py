#!/usr/bin/env python3
"""New W23 disabled-workspace prune gate, derived from literal upstream pruner.js.

Original private gate bytes/old candidate binaries were lost. This gate is a
new implementation, not evidence of candidate behavior. No upstream script
evaluation, no external registry, no lifecycle scripts, no real user files.
For ordinary prune, keep exact physical data + reported actions separate from
npm private-cache ghost differences. Never regard stale lock data as a reason
for a filesystem action. A previous exact executable is needed to certify
unchanged behavior of out-of-scope boundary inputs.
"""
from pathlib import Path
from itertools import product
import argparse, ast, hashlib, json, os, re, shutil, stat, subprocess, tempfile
def exact_fixture_root():
 # No user-supplied arbitrary destination: reviewed orchestration creates only
 # this private direct child of the hosted runner temp.
 rt=Path(os.environ['RUNNER_TEMP']);p=rt/'saved2-synthetic-fixtures'
 if rt.resolve()!=rt or p.resolve()!=p or not p.is_dir() or p.is_symlink() or stat.S_IMODE(p.lstat().st_mode)!=0o700 or p.stat().st_uid!=os.getuid():
  raise ValueError('expected exact private ordinary hosted synthetic fixture root')
 return p
B=exact_fixture_root()
PIN='7acc37758c66bd6c7fb04d80e21b61c2e886a71a';SRC_TREE='6937d5f894820189f8803d52e896e0ebf419dccf'
PRUNER='workspaces/arborist/test/arborist/pruner.js'
LOCKS={'package-lock.json','node_modules/.package-lock.json'}
sha=lambda path:hashlib.file_digest(path.open('rb'),'sha256').hexdigest()
def capacity():return int(next(x for x in Path('/proc/meminfo').read_text().splitlines() if x.startswith('MemAvailable:')).split()[1])*1024>=2_000_000_000
def compact(o):return json.dumps(o,ensure_ascii=False,separators=(',',':')).encode()
def write(root,path,body):
 loc=root/path/'package.json';loc.parent.mkdir(parents=True,exist_ok=True);loc.write_bytes(compact(body))
def literal(source,project):
 # The original pruner.js literal is the only evaluated *data* here.
 text=source.split("t.test('prune workspaces'",1)[1].split("const path = t.testdir(",1)[1].split(")\n  const tree = await pruneTree(",1)[0]
 pattern=r"'(?:[^'\\]|\\.)*'|JSON\.stringify|[A-Za-z_][A-Za-z0-9_]*|[{}\[\]():,]|."
 stream=iter(token for token in re.findall(pattern,text,re.S) if not token.isspace())
 current=next(stream)
 def pop(expected=None):
  nonlocal current
  old,current=current,next(stream,None)
  assert old is not None and (expected is None or old==expected),(old,expected)
  return old
 def parse():
  token=pop()
  if token=='JSON.stringify':
   pop('(');v=compact(parse());pop(')');return v
  if token=='{':
   obj={}
   while current!='}':
    key=pop();key=ast.literal_eval(key) if key.startswith("'") else key
    assert isinstance(key,str) and key not in obj;pop(':');obj[key]=parse()
    if current!='}':pop(',')
   pop('}');return obj
  if token=='[':
   values=[]
   while current!=']':
    values.append(parse())
    if current!=']':pop(',')
   pop(']');return values
  assert token.startswith("'");v=ast.literal_eval(token);assert isinstance(v,str);return v
 def materialize(path,value):
  if isinstance(value,bytes):path.write_bytes(value);return
  assert isinstance(value,dict);path.mkdir(exist_ok=True)
  for name,child in value.items():
   assert name not in ('','.','..') and '/' not in name and '\\' not in name
   materialize(path/name,child)
 materialize(project,parse());assert current is None
def edit(root,loc,fn):
 p=root/loc/'package.json';data=json.loads(p.read_bytes());fn(data);p.write_bytes(compact(data))
def setup(source,project,mode,kind,links=False,omit=None):
 if kind=='plain-root':
  project.mkdir();write(project,'',{'name':'plain-root','version':'1.0.0','dependencies':{'qs':'1.0.0'},str(omit or 'dev')+'Dependencies':{'roottool':'1.0.0'}})
  for n in ['qs','roottool']:write(project,'node_modules/'+n,{'name':n,'version':'1.0.0','funding':'https://example.org/'+n})
  return
 literal(source,project);nm=project/'node_modules'
 if links:
  for name in ('a','b'):
   p=nm/name;shutil.rmtree(p);p.symlink_to('../packages/'+name,target_is_directory=True)
 if kind=='renamed':edit(project,'',lambda p:p.update(name='suite-other',version='2.3.4'))
 if kind in ('shared','copy-private-same','copy-private-other'):edit(project,'',lambda p:p['dependencies'].update(once='*'))
 if kind=='version-drift':edit(project,'node_modules/a',lambda p:p.update(version='1.1.4'))
 if kind=='manifest-source':
  edit(project,'node_modules/qs',lambda p:p.update(resolved='https://registry.npmjs.org/qs/-/qs-1.2.3.tgz'))
 if kind=='public-exists':
  host=json.loads((project/'package.json').read_bytes());(project/'package-lock.json').write_bytes(compact({'name':host['name'],'version':host['version'],'lockfileVersion':3,'requires':True,'packages':{'':host}}))
 if kind=='direct-overlap':edit(project,'',lambda p:p['dependencies'].update(a='^1'))
 if kind=='scripted':edit(project,'node_modules/qs',lambda p:p.update(scripts={'install':'echo lifecycle-disabled'}))
 if kind=='nonregistry':
  write(project,'node_modules/once/local-wrappy',{'name':'wrappy','version':'1.2.3'})
  edit(project,'node_modules/once',lambda p:p['dependencies'].update(wrappy='file:local-wrappy'))
 if kind in ('copy-private-same','copy-private-other'):
  nested=nm/'a/node_modules/once';nested.mkdir(parents=True)
  shutil.copyfile(nm/'once/package.json',nested/'package.json')
  if kind.endswith('other'):edit(project,'node_modules/a/node_modules/once',lambda p:p.update(version='2.1.0'))
 if kind=='spare':write(project,'node_modules/spare',{'name':'spare','version':'1.0.0'})
 if omit:
  edit(project,'',lambda p:p.update({omit+'Dependencies':{'roottool':'1.0.0'}}))
  write(project,'node_modules/roottool',{'name':'roottool','version':'1.0.0','funding':'https://example.org/roottool'})
 if mode=='funding':
  for name in ['qs','once','wrappy','a']:
   for parent in ['node_modules','packages']:
    loc=project/parent/name
    if (loc/'package.json').is_file() and not loc.is_symlink():edit(project,parent+'/'+name,lambda p,n=name:p.update(funding='https://example.org/'+n))
def snapshot(root):
 states={}
 for p in sorted(root.rglob('*')):
  k=p.relative_to(root).as_posix();s=p.lstat()
  if stat.S_ISREG(s.st_mode):v=sha(p)
  elif stat.S_ISLNK(s.st_mode):v=os.readlink(p)
  else:assert stat.S_ISDIR(s.st_mode);v=None
  # Writing the private lock legitimately changes only node_modules parent
  # directory mtime, not any installed payload, link or mode/inode.
  states[k]=[s.st_mode,v,s.st_ino,None if k=='node_modules' else s.st_mtime_ns]
 return states
def byte_projection(state):return {k:v[:2] for k,v in state.items()}
def cases(mode):
 if mode=='metadata':
  positives=['base','renamed','shared'];boundaries=['version-drift','manifest-source','public-exists','direct-overlap','scripted','nonregistry','copy-private-same','copy-private-other']
  return [(kind,False,None,False,flags,kind in positives) for kind in positives+boundaries for flags in [[],['--no-save'],['--no-package-lock']]]+[(kind,False,None,True,[],True) for kind in positives]
 if mode=='actions':
  return [(kind,links,omit,dry,[],True) for kind,omit in [('base',None),('spare',None),('root-dev','dev'),('root-opt','optional')] for links in [False,True] for dry in [False,True]]+[('plain-root',False,'dev',dry,[],True) for dry in [False,True]]
 if mode=='funding':
  return [('base',links,omit,dry,[],True) for links in [False,True] for omit in [None,'dev','optional'] for dry in [False,True]]+[('enabled',True,None,dry,[],True) for dry in [False,True]]+[('plain-root',False,omit,dry,[],True) for omit in ['dev','optional'] for dry in [False,True]]
 raise AssertionError(mode)
def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--mode',choices=['metadata','actions','funding'],required=True);p.add_argument('--fixtures',type=Path,required=True);p.add_argument('--npm-js',type=Path,required=True);p.add_argument('--native',type=Path);p.add_argument('--baseline',type=Path);p.add_argument('--receipt',type=Path,required=True);a=p.parse_args()
 assert not a.native or a.baseline,'actual candidate comparisons require an independently identified previous executable, especially unsupported-boundary and old lock policy checks'
 def git(*args):return subprocess.check_output(['git','-C',a.fixtures,*args])
 assert git('rev-parse','HEAD').decode().strip()==PIN and git('rev-parse','HEAD^{tree}').decode().strip()==SRC_TREE
 assert subprocess.check_output(['node',str(a.npm_js),'--version'],text=True).strip()=='12.2.3'
 raw=git('show',PIN+':'+PRUNER);source=raw.decode();mode=a.mode
 records=[];failures=[];aborted=False
 with tempfile.TemporaryDirectory(prefix='modpkg-prune-recovery-',dir=B) as tmp:
  home=Path(tmp);project=home/'project'
  env={'PATH':os.environ['PATH'],'HOME':tmp,'LC_ALL':'C.UTF-8','npm_config_userconfig':str(home/'user'),'npm_config_globalconfig':str(home/'global'),'npm_config_update_notifier':'false','npm_config_registry':'http://127.0.0.1:9','npm_config_fetch_retries':'0','npm_config_cache':str(home/'cache')}
  def arm(cmd,kind,links,omit,dry,flags):
   if project.exists():shutil.rmtree(project)
   setup(source,project,mode,kind,links,omit);start=snapshot(project)
   argv=['prune','--offline','--ignore-scripts','--no-audit','--json','--loglevel=error','--fund' if mode=='funding' else '--no-fund']
   if kind not in ('plain-root','enabled'):argv+=['--workspaces=false']
   if mode=='metadata':argv+=['--package-lock-only']
   if omit:argv+=['--omit='+omit]
   if dry:argv+=['--dry-run']
   argv+=flags
   out=subprocess.run([*cmd,*argv],cwd=project,env=env,capture_output=True,timeout=35)
   end=snapshot(project);before=byte_projection(start);after=byte_projection(end)
   changed=[k for k in sorted(start.keys()|end.keys()) if start.get(k)!=end.get(k)]
   live=[k for k in changed if k not in LOCKS]
   rawstdout=out.stdout.decode(errors='replace');rawerr=out.stderr.decode(errors='replace')
   try:report=json.loads(rawstdout)
   except ValueError:report=rawstdout
   return {'exit':out.returncode,'argv':argv,'stdout':rawstdout,'stderr':rawerr,'report':report,'initial':before,'files':after,'payload':{k:v for k,v in after.items() if k not in LOCKS},'liveEdits':live,'changedPaths':changed,'removedDirs':sorted(k for k in before if k not in after and k.startswith('node_modules/') and k.count('/')==1),'locks':{k:(project/k).read_bytes().decode(errors='replace') for k in sorted(LOCKS) if (project/k).is_file()}}
  for kind,links,omit,dry,flags,positive in cases(mode):
   if not capacity():aborted=True;break
   n=arm(['node',str(a.npm_js)],kind,links,omit,dry,flags)
   if mode=='metadata':valid=not n['liveEdits'] and (not positive or n['exit']==0 and isinstance(n['report'],dict) and n['report']['removed']==0) and (not dry or not n['changedPaths'])
   else:
    expected_names=['roottool'] if omit else []
    expected_dirs=([] if kind in ('enabled','plain-root') else ['a','b','once','wrappy'])+expected_names
    valid=n['exit']==0 and isinstance(n['report'],dict) and [r['name'] for r in n['report']['remove']]==expected_names and n['report']['removed']==len(expected_names) and n['removedDirs']==([] if dry else sorted('node_modules/'+k for k in expected_dirs)) and (not dry or not n['changedPaths'])
    if mode=='funding' and omit is None:valid=valid and n['report']['funding']==4
    if mode=='funding' and kind=='plain-root':valid=valid and n['report']['funding']==1
   label=f'{kind}/links={links}/omit={omit}/dry={dry}/{" ".join(flags)}'
   row={'label':label,'kind':kind,'positive':positive,'npm':n,'oracleValid':valid}
   if a.native:
    if not capacity():aborted=True;break
    old=arm([str(a.baseline.resolve())],kind,links,omit,dry,flags)
    if not capacity():aborted=True;break
    m=arm([str(a.native.resolve())],kind,links,omit,dry,flags)
    row.update(native=m,baseline=old)
    equal_npm=n['exit']==m['exit'] and n['report']==m['report'] and n['files']==m['files']
    equal_baseline=old['exit']==m['exit'] and old['report']==m['report'] and old['files']==m['files']
    both_npm_native_no_live=not n['liveEdits'] and not m['liveEdits']
    row['fullRawEqual']=equal_npm;row['baselineRawEqual']=equal_baseline
    if mode=='metadata':passed=valid and both_npm_native_no_live and (equal_npm if positive else equal_baseline)
    else:passed=valid and n['exit']==m['exit']==old['exit'] and n['report']==m['report'] and n['payload']==m['payload']==old['payload'] and m['locks']==old['locks'] and m['removedDirs']==n['removedDirs']==old['removedDirs'] and (not dry or both_npm_native_no_live)
    passed=passed and (not dry or not m['changedPaths'])
    row['candidateGatePassed']=passed
    if not passed:failures.append(label)
   elif not valid:failures.append(label)
   records.append(row);print(label,'oracle',valid,'candidate',row.get('candidateGatePassed','not run'),flush=True)
 receipt={'gate':'new reconstruction after reset, not an old receipt','upstreamCommit':PIN,'upstreamTree':SRC_TREE,'prunerSourcePath':PRUNER,'prunerSourceSHA256':hashlib.sha256(raw).hexdigest(),'prunerSourceBlob':git('rev-parse',PIN+':'+PRUNER).decode().strip(),'mode':mode,'npm':'12.2.3','nativeSHA256':sha(a.native) if a.native else None,'baselineSHA256':sha(a.baseline) if a.baseline else None,'rows':records,'failures':failures,'capacityAbort':aborted}
 a.receipt.write_text(json.dumps(receipt,sort_keys=True,indent=2)+'\n')
 print('Rows',len(records),'valid npm references',sum(r['oracleValid'] for r in records),'candidate gate pass',sum(r.get('candidateGatePassed',False) for r in records),'failures',len(failures),flush=True)
 return 75 if aborted else (1 if failures else 0)
if __name__=='__main__':raise SystemExit(75) # pending exact hosted activation
