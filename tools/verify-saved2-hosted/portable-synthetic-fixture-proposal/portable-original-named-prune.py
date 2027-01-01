#!/usr/bin/env python3
"""New W23 named workspace prune safety comparator from exact c165 test.

Not the vanished old 9-row comparator or the different recovered disabled
workspace matrix. Four source lock-only preservation routes, six existing
ordinary/dry controls, two existing invalid selector controls are reconstructed
as 12 new rows. Compare raw report and both locks separately from per-arm
filesystem nonmutation. All projects/cache/home are private, offline, no
lifecycle, no real user files.
"""
import argparse,hashlib,json,os,re,shutil,stat,subprocess,tempfile
from pathlib import Path
import sys

def exact_fixture_root():
 # No user-supplied arbitrary destination: reviewed orchestration creates only
 # this private direct child of the hosted runner temp.
 rt=Path(os.environ['RUNNER_TEMP']);p=rt/'saved2-synthetic-fixtures'
 if rt.resolve()!=rt or p.resolve()!=p or not p.is_dir() or p.is_symlink() or stat.S_IMODE(p.lstat().st_mode)!=0o700 or p.stat().st_uid!=os.getuid():
  raise ValueError('expected exact private ordinary hosted synthetic fixture root')
 return p
B=exact_fixture_root()
SOURCE_COMMIT='c165d65cb5a89f7ff9e6a019e40809122af0d5b8220d77233d0d1e9a3c76d5a6'
SOURCE_TREE='dd36d92f2c446a73ab9cf745ab0e3bfa989aa72cfc11c0b181825c0e9edefcc0'
SOURCE='crates/cli/tests/prune_scope.rs'
SOURCE_SHA='da5d9c2b264a0c5adf1d6f0495022a7aa3fd541297518c8621c331f4d08cd122'
LOCKS={'package-lock.json','node_modules/.package-lock.json'}
EXTRA_A={'packages/a/node_modules/once','node_modules/shared/node_modules/nested'}
EXTRA_ROOT_B={'packages/b/node_modules/abbrev','node_modules/rootdep/node_modules/other','node_modules/shared/node_modules/nested'}
EXTRA_BOTH={'packages/a/node_modules/once','packages/b/node_modules/abbrev','node_modules/shared/node_modules/nested'}
CASES=[
 ('named-a-lock-only','',('--workspace=a','--package-lock-only'),'lock-preservation',None),
 ('implicit-a-lock-only','packages/a',('--package-lock-only',),'lock-preservation',None),
 ('named-b-include-root-lock-only','',('-w','b','--include-workspace-root','--package-lock-only'),'lock-preservation',None),
 ('multi-a-b-no-save-lock-only','',('-w','a','--workspace=b','--package-lock-only','--no-save'),'lock-preservation',None),
 ('named-a-dry','',('--workspace=a','--dry-run'),'dry-control',EXTRA_A),
 ('implicit-a-dry','packages/a',('--dry-run',),'dry-control',EXTRA_A),
 ('named-a-ordinary','',('-w','packages/a'),'ordinary-control',EXTRA_A),
 ('all-workspaces-dry','',('--workspaces','--dry-run'),'dry-control',EXTRA_BOTH),
 ('multi-a-b-dry','',('-w','a','--workspace=b','--dry-run'),'dry-control',EXTRA_BOTH),
 ('named-b-include-root-ordinary','',('-w','b','--include-workspace-root'),'ordinary-control',EXTRA_ROOT_B),
 ('invalid-missing-member','',('--workspace=missing',),'invalid-control','No workspaces found'),
 ('invalid-conflicting-global-selector','',('--workspace=a','--no-workspaces'),'invalid-control','Cannot use --no-workspaces'),
]
def req(ok,msg):
 if not ok:raise ValueError(msg)
def sha(b):return hashlib.sha256(b).hexdigest()
def sj(v):return json.dumps(v,separators=(',',':')).encode()
def capacity():
 return int(next(v for v in Path('/proc/meminfo').read_text().splitlines() if v.startswith('MemAvailable:')).split()[1])*1024>=2_000_000_000
