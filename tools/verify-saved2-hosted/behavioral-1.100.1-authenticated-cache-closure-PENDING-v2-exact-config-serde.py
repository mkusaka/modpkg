#!/usr/bin/env python3
"""PRIVATE inactive authenticated-cache closure verifier for separate hosted
behavioral-only Rust 1.100.1. No installer, extraction, network, cache mutation,
product execution, or local/performance claim. Final exact review required.
"""
import hashlib, json, os, pathlib, re, stat, tomllib
P=pathlib.Path
ACTIVE=True
BASIS='HOSTED_BEHAVIORAL_ONLY_AUTHENTICATED_CACHED_STABLE_1_100_1'
SLOT='stable-x86_64-unknown-linux-gnu'
TARGET='x86_64-unknown-linux-gnu'
DATE='2026-11-27'
MANIFEST_SHA='5b7037aed7436905b9c8ebc5af92554df9e045408a294a8f08f216ff7687d273'
SIGNER='108F66205EAEB0AAA8DD5E1C85AB96E6FA1BE5FE'
RUSTUP_RELEASES={'1.29.3':'edbc831cec44dc2858a4a4dce768c74361d027dc','1.29.4':'373310ae71a2ec150a7f14f039c244fbfec90cb3'}
BASE='https://static.rust-lang.org/dist/2026-11-27/'
COMPONENTS={
 'rustc':('rustc-1.100.1-x86_64-unknown-linux-gnu.tar.xz',84930740,'e8e8f0a79da23a7526aea34f2da59e96ea8f51e4ef5e5a3831f71f41e63a495e','1.100.1 (20ddd0171 2026-11-25)'),
 'cargo':('cargo-1.100.1-x86_64-unknown-linux-gnu.tar.xz',10932160,'f0a81f7ea2e3238e85fadb3b9f5bc03111ed368697a04dd350567f6ed836d638','0.101.0 (3acc79c0c 2026-11-05)'),
 'rust-std':('rust-std-1.100.1-x86_64-unknown-linux-gnu.tar.xz',31378852,'27c6ff8ce7d6a968dc98c74e0c214a92a1e7b61d7c2b027189040bc649a4bdc1','1.100.1 (20ddd0171 2026-11-25)'),
 'clippy-preview':('clippy-1.100.1-x86_64-unknown-linux-gnu.tar.xz',5352208,'b52b5e99cefde12a46f861c39f335a4fc441e5c56bddf1f4884536ebf29a6fd7','0.1.100'),
 'rustfmt-preview':('rustfmt-1.100.1-x86_64-unknown-linux-gnu.tar.xz',2524940,'26c96dbf9253c9be9c340233d91ca9e385095335fd8a97a2698373e188620461','1.11.0'),
}
INSTALLED={k:k+'-'+TARGET for k in COMPONENTS}
# The package generator writes these top-level registration/version/script
# members and an official non-installed overlay. Unknown overlays remain
# a HOLD, not permission to read arbitrary cache data or execute installers.
WRAPPERS={'components','rust-installer-version','install.sh','version','git-commit-hash','git-commit-info',
          'builder-config','README.md','README','LICENSE-APACHE','LICENSE-MIT','LICENSE-THIRD-PARTY','COPYRIGHT'}
RUSTLIB='lib/rustlib/'
BOOKKEEPING={RUSTLIB+n for n in ('components','rust-installer-version','multirust-channel-manifest.toml','multirust-config.toml')}
BOOKKEEPING|={RUSTLIB+'manifest-'+n for n in INSTALLED.values()}
REQUIRED_BINS={'bin/rustc','bin/cargo','bin/rustdoc','bin/rustfmt','bin/cargo-fmt','bin/cargo-clippy','bin/clippy-driver'}
CHUNK=1<<20;MAX_PATH=4096;MAX_MEMBER=512<<20;MAX_MEMBERS=100000;MAX_RAW=2<<30
MAX_META=32<<20;MAX_DIRECTIVE=8<<20;MAX_CLOSURE=8<<20
DFLAGS=os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC
FFLAGS=os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC|os.O_NONBLOCK

def need(ok,msg):
    if not ok:raise RuntimeError(msg)
