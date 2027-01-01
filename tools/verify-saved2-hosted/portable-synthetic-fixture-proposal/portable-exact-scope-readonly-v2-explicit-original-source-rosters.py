#!/usr/bin/env python3
"""Pending hosted synthetic saved2 scope adjudicator. No runtime in this source.
The separately reviewed controller must bind both exact source/producer/custody
identities and original guards before calling these read-only predicates.
"""
import collections,hashlib,json,pathlib,runpy,stat
HERE=pathlib.Path(__file__).resolve().parent
PROJ='5f0da28effe3fdb0575e567ec31408c29cfadc1519acc921b913c58e4046ed02'
EXPECT='4084e56f086a6574da458c90c94d772a2d8717ee32d8f8fe6812c9c4d6b12884'
OBS='c4f2c94776efe45420c89dde7d6d50abc434ff4cf80f8efc619483da03ca034d'
LOCK='node_modules/.package-lock.json';LOCKS={LOCK,'package-lock.json'}
def need(x,m):
 if not x:raise ValueError(m)
def sha(b):return hashlib.sha256(b).hexdigest()
def load(name,digest,python=False):
 p=HERE/name;need(p.is_file() and not p.is_symlink() and sha(p.read_bytes())==digest,'exact reviewed helper '+name)
 return runpy.run_path(str(p)) if python else json.loads(p.read_bytes())
def exact_keys(x,y):
 return set(x)==set(y) and len(x)==len(y)
def literal(a,b):return all(a[k]==b[k] for k in ('exit','stdout','stderr'))
def strict_broad(a,b):return all(a[k]==b[k] for k in ('exit','report','files'))
def strict_named(a,b):return all(a[k]==b[k] for k in ('exit','report','locksAfter','crossState'))
def hidden_scope(actual,expected,base,P,C,p,host):
 h=load('portable-original-hidden-observations.py',OBS,True);rows=actual['rows'];frozen=expected['hidden12']
 need(actual['parentELFSHA256']==P and actual['candidateELFSHA256']==C and not actual['failures'] and len(rows)==len(frozen)==12 and {r['label'] for r in rows}==set(frozen),'exact hidden12 rows/producer identities')
 need([r['label'] for r in rows]==[omit+'/'+mode for omit,mode,flags in h['CASES']],'exact original hidden order')
 root=p['find_root'](rows,('npm','parent','candidate'),'hidden',base);facts=[]
 for row in rows:
  label=row['label'];mode=label.split('/')[1];n,b,c=(row[x] for x in ('npm','parent','candidate'))
  for a,k in ((n,'npm'),(b,'parent'),(c,'candidate')):
   selected=[host['node'],host['npm']] if k=='npm' else [host[k+'_elf']]
   need(a['command']==selected+a['argv'] and a['client']==('npm' if k=='npm' else 'native'),'exact hosted original raw command identity')
   checks=h['physical_checks'](a,mode);need(a['status']==0 and not a['timedOut'],'actual prior status0 and full own retained identity')
   if 'physicalChecks' in a:need(a['physicalChecks']==checks,'raw own physical check record')
  np,bp,cp=(p['hidden_projection'](a,label,k,root,base) for a,k in ((n,'npm'),(b,'native'),(c,'native')))
  need(p['fingerprint'](np)==frozen[label]['npm'] and p['fingerprint'](bp)==frozen[label]['native'],'old stock/actual freshly built parent exact portable raw fields '+label)
  need(n['stdout']==b['stdout']==c['stdout'] and n['stderr']==b['stderr']==c['stderr'] and n['parsedReport']==b['parsedReport']==c['parsedReport'] and n['argv']==b['argv']==c['argv'],'literal within-run triple '+label)
  need(np['before']==bp['before']==cp['before'] and {k:v for k,v in np['after'].items() if k not in LOCKS}=={k:v for k,v in bp['after'].items() if k not in LOCKS}=={k:v for k,v in cp['after'].items() if k not in LOCKS},'physical cross-client modes/bytes '+label)
  if mode=='ordinary':
   need(set(b['locks'])=={'package-lock.json'} and set(n['locks'])==set(c['locks'])==LOCKS and n['locks']==c['locks'] and n['locks']['package-lock.json']==b['locks']['package-lock.json'] and c['locks'][LOCK]['sha256']=='46d5806eb43936f1dd54caee769cc779ef56e836f98903c76cf4a65f18d8d5a6','only exact elected hidden lock')
   need(cp['after']==np['after'] and set(cp['after'])-set(bp['after'])=={LOCK} and {k:v for k,v in cp['after'].items() if k!=LOCK}==bp['after'] and cp['after'][LOCK]['type']=='regular','only exact regular hidden file inserted')
  else:
   need(cp==bp,'unchanged original native boundary/dry/lock-only whole projection')
   if mode in ('no-save','no-package-lock'):need(not c['locks'] and set(n['locks'])=={LOCK} and n['locks'][LOCK]['sha256']=='183265ea0ed8a84b0b7b3a01e7b75734d06e6de36ae53b1f7cb8990083ce6d92','headerless separate')
   else:need(n['locks']==c['locks'],'old exact lock control')
  facts.append({'label':label,'saved_hidden_repair':mode=='ordinary','strictStockCandidate':n['locks']==c['locks'],'separateHeaderlessGap':mode in ('no-save','no-package-lock')})
 need(sum(x['saved_hidden_repair'] for x in facts)==2 and sum(x['strictStockCandidate'] for x in facts)==8 and sum(x['separateHeaderlessGap'] for x in facts)==4,'exact hidden12 denominators')
 return facts