def git(repo,*args):return subprocess.check_output(['git','--no-optional-locks','--no-lazy-fetch','-C',str(repo),*args])
def certify_source(repo):
 req(git(repo,'rev-parse',SOURCE_COMMIT+'^{tree}').decode().strip()==SOURCE_TREE,'wrong original c165 tree')
 raw=git(repo,'show',SOURCE_COMMIT+':'+SOURCE)
 req(sha(raw)==SOURCE_SHA,'wrong exact original source fixture')
 for token in (b'lock_only_never_applies_a_workspace_removal_plan',b'validate_filters_before_touching_the_root_tree',b'selected_prune_matches_the_plan_without_touching_unselected_members',b'include_root_adds_root_dependencies_without_selecting_loose_root_entries'):
  req(token in raw,'missing exact source control')
 return {'sourceCommit':SOURCE_COMMIT,'sourceTree':SOURCE_TREE,'sourceFile':SOURCE,'sourceSHA256':sha(raw),'patchID':'328ac1ae067b809abaaca7eae3055c7367f250795657ed3fdaae09d1e77cd6e2'}
def write_package(root,path,manifest):
 p=root/path/'package.json';p.parent.mkdir(parents=True,exist_ok=True);p.write_bytes(sj(manifest))
def selected_fixture(root):
 write_package(root,'',{'name':'host','version':'1.0.0','workspaces':['packages/*'],'dependencies':{'rootdep':'1.0.0'}})
 for n in ('a','b'):
  write_package(root,'packages/'+n,{'name':n,'version':'1.0.0','dependencies':{'shared':'1.0.0'}})
 for location,name in [
  ('node_modules/shared','shared'),('node_modules/rootdep','rootdep'),('node_modules/loose','loose'),
  ('node_modules/shared/node_modules/nested','nested'),('node_modules/rootdep/node_modules/other','other'),
  ('packages/a/node_modules/once','once'),('packages/b/node_modules/abbrev','abbrev')]:
  write_package(root,location,{'name':name,'version':'1.0.0'})
 for n in ('a','b'):
  # Exact absolute link target as source fixture, inside private project.
  (root/'node_modules'/n).symlink_to(root/'packages'/n,target_is_directory=True)
def invalid_fixture(root):
 manifest={'name':'root','workspaces':['packages/*']};write_package(root,'',manifest)
 for n in ('a','b'):write_package(root,'packages/'+n,{'name':n,'version':'1.0.0'})
 write_package(root,'node_modules/unused',{'name':'unused','version':'1.0.0'})
 (root/'package-lock.json').write_bytes(sj({'lockfileVersion':3,'packages':{'':manifest}}))
def snap(root):
 # Never traverse links. Keep every regular file byte digest and exact
 # per-arm inode/mode/mtime, including directory and symlink metadata.
 rows={}
 def walk(path,rel):
  m=path.lstat();v=None
  if stat.S_ISLNK(m.st_mode):v=os.readlink(path)
  elif stat.S_ISREG(m.st_mode):v=sha(path.read_bytes())
  else:req(stat.S_ISDIR(m.st_mode),'unexpected fixture file kind '+rel)
  rows[rel]={'mode':m.st_mode,'value':v,'inode':m.st_ino,'mtimeNs':m.st_mtime_ns,'size':m.st_size}
  if stat.S_ISDIR(m.st_mode):
   with os.scandir(path) as it:children=sorted(it,key=lambda d:d.name)
   for d in children:walk(Path(d.path),d.name if rel=='.' else rel+'/'+d.name)
 walk(root,'.');return rows
def cross_state(rows):
 return {k:{i:v for i,v in item.items() if i in ('mode','value')} for k,item in rows.items()}
def unchanged_live(before,after):
 # Only creation/save of public/hidden lock may legitimately change their
 # immediate containing directory mtime/size. Preserve raw all metadata;
 # permit exactly those container differences when a lock path changed.
 changed_locks={k for k in LOCKS if before.get(k)!=after.get(k)}
 containers=set()
 if 'package-lock.json' in changed_locks:containers.add('.')
 if 'node_modules/.package-lock.json' in changed_locks:containers.add('node_modules')
 edits=[]
 for k in sorted(before.keys()|after.keys()):
  if k in LOCKS:continue
  x,y=before.get(k),after.get(k)
  if x==y:continue
  if k in containers and x and y and stat.S_ISDIR(x['mode']) and x['mode']==y['mode'] and x['inode']==y['inode']:
   # Directory size/mtime are metadata effects of the lock creation itself.
   continue
  edits.append(k)
 return edits
