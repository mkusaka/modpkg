#!/usr/bin/env python3
"""PRIVATE separately held behavioral-only private official Rust1.101.0 headerless4 raw restorer.
Independent same-run archive/custody and restored raw semantic adjudication.
No fixture invocation, network, installer, local ELF or performance claim.
"""
import gzip, hashlib, io, json, os, pathlib, re, runpy, stat, sys, tarfile, zipfile
P=pathlib.Path
HERE=P(__file__).resolve().parent
ACTIVE=True
FINAL_SOURCE_PINS_FROZEN=True
BASIS="HOSTED_BEHAVIORAL_ONLY_PRIVATE_OFFICIAL_STABLE_1_101_0"
PAIR_KIND="ACTUAL_HOSTED_HEADERLESS4_1_101_OFFICIAL_PRIVATE_TOOLCHAIN_DEBUG_PAIR_ONLY_NO_RUNTIME_OR_LOCAL_ELF_CLAIM"
# Exact final activated helper identities must be rebound after independent review.
PRODUCER_RESTORE_NAME='hosted-headerless4-independent-producer-restore-PENDING.py'
PRODUCER_RESTORE_SHA='4a4ea6ee36e18c1d727b1fab877d2e0120c2c5503345002917223df9b124dba2'
RAW_CHECKER_NAME='portable-headerless4-runtime-adjudicate-PENDING.py'
RAW_CHECKER_SHA='e1390ceac99a5f33b2b32fb50f703f8b7b3db598717dabe7da45ef74a259e102'
RAW_SEALER_NAME='hosted-headerless4-runtime-evidence-seal-PENDING.py'
RAW_SEALER_SHA='d8854ab18352761403832abf06b0bf68f77e832e0572ecf278f3aac6b5dfabcf'
RESOURCE_SHA='8a8441ad5b3633224e0d543c9b3ac8f0eff9e9304bee27b72e60d307df131008'
RAW_HELPERS=HERE/'portable-synthetic-fixture-proposal'
PRODUCER_ARTIFACT='headerless4-88df880c-exact-hosted-producers'
ARTIFACT='headerless4-88df880c-exact-external-raw'
BRANCH='refs/heads/verify/prune-headerless4-runtime-88df880c-ubuntu22-rust101'
JOB='external-headerless4-exact'
PAIR={
    'parent':'3850031d779a8d8e4c76c956e7b323c017f40ef2716bd641c15b8ac908543b09',
    'candidate':'88df880c3ec14288ebc52d316d403319214998b77b58a5b3e0d4b8fe2aa4812d'
}
GUARD_SHA='136fddebc0a289c0c4ccf37d3733e4b98cadff0111cb6e2ba37314421ac4c4d3'
CAP=40_000_000;RAW_CAP=32_000_000;OVERHEAD=8*(1<<20);MANIFEST_CAP=1_000_000
TAGS=('hidden12','metadata','actions','funding','named-baseline','named')
MODES=('ordinary','dry','no-save','no-package-lock','lock-only','lock-only-dry')
STAGES=(('hidden12',0,12),('metadata',1,36),('actions',0,18),('funding',0,18),('named-baseline',0,12),('named',0,12))
EXPECTED={'input-binding.json','source-before.json','source-after.json','controller-terminal.json',
          'qualification.json','hidden12/candidate.json'}
EXPECTED|={t+s for t in TAGS for s in ('.resource.json','.log','.rc','.cgroup.jsonl')}
EXPECTED|={t+'.json' for t in TAGS[1:]}
CASES={o+'-'+m+'-'+a+'.json' for o in ('dev','optional') for m in MODES for a in ('npm','parent','candidate')}
EXPECTED|={'hidden12/'+n for n in CASES}
ADVERSE={t+s for t in TAGS for s in ('.log-overflow.json','.log-capture-stop.json')}
CUSTODY={'producer-pair.json','producer-seal.json','producer-restore-verified.json'}

def need(x,m):
    if not x:raise RuntimeError(m)

def sha(b):return hashlib.sha256(b).hexdigest()

def module(path,digest):
    # Only pre-reviewed repository helper code, never archive-supplied code.
    s=path.lstat()
    need(stat.S_ISREG(s.st_mode) and s.st_size<=100000 and path.resolve(strict=True)==path,'exact reviewed helper ordinary file')
    need(sha(path.read_bytes())==digest,'pinned reviewed helper source')
    return runpy.run_path(str(path))

