"""Run only inside a new same-uid/GID unprivileged network namespace."""
import json
import os
from pathlib import Path
import socket
import sys

def main():
    if len(sys.argv)<7 or sys.argv[5]!='--':raise ValueError('bad offline wrapper arguments')
    host,uid,gid,proof=sys.argv[1:5];argv=sys.argv[6:]
    own=os.readlink('/proc/self/ns/net');interfaces=sorted(n for _,n in socket.if_nameindex())
    if own==host or interfaces!=['lo'] or (os.getuid(),os.geteuid(),os.getgid(),os.getegid())!=(int(uid),int(uid),int(gid),int(gid)):
        raise ValueError('not an isolated same-user network namespace')
    # Preserve original installation mode; proof creation is outside timers.
    os.umask(0o022)
    payload=(json.dumps({'network_namespace':own,'parent_network_namespace':host,'interfaces':interfaces,'uid':os.getuid(),'gid':os.getgid(),'umask':'0022','argv':argv},sort_keys=True)+'\n').encode()
    if len(payload)>16*1024:raise ValueError('network proof cap exceeded')
    with Path(proof).open('xb') as out:out.write(payload)
    os.execvpe(argv[0],argv,os.environ)
if __name__=='__main__':main()