def removed_package_dirs(before,after):
 return sorted(k for k,v in before.items() if k not in after and stat.S_ISDIR(v['mode']) and k+'/package.json' in before)
def report_locations(report,root):
 if not isinstance(report,dict) or not isinstance(report.get('remove'),list):return None
 out=[]
 for item in report['remove']:
  p=Path(item['path'])
  if not p.is_absolute() or not p.is_relative_to(root):return None
  out.append(p.relative_to(root).as_posix())
 return out
def invoke(cmd,root,home,case):
 label,cwd,args,group,want=case
 if root.exists():shutil.rmtree(root)
 private_cache=home/'cache'
 if private_cache.exists():shutil.rmtree(private_cache)
 root.mkdir()
 if group=='invalid-control':invalid_fixture(root)
 else:selected_fixture(root)
 before=snap(root);lock_before={p:(root/p).read_text() for p in LOCKS if (root/p).is_file()}
 env={'PATH':os.environ['PATH'],'HOME':str(home),'LC_ALL':'C.UTF-8','npm_config_userconfig':str(home/'u'),'npm_config_globalconfig':str(home/'g'),'npm_config_update_notifier':'false','npm_config_registry':'http://127.0.0.1:9','npm_config_fetch_retries':'0','npm_config_cache':str(home/'cache'),'npm_config_offline':'true','npm_config_audit':'false','npm_config_fund':'false','npm_config_ignore_scripts':'true'}
 argv=['prune','--offline','--ignore-scripts']
 if group!='invalid-control':argv+=['--json','--no-fund']
 argv+=list(args)
 q=subprocess.run([*cmd,*argv],cwd=root/cwd,env=env,capture_output=True,timeout=30)
 after=snap(root);locks={p:(root/p).read_text() for p in LOCKS if (root/p).is_file()}
 rawstdout=q.stdout.decode(errors='replace');stderr=q.stderr.decode(errors='replace')
 try:report=json.loads(rawstdout)
 except ValueError:report=rawstdout
 live=unchanged_live(before,after)
 removed_dirs=removed_package_dirs(before,after)
 all_changed=[k for k in sorted(before.keys()|after.keys()) if before.get(k)!=after.get(k)]
 removal_report=report_locations(report,root)
 state={'exit':q.returncode,'argv':argv,'cwd':cwd,'stdout':rawstdout,'stderr':stderr,'report':report,'reportedRemovalPaths':removal_report,'before':before,'after':after,'crossState':cross_state(after),'locksBefore':lock_before,'locksAfter':locks,'livePayloadEdits':live,'allMetadataChanges':all_changed,'removedPackageDirs':removed_dirs}
 if group=='lock-preservation':
  source_ok=q.returncode==0 and isinstance(report,dict) and report.get('removed')==0 and report.get('remove')==[] and not live
  if '--no-save' in args:source_ok=source_ok and lock_before.get('package-lock.json')==locks.get('package-lock.json')
 elif group=='dry-control':
  source_ok=q.returncode==0 and not all_changed and isinstance(report,dict) and report.get('removed')==len(want) and removal_report is not None and len(removal_report)==len(want) and set(removal_report)==want
 elif group=='ordinary-control':
  source_ok=q.returncode==0 and isinstance(report,dict) and report.get('removed')==len(want) and removal_report is not None and len(removal_report)==len(want) and set(removal_report)==want and set(removed_dirs)==want
  # Other payload files/links must retain exact bytes/mode/inode. A parent
  # directory metadata change caused by pruning its child is ordinary.
  for k,v in before.items():
   if k in LOCKS or any(k==p or k.startswith(p+'/') for p in want):continue
   if stat.S_ISDIR(v['mode']):
    if k not in after or after[k]['mode']!=v['mode'] or after[k]['inode']!=v['inode']:source_ok=False
   elif after.get(k)!=v:source_ok=False
 else:
  source_ok=q.returncode!=0 and want in stderr and not all_changed and lock_before==locks
 state['sourceControlSatisfied']=bool(source_ok)
 return state