def exact_roster(work):
    root=work/'runtime';need(root.is_dir() and not root.is_symlink(),'actual known runtime directory')
    need(stat.S_IMODE(root.lstat().st_mode)==0o700 and root.stat().st_uid==os.getuid(),'private runtime root')
    found=set()
    for p in root.iterdir():
        if p.name=='hidden12':
            need(p.is_dir() and not p.is_symlink() and p.resolve(strict=True)==p,'known ordinary hidden raw subdirectory')
            for q in p.iterdir():
                need(stat.S_ISREG(q.lstat().st_mode) and not q.is_symlink(),'known regular hidden raw file')
                found.add('hidden12/'+q.name)
        else:
            need(stat.S_ISREG(p.lstat().st_mode) and not p.is_symlink(),'known regular runtime raw file')
            found.add(p.name)
    need(found<=EXPECTED|ADVERSE,'unknown runtime raw file; no qualification')
    return found

def check_context():
    need(os.environ['GITHUB_REPOSITORY']=='mkusaka/modpkg' and os.environ['GITHUB_REPOSITORY_ID']=='1512940140' and
         os.environ['GITHUB_REF']==BRANCH and os.environ['GITHUB_EVENT_NAME']=='push' and
         os.environ['GITHUB_RUN_ATTEMPT']=='1' and os.environ['GITHUB_JOB']==JOB,'exact approved current same-run context')
    run=os.environ['GITHUB_RUN_ID'];head=os.environ['GITHUB_SHA']
    pid=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_ID'];pdigest=os.environ['HEADERLESS4_PRODUCER_ARTIFACT_DIGEST']
    rid=os.environ['HEADERLESS4_ARTIFACT_ID'];rdigest=os.environ['HEADERLESS4_ARTIFACT_DIGEST']
    need(all(re.fullmatch(r'[1-9][0-9]{0,19}',i) for i in (run,pid,rid)) and pid!=rid and re.fullmatch(r'[0-9a-f]{64}',head)
         and all(re.fullmatch(r'(?:sha256:)?[0-9a-f]{64}',v) for v in (pdigest,rdigest)),'two exact distinct official artifact outputs')
    status=os.environ['HEADERLESS4_RUNTIME_STEP_OUTCOME'];qstatus=os.environ['HEADERLESS4_QUALIFICATION_STEP_OUTCOME']
    need(status in ('success','failure') and qstatus in ('success','failure','skipped'),'official actual original step outcomes')
    return run,head,pid,pdigest,rid,rdigest,status,qstatus

def restore_tar(u,inner,inner_stamp,work,dest,members,manifest_bytes,res):
    # Source-only independent fixed canonical tar parse. No extractall and no
    # filesystem path derived from archive headers. Full gzip trailer/CRC.
    root=dest/'members';root.mkdir(mode=0o700)
    out={};tar_bytes=0
    with u['open_read'](inner,inner_stamp) as compressed:
        with gzip.GzipFile(fileobj=compressed,mode='rb') as gz:
            for n in sorted(members)+['runtime-manifest.json']:
                m=members.get(n);size=len(manifest_bytes) if m is None else m['bytes'];mode=0o600 if m is None else m['mode']
                path=root/n
                if path.parent!=root:
                    path.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
                    need(path.parent.resolve(strict=True)==path.parent and path.parent.is_dir(),'fixed private restored directory')
                res.sample('before_runtime_tar_header')
                need(gz.read(512)==u['tar_header'](n,size,mode),'canonical exact raw-only USTAR member header')
                if m is None:
                    payload=gz.read(size);need(payload==manifest_bytes,'exact independent runtime manifest bytes')
                    out[n]=u['write_exact'](path,io.BytesIO(payload),size,sha(payload),mode,res)
                else:
                    out[n]=u['write_exact'](path,gz,size,m['sha256'],mode,res,work/n,m['source_stat'])
                pad=(-size)%512;need(gz.read(pad)==b'\0'*pad,'exact raw member padding')
                tar_bytes+=512+size+pad
            tail=1024+(-(tar_bytes+1024))%tarfile.RECORDSIZE
            need(gz.read(tail)==b'\0'*tail and gz.read(1)==b'','closed exact tar end and gzip CRC/no extra members')
        u['intact'](inner,compressed,inner_stamp)
    return root,out