def canon(x):
    return json.dumps(x,sort_keys=True,separators=(',',':'),ensure_ascii=True).encode()
def digest(b):return hashlib.sha256(b).hexdigest()
def stamp(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'uid':s.st_uid,'gid':s.st_gid,
            'nlink':s.st_nlink,'size':s.st_size,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns}
def kind(s):
    if stat.S_ISREG(s.st_mode):return 'regular'
    if stat.S_ISDIR(s.st_mode):return 'directory'
    raise RuntimeError('nonregular/symlink in exact selected cache')
def relative(name):
    need(isinstance(name,str) and 0<len(name.encode('utf-8','strict'))<=MAX_PATH and
         not name.startswith('/') and '\\' not in name and '\x00' not in name,'ordinary bounded relative UTF-8 path')
    parts=name.split('/')
    need(all(p not in ('','.','..') and not any(ord(c)<32 or ord(c)==127 for c in p) for p in parts),
         'noncanonical relative path')
    return parts
def ancestors(name):
    p=relative(name)
    return ('/'.join(p[:i]) for i in range(1,len(p)))
def file_stamp(s):
    need(kind(s)=='regular' and s.st_nlink==1 and 0<=s.st_size<=MAX_MEMBER,
         'exact regular single-link bounded cached file; no alias fallback')
    return stamp(s)
def transformed(mode):
    # Rustup package.rs 1.29.3/4 reviewed permission transformation:
    # keep user rwx; propagate only user read/execute to group and other.
    need(type(mode) is int and 0<=mode<=0o777,'no unsupported tar special permission bits')
    u=mode&0o700;g=(u&0o500)>>3;o=g>>3
    return u|g|o
class MetaBudget:
    def __init__(self):self.total=0
    def charge(self,obj):
        self.total+=len(canon(obj))+16
        need(self.total<=MAX_META,'bounded exact closure metadata, never truncate')

def anchored_dir(path,active):
    # No following a symlink in any ancestor, including the selected root.
    p=P(path);need(p.is_absolute() and str(p)==p.as_posix() and all(x not in ('.','..') for x in p.parts[1:]),'canonical absolute directory')
    fd=os.open('/',DFLAGS)
    try:
        for name in p.parts[1:]:
            active('before_cache_ancestor_open')
            a=os.stat(name,dir_fd=fd,follow_symlinks=False)
            need(kind(a)=='directory','ordinary exact ancestor')
            new=os.open(name,DFLAGS,dir_fd=fd)
            try:
                need(stamp(os.fstat(new))==stamp(a),'anchored nofollow ancestor identity')
            except BaseException:
                os.close(new);raise
            os.close(fd);fd=new
            active('after_cache_ancestor_open')
        return fd
    except BaseException:
        os.close(fd);raise

