#!/usr/bin/env python3
"""PRIVATE inactive verification-only XZ/GNU tar streaming reader.
No install, extraction, archive-supplied execution, network, cache mutation,
or fixture runtime. Final exact separately scoped activation is required.

scan_xz(archive, expected_size, expected_sha, budget, on_header, on_chunk,
        on_end, active): exact known compressed input only. See API manifest.
"""
import hashlib,lzma,os,pathlib,re,stat
ACTIVE=True
CHUNK=1<<20
XZ_MEMLIMIT=256<<20
MAX_RAW=2<<30
MAX_MEMBER=512<<20
MAX_MEMBERS=100_000
MAX_PATH=4096
MAX_PATH_METADATA=32<<20
MAX_COMPRESSED=84_930_740
BUDGET_KEYS=('rawBytes','memberCount','payloadBytes')
# Exact already-reviewed signed manifest and official HEAD sizes. The reader
# accepts only these declared component pairs and still verifies actual bytes.
COMPONENTS={
 'rustc':(84930740,'e8e8f0a79da23a7526aea34f2da59e96ea8f51e4ef5e5a3831f71f41e63a495e'),
 'cargo':(10932160,'f0a81f7ea2e3238e85fadb3b9f5bc03111ed368697a04dd350567f6ed836d638'),
 'rust-std':(31378852,'27c6ff8ce7d6a968dc98c74e0c214a92a1e7b61d7c2b027189040bc649a4bdc1'),
 'clippy-preview':(5352208,'b52b5e99cefde12a46f861c39f335a4fc441e5c56bddf1f4884536ebf29a6fd7'),
 'rustfmt-preview':(2524940,'26c96dbf9253c9be9c340233d91ca9e385095335fd8a97a2698373e188620461'),
}
DIR_FLAGS=os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW|os.O_CLOEXEC
FILE_FLAGS=os.O_RDONLY|os.O_NOFOLLOW|os.O_CLOEXEC

def need(condition,message):
    if not condition:raise RuntimeError(message)

def source_stamp(s):
    return {'dev':s.st_dev,'ino':s.st_ino,'mode':stat.S_IMODE(s.st_mode),'uid':s.st_uid,'gid':s.st_gid,'size':s.st_size,'nlink':s.st_nlink,'mtime_ns':s.st_mtime_ns,'ctime_ns':s.st_ctime_ns}

def directory_stamp(s):return (s.st_dev,s.st_ino,stat.S_IMODE(s.st_mode),s.st_uid,s.st_gid)

def open_path(path,active):
    # Each ancestor is an anchored nofollow FD. The exact private archive
    # directory must preexist, not be a symlink, and be owned mode0700.
    need(path.is_absolute() and path.parts[0]=='/' and len(path.parts)>=3 and all(x not in ('','.','..') for x in path.parts[1:]),'ordinary canonical absolute archive path')
    active('before_archive_path_walk');directory=os.open('/',DIR_FLAGS);chain=[]
    try:
        chain.append(directory_stamp(os.fstat(directory)))
        for item in path.parts[1:-1]:
            active('before_archive_ancestor_open');new=os.open(item,DIR_FLAGS,dir_fd=directory)
            os.close(directory);directory=new;s=os.fstat(directory);need(stat.S_ISDIR(s.st_mode),'ordinary directory ancestor');chain.append(directory_stamp(s));active('after_archive_ancestor_open')
        s=os.fstat(directory);need(s.st_uid==os.getuid() and stat.S_IMODE(s.st_mode)==0o700,'exact private archive directory')
        active('before_archive_file_open');f=os.open(path.name,FILE_FLAGS,dir_fd=directory)
        try:
            a=os.fstat(f);b=os.stat(path.name,dir_fd=directory,follow_symlinks=False)
            need(stat.S_ISREG(a.st_mode) and a.st_uid==os.getuid() and a.st_nlink==1 and stat.S_IMODE(a.st_mode)==0o600 and source_stamp(a)==source_stamp(b),'exact owned private single-link regular archive')
            active('after_archive_file_open')
            return directory,f,tuple(chain),source_stamp(a)
        except BaseException:
            os.close(f);raise
    except BaseException:
        os.close(directory);raise

