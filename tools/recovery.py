"""Interoperability tests. Processes and databases are private to this run."""
import socket, contextlib, os, subprocess, tempfile, time
from pathlib import Path
from live import Client, running, binary

ref=os.environ.get("RR_REFERENCE")
def wait(check):
    deadline=time.monotonic()+10
    while time.monotonic()<deadline:
        if check():return
        time.sleep(0.02)
    raise AssertionError('condition not met')
@contextlib.contextmanager
def original(folder,*options):
    sock=folder/'s'
    p=subprocess.Popen([ref,'--port','0','--unixsocket',str(sock),'--dir',str(folder),'--save','','--logfile',str(folder/'redis.log'),*options],stdout=subprocess.DEVNULL)
    try:
        wait(lambda:sock.exists() or p.poll() is not None)
        assert p.poll() is None
        c=Client(sock)
        try:
            wait(lambda:c("PING")==b"+PONG")
            yield c
        finally:c.close()
    except BaseException:
        print((folder/'redis.log').read_text()[-1500:])
        raise
    finally:
        p.terminate();p.wait(timeout=8)
def seed(c):
    assert c('SET',b'bin\0',b'\xff\r\n'*6000)==b'+OK'
    assert c('HSET','h','age',17,'n',b'')==2
    assert c('RPUSH','l','a','b','a')==3
    assert c('SADD','s',2,1)==2
    assert c('ZADD','z',-3.5,'left',2,'right')==2
    assert c('SET','t',1,'PX',100000)==b'+OK'
    assert c('MULTI')==b'+OK'
    c('SELECT',3);c('SET','key','db3');c('SELECT',0);c('SET','key','db0')
    assert c('EXEC')==[b'+OK']*4
    return c('PEXPIRETIME','t')
def check(c,deadline):
    assert c('GET',b'bin\0')==b'\xff\r\n'*6000
    assert c('HMGET','h','age','n')==[b'17',b'']
    assert c('LRANGE','l',0,-1)==[b'a',b'b',b'a']
    assert set(c('SMEMBERS','s'))=={b'1',b'2'}
    assert c('ZRANGE','z',0,-1,'WITHSCORES')==[b'left',b'-3.5',b'right',b'2']
    assert c('PEXPIRETIME','t')==deadline
    assert c('GET','key')==b'db0'
    c('SELECT',3);assert c('GET','key')==b'db3';c('SELECT',0)
def recover(folder,kind):
    f=folder/('dump.rdb' if kind=='rdb' else 'appendonly.aof')
    with running('--'+kind,f,'--shards','4') as port:
        c=Client(port);deadline=seed(c)
        if kind=='rdb':
            assert c('SAVE')==b'+OK';old=f.stat().st_ino
            assert c('BGSAVE')==b'+Background saving started'
            wait(lambda:f.stat().st_ino!=old)
        c.close()
    with running('--'+kind,f,'--shards','2') as port:
        c=Client(port);check(c,deadline);c.close()
    bad=folder/'broken'
    bad.write_bytes(f.read_bytes()[:-3])
    result=subprocess.run([binary,'--port','0','--'+kind,bad],capture_output=True,timeout=6)
    assert result.returncode!=0 and b'ready' not in result.stdout
    print('PASS Redix restart + truncated file rejection',kind,flush=True)
    if ref:
        checker=Path(ref).with_name('redis-check-'+kind)
        result=subprocess.run([checker,f],capture_output=True)
        assert result.returncode==0,result.stdout[-600:]
        with original(folder,'--appendonly','yes' if kind=='aof' else 'no') as c:check(c,deadline)
        print('PASS Redis checker and Redis load',kind,flush=True)
def replicate(folder):
    with running('--shards', '4') as port:
        c=Client(port);deadline=seed(c)
        with running('--replica-of',str(port),'--shards','2') as follower:
            r=Client(follower);check(r,deadline)
            assert r('SET','x',1).startswith(b'-READONLY')
            assert r('EVAL',"return redis.call('SET','x',1)",0).startswith(b'-READONLY')
            for i in range(20):
                assert c('MSET','x',i,'y',i)==b'+OK'
                pair=r('MGET','x','y')
                assert pair[0]==pair[1]
            wait(lambda:r('GET','x')==b'19')
            assert c('DEL','x')==1
            wait(lambda:r('GET','x') is None)
            r.close()
            print('PASS Redix replica full sync, read-only, live atomic updates and delete',flush=True)
        if ref:
            with original(folder,'--replicaof','127.0.0.1',str(port),'--repl-diskless-load','disabled') as r:
                wait(lambda:r('GET','key')==b'db0');check(r,deadline)
                assert c('MSET','x',50,'y',50)==b'+OK'
                wait(lambda:r('MGET','x','y')==[b'50',b'50'])
                print('PASS Redis as replica of Redix primary',flush=True)
        c.close()
def upstream(folder):
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0))
        port=sock.getsockname()[1]
    with original(folder,'--bind','127.0.0.1','--port',str(port),'--repl-diskless-sync','no') as source:
        deadline=seed(source)
        assert source('RPUSH','packed',-100,70000,81000000,'x'*350)==4
        assert source('SADD','words','one','two')==2
        assert source('SAVE')==b'+OK'
        with running('--rdb',folder/'dump.rdb') as node:
            r=Client(node)
            check(r,deadline)
            assert r('LRANGE','packed',0,-1)==[b'-100',b'70000',b'81000000',b'x'*350]
            assert set(r('SMEMBERS','words'))=={b'one',b'two'}
            r.close()
            print('PASS Redis snapshot to Redix, compact encodings and compressed strings',flush=True)
        with running('--replica-of',str(port)) as node:
            r=Client(node);check(r,deadline)
            assert source('SET','after',123)==b'+OK'
            assert source('WAIT',1,3000)==1
            wait(lambda:r('GET','after')==b'123')
            assert source('CLIENT','KILL','TYPE','replica')==1
            source('DEL','after')
            source('SET','fresh','ok')
            wait(lambda:r('GET','fresh')==b'ok')
            assert r('GET','after') is None
            r.close()
            print('PASS Redis primary to Redix, WAIT acknowledgement and forced reconnect',flush=True)
if __name__=='__main__':
    if ref:
        with tempfile.TemporaryDirectory() as d:upstream(Path(d))
    for kind in ['rdb','aof','replication']:
        with tempfile.TemporaryDirectory() as d:
            if kind=='replication':replicate(Path(d))
            else:recover(Path(d),kind)