class CacheRoot:
    def __init__(self,path,active,selected=True):
        self.path=P(path);self.active=active
        need(self.path.is_absolute(),'absolute selected cache path')
        if selected:
            need(self.path.name==SLOT and self.path.parent.name=='toolchains','only declared preexisting stable cache slot')
        self.root=anchored_dir(self.path,active)
        self.root_stat=stamp(os.fstat(self.root))
    def close(self):os.close(self.root)
    def same_root(self):
        fd=anchored_dir(self.path,self.active)
        try:
            need(stamp(os.fstat(fd))==self.root_stat==stamp(os.fstat(self.root)),'selected root path and retained FD unchanged')
        finally:os.close(fd)
    def parent(self,rel):
        parts=relative(rel);fd=os.dup(self.root)
        try:
            for name in parts[:-1]:
                self.active('before_cache_relative_ancestor')
                a=os.stat(name,dir_fd=fd,follow_symlinks=False)
                need(kind(a)=='directory','exact nofollow relative directory')
                b=os.open(name,DFLAGS,dir_fd=fd)
                try:need(stamp(os.fstat(b))==stamp(a),'same relative directory')
                except BaseException:
                    os.close(b);raise
                os.close(fd);fd=b
            return fd,parts[-1]
        except BaseException:
            os.close(fd);raise
    def open_file(self,rel):
        parent,name=self.parent(rel)
        try:
            self.active('before_exact_cache_file_open')
            a=file_stamp(os.stat(name,dir_fd=parent,follow_symlinks=False))
            fd=os.open(name,FFLAGS,dir_fd=parent)
            try:
                need(file_stamp(os.fstat(fd))==a,'exact nofollow cached file identity')
                self.active('after_exact_cache_file_open')
                return parent,name,fd,a
            except BaseException:
                os.close(fd);raise
        except BaseException:
            os.close(parent);raise
    def close_file(self,record):
        parent,name,fd,a=record
        try:
            need(file_stamp(os.fstat(fd))==a and file_stamp(os.stat(name,dir_fd=parent,follow_symlinks=False))==a,'cached file bytes/stat identity unchanged')
        finally:
            os.close(fd);os.close(parent)
    def abort_file(self,record):
        if record is not None:
            os.close(record[2]);os.close(record[0])
    def dir_stat(self,rel):
        parent,name=self.parent(rel)
        try:
            self.active('before_cache_directory_identity')
            a=os.stat(name,dir_fd=parent,follow_symlinks=False);need(kind(a)=='directory','expected installed directory')
            fd=os.open(name,DFLAGS,dir_fd=parent)
            try:
                need(stamp(os.fstat(fd))==stamp(a) and stamp(os.stat(name,dir_fd=parent,follow_symlinks=False))==stamp(a),'exact nofollow cached directory identity')
                return stamp(a)
            finally:os.close(fd)
        finally:os.close(parent)
    def read_file(self,rel,cap=MAX_MEMBER,collect=False):
        record=self.open_file(rel);fd=record[2];a=record[3];h=hashlib.sha256();left=a['size'];data=bytearray() if collect else None
        try:
            need(a['size']<=cap,'bounded exact cached member read')
            while left:
                self.active('before_cache_chunk_read')
                b=os.read(fd,min(CHUNK,left));need(b and len(b)<=left,'truncated exact cached file')
                h.update(b);left-=len(b)
                if collect:data.extend(b)
                self.active('after_cache_chunk_read')
            self.active('before_cache_eof');need(os.read(fd,1)==b'','excess cached file bytes');self.active('after_cache_eof')
            # Closing validates FD and directory entry identity; handle an
            # earlier exception without a second close.
        except BaseException:
            self.abort_file(record);raise
        self.close_file(record)
        return {'bytes':a['size'],'sha256':h.hexdigest(),'stat':a},bytes(data) if collect else None

