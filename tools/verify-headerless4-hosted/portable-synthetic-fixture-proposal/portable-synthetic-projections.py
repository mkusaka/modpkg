#!/usr/bin/env python3
"""Pure synthetic raw projections for cross-run equivalence only.
Actual stock/native same-run output and locks must be compared without relocation.
No runtime, process, filesystem mutation or network behavior in these helpers.
"""
import base64,hashlib,json,pathlib,re,stat
LOCKS={'package-lock.json','node_modules/.package-lock.json'}
HIDDEN='node_modules/.package-lock.json'
ROOT='<EXACT_SYNTHETIC_PROJECT_ROOT>'
BROAD_REFUSALS={'public-exists/links=False/omit=None/dry=False/'+f for f in ('','--no-save','--no-package-lock')}
NAMED_REFUSALS={'invalid-missing-member','invalid-conflicting-global-selector'}
BODY={
 'invalid-missing-member':'npm error No workspaces found:\nnpm error   --workspace=missing\n',
 'invalid-conflicting-global-selector':'npm error Cannot use --no-workspaces and --workspace at the same time\n',
 'ENOTCACHED':"npm error code ENOTCACHED\nnpm error request to http://127.0.0.1:9/derp failed: cache mode is 'only-if-cached' but no cached response is available.\n",
}
REFUSAL_TAIL='npm error A complete log of this run can be found in: '
STAMP=r'[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}_[0-9]{2}_[0-9]{2}_[0-9]{3}Z-debug-0\.log\n'
PREFIXES={'hidden':'modpkg-prune-fresh-hidden-baseline-','broad':'modpkg-prune-recovery-','named':'modpkg-w23-named-prune-recovery-'}
def need(x,m):
 if not x:raise ValueError(m)
def sha(b):return hashlib.sha256(b).hexdigest()
def fingerprint(x):return sha(json.dumps(x,sort_keys=True,ensure_ascii=False,separators=(',',':')).encode())
def strict_pairs(xs):
 r={}
 for k,v in xs:need(k not in r,'duplicate raw JSON member');r[k]=v
 return r
def rawtext(v):
 b=base64.b64decode(v['b64'],validate=True);need(len(b)==v['bytes'] and sha(b)==v['sha256'] and isinstance(v['utf8'],str) and b==v['utf8'].encode(),'malformed raw UTF8 capture')
 return v['utf8']
def report_check(stdout,parsed):
 need('\ufffd' not in stdout,'lossy raw stdout')
 if stdout:need(json.loads(stdout,object_pairs_hook=strict_pairs)==parsed,'literal raw JSON and typed report mismatch')
 else:need(parsed in ('',None),'nonempty parsed result for empty stdout')
def root_check(root,base,family):
 p=pathlib.PurePosixPath(root);b=pathlib.PurePosixPath(base);need(p.is_absolute() and p.name=='project' and p.parent.parent==b and re.fullmatch(re.escape(PREFIXES[family])+r'[A-Za-z0-9_]+',p.parent.name) is not None,'unexpected private synthetic fixture root')
 return str(p)
def refusal_root(stderr,label,family,base):
 body=BODY['ENOTCACHED' if family=='broad' else label]
 need(label in (BROAD_REFUSALS if family=='broad' else NAMED_REFUSALS),'unexpected dynamic diagnostic')
 start=body+REFUSAL_TAIL;need(stderr.startswith(start),'exact typed stock fixed diagnostic body')
 prefix=str(pathlib.PurePosixPath(base))+'/'+PREFIXES[family]
 m=re.fullmatch(re.escape(prefix)+r'([A-Za-z0-9_]+)/cache/_logs/'+STAMP,stderr[len(start):]);need(m is not None,'exact private own debug log suffix')
 return root_check(prefix+m[1]+'/project',base,family)
def find_root(rows,arms,family,base):
 roots=set()
 for row in rows:
  label=row['label']
  for key in arms:
   a=row[key];report=a.get('parsedReport',a.get('report'));stderr=rawtext(a['stderr']) if isinstance(a['stderr'],dict) else a['stderr']
   if key=='npm' and ((family=='broad' and label in BROAD_REFUSALS) or (family=='named' and label in NAMED_REFUSALS)):
    roots.add(refusal_root(stderr,label,family,base))
   if isinstance(report,dict):
    for r in report.get('remove',[]):
     path=r['path'];m=re.fullmatch(re.escape(str(pathlib.PurePosixPath(base)))+'/'+re.escape(PREFIXES[family])+r'[A-Za-z0-9_]+/project/.+',path)
     need(m is not None,'unrecognized actual absolute fixture removal path')
     root=path.split('/project/',1)[0]+'/project';roots.add(root_check(root,base,family))
   if family=='named' and label not in NAMED_REFUSALS:
    for n in ('a','b'):
     v=a['before']['node_modules/'+n];need(stat.S_ISLNK(v['mode']) and v==a['after']['node_modules/'+n] and v['value'].endswith('/packages/'+n),'exact named source link')
     roots.add(root_check(v['value'].removesuffix('/packages/'+n),base,family))
 need(len(roots)==1,'one exact observed private root per entire comparator run')
 return roots.pop()