def broad_scope(mode,actual,expected,base,P,C,p,broad):
 rows=actual['rows'];ref=expected['original72'][mode];want,nGate,nStrict,nLiteral=expected['original_expected_scopes'][mode];count=len(ref['rows'])
 need(actual['mode']==mode and actual['npm']=='12.2.3' and actual['nativeSHA256']==C and actual['baselineSHA256']==P and actual['upstreamCommit']=='7acc37758c66bd6c7fb04d80e21b61c2e886a71a' and actual['upstreamTree']=='6937d5f894820189f8803d52e896e0ebf419dccf' and actual['prunerSourceSHA256']=='33d88397ecf56ef584fa3eca193d712b6f86e16f1039741b9e9bf7afe0734b05' and actual['prunerSourceBlob']=='208acc1d2a05e609f2fb7f95e02cadf7df88487b' and not actual['capacityAbort'] and len(rows)==count and {r['label'] for r in rows}==set(ref['rows']),'exact original broad72 source/census')
 cases=broad['cases'](mode)
 need(len(cases)==len(rows) and all((r['label'],r['kind'],r['positive'])==(f'{k}/links={links}/omit={omit}/dry={dry}/{" ".join(flags)}',k,positive) for r,(k,links,omit,dry,flags,positive) in zip(rows,cases,strict=True)),'exact original broad ordered source case roster')
 root=p['find_root'](rows,('npm','baseline','native'),'broad',base);intended={x['label']:x for x in ref['only_intended_new_hidden']};facts=[];fails=[];gaps=[]
 for row in rows:
  label=row['label'];n,b,c=(row[k] for k in ('npm','baseline','native'));d=intended.get(label)
  np,bp,cp=[p['broad_projection'](a,label,k,root,base) for a,k in ((n,'npm'),(b,'native'),(c,'native'))]
  need(p['fingerprint'](np)==ref['rows'][label]['npm'] and p['fingerprint'](bp)==ref['rows'][label]['native'],'exact current stock/parent historically observed full field projection '+label)
  need(n['initial']==b['initial']==c['initial'] and n['argv']==b['argv']==c['argv'] and literal(b,c) and c['report']==b['report'] and c['exit']==b['exit']==0,'raw current native report/status/control unchanged '+label)
  if d is None:need(cp==bp,'non-elected broad row unchanged '+label)
  else:
   need({k:sha(v.encode()) for k,v in b['locks'].items()}==d['priorNativeLocks'] and {k:sha(v.encode()) for k,v in c['locks'].items()}==d['expectedCandidateLocks'] and c['locks']==n['locks'],'exact elected stock hidden bytes '+label)
   need(set(c['files'])-set(b['files'])=={LOCK} and {k:v for k,v in c['files'].items() if k!=LOCK}==b['files'] and c['files'][LOCK]==n['files'][LOCK] and stat.S_ISREG(c['files'][LOCK][0]) and c['changedPaths']==sorted(set(b['changedPaths'])|{LOCK}),'only elected regular hidden added '+label)
   need({k:v for k,v in cp.items() if k not in ('files','locks','changedPaths')}=={k:v for k,v in bp.items() if k not in ('files','locks','changedPaths')},'all other raw candidate fields unchanged '+label)
  strict=strict_broad(n,c);same=strict_broad(b,c);dry='--dry-run' in c['argv']
  need(row['oracleValid'] and row['fullRawEqual'] is strict and row['baselineRawEqual'] is same and same==(d is None),'original raw comparator predicates')
  if mode=='metadata':gate=row['oracleValid'] and not n['liveEdits'] and not c['liveEdits'] and (strict if row['positive'] else same)
  else:gate=row['oracleValid'] and n['exit']==c['exit']==b['exit'] and n['report']==c['report'] and n['payload']==c['payload']==b['payload'] and c['locks']==b['locks'] and n['removedDirs']==c['removedDirs']==b['removedDirs'] and (not dry or not n['liveEdits'] and not c['liveEdits'])
  gate=gate and (not dry or not c['changedPaths']);need(row['candidateGatePassed'] is gate,'unmodified original candidateGatePassed')
  if not gate:fails.append(label)
  if mode=='funding' and n['locks']!=c['locks']:
   need(set(n['locks'])==LOCKS and not c['locks'],'only seven remaining workspace gaps');gaps.append(label)
  facts.append({'label':label,'originalGate':gate,'originalStrict':strict,'literalStock':literal(n,c),'onlyElectedHiddenInsertion':d is not None})
 need((sum(x['originalGate'] for x in facts),sum(x['originalStrict'] for x in facts),sum(x['literalStock'] for x in facts))==(nGate,nStrict,nLiteral) and fails==actual['failures']==(ref['old_failure_labels'] if mode=='metadata' else list(intended)) and (mode!='funding' or len(gaps)==7),'original exact preserved refusal denominator or scope changed '+mode)
 return {'rows':facts,'originalExpectedExit':want,'originalRefusalLabels':fails,'remainingWorkspaceBothAbsent':gaps}