class ArchiveCompare:
    def __init__(self,cache,pkg,meta):
        self.cache=cache;self.pkg=pkg;self.meta=meta;self.root=COMPONENTS[pkg][0].removesuffix('.tar.xz')
        self.allowed={pkg,INSTALLED[pkg]};self.actual_component=None
        self.root_seen=False;self.component_seen=False;self.wrappers={};self.text={};self.payload_files={};self.payload_dirs={}
        self.current=None
    def header(self,e):
        need(self.current is None and set(e)=={'path','type','mode','size'},'one exact parser entry')
        path=e['path'];parts=relative(path);typ=e['type'];size=e['size'];rawmode=e['mode']
        mode=transformed(rawmode)
        need(parts[0]==self.root and typ in ('regular','directory') and type(size) is int and 0<=size<=MAX_MEMBER
             and (typ!='directory' or size==0),'exact authenticated package root and member type')
        state={'entry':dict(e),'count':0,'hash':hashlib.sha256(),'record':None,'text':None,'mode':mode,'path':None,'what':None}
        self.current=state
        if len(parts)==1:
            need(typ=='directory' and not self.root_seen,'one ordinary installer package wrapper root')
            self.root_seen=True;state['what']='root';return
        need(self.root_seen,'authenticated archive root must precede members')
        item=parts[1]
        if len(parts)==2 and item in WRAPPERS:
            need(typ=='regular' and item not in self.wrappers and size<=MAX_DIRECTIVE,'known bounded noninstalled archive wrapper')
            state['what']='wrapper';state['path']=item
            if item in ('components','rust-installer-version'):state['text']=bytearray()
            return
        need(item in self.allowed and (self.actual_component is None or self.actual_component==item),'exact one authenticated archive component name')
        self.actual_component=item
        if len(parts)==2:
            need(typ=='directory' and not self.component_seen,'single archive component root')
            self.component_seen=True;state['what']='component-root';return
        need(self.component_seen,'authenticated archive component directory precedes payload')
        p='/'.join(parts[2:]);relative(p)
        if p=='manifest.in':
            need(typ=='regular' and 'manifest.in' not in self.text and size<=MAX_DIRECTIVE,'single bounded authenticated manifest.in')
            state['what']='manifest';state['path']=p;state['text']=bytearray();return
        need(p not in BOOKKEEPING and p not in self.payload_dirs and p not in self.payload_files,'payload path unique and no generated bookkeeping collision')
        state['path']=p
        if typ=='directory':
            state['what']='payload-dir';s=self.cache.dir_stat(p)
            need(s['mode']==mode,'exact source-proven installed directory mode')
            state['dir_stat']=s
        else:
            state['what']='payload-file';record=self.cache.open_file(p);state['record']=record
            need(record[3]['size']==size and record[3]['mode']==mode,'exact source-proven installed file size and mode')
    def chunk(self,e,data):
        s=self.current
        need(s is not None and s['entry']==e and e['type']=='regular' and 0<len(data)<=CHUNK and s['count']+len(data)<=e['size'],'bounded exact archive payload chunk')
        s['count']+=len(data);s['hash'].update(data)
        if s['text'] is not None:
            need(len(s['text'])+len(data)<=MAX_DIRECTIVE,'bounded retained authenticated text')
            s['text'].extend(data)
        if s['record'] is not None:
            left=len(data);off=0;fd=s['record'][2]
            while left:
                self.cache.active('before_archive_to_cache_byte_compare')
                b=os.read(fd,left);need(b and len(b)<=left and b==data[off:off+len(b)],'authenticated archive/cache full direct bytes differ')
                off+=len(b);left-=len(b)
                self.cache.active('after_archive_to_cache_byte_compare')
    def end(self,e):
        s=self.current;need(s is not None and s['entry']==e and s['count']==e['size'],'exact complete archive entry')
        try:
            if s['record'] is not None:
                record=s['record']
                # If EOF fails, outer abort still owns the open pair.
                self.cache.active('before_archive_compare_eof');need(os.read(record[2],1)==b'','exact cache EOF');self.cache.active('after_archive_compare_eof')
                s['record']=None;self.cache.close_file(record)
            what=s['what'];p=s['path'];h=s['hash'].hexdigest()
            if what=='payload-file':
                r={'component':self.pkg,'bytes':e['size'],'sha256':h,'raw_tar_mode':e['mode'],'installed_mode':s['mode'],'stat':record[3]}
                self.meta.charge({p:r});self.payload_files[p]=r
            elif what=='payload-dir':
                r={'component':self.pkg,'raw_tar_mode':e['mode'],'installed_mode':s['mode'],'stat':s['dir_stat']}
                self.meta.charge({p:r});self.payload_dirs[p]=r
            elif what=='wrapper':
                r={'bytes':e['size'],'sha256':h,'raw_tar_mode':e['mode']}
                self.meta.charge({p:r});self.wrappers[p]=r
                if s['text'] is not None:self.text[p]=bytes(s['text'])
            elif what=='manifest':
                self.text[p]=bytes(s['text'])
            else:need(what in ('root','component-root'),'known authenticated archive member class')
        except BaseException:
            self.abort();raise
        self.current=None
    def abort(self):
        if self.current is not None:
            r=self.current.get('record')
            if r is not None:self.cache.abort_file(r)
            self.current=None
    def finish(self):
        need(self.current is None and self.root_seen and self.component_seen and self.actual_component in self.allowed,'complete exact authenticated archive structure')
        need({'components','rust-installer-version','install.sh'}<=set(self.wrappers) and set(self.text)=={'components','rust-installer-version','manifest.in'},'exact required installer metadata')
        need(self.text['components']==(self.actual_component+'\n').encode() and self.text['rust-installer-version'].strip()==b'3','exact one archive component and installer v3')
        directives=parse_directives(self.text['manifest.in'])
        ff={p for t,p in directives if t=='file'};dd={p for t,p in directives if t=='dir'}
        need(ff<=set(self.payload_files) and dd<=set(self.payload_dirs),'each authenticated directive exists with correct type')
        structural={a for p in ff|dd for a in ancestors(p)}
        for p in self.payload_files:
            need(int(p in ff)+sum(a in dd for a in ancestors(p))==1,'exact one authenticated directive owns every payload file')
        for p in self.payload_dirs:
            need(p in dd or any(a in dd for a in ancestors(p)) or p in structural,'all payload dirs exact directive or structural ancestors')
        for p in dd:
            need(not any(a in dd for a in ancestors(p)),'no overlapping bulk directory directives')
        # Directory headers must be explicit in the authenticated source.
        # Unknown synthesized parent modes are a HOLD rather than inventing
        # a normalization or silently exempting a directory.
        need(all(set(ancestors(p))<=set(self.payload_dirs) for p in set(self.payload_files)|set(self.payload_dirs)),
             'complete explicit archived payload parent closure')
        path=RUSTLIB+'manifest-'+INSTALLED[self.pkg]
        meta,raw=self.cache.read_file(path,MAX_DIRECTIVE,True)
        need(parse_directives(raw)==directives and raw==self.text['manifest.in'],'actual installed component relative directives and exact manifest bytes')
        need(meta['stat']['mode']&0o111==0,'nonexecutable generated installed manifest')
        proof={'archive_component_name':self.actual_component,'installed_component_name':INSTALLED[self.pkg],
               'installer_version':3,'installer_wrappers':self.wrappers,'archive_manifest_bytes':len(raw),
               'archive_manifest_sha256':digest(raw),'installed_manifest':meta,
               'directive_count':len(directives),'file_directives':len(ff),'directory_directives':len(dd),
               'payload_files':len(self.payload_files),'payload_directories':len(self.payload_dirs)}
        self.meta.charge(proof)
        return self.payload_files,self.payload_dirs,path,meta,proof

