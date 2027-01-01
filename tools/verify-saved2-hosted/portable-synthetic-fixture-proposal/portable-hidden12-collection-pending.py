#!/usr/bin/env python3
"""Held exact synthetic hidden12 triple collector with original observation functions."""
import importlib.util,json,pathlib,hashlib,stat,subprocess,tempfile
HERE=pathlib.Path(__file__).resolve().parent
ACTIVATION_READY=True
def need(x,m):
 if not x:raise ValueError(m)
def module(name,digest):
 p=HERE/name;need(p.is_file() and not p.is_symlink() and hashlib.sha256(p.read_bytes()).hexdigest()==digest,'exact frozen portable helper')
 s=importlib.util.spec_from_file_location(name,p);m=importlib.util.module_from_spec(s);s.loader.exec_module(m);return m
def collect(verified_input,stock_source,fixture_root,out):
 # Integration-owned final controller verifies actual official same-job
 # source/producer/binary custody/guard before this pending code may activate.
 need(ACTIVATION_READY is True,'source-only pending, no runtime')
 need(verified_input['source_identity_verified'] and verified_input['official_exact_binary_custody_verified'],'exact independently verified hosted producer/custody required')
 root=pathlib.Path(fixture_root);dest=pathlib.Path(out)
 need(root.is_dir() and not root.is_symlink() and stat.S_IMODE(root.lstat().st_mode)==0o700 and dest.is_dir() and not dest.is_symlink() and stat.S_IMODE(dest.lstat().st_mode)==0o700 and not list(dest.iterdir()),'exact private empty fixture/output roots')
 fix=module('portable-original-prune-workspace.py','1496a4d7709e2a540800b9938ea74f4fabbf956b53c7bae799f55de4d7606839')
 h=module('portable-original-hidden-observations.py','c4f2c94776efe45420c89dde7d6d50abc434ff4cf80f8efc619483da03ca034d')
 need(fix.B==root,'exact private runner root')
 def git(*a):return subprocess.check_output(['git','--no-lazy-fetch','--no-optional-locks','-C',str(stock_source),*a])
 source=git('show',fix.PIN+':'+fix.PRUNER);need(git('rev-parse','HEAD').decode().strip()==fix.PIN and git('rev-parse','HEAD^{tree}').decode().strip()==fix.SRC_TREE and git('rev-parse',fix.PIN+':'+fix.PRUNER).decode().strip()=='208acc1d2a05e609f2fb7f95e02cadf7df88487b' and hashlib.sha256(source).hexdigest()=='33d88397ecf56ef584fa3eca193d712b6f86e16f1039741b9e9bf7afe0734b05','exact npm source fixture')
 h.NODE=pathlib.Path(verified_input['node']);h.NPM=pathlib.Path(verified_input['npm']);parent=pathlib.Path(verified_input['parent_elf']);candidate=pathlib.Path(verified_input['candidate_elf'])
 need(h.sha(parent)==verified_input['parent_sha256'] and h.sha(candidate)==verified_input['candidate_sha256'] and parent!=candidate,'exact separately restored binary inputs')
 need(subprocess.check_output([str(h.NODE),'--version'],text=True).strip()=='v24.24.0' and subprocess.check_output([str(h.NODE),str(h.NPM),'--version'],text=True).strip()=='12.2.3','exact version')
 rows=[];failures=[]
 with tempfile.TemporaryDirectory(prefix='modpkg-prune-fresh-hidden-baseline-',dir=root) as raw:
  home=pathlib.Path(raw);project=home/'project';need(stat.S_IMODE(home.lstat().st_mode)==0o700,'private synthetic home')
  for omit,mode,flags in h.CASES:
   name=omit+'/'+mode;paths={k:dest/f'{omit}-{mode}-{k}.json' for k in ('npm','parent','candidate')}
   try:
    h.ELF=parent;stock=h.run_arm(fix,source.decode(),home,project,omit,mode,flags,'npm',paths['npm']);base=h.run_arm(fix,source.decode(),home,project,omit,mode,flags,'native',paths['parent'])
    h.ELF=candidate;new=h.run_arm(fix,source.decode(),home,project,omit,mode,flags,'native',paths['candidate'])
    arms={'npm':stock,'parent':base,'candidate':new}
    for k,a in arms.items():a['physicalChecks']=h.physical_checks(a,mode)
    rows.append({'label':name,**arms,'rawCaptureSHA256':{k:h.sha(p) for k,p in paths.items()}})
   except Exception as ex:
    failures.append({'label':name,'typed':type(ex).__name__,'rawCaptured':{k:h.sha(p) for k,p in paths.items() if p.is_file()}});break
 need(h.sha(parent)==verified_input['parent_sha256'] and h.sha(candidate)==verified_input['candidate_sha256'],'exact immutable inputs preserved after collection')
 receipt={'kind':'actual synthetic hidden12 original stock/parent/candidate collection separate scope verification required','parentELFSHA256':verified_input['parent_sha256'],'candidateELFSHA256':verified_input['candidate_sha256'],'rows':rows,'failures':failures}
 p=dest/'candidate.json'
 with p.open('x') as f:json.dump(receipt,f,sort_keys=True,indent=2);f.write('\n')
 return 0 if len(rows)==12 and not failures else 1
if __name__=='__main__':raise SystemExit(75)