def validate_budget(b):
    need(type(b) is dict and set(b)==set(BUDGET_KEYS),'exact shared sweep budget schema')
    need(all(type(b[k]) is int and b[k]>=0 for k in BUDGET_KEYS),'nonnegative exact shared sweep counters')
    need(b['rawBytes']<=MAX_RAW and b['payloadBytes']<=b['rawBytes'] and b['memberCount']<=MAX_MEMBERS,'existing shared budget within limits')

def auth_compressed(fd,expected_size,expected_sha,active):
    h=hashlib.sha256();left=expected_size
    while left:
        active('before_auth_compressed_read');data=os.read(fd,min(CHUNK,left));need(data and len(data)<=left,'exact compressed source not truncated');left-=len(data);h.update(data);active('after_auth_compressed_read')
    active('before_auth_compressed_eof');need(os.read(fd,1)==b'' and h.hexdigest()==expected_sha,'exact official compressed SHA and length');active('after_auth_compressed_eof')
    return h.hexdigest()

class XzReader:
    def __init__(self,fd,expected_size,expected_sha,budget,active):
        self.fd=fd;self.left=expected_size;self.expected_sha=expected_sha;self.budget=budget;self.active=active
        self.h=hashlib.sha256();self.decoder=lzma.LZMADecompressor(format=lzma.FORMAT_XZ,memlimit=XZ_MEMLIMIT)
        self.buffer=b'';self.offset=0;self.terminal=False
    def next_output(self):
        if self.terminal:return b''
        while True:
            if self.decoder.eof:
                # Exactly one complete authenticated XZ stream. Reject even
                # zero-byte stream padding/trailing data and concatenation.
                need(self.left==0 and self.decoder.unused_data==b'' and self.h.hexdigest()==self.expected_sha,'exact single XZ stream with no trailing compressed bytes')
                check=self.decoder.check;need(check in (lzma.CHECK_CRC32,lzma.CHECK_CRC64,lzma.CHECK_SHA256) and lzma.is_check_supported(check),'actual verified XZ integrity check required')
                self.active('before_xz_physical_eof');need(os.read(self.fd,1)==b'','no excess compressed bytes');self.active('after_xz_physical_eof');self.terminal=True;return b''
            if self.decoder.needs_input:
                need(self.left>0,'compressed XZ truncated before checked EOF');self.active('before_xz_compressed_read');data=os.read(self.fd,min(CHUNK,self.left));need(data and len(data)<=self.left,'compressed exact bounded read');self.left-=len(data);self.h.update(data);self.active('after_xz_compressed_read')
            else:data=b''
            # Ask for at most 1MiB, and at most one excess byte beyond the
            # remaining hard whole-sweep limit to detect refusal precisely.
            want=min(CHUNK,MAX_RAW-self.budget['rawBytes']+1)
            need(want>0,'raw expanded total cap');self.active('before_xz_decompress');out=self.decoder.decompress(data,max_length=want);self.active('after_xz_decompress')
            need(len(out)<=want and self.budget['rawBytes']+len(out)<=MAX_RAW,'raw decompressed total across sweep cap')
            self.budget['rawBytes']+=len(out)
            if out:return out
            need(self.decoder.eof or self.decoder.needs_input,'XZ decoder made no bounded progress')
    def read_exact(self,n):
        need(type(n) is int and 0<=n<=CHUNK,'exact bounded expanded read size');out=bytearray()
        while len(out)<n:
            if self.offset==len(self.buffer):
                self.buffer=self.next_output();self.offset=0;need(bool(self.buffer),'truncated expanded GNU tar')
            size=min(n-len(out),len(self.buffer)-self.offset);out.extend(self.buffer[self.offset:self.offset+size]);self.offset+=size
        return bytes(out)
    def require_end(self):
        # The official Rust tar builder terminates with two zero headers;
        # no arbitrary data or second TAR is accepted after that endpoint.
        need(self.offset==len(self.buffer),'extra decompressed bytes after two tar end blocks')
        need(self.next_output()==b'' and self.terminal and self.decoder.eof,'exact checked XZ EOF immediately after tar terminator')

def number(buf,label,empty_zero=False):
    # Reject signed/base-256, GNU sparse format or ambiguous octal spelling.
    # Standard octal ASCII with NUL/space padding only; no interior NUL.
    x=buf.rstrip(b'\0 ').lstrip(b' ')
    if not x:
        need(empty_zero,'missing tar numeric field '+label);return 0
    need(re.fullmatch(b'[0-7]+',x) is not None,'invalid octal tar numeric field '+label)
    return int(x,8)

