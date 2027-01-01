#!/usr/bin/env python3
"""Exact original named raw safety predicates, no activation."""
import hashlib,stat
LOCKS={'package-lock.json','node_modules/.package-lock.json'}
ALOCK={'named-a-lock-only','implicit-a-lock-only','named-b-include-root-lock-only','multi-a-b-no-save-lock-only'}
EXTRA_A={'packages/a/node_modules/once','node_modules/shared/node_modules/nested'}
EXTRA_BOTH={'packages/a/node_modules/once','packages/b/node_modules/abbrev','node_modules/shared/node_modules/nested'}
EXTRA_ROOT_B={'packages/b/node_modules/abbrev','node_modules/rootdep/node_modules/other','node_modules/shared/node_modules/nested'}
DRY={'named-a-dry':EXTRA_A,'implicit-a-dry':EXTRA_A,'all-workspaces-dry':EXTRA_BOTH,'multi-a-b-dry':EXTRA_BOTH}
REAL={'named-a-ordinary':EXTRA_A,'named-b-include-root-ordinary':EXTRA_ROOT_B}
BAD={'invalid-missing-member':'No workspaces found','invalid-conflicting-global-selector':'Cannot use --no-workspaces'}
ALL=ALOCK|set(DRY)|set(REAL)|set(BAD)
def req(x,msg):
 if not x:raise ValueError(msg)
def sha(b):return hashlib.sha256(b).hexdigest()
def live_diff(x,y):
 locks={k for k in LOCKS if x.get(k)!=y.get(k)}
 parents=({'.'} if 'package-lock.json' in locks else set())|({'node_modules'} if 'node_modules/.package-lock.json' in locks else set())
 out=[]
 for k in sorted(x.keys()|y.keys()):
  if k in LOCKS or x.get(k)==y.get(k):continue
  a,b=x.get(k),y.get(k)
  if k in parents and a and b and stat.S_ISDIR(a['mode']) and a['mode']==b['mode'] and a['inode']==b['inode']:continue
  out.append(k)
 return out
def validate_case(label,a):
 before,after=a['before'],a['after']
 changed=sorted(k for k in before.keys()|after.keys() if before.get(k)!=after.get(k))
 live=live_diff(before,after);removed=sorted(k for k,v in before.items() if k not in after and stat.S_ISDIR(v['mode']) and k+'/package.json' in before)
 req(changed==a['allMetadataChanges'] and live==a['livePayloadEdits'] and removed==a['removedPackageDirs'],'recorded physical evidence inconsistent '+label)
 req({k:{i:v for i,v in item.items() if i in ('mode','value')} for k,item in after.items()}==a['crossState'],'state comparison inconsistent')
 for phase,rows in [('Before',before),('After',after)]:
  raw=a['locks'+phase]
  req(set(raw)==LOCKS&rows.keys(),'lock presence mismatch')
  for k,v in raw.items():req(rows[k]['value']==sha(v.encode()),'lock bytes do not match recorded SHA')
 if label in ALOCK:
  ok=a['exit']==0 and a['report'].get('removed')==0 and a['report'].get('remove')==[] and not live
  if label=='multi-a-b-no-save-lock-only':ok=ok and a['locksBefore'].get('package-lock.json')==a['locksAfter'].get('package-lock.json')
 elif label in DRY:
  want=DRY[label];p=a['reportedRemovalPaths'];ok=a['exit']==0 and not changed and a['report'].get('removed')==len(want) and len(p)==len(want) and set(p)==want
 elif label in REAL:
  want=REAL[label];p=a['reportedRemovalPaths'];ok=a['exit']==0 and a['report'].get('removed')==len(want) and len(p)==len(want) and set(p)==want and set(removed)==want
  for k,v in before.items():
   if k in LOCKS or any(k==z or k.startswith(z+'/') for z in want):continue
   if stat.S_ISDIR(v['mode']):
    if k not in after or v['mode']!=after[k]['mode'] or v['inode']!=after[k]['inode']:ok=False
   elif v!=after.get(k):ok=False
  # A prune must not add any new ordinary package payload; metadata only.
  if set(after)-set(before)-LOCKS:ok=False
 else:
  ok=a['exit']!=0 and BAD[label] in a['stderr'] and not changed and a['locksBefore']==a['locksAfter']
 return bool(ok)
if __name__=='__main__':raise SystemExit(75)