def parse_directives(raw):
    need(0<len(raw)<=MAX_DIRECTIVE,'bounded authenticated manifest directive text')
    text=raw.decode('utf-8','strict');lines=text.splitlines()
    need(text=='\n'.join(lines)+'\n' and len(lines)<=MAX_MEMBERS,'exact LF relative manifest')
    rows=[];seen=set()
    for line in lines:
        t,sep,p=line.partition(':')
        need(sep==':' and t in ('file','dir') and p not in seen,'one known file/dir manifest directive')
        relative(p);seen.add(p);rows.append((t,p))
    return rows

def exact_small_under_root(root,rel,cap,active):
    c=CacheRoot(root,active,selected=False)
    try:
        q,b=c.read_file(rel,cap,True);c.same_root();return q,b
    finally:c.close()
def validate_signed_metadata(work,spec,active):
    need(set(spec)==set(COMPONENTS) and P(work).is_absolute(),'exact five fixed component inputs')
    scratch=P(work);fd=anchored_dir(scratch,active)
    try:
        s=os.fstat(fd);need(s.st_uid==os.getuid() and stat.S_IMODE(s.st_mode)==0o700,'owned private work root')
    finally:os.close(fd)
    for k,(fn,n,h,v) in COMPONENTS.items():
        need(spec[k]=={'path':str(scratch/'toolchain-archives'/fn),'bytes':n,'sha256':h,'version':v,'url':BASE+fn},'exact literal signed archive spec')
    path='toolchain-proof/channel-rust-1.100.1.toml';receipt,raw=exact_small_under_root(scratch,path,893976,active)
    need(receipt['bytes']==893976 and receipt['sha256']==MANIFEST_SHA,'exact already authenticated signed official manifest body')
    doc=tomllib.loads(raw.decode('utf-8','strict'))
    need(doc['date']==DATE and doc['manifest-version']=='2','exact signed release manifest')
    selected={}
    # Official Rustup Component config serialization records is_extension;
    # signed manifest parser marks entries in extensions true.
    core=doc['pkg']['rust']['target'][TARGET]
    required={(r['pkg'],r['target']) for r in core['components']}
    extensions={(r['pkg'],r['target']) for r in core['extensions']}
    need(required.isdisjoint(extensions),'signed root components disjoint from extensions')
    for k,(fn,n,h,v) in COMPONENTS.items():
        need(((k,TARGET) in required)^((k,TARGET) in extensions),'exact signed selected root component/extension identity')
        p=doc['pkg'][k];t=p['target'][TARGET]
        need(p['version']==v and t['available'] is True and t['xz_url']==BASE+fn and t['xz_hash']==h,'exact signed selected component')
        selected[k]={'version':v,'xz_url':t['xz_url'],'xz_hash':h,'gzip_url':t['url'],'gzip_hash':t['hash'],'is_extension':(k,TARGET) in extensions}
    return selected,receipt