def main():
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('--source-repo',required=True,type=Path);p.add_argument('--npm-js',required=True,type=Path);p.add_argument('--native',type=Path);p.add_argument('--native-sha256');p.add_argument('--receipt',required=True,type=Path);a=p.parse_args()
 req(bool(a.native)==bool(a.native_sha256),'exact native ELF and SHA required together')
 source=certify_source(a.source_repo)
 req(subprocess.check_output(['node',a.npm_js,'--version'],text=True).strip()=='12.2.3','wrong npm')
 if a.native:req(sha(a.native.read_bytes())==a.native_sha256,'wrong native executable')
 rows=[];errors=[];aborted=False
 with tempfile.TemporaryDirectory(prefix='modpkg-w23-named-prune-recovery-',dir=B) as td:
  h=Path(td);root=h/'project'
  for case in CASES:
   if not capacity():aborted=True;break
   label,cwd,args,group,want=case
   n=invoke(['node',str(a.npm_js)],root,h,case)
   row={'label':label,'group':group,'sourceExpectedRemovalPaths':sorted(want) if isinstance(want,set) else None,'npm':n}
   # The original test is native source evidence, not a claim that stock
   # npm's action counts/metadata exactly equal it. Preserve stock raw.
   # Safety alone must hold in stock lock-only, preview and invalid inputs.
   if group=='lock-preservation':n_safe=n['exit']==0 and not n['livePayloadEdits']
   elif group=='dry-control':n_safe=n['exit']==0 and not n['allMetadataChanges']
   elif group=='invalid-control':n_safe=n['exit']!=0 and not n['allMetadataChanges']
   else:n_safe=n['exit']==0
   row['stockSafetyObserved']=n_safe
   if not n_safe:errors.append([label,'stock unexpected physical mutation'])
   if a.native:
    if not capacity():aborted=True;break
    m=invoke([str(a.native.resolve())],root,h,case);row['native']=m
    row['strictRawEqual']=n['exit']==m['exit'] and n['report']==m['report'] and n['locksAfter']==m['locksAfter'] and n['crossState']==m['crossState']
    row['nativeSourceSafetyPassed']=m['sourceControlSatisfied']
    if not m['sourceControlSatisfied']:errors.append([label,'native original source safety/control failed'])
   rows.append(row)
   print(label,group,'stock',n['exit'],'stock source control',n['sourceControlSatisfied'],'native',row.get('native',{}).get('exit'),'strict',row.get('strictRawEqual','not run'),flush=True)
  # Exact per-client preview/ordinary correspondence tests from c165
  # existing source test (raw root path reused, before/after states separate).
  controls={}
  for arm in ('npm','native'):
   if all(arm in r for r in rows) and len(rows)==len(CASES):
    by={r['label']:r[arm]['report'] for r in rows}
    controls[arm]={'namedImplicitOrdinaryReportsEqual':by['named-a-dry']==by['implicit-a-dry']==by['named-a-ordinary'],'allSelectedReportsEqual':by['all-workspaces-dry']==by['multi-a-b-dry']}
    if arm=='native':
     for name,ok in controls[arm].items():
      if not ok:errors.append([name,'original source report correspondence failed'])
 if a.native:req(sha(a.native.read_bytes())==a.native_sha256,'actual ELF changed')
 receipt={'status':'new source-derived 12 named workspace controls, not old vanished 9-row gate or disabled workspace matrix','sourceProvenance':source,'npm':'12.2.3','nativeSHA256':a.native_sha256 if a.native else None,'groups':{'lock-preservation':4,'dry-control':4,'ordinary-control':2,'invalid-control':2},'rows':rows,'controls':controls,'capacityAbort':aborted,'failures':errors}
 receipt.update({'referenceRows':sum('npm' in r for r in rows),'nativeRows':sum('native' in r for r in rows),'strictRawMatches':sum(r.get('strictRawEqual') is True for r in rows),'nativeSourceSafetyPassing':sum(r.get('nativeSourceSafetyPassed') is True for r in rows),'nativeFourPreservationPassed':sum(r['group']=='lock-preservation' and r.get('nativeSourceSafetyPassed') is True for r in rows)})
 a.receipt.write_text(json.dumps(receipt,indent=2,sort_keys=True)+'\n')
 print('rows',len(rows),'/',len(CASES),'stock safety',sum(r['stockSafetyObserved'] for r in rows),'native source safety',receipt['nativeSourceSafetyPassing'],'strict',receipt['strictRawMatches'],'failures',errors,flush=True)
 return 75 if aborted else (0 if len(rows)==len(CASES) and not errors else 1)
if __name__=='__main__':raise SystemExit(75) # pending exact hosted activation