def relocate_report(report,root):
 if not isinstance(report,dict) or 'remove' not in report:return report
 out=report.copy();out['remove']=[x.copy() for x in report['remove']]
 for r in out['remove']:
  need(r['path'].startswith(root+'/'),'exact own actual project removal path');r['path']=ROOT+r['path'][len(root):]
 return out
def stderr_projection(a,label,client,family,root,base):
 val=rawtext(a['stderr']) if isinstance(a['stderr'],dict) else a['stderr'];need('\ufffd' not in val,'lossy stderr')
 if client=='npm' and ((family=='broad' and label in BROAD_REFUSALS) or (family=='named' and label in NAMED_REFUSALS)):
  need(a['exit']==1 and refusal_root(val,label,family,base)==root,'exact typed refusal own path');return BODY['ENOTCACHED' if family=='broad' else label]+REFUSAL_TAIL+'<EXACT_OWN_NPM_CACHE_TIMESTAMP_LOG>\n'
 return val
def broad_projection(a,label,client,root,base):
 report_check(a['stdout'],a['report'])
 need(set(a['locks'])==LOCKS&set(a['files']) and a['payload']=={k:v for k,v in a['files'].items() if k not in LOCKS},'broad raw lock/payload closure')
 for k,v in a['locks'].items():need(sha(v.encode())==a['files'][k][1] and stat.S_ISREG(a['files'][k][0]),'regular exact raw lock bytes')
 need(a['removedDirs']==sorted(k for k in a['initial'] if k not in a['files'] and k.startswith('node_modules/') and k.count('/')==1),'exact removal list')
 return {**{k:a[k] for k in ('initial','files','payload','locks','liveEdits','changedPaths','removedDirs','argv','exit')},'stdout':a['stdout'].replace(root,ROOT),'stderr':stderr_projection(a,label,client,'broad',root,base),'report':relocate_report(a['report'],root)}
def hidden_projection(a,label,client,root,base):
 out=rawtext(a['stdout']);report_check(out,a['parsedReport'])
 def snap(s):
  o={}
  for k,v in s.items():
   need(not pathlib.PurePosixPath(k).is_absolute() and '..' not in pathlib.PurePosixPath(k).parts,'safe captured synthetic pathname')
   t=v['type'];mode=v['mode'];body=v['body']
   need((t=='dir' and stat.S_ISDIR(mode) and body is None) or (t=='regular' and stat.S_ISREG(mode) and body is not None) or (t=='link' and stat.S_ISLNK(mode) and body is not None),'exact captured object type and mode')
   o[k]={'type':t,'mode':mode,'body':None if body is None else sha(rawtext(body).encode())}
  return o
 before,after=snap(a['before']),snap(a['after']);need(not LOCKS&set(before) and a['locks']=={k:a['after'][k]['body'] for k in sorted(LOCKS&set(after))} and all(after[k]['type']=='regular' for k in a['locks']),'hidden exact synthetic lock shape')
 return {'before':before,'after':after,'locks':{k:rawtext(v) for k,v in a['locks'].items()},'status':a['status'],'timedOut':a['timedOut'],'argv':a['argv'],'stdout':out.replace(root,ROOT),'stderr':stderr_projection(a,label,client,'hidden',root,base),'report':relocate_report(a['parsedReport'],root)}
def named_projection(a,label,client,root,base):
 report_check(a['stdout'],a['report'])
 def snap(rows):
  out={k:{'mode':v['mode'],'value':v['value']} for k,v in rows.items()}
  if label not in NAMED_REFUSALS:
   for n in ('a','b'):
    v=out['node_modules/'+n];need(stat.S_ISLNK(v['mode']) and v['value']==root+'/packages/'+n,'exact own named absolute symlink');v['value']=ROOT+'/packages/'+n
  return out
 for phase in ('Before','After'):
  rows=a[phase.lower()];locks=a['locks'+phase]
  need(set(locks)==LOCKS&set(rows),'named lock closure')
  for k,v in locks.items():need(stat.S_ISREG(rows[k]['mode']) and sha(v.encode())==rows[k]['value'],'named exact raw lock bytes')
 return {**{k:a[k] for k in ('exit','argv','cwd','locksBefore','locksAfter','removedPackageDirs','livePayloadEdits','allMetadataChanges','reportedRemovalPaths','sourceControlSatisfied')},'before':snap(a['before']),'after':snap(a['after']),'stdout':a['stdout'].replace(root,ROOT),'stderr':stderr_projection(a,label,client,'named',root,base),'report':relocate_report(a['report'],root)}
if __name__=='__main__':raise SystemExit(75) # no direct activation