def validate_bookkeeping(cache,selected,manifest_records,meta):
    book=dict(manifest_records)
    def rd(rel,cap):
        q,b=cache.read_file(rel,cap,True)
        need(q['stat']['mode']&0o111==0,'known generated bookkeeping is nonexecutable')
        book[rel]=q;meta.charge({rel:q});return b
    components=rd(RUSTLIB+'components',65536).decode('utf-8','strict')
    names=components.splitlines()
    need(components=='\n'.join(names)+'\n' and len(names)==len(set(names))==5 and set(names)==set(INSTALLED.values()),'exact registered five installed host component names')
    need(rd(RUSTLIB+'rust-installer-version',1024).strip()==b'3','actual generated installer metadata version')
    # Rustup serializes its parsed distribution manifest. Compare selected
    # exact signed package semantics, never assume generated TOML equals raw.
    installed=tomllib.loads(rd(RUSTLIB+'multirust-channel-manifest.toml',MAX_DIRECTIVE).decode('utf-8','strict'))
    need(installed['date']==DATE and installed['manifest-version']=='2','actual generated installed manifest selected release')
    for k,v in selected.items():
        p=installed['pkg'][k];t=p['target'][TARGET]
        need(p['version']==v['version'] and t['available'] is True and
             t['xz_url']==v['xz_url'] and t['xz_hash']==v['xz_hash'] and
             t['url']==v['gzip_url'] and t['hash']==v['gzip_hash'],'actual selected generated package record agrees signed source')
    conf=tomllib.loads(rd(RUSTLIB+'multirust-config.toml',MAX_DIRECTIVE).decode('utf-8','strict'))
    # Official exact Rustup 1.29.3/4 Config/Component serde schema:
    # config_version string 1; pkg, target, is_extension all serialized.
    need(set(conf)=={'config_version','components'} and conf['config_version']=='1'
         and isinstance(conf['components'],list) and len(conf['components'])==5,'exact generated Rustup config schema')
    cfg_names=set();cfg_extensions={}
    for x in conf['components']:
        need(isinstance(x,dict) and set(x)=={'pkg','target','is_extension'} and x['pkg'] in COMPONENTS and
             x['target']==TARGET and type(x['is_extension']) is bool and x['is_extension'] is selected[x['pkg']]['is_extension'],'exact generated selected component config record')
        need(x['pkg'] not in cfg_names,'no duplicate configured component');cfg_names.add(x['pkg']);cfg_extensions[x['pkg']]=x['is_extension']
    need(cfg_names==set(COMPONENTS) and set(book)==BOOKKEEPING,'exact installed config five and generated bookkeeping roster')
    return book,{'registered_component_names':names,'configured_components':sorted(cfg_names),'configured_component_extension_flags':cfg_extensions,
                 'installed_channel_selected_packages':selected,'generated_config_raw_sha256':book[RUSTLIB+'multirust-config.toml']['sha256'],
                 'no_generated_toml_raw_equality_claim':True}