def named_scope(actual,expected,base,elf,p,named):
 rows=actual['rows'];ref=expected['original_named12'];need(actual['nativeSHA256']==elf and actual['npm']=='12.2.3' and not actual['capacityAbort'] and not actual['failures'] and len(rows)==len(ref)==12 and {r['label'] for r in rows}==set(ref),'named exact roster/producer')
 prov=actual['sourceProvenance'];need(prov=={'sourceCommit':'c165d65cb5a89f7ff9e6a019e40809122af0d5b8220d77233d0d1e9a3c76d5a6','sourceTree':'dd36d92f2c446a73ab9cf745ab0e3bfa989aa72cfc11c0b181825c0e9edefcc0','sourceFile':'crates/cli/tests/prune_scope.rs','sourceSHA256':'da5d9c2b264a0c5adf1d6f0495022a7aa3fd541297518c8621c331f4d08cd122','patchID':'328ac1ae067b809abaaca7eae3055c7367f250795657ed3fdaae09d1e77cd6e2'},'exact historical named source')
 safety=load('portable-original-named-independent-safety.py','27dc1e5ca5279053c74f30d204b2f219af45c0c97406bcaaeebe27d06878001c',True)
 need(len(named['CASES'])==len(rows) and all((r['label'],r['group'],r['sourceExpectedRemovalPaths'])==(label,group,sorted(want) if isinstance(want,set) else None) for r,(label,cwd,args,group,want) in zip(rows,named['CASES'],strict=True)),'exact original named ordered source case roster')
 root=p['find_root'](rows,('npm','native'),'named',base);facts=[]
 for row in rows:
  label=row['label'];n,c=row['npm'],row['native']
  for arm,client in ((n,'npm'),(c,'native')):
   before,after=arm['before'],arm['after'];need(named['cross_state'](after)==arm['crossState'] and named['unchanged_live'](before,after)==arm['livePayloadEdits'] and named['removed_package_dirs'](before,after)==arm['removedPackageDirs'] and sorted(k for k in set(before)|set(after) if before.get(k)!=after.get(k))==arm['allMetadataChanges'],'exact raw original named physical derivation')
   need(named['report_locations'](arm['report'],pathlib.Path(root))==arm['reportedRemovalPaths'] and safety['validate_case'](label,arm) and arm['sourceControlSatisfied'],'named raw independently recomputed exact original source safety and removal paths')
   value=p['fingerprint'](p['named_projection'](arm,label,client,root,base));need(value in ref[label]['npm'] if client=='npm' else value==ref[label]['native'],'exact historically observed portable named arm '+label+' '+client)
   if row['group'] in ('lock-preservation','dry-control','invalid-control'):need(not arm['livePayloadEdits'],'named preserve nonlock objects')
  exact=strict_named(n,c);need(row['nativeSourceSafetyPassed'] and row['stockSafetyObserved'] and c['sourceControlSatisfied'] and row['strictRawEqual'] is exact,'original strict named predicates')
  facts.append({'label':label,'strict':exact,'literal':literal(n,c),'wholeSourceSafety':True})
 need(sum(x['strict'] for x in facts)==6 and sum(x['literal'] for x in facts)==10 and actual['nativeSourceSafetyPassing']==12 and actual['nativeFourPreservationPassed']==4 and actual['referenceRows']==actual['nativeRows']==12,'named original exact scoped denominators')
 for k in ('npm','native'):need(actual['controls'][k]=={'namedImplicitOrdinaryReportsEqual':True,'allSelectedReportsEqual':True},'original preview correspondence')
 return {'rows':facts,'actualRoot':root,'nativeSourceSafety':12,'fourPreservation':4,'strict':6,'literal':10}