def cfield(buf):
    if b'\0' not in buf:return buf
    text,tail=buf.split(b'\0',1);need(all(b==0 for b in tail),'nonzero tar string tail');return text

def parse_header(h):
    need(len(h)==512 and h!=bytes(512),'nonzero exact tar header')
    # Rust tarballer Header::new_gnu() uses GNU magic, not POSIX/PAX.
    need(h[257:265]==b'ustar  \0','only official GNU tar header format')
    c=number(h[148:156],'checksum');need(c==sum(h[:148])+8*32+sum(h[156:]),'exact unsigned tar header checksum')
    mode=number(h[100:108],'mode');size=number(h[124:136],'size')
    need(0<=mode<=0o177777 and mode&0o7000==0 and 0<=size<=MAX_MEMBER,'ordinary bounded tar member mode/size')
    number(h[108:116],'uid',True);number(h[116:124],'gid',True);number(h[136:148],'mtime',True)
    flag=h[156:157];need(flag in (b'0',b'5',b'L'),'only source-proven regular/directory/GNU long name; no links/special/PAX/sparse')
    name=cfield(h[:100]);need(bool(name),'tar header path present')
    need(cfield(h[157:257])==b'' and number(h[329:337],'devmajor',True)==number(h[337:345],'devminor',True)==0,'no link/device metadata')
    # Ordinary GNU atime/ctime fields may be absent; sparse offsets,
    # long-link/sparse structures and all extended reserved bytes unneeded.
    number(h[345:357],'atime',True);number(h[357:369],'ctime',True)
    need(number(h[369:381],'offset',True)==0 and h[381:483]==bytes(102) and number(h[483:495],'realsize',True)==0 and h[495:512]==bytes(17),'no GNU sparse or unsupported reserved metadata')
    if flag==b'5':need(size==0 and stat.S_IFMT(mode) in (0,stat.S_IFDIR),'ordinary zero-size directory')
    if flag==b'0':need(stat.S_IFMT(mode) in (0,stat.S_IFREG),'ordinary regular file type')
    return name,flag,mode,size

def canonical(raw,is_directory):
    need(isinstance(raw,bytes) and 0<len(raw)<=MAX_PATH,'bounded UTF-8 tar path bytes')
    if is_directory and raw.endswith(b'/'):raw=raw[:-1]
    need(bool(raw) and not raw.startswith(b'/') and not raw.endswith(b'/') and b'\\' not in raw,'relative canonical tar path')
    need(all(p not in (b'',b'.',b'..') for p in raw.split(b'/')) and all(c>=32 and c!=127 for c in raw),'no tar path alias/traversal/control')
    value=raw.decode('utf-8','strict');need(value.isprintable() and len(value.encode('utf-8'))<=MAX_PATH,'canonical printable UTF-8 relative tar path')
    return value

def charge_member(b):
    need(b['memberCount']<MAX_MEMBERS,'whole sweep physical tar header count cap');b['memberCount']+=1

def read_payload(r,b,size):
    # Precheck declared bound, then account actual consumed payload bytes.
    need(0<=size<=MAX_MEMBER and size<=MAX_RAW-b['payloadBytes'],'whole sweep payload cap')
    left=size
    while left:
        k=min(CHUNK,left);data=r.read_exact(k);b['payloadBytes']+=len(data);left-=len(data);yield data

def padding(r,size):
    n=(-size)%512
    need(r.read_exact(n)==bytes(n),'exact zero tar payload padding')