def restore_semantics(root,work,res,u):
    # The earlier qualification file is not trusted on its own. Re-run the
    # same pinned read-only semantic functions against the independently
    # restored raw files and compare every result/hash to the archived record.
    a=module(RAW_HELPERS/RAW_CHECKER_NAME,RAW_CHECKER_SHA)
    need(a['STAGES']==STAGES and set(a['MEMBERS'])==EXPECTED-{'qualification.json'} and
         set(a['CASES'])==CASES and a['GUARD_SHA']==GUARD_SHA,'exact unchanged original adjudicator scope')
    need(a['sha'](a['raw'](RAW_HELPERS/a['STAGE_NAME']))==a['STAGE_SHA'] and
         a['sha'](a['raw'](RAW_HELPERS/a['CONTROLLER_NAME']))==a['CONTROLLER_SHA'],'exact runtime controller/stage source')
    pins=a['module'](a['PINS_NAME'],a['PINS_SHA'])
    res.sample('before_runtime_input_recheck')
    binding=pins['verify_inputs']()
    rt,ws,actual_work,live,producer_restore,fixtures=pins['runtime_layout']()
    need(actual_work==work and live==work/'runtime' and binding['actual_toolchain_basis']==BASIS and binding['behavioral_toolchain_release']=='1.101.0','exact live source/producer behavioral-only rebind')
    rawroot=root/'runtime';need(rawroot.resolve(strict=True)==rawroot and rawroot.is_dir(),'exact independently restored raw root')
    need(exact_roster(root)==EXPECTED,'complete restored raw closure including earlier qualification')
    route=binding['actual_resource_route'];need(u['cgroup']()==route,'same live actual route throughout restored raw verification')
    b=a['raw'](rawroot/'input-binding.json');bh=sha(b)
    need(a['read'](rawroot/'input-binding.json')==binding and
         a['read'](rawroot/'source-before.json')==a['read'](rawroot/'source-after.json')==binding,'restored exact runtime source/producer pre/post')
    terminal=a['read'](rawroot/'controller-terminal.json')
    need(terminal['kind']=='ACTUAL_HEADERLESS4_SIX_ORIGINAL_GUARDED_STAGES_COLLECTION_ONLY' and
         terminal['status']=='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION' and
         terminal['source_before_after_exact'] and terminal['input_binding_sha256']==bh and
         terminal['original_exact_guard_sha256']==GUARD_SHA and terminal['failed_or_inflight_stage'] is None and
         terminal['exception_type'] is None and terminal['postcheck_exception_type'] is None and terminal['no_qualification_pass_claim'],'restored actual complete collector')
    prior=0;guards=[];docs={}
    for tag,want,count in STAGES:
        res.sample('before_restored_original_guard')
        cmd=['taskset','-c','0','bash','-c','umask 022;exec "$@"','bash',sys.executable,'-B',str(RAW_HELPERS/a['STAGE_NAME']),tag,bh]
        g,r=a['guard'](rawroot,tag,want,cmd,binding)
        rb=u['read_small'](rawroot/(tag+'.cgroup.jsonl'),131072,res)
        rows=[u['loads'](x) for x in rb.splitlines()]
        label='headerless4-runtime-'+tag
        need(rb.endswith(b'\n') and rows==[{'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':route},
                                           {'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':route,'guard_outer_rc':want}] and
             g['actual_cgroup_route_sibling_sha256']==sha(rb) and g['actual_cgroup_route_before_after_equal'] is True and u['cgroup']()==route,
             'independent exact restored raw same-route envelope per original stage')
        need(g['start']>=prior and g['rows']==count,'actual original six serial stages from restored raw')
        prior=g['end'];guards.append(g);docs[tag]=r
        res.sample('after_restored_original_guard')
    need(guards==terminal['completed_stages'],'all restored actual guard and row hashes join terminal')
    names=set()
    for row in docs['hidden12']['rows']:
        for k in ('npm','parent','candidate'):
            f=row['label'].replace('/','-')+'-'+k+'.json'
            b=a['raw'](rawroot/'hidden12'/f)
            arm=dict(row[k]);arm.pop('physicalChecks')
            need(f not in names and sha(b)==row['rawCaptureSHA256'][k] and json.loads(b)==arm,'restored literal hidden raw arm equality')
            names.add(f)
    need(names==CASES and len(names)==36,'exact hidden12 triple36 existing raw arms')
    scope=a['module'](a['SCOPE_NAME'],a['SCOPE_SHA']);named=a['module'](a['NAMED_NAME'],a['NAMED_SHA'])
    res.sample('before_restored_semantic_scope')
    result=scope['qualify_all'](binding,docs,str(fixtures),named)
    res.sample('after_restored_semantic_scope')
    need(pins['verify_inputs']()==binding,'actual live exact source/producer custody preserved after restored adjudication')
    recomputed={'kind':'ACTUAL_HOSTED_HEADERLESS4_INDEPENDENT_SYNTHETIC_RAW_ADJUDICATION',
                'status':'PASS_EXACT_HOSTED_HEADERLESS4_SYNTHETIC_SCOPE','exact_input_binding_sha256':bh,
                'actual_producer_restore_verified_sha256':binding['producer_restore_verified_sha256'],
                'actual_current_run':binding['run_id'],'actual_run_attempt':binding['run_attempt'],'actual_job':binding['job'],
                'actual_source_pair':binding['actual_source_pair'],'actual_toolchain_basis':binding['actual_toolchain_basis'],
                'behavioral_toolchain_release':binding['behavioral_toolchain_release'],'actual_behavioral_toolchain_identity':binding['actual_behavioral_toolchain_identity'],
                'actual_parent_sha256':binding['parent_sha256'],
                'actual_candidate_sha256':binding['candidate_sha256'],'all_six_original_guards':guards,
                'actual_scope':result,
                'exact_runtime_raw_members_before_qualification':{k:sha(a['raw'](rawroot/k)) for k in sorted(a['MEMBERS'])},
                'no_local_elf_or_source314_credit':True,'no_universal_parity_claim':True}
    need(a['read'](rawroot/'qualification.json')==recomputed,'independent restored raw recomputation exactly matches earlier qualification')
    return recomputed