def qualify_all(host_evidence,actual,base,named):
 # Host evidence MUST originate from the independently reviewed same-job
 # source/producer and official artifact transfer/restore controller; this
 # helper does not itself claim that metadata is trusted or execute anything.
 need(host_evidence['source_identity_verified'] and host_evidence['official_exact_binary_custody_verified'],'missing reviewed hosted producer/custody')
 P,C=host_evidence['parent_sha256'],host_evidence['candidate_sha256'];need(len(P)==len(C)==64 and P!=C,'distinct guarded exact hosted binaries')
 p=load('portable-synthetic-projections.py',PROJ,True);expected=load('synthetic-only-historical-expected-fingerprints-v2-both-actual-stock-orders.json',EXPECT)
 broad=load('portable-original-prune-workspace.py','1496a4d7709e2a540800b9938ea74f4fabbf956b53c7bae799f55de4d7606839',True)
 h=hidden_scope(actual['hidden12'],expected,base,P,C,p,host_evidence);b={k:broad_scope(k,actual[k],expected,base,P,C,p,broad) for k in ('metadata','actions','funding')}
 n=named_scope(actual['named-baseline'],expected,base,P,p,named);c=named_scope(actual['named'],expected,base,C,p,named);need(n['actualRoot']!=c['actualRoot'],'independent fresh named roots')
 return {'hidden12':h,'broad72':b,'namedParent':n,'namedCandidate':c,'actualUniversalParityClaim':False,'source312RequiresSeparateOrdinaryRuntimeEvidence':True}
if __name__=='__main__':raise SystemExit(75) # deliberately no standalone activation