def scan_tar(r,b,on_header,on_chunk,on_end,active):
    absolute_entries=set();metadata=0;pending=None;visible=0;long_count=0
    while True:
        active('before_tar_header');h=r.read_exact(512);active('after_tar_header')
        if h==bytes(512):
            need(pending is None and visible>0 and r.read_exact(512)==bytes(512),'exact two tar end blocks and no orphan GNU long name');r.require_end();break
        charge_member(b);raw,flag,mode,size=parse_header(h)
        if flag==b'L':
            need(pending is None and raw==b'././@LongLink' and 101<size<=MAX_PATH+1,'only ordinary bounded GNU long pathname extension')
            data=b''.join(read_payload(r,b,size));need(len(data)==size and data.endswith(b'\0') and b'\0' not in data[:-1] and len(data[:-1])>100,'exact single NUL GNU long path data')
            pending=data[:-1];padding(r,size);long_count+=1;continue
        if pending is not None:
            # GNU L is authoritative for pathname. Header still carries a
            # truncated prefix from the same raw pathname; it may be split
            # at a UTF-8 boundary, so validate bytes, not a guessed string.
            need(pending.startswith(raw) or (flag==b'5' and pending.rstrip(b'/').startswith(raw.rstrip(b'/'))),'GNU truncated header path consistent with long pathname')
        path=canonical(pending if pending is not None else raw,flag==b'5');pending=None
        need(path not in absolute_entries,'duplicate exact canonical tar path')
        # Charge conservative path metadata before retaining each set item;
        # no unbounded Python set from 100k hostile-length names.
        cost=256+4*len(path.encode('utf-8'));need(metadata+cost<=MAX_PATH_METADATA,'retained tar path metadata cap');metadata+=cost;absolute_entries.add(path)
        entry={'path':path,'type':'directory' if flag==b'5' else 'regular','mode':mode,'size':size};visible+=1
        # A caller cannot mutate the parser's internal member record.
        active('before_tar_header_callback');on_header(dict(entry));active('after_tar_header_callback')
        for chunk in read_payload(r,b,size):
            active('before_tar_chunk_callback');on_chunk(dict(entry),chunk);active('after_tar_chunk_callback')
        padding(r,size);active('before_tar_end_callback');on_end(dict(entry));active('after_tar_end_callback')
    return {'visibleMembers':visible,'gnuLongNameHeaders':long_count,'pathMetadataChargedBytes':metadata}

def scan_xz(archive,expected_size,expected_sha,budget,on_header,on_chunk,on_end,active):
    need(ACTIVE,'held source-only parser; separate reviewed activation required')
    need(type(expected_size) is int and 0<expected_size<=MAX_COMPRESSED and isinstance(expected_sha,str) and re.fullmatch('[0-9a-f]{64}',expected_sha) is not None,'exact expected compressed size and SHA')
    names=[k for k,v in COMPONENTS.items() if v==(expected_size,expected_sha)];need(len(names)==1,'only exact five official signed component inputs')
    validate_budget(budget);need(all(callable(x) for x in (on_header,on_chunk,on_end,active)),'fixed streaming callback API');before=dict(budget);path=pathlib.Path(archive)
    parent,fd,ancestors,ident=open_path(path,active)
    try:
        need(ident['size']==expected_size,'actual compressed size exact');first=auth_compressed(fd,expected_size,expected_sha,active)
        need(source_stamp(os.fstat(fd))==ident==source_stamp(os.stat(path.name,dir_fd=parent,follow_symlinks=False)),'compressed authenticated file unchanged')
        active('before_compressed_rewind');need(os.lseek(fd,0,os.SEEK_SET)==0,'actual authenticated FD rewind');active('after_compressed_rewind')
        r=XzReader(fd,expected_size,expected_sha,budget,active);proof=scan_tar(r,budget,on_header,on_chunk,on_end,active)
        need(r.terminal and r.h.hexdigest()==first==expected_sha and source_stamp(os.fstat(fd))==ident==source_stamp(os.stat(path.name,dir_fd=parent,follow_symlinks=False)),'complete checked stream exact authenticated source unchanged')
        validate_budget(budget);need(proof['visibleMembers']+proof['gnuLongNameHeaders']==budget['memberCount']-before['memberCount'],'physical header count exact')
        # Independently repeat anchored ancestor/file identity read, not a
        # path-string equality or a follow-symlink check.
        p2,f2,a2,i2=open_path(path,active)
        try:need(a2==ancestors and i2==ident,'exact live archive ancestry and stamps preserved')
        finally:os.close(f2);os.close(p2)
        active('archive_scan_complete')
        return {'component':names[0],'archive':{'bytes':expected_size,'sha256':first,'source_stat':ident},'xzIntegrityCheck':r.decoder.check,'budgetBefore':before,'budgetAfter':dict(budget),'budgetDelta':{k:budget[k]-before[k] for k in BUDGET_KEYS},**proof,'completeSingleXzAndGnuTar':True,'noExtractionOrInstall':True}
    finally:
        os.close(fd);os.close(parent)