def exact_inventory(cache,files,dirs,book,rehash):
    # Closed selected toolchain only. No broad user/home scan. All official
    # payload and only the exact Rustup bookkeeping names are allowed.
    need(not (set(files)&set(book)) and not (set(files)&set(dirs)) and not (set(book)&set(dirs)),'disjoint cache record types')
    expect={**{p:('regular',x['stat'],x['sha256']) for p,x in files.items()},
            **{p:('regular',x['stat'],x['sha256']) for p,x in book.items()},
            **{p:('directory',x['stat'],None) for p,x in dirs.items()}}
    need(len(expect)<=MAX_MEMBERS and all(set(ancestors(p))<=set(dirs) for p in expect),'complete selected cache directory closure')
    found=set();bytes_read=0
    def walk(fd,prefix):
        nonlocal bytes_read
        cache.active('before_exact_cache_inventory')
        # Stream directory entries; never follow an unexpected path.
        with os.scandir(fd) as entries:
            for entry in entries:
                name=entry.name;p=prefix+'/'+name if prefix else name;relative(p)
                need(p in expect and p not in found,'unknown or duplicate actual selected cache member')
                found.add(p);want=expect[p]
                cache.active('before_cache_inventory_member')
                current=os.stat(name,dir_fd=fd,follow_symlinks=False)
                need(kind(current)==want[0] and stamp(current)==want[1],'actual exact selected cache type/stat')
                if want[0]=='directory':
                    child=os.open(name,DFLAGS,dir_fd=fd)
                    try:
                        need(stamp(os.fstat(child))==want[1],'exact directory FD')
                        walk(child,p)
                        need(stamp(os.fstat(child))==want[1] and stamp(os.stat(name,dir_fd=fd,follow_symlinks=False))==want[1],'exact directory closure unchanged')
                    finally:os.close(child)
                else:
                    need(current.st_nlink==1,'no unverified hardlink alias')
                    if rehash:
                        r,_=cache.read_file(p)
                        need(r['stat']==want[1] and r['sha256']==want[2],'full frozen installed cache bytes changed')
                        bytes_read+=r['bytes']
                cache.active('after_cache_inventory_member')
        cache.active('after_exact_cache_inventory')
    walk(cache.root,'')
    need(found==set(expect),'complete actual cache inventory without omitted expected files')
    cache.same_root()
    return {'regular_files':len(files)+len(book),'directories':len(dirs),
            'payload_bytes':sum(x['bytes'] for x in files.values()),'bytes_rehashed':bytes_read,
            'exact_whole_selected_slot_no_unlisted_files_or_dirs':True,
            'no_symlink_or_unknown_hardlink_alias':True}
def verify_cache(cache_root,archive_specs,scratch,route_version,active,scan_xz):
    need(ACTIVE,'held source-only comparator; separate exact reviewed activation required')
    need(route_version in RUSTUP_RELEASES and callable(active) and callable(scan_xz),'exact reviewed rustup route and streaming reader')
    selected,signed=validate_signed_metadata(scratch,archive_specs,active)
    cache=CacheRoot(cache_root,active);meta=MetaBudget();budget={'rawBytes':0,'memberCount':0,'payloadBytes':0}
    files={};dirs={};book={};components={};scans={}
    try:
        for pkg,(fn,n,h,v) in COMPONENTS.items():
            active('before_authenticated_component_scan')
            cb=ArchiveCompare(cache,pkg,meta)
            before=dict(budget)
            try:
                proof=scan_xz(P(archive_specs[pkg]['path']),n,h,budget,cb.header,cb.chunk,cb.end,active)
                pf,pd,bp,bm,cm=cb.finish()
            finally:cb.abort()
            need(proof['component']==pkg and proof['archive']['bytes']==n and proof['archive']['sha256']==h and
                 proof['budgetBefore']==before and proof['budgetAfter']==budget and proof['completeSingleXzAndGnuTar'] is True and
                 proof['noExtractionOrInstall'] is True,'exact complete bounded authenticated component archive scan')
            need(not (set(pf)&(set(files)|set(dirs)|set(book))) and not (set(pd)&(set(files)|set(book))) and
                 bp not in files and bp not in dirs and bp not in book,'no overlapping installed payload ownership')
            files.update(pf)
            for p,r in pd.items():
                if p in dirs:
                    q=dirs[p];need(q['stat']==r['stat'] and q['installed_mode']==r['installed_mode'],'shared structural directory exact same installed mode/identity')
                    q['archive_modes'][pkg]=r['raw_tar_mode']
                else:dirs[p]={'stat':r['stat'],'installed_mode':r['installed_mode'],'archive_modes':{pkg:r['raw_tar_mode']}}
                meta.charge({p:dirs[p]})
            book[bp]=bm;components[pkg]=cm;scans[pkg]=proof
            active('after_authenticated_component_scan')
        need(set(components)==set(COMPONENTS) and REQUIRED_BINS<=set(files) and
             all(files[p]['installed_mode']&0o111 for p in REQUIRED_BINS),'complete official compiler/cargo/rustfmt/clippy executables')
        need(any(p.startswith('lib/rustlib/'+TARGET+'/lib/') and p.endswith(('.rlib','.rmeta')) for p in files)
             and any(p.startswith('lib/') and 'librustc_driver' in p for p in files)
             and any(p.startswith('lib/') and 'LLVM' in p for p in files),'actual verified sysroot/compiler driver/LLVM file closure')
        book,book_sem=validate_bookkeeping(cache,selected,book,meta)
        inventory=exact_inventory(cache,files,dirs,book,rehash=False)
        stable={'basis':BASIS,'selected_slot':SLOT,'actual_cache_root':str(cache.path),
                'selected_root_stat':cache.root_stat,'rustup_route_version':route_version,
                'rustup_route_full_source_commit':RUSTUP_RELEASES[route_version],
                'official_signed_manifest_sha256':signed['sha256'],'verified_release_signer':SIGNER,
                'authenticated_component_pins':selected,'file_records':files,'directory_records':dirs,
                'component_metadata':components,'bookkeeping_records':book,'bookkeeping_semantics':book_sem,
                'actual_inventory':inventory,'no_cache_mutation_or_installer':True}
        encoded=canon(stable);need(len(encoded)<=MAX_CLOSURE,'bounded full stable cache closure receipt')
        active('complete_archive_to_cache_closure')
        return {'kind':'ACTUAL_COMPLETE_AUTHENTICATED_FIVE_COMPONENT_CACHE_CLOSURE','basis':BASIS,
                'all_authenticated_runtime_bearing_cache_files_exact':True,'cache_closure':stable,
                'closure_sha256':digest(encoded),'archive_scans':scans,'archive_sweep_budget':dict(budget),
                'actual_metadata_charged_bytes':meta.total,'no_install_or_extraction_or_local_1_101_e5c_performance_claim':True}
    finally:cache.close()