def compact_scope(qualification, root, u, res):
    # Derive the compact counts from the independently restored/adjudicated
    # actual rows, not a hard-coded anticipated success or earlier receipt.
    if qualification is None:
        return None
    scope=qualification['actual_scope']
    hidden=u['loads'](u['read_small'](root/'runtime/hidden12/candidate.json',4_000_000,res))['rows']
    facts=scope['hidden12']
    need([x['label'] for x in hidden]==[x['label'] for x in facts],'exact actual hidden compact roster join')
    hidden_counts={'rows':len(hidden),'actual_arms':sum(1 for x in hidden for k in ('npm','parent','candidate') if k in x),
                   'actual_status0_arms':sum(x[k]['status']==0 for x in hidden for k in ('npm','parent','candidate')),
                   'strict_parent':sum(x['npm']['locks']==x['parent']['locks'] for x in hidden),
                   'strict_candidate':sum(x['npm']['locks']==x['candidate']['locks'] for x in hidden),
                   'savedOrdinaryPairUnchanged':sum(x['savedOrdinaryPairUnchanged'] for x in facts),
                   'electedHeaderlessRepair':sum(x['electedHeaderlessRepair'] for x in facts),
                   'strictStockCandidate':sum(x['strictStockCandidate'] for x in facts),
                   'remainingHeaderlessGap':sum(x['remainingHeaderlessGap'] for x in facts)}
    need(hidden_counts=={'rows':12,'actual_arms':36,'actual_status0_arms':36,'strict_parent':8,'strict_candidate':12,
                        'savedOrdinaryPairUnchanged':2,'electedHeaderlessRepair':4,'strictStockCandidate':12,'remainingHeaderlessGap':0},
         'actual strict current parent and elected candidate counts derived from restored raw locks and per-case scope')
    broad={}
    for tag in ('metadata','actions','funding'):
        q=scope['broad72'][tag]; rows=q['rows']
        broad[tag]={'rows':len(rows),'original_gate_matches':sum(x['originalGate'] for x in rows),
                    'strict_stock_candidate':sum(x['originalStrict'] for x in rows),
                    'literal_stock_candidate':sum(x['literalStock'] for x in rows),
                    'only_elected_hidden_insertions':sum(x['onlyElectedHiddenInsertion'] for x in rows),
                    'original_refusals':len(q['originalRefusalLabels']),
                    'remaining_workspace_both_locks_absent':len(q['remainingWorkspaceBothAbsent']),
                    'original_expected_exit':q['originalExpectedExit']}
    named={}
    for key,tag in (('namedParent','named-baseline'),('namedCandidate','named')):
        q=scope[key]; rows=q['rows']
        raw=u['loads'](u['read_small'](root/'runtime'/(tag+'.json'),4_000_000,res))
        named[key]={'rows':len(rows),'strict':sum(x['strict'] for x in rows),
                    'literal':sum(x['literal'] for x in rows),'whole_source_safety':sum(x['wholeSourceSafety'] for x in rows),
                    'native_source_safety':q['nativeSourceSafety'],'four_preservation':q['fourPreservation'],
                    'preview_controls':{client:{k:raw['controls'][client][k] for k in ('namedImplicitOrdinaryReportsEqual','allSelectedReportsEqual')}
                                        for client in ('npm','native')}}
    need(len(qualification['all_six_original_guards'])==6,'actual exact six original scope guards')
    return {'hidden12':hidden_counts,'original72':broad,'named24':named,
            'actual_serial_guarded_scopes':len(qualification['all_six_original_guards']),
            'no_universal_parity_or_source314_credit':True}