def recheck_cache(cache_root,frozen,active):
    # Re-read every actual selected cache byte and whole namespace, compare
    # strict nonallocation identities to the frozen authenticated snapshot;
    # compact dynamic recheck receipt only, not another duplicate full map.
    need(ACTIVE,'held source-only cache recheck')
    need(frozen['kind']=='ACTUAL_COMPLETE_AUTHENTICATED_FIVE_COMPONENT_CACHE_CLOSURE' and frozen['basis']==BASIS and
         frozen['all_authenticated_runtime_bearing_cache_files_exact'] is True,'exact initially authenticated closure')
    stable=frozen['cache_closure'];b=canon(stable)
    need(len(b)<=MAX_CLOSURE and digest(b)==frozen['closure_sha256'] and stable['basis']==BASIS and stable['selected_slot']==SLOT and
         stable['official_signed_manifest_sha256']==MANIFEST_SHA and set(stable['component_metadata'])==set(COMPONENTS) and
         set(stable['bookkeeping_records'])==BOOKKEEPING,'exact original authenticated closure seal')
    cache=CacheRoot(cache_root,active)
    try:
        need(str(cache.path)==stable['actual_cache_root'] and cache.root_stat==stable['selected_root_stat'],'same exact original cached stable root inode')
        got=exact_inventory(cache,stable['file_records'],stable['directory_records'],stable['bookkeeping_records'],rehash=True)
        old=stable['actual_inventory']
        need({k:v for k,v in got.items() if k!='bytes_rehashed'}=={k:v for k,v in old.items() if k!='bytes_rehashed'}
             and got['bytes_rehashed']==sum(x['bytes'] for x in stable['file_records'].values())+sum(x['bytes'] for x in stable['bookkeeping_records'].values()),
             'complete full actual cache rehash and original namespace')
        active('full_cache_recheck_complete')
        return {'kind':'ACTUAL_FULL_FROZEN_AUTHENTICATED_CACHE_CLOSURE_RECHECK','basis':BASIS,
                'all_authenticated_runtime_bearing_cache_files_exact':True,'closure_sha256':frozen['closure_sha256'],
                'actual_cache_root':str(cache.path),'actual_cache_inventory':got,'source_stamps_unchanged':True,
                'no_cache_mutation_or_installer_or_archive_reread':True}
    finally:cache.close()

if __name__=='__main__':
    raise SystemExit(75)