def main():
    need(ACTIVE and FINAL_SOURCE_PINS_FROZEN,'held source-only exact final review and all source pins required; no execution')
    os.umask(0o077)
    run,head,pid,pdigest,rid,rdigest,status,qstatus=check_context()
    u=module(HERE/PRODUCER_RESTORE_NAME,PRODUCER_RESTORE_SHA)
    need(u['PAIR']==PAIR and u['GUARD_SHA']==GUARD_SHA and u['BASIS']==BASIS and u['RESOURCE_SHA']==RESOURCE_SHA and u['BRANCH']==BRANCH and u['ROUTE_ROSTER_FROZEN'] is True,'exact prior separate behavioral independent producer verifier helpers')
    rt=P(os.environ['RUNNER_TEMP']).resolve(strict=True);work=rt/'headerless4-exact-hosted-output'
    download=rt/'headerless4-exact-hosted-restore';dest=work/'runtime-restore-exact'
    u['private_dir'](work,rt.stat().st_dev);u['private_dir'](download,work.stat().st_dev)
    output=work/'runtime-restore-verified.json'
    need(not dest.exists() and not output.exists(),'fresh independent final raw restore')
    res=u['Resources'](work);res.sample('initial_final_raw_restore',True);cg=u['cgroup']()
    rd=lambda p,cap=4_000_000:u['read_small'](p,cap,res)
    sp=HERE/RAW_SEALER_NAME;need(sp.resolve(strict=True)==sp and u['inspect'](sp,100000,res,one_link=False,owned=False)['sha256']==RAW_SEALER_SHA,'exact reviewed behavioral raw sealer source')
    seal_raw=rd(work/'runtime-seal.json');seal=u['loads'](seal_raw)
    need(seal['kind']=='EXACT_HOSTED_RUNTIME_RAW_SEALED_AWAITING_OFFICIAL_RESTORE' and
         seal['source_pair']==PAIR and seal['originals_preserved'] is True,'exact live final raw seal')
    observed=exact_roster(work);missing=sorted(EXPECTED-observed)
    overflow=sorted(n for n in observed if n.endswith('.log-overflow.json'))
    capture_stop=sorted(n for n in observed if n.endswith('.log-capture-stop.json'))
    complete=not missing and not overflow and not capture_stop
    need(len(EXPECTED)==71 and seal['missing_expected_runtime_names']==missing and seal['overflow_receipts']==overflow and
         seal['capture_stop_receipts']==capture_stop and seal['actual_complete_exact_raw_roster'] is complete,'exact complete/adverse roster recomputation')
    potential_pass=complete and status=='success' and qstatus=='success'
    custody=u['loads'](rd(work/'producer-restore-verified.json'))
    if potential_pass:
        route_matches=True
        for tag,want,count in STAGES:
            label='headerless4-runtime-'+tag
            try:
                b=rd(work/'runtime'/(tag+'.cgroup.jsonl'),131072)
                route_matches=route_matches and b.endswith(b'\n') and [u['loads'](x) for x in b.splitlines()]==[
                    {'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'before','route':cg},
                    {'kind':'ACTUAL_GUARDED_STAGE_CGROUP2_ROUTE','label':label,'stage':'after','route':cg,'guard_outer_rc':want}]
            except (OSError,ValueError,RuntimeError):
                route_matches=False
        potential_pass=route_matches and custody['actual_resource_route_before_after']==cg
        terminal=u['loads'](rd(work/'runtime/controller-terminal.json'));qual=u['loads'](rd(work/'runtime/qualification.json'))
        potential_pass=(potential_pass and terminal['kind']=='ACTUAL_HEADERLESS4_SIX_ORIGINAL_GUARDED_STAGES_COLLECTION_ONLY' and terminal['status']=='COLLECTION_COMPLETE_REQUIRES_SEPARATE_RAW_ADJUDICATION'
                        and terminal['source_before_after_exact'] is True and qual['kind']=='ACTUAL_HOSTED_HEADERLESS4_INDEPENDENT_SYNTHETIC_RAW_ADJUDICATION' and qual['status']=='PASS_EXACT_HOSTED_HEADERLESS4_SYNTHETIC_SCOPE'
                        and qual['actual_toolchain_basis']==BASIS and qual['behavioral_toolchain_release']=='1.101.0' and qual['actual_behavioral_toolchain_identity']['behavioral_toolchain_proof']==seal['behavioral_toolchain_proof'])
    need(seal['potential_success_requires_independent_restored_raw_checker'] is potential_pass,'exact official outcomes and preliminary qualification claim')
    members=seal['original_members'];need(set(members)==CUSTODY|{'runtime/'+n for n in observed} and seal['archive_members']==len(members)+1 and (not complete or seal['archive_members']==75),'closed explicit raw/custody-only allowlist')
    for n,m in members.items():
        need(m['mode'] in (0o600,0o644) and u['inspect'](work/n,131072 if n.endswith('.cgroup.jsonl') else RAW_CAP,res,m['mode'])==m,'original raw regular bytes/mode/stamps')
    rawsize=sum(m['bytes'] for m in members.values());need(rawsize<=RAW_CAP,'combined synthetic raw bound')
    need(u['loads'](rd(work/'producer-restore-verified.json'))==custody,'exact producer custody unchanged during raw roster verification')
    need(custody['kind']=='EXACT_HOSTED_HEADERLESS4_PAIRED_PRODUCER_CUSTODY_VERIFIED_BEFORE_RUNTIME' and custody['source_pair']==PAIR and
         custody['source_helper_commit']==head and custody['repository']=='mkusaka/modpkg' and custody['ref']==BRANCH and
         custody['run_id']==int(run) and custody['run_attempt']==1 and custody['github_job_key']==JOB and
         custody['producer_artifact_id']==int(pid) and custody['producer_artifact_name']==PRODUCER_ARTIFACT and
         custody['producer_artifact_digest_sha256']==pdigest.removeprefix('sha256:') and custody['producer_outer_zip_single_member']=='producers.tar.gz' and
         custody['producer_pair_sha256']==members['producer-pair.json']['sha256'] and
         custody['producer_seal_sha256']==members['producer-seal.json']['sha256'] and custody['all_original_bytes_equal_restored'] is True and
         custody['all_originals_preserved'] is True and custody['new_independent_restored_inodes'] is True and
         custody['runtime_claim'] is False and custody['local_e5c_ELF_custody'] is False and
         custody['hosted_original_immutable_pair_only_for_runtime'] is True,'exact same original pre-runtime producer custody proof')
    pair=u['loads'](rd(work/'producer-pair.json'));producer_seal=u['loads'](rd(work/'producer-seal.json'));proof=custody['behavioral_toolchain_proof']
    need(pair['kind']==PAIR_KIND and pair['actual_toolchain_basis']==BASIS and pair['behavioral_toolchain_release']=='1.101.0' and proof==seal['behavioral_toolchain_proof'],
         'exact newly produced headerless4 toolchain substrate')
    need(custody['behavioral_toolchain_proof']==producer_seal['behavioral_toolchain_proof'] and
         proof['actual_toolchain_basis']==BASIS and proof['behavioral_toolchain_release']=='1.101.0' and
         proof['actual_toolchain_identity_receipt_sha256']==pair['actual_toolchain_identity_receipt_sha256'] and
         proof['actual_verified_host_toolchain_identity_sha256']==pair['actual_verified_host_toolchain_identity_sha256']==custody['actual_independent_host_toolchain_identity_sha256'] and
         proof['toolchain_recheck_sha256']=={k:v['receipt_sha256'] for k,v in sorted(pair['actual_toolchain_rechecks'].items())} and
         proof['actual_toolchain_install_guard']==pair['actual_toolchain_install_guard'] and
         proof['early_route_preflight_sha256']==pair['early_route_preflight_sha256'] and
         proof['no_local_e5c_or_p0_or_performance_equivalence_claim'] is True and
         custody['actual_independent_live_private_toolchain_identity_reverified'] is True and
         len(custody['original_members'])==42 and len(custody['restored_members'])==43 and
         set(custody['all_six_original_guards'])=={'toolchain-install','stock-npm-fetch','parent-locked-cargo-fetch','candidate-locked-cargo-fetch','parent-stable-build','candidate-stable-build'},
         'exact independently reverified private official Rust1.101 toolchain producer custody')
    need(not potential_pass or custody['actual_resource_route_before_after']==cg,'same exact actual route')
    manifest={'kind':'EXACT_HOSTED_HEADERLESS4_RUNTIME_RAW_ARCHIVE','source_pair':PAIR,'behavioral_toolchain_proof':proof,'official_runtime_step_outcome':status,
              'official_raw_checker_step_outcome':qstatus,'actual_complete_exact_raw_roster':complete,
              'potential_success_REQUIRES_independent_restored_raw_adjudication':potential_pass,
              'adverse_or_partial_do_not_qualify':not potential_pass,'expected_runtime_names':sorted(EXPECTED),'actual_runtime_names':sorted(observed),
              'missing_expected_runtime_names':missing,'overflow_receipts':overflow,'capture_stop_receipts':capture_stop,
              'producer_artifact_id':pid,'producer_artifact_digest':pdigest,'producer_custody_receipt_sha256':members['producer-restore-verified.json']['sha256'],
              'members':members,'no_duplicate_raw_ELFs':True,'no_local_e5c_claim':True}
    mb=u['canon'](manifest)
    need(0<len(mb)<=MANIFEST_CAP and sha(mb)==seal['manifest_sha256'],'independently reconstructed exact runtime manifest')
    archive=work/'evidence.tar.gz';original=u['inspect'](archive,CAP,res,0o600)
    need(0<original['bytes']==seal['archive_bytes'] and original['sha256']==seal['archive_sha256'],'original exact synthetic inner archive')
    u['admission_rows'](seal['preflight'],4*CAP+rawsize+4*OVERHEAD)
    inner_bytes=original['bytes'];outer_upper=inner_bytes+OVERHEAD;expanded=rawsize+len(mb)
    transfer=2*outer_upper+inner_bytes+expanded+OVERHEAD
    need(seal['transfer_reserve']=={'actual_inner_bytes':inner_bytes,'each_raw_outer_upper_bound':outer_upper,'expanded_all_members_and_manifest':expanded,
                                    'additional_overhead':OVERHEAD,'required_free_above_original_floor':transfer},'exact full runtime transfer reserve components')
    u['admission_rows'](seal['transfer_preflight'],transfer)
    outer=download/(ARTIFACT+'.zip')
    need(set(q.name for q in download.iterdir())=={outer.name},'one exact same-run downloaded raw ZIP filename')
    outer_meta=u['inspect'](outer,outer_upper,res)
    need(0<outer_meta['bytes']<=outer_upper and outer_meta['sha256']==rdigest.removeprefix('sha256:'),'independently rehashed official final artifact ZIP')
    reserve=inner_bytes+expanded+OVERHEAD
    admission=res.admit(reserve)
    dest.mkdir(mode=0o700)
    try:
        inner=dest/'evidence.tar.gz'
        with u['open_read'](outer,outer_meta['source_stat']) as outer_file:
            with zipfile.ZipFile(outer_file) as z:
                infos=z.infolist();need(len(infos)==1,'exact one final outer ZIP member')
                zi=infos[0];mode=zi.external_attr>>16
                need(zi.filename=='evidence.tar.gz' and not zi.is_dir() and stat.S_IFMT(mode) in (0,stat.S_IFREG) and
                     not (zi.external_attr&16) and not (zi.flag_bits&1) and zi.file_size==inner_bytes and
                     0<zi.compress_size<=outer_meta['bytes'],'exact bounded regular raw outer content')
                with z.open(zi) as src:
                    restored_archive=u['write_exact'](inner,src,inner_bytes,original['sha256'],0o600,res,archive,original['source_stat'])
                    need(src.read(1)==b'','complete final ZIP single member CRC and EOF')
            u['intact'](outer,outer_file,outer_meta['source_stat'])
        root,restored=restore_tar(u,inner,restored_archive['source_stat'],work,dest,members,mb,res)
        need(set(restored)==set(members)|{'runtime-manifest.json'} and
             len({(v['source_stat']['dev'],v['source_stat']['ino']) for v in restored.values()})==len(restored) and
             not ({(v['source_stat']['dev'],v['source_stat']['ino']) for v in restored.values()} & {(v['source_stat']['dev'],v['source_stat']['ino']) for v in members.values()}),'exact all distinct restored raw members')
        need(set(x.name for x in root.iterdir())==CUSTODY|{'runtime-manifest.json'}|({'runtime'} if observed else set()),'exact restored top-level namespace')
        if observed:need(exact_roster(root)==observed,'exact physical restored runtime namespace')
        qualification=None;adjudication_error=None
        if potential_pass:
            try:
                qualification=restore_semantics(root,work,res,u)
            except Exception as ex:
                adjudication_error=type(ex).__name__
        # Complete/adverse archive custody is separate from semantic PASS.
        # Every preserved byte and identity must still hold after adjudication.
        for n,m in members.items():
            need(u['inspect'](work/n,m['bytes'],res,m['mode'])==m,'all original raw members preserved')
        for n,m in restored.items():
            need(u['inspect'](root/n,m['bytes'],res,m['mode'])==m,'all restored raw members preserved')
        need(exact_roster(work)==observed and u['inspect'](archive,CAP,res,0o600)==original and
             u['inspect'](inner,CAP,res,0o600)==restored_archive and u['inspect'](outer,outer_upper,res)==outer_meta and
             sha(rd(work/'runtime-seal.json'))==sha(seal_raw) and u['cgroup']()==cg,'final exact archive/source identities and host unchanged')
        post=res.sample('final_restored_raw_post')
        qualified=qualification is not None and adjudication_error is None
        receipt={'kind':'ACTUAL_HOSTED_HEADERLESS4_INDEPENDENT_FINAL_RESTORED_RAW_CUSTODY_AND_ADJUDICATION',
                 'status':'PASS_EXACT_HOSTED_HEADERLESS4_RESTORED_RAW_SCOPE' if qualified else 'VERIFIED_RAW_BYTES_ADVERSE_OR_UNQUALIFIED',
                 'qualified':qualified,'adjudication_error_type':adjudication_error,'source_pair':PAIR,
                 'actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.101.0','behavioral_toolchain_proof':proof,
                 'actual_resource_route_before_after':cg,
                 'original_producer_resource_route_equals_final_restore':custody['actual_resource_route_before_after']==cg,
                 'helper_commit':head,'repository':'mkusaka/modpkg','ref':BRANCH,'run_id':int(run),'run_attempt':1,'github_job_key':JOB,
                 'producer_artifact_id':int(pid),'producer_artifact_sha256':pdigest.removeprefix('sha256:'),'producer_custody_receipt_sha256':members['producer-restore-verified.json']['sha256'],
                 'runtime_artifact_id':int(rid),'runtime_artifact_name':ARTIFACT,'runtime_artifact_sha256':rdigest.removeprefix('sha256:'),
                 'runtime_outer_zip_bytes':outer_meta['bytes'],'runtime_outer_zip_stat':outer_meta['source_stat'],'runtime_outer_single_member':'evidence.tar.gz',
                 'runtime_outer_member_crc32':zi.CRC,'runtime_inner_bytes':inner_bytes,'runtime_inner_sha256':original['sha256'],
                 'runtime_manifest_sha256':sha(mb),'runtime_seal_sha256':sha(seal_raw),'original_archive':original,'restored_archive':restored_archive,
                 'original_members':members,'restored_members':restored,'actual_runtime_step_outcome':status,'actual_qualification_step_outcome':qstatus,
                 'actual_complete_raw_roster':complete,'actual_runtime_names':sorted(observed),'missing_expected_runtime_names':missing,
                 'overflow_receipts':overflow,'capture_stop_receipts':capture_stop,'all_original_raw_bytes_equal_fresh_restored':True,
                 'restored_semantic_qualification':qualification,'restore_admission':admission,'restore_required_reserve_bytes':reserve,
                 'restore_active_minima':res.minimum,'restore_active_sample_counts':res.counts,'restore_post':post,
                 'no_new_fixture_execution':True,'no_duplicate_raw_ELFs':True,'no_local_e5c_or_source314_credit':True,'no_performance_claim':True}
        u['save'](output,receipt,res)
        saved=rd(output);need(u['loads'](saved)==receipt,'exact independent final receipt readback')
        # Small deterministic synthetic-only terminal receipt metadata in logs;
        # external source/run/job/actual artifact evidence still required.
        print('HEADERLESS4_RESTORED_RUNTIME_CUSTODY '+json.dumps({'status':receipt['status'],'run_id':int(run),'helper_commit':head,'producer_artifact_id':int(pid),
              'runtime_artifact_id':int(rid),'runtime_outer_sha256':outer_meta['sha256'],'runtime_outer_bytes':outer_meta['bytes'],
              'runtime_inner_sha256':original['sha256'],'runtime_inner_bytes':inner_bytes,'manifest_sha256':sha(mb),
              'receipt_sha256':sha(saved),'actual_raw_members':len(members),'complete':complete,'qualified':qualified,
              'actual_scoped_qualification':compact_scope(qualification,root,u,res),
              'behavioral_toolchain_proof':proof,'actual_toolchain_basis':BASIS,'behavioral_toolchain_release':'1.101.0',
              'no_local_e5c_or_performance_claim':True},sort_keys=True,separators=(',',':')),flush=True)
        return 0 if qualified else 1
    except BaseException:
        stop=work/'runtime-restore-stop.json'
        if not stop.exists():
            with stop.open('xb') as f:f.write(u['canon']({'kind':'STOP_PRESERVE_OWNED_PARTIAL_NO_RETRY','qualified':False,'no_new_fixture_execution':True}))
        raise

if __name__=='__main__':
    raise SystemExit(main())
