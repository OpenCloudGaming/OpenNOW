import socket,sys,threading,time
log=open(sys.argv[1],'ab',0); ls=socket.create_server(('127.0.0.1',0)); print(ls.getsockname()[1],flush=True)
port=ls.getsockname()[1]
RAW={ 'chunked':b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n3;x=y\r\nabc\r\n0A\r\n0123456789\r\n0\r\nt: v\r\n\r\n",
'close':b"HTTP/1.1 200 OK\r\n\r\nuntil",'short':b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nshort",'chunkshort':b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nab",
'badchunk':b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nzz\r\n",'dupsame':b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-length: 2\r\n\r\nab",
'dupdiff':b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\ncontent-length: 3\r\n\r\nabc",'tegzip':b"HTTP/1.1 200 OK\r\ntransfer-encoding: gzip\r\ncontent-length: 1\r\n\r\nabc",
'http10te':b"HTTP/1.0 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1\r\na\r\n0\r\n\r\n",'garbage':b"SSH-2.0-x\r\n\r\n",'empty':b"",'status204':b"HTTP/1.1 204 No\r\ncontent-length: 3\r\n\r\nabc",
'badlen':b"HTTP/1.1 200 OK\r\ncontent-length: 2x\r\n\r\nab",'lf':b"HTTP/1.1 200 OK\ncontent-length: 2\n\nab",'fold':b"HTTP/1.1 200 OK\r\nx: a\r\n b\r\ncontent-length: 2\r\n\r\nab",
'space':b"HTTP/1.1 200 OK\r\nx : a\r\ncontent-length: 2\r\n\r\nab",'one00':b"HTTP/1.1 103 Early\r\nlink: x\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nab",
'neglen':b"HTTP/1.1 200 OK\r\ncontent-length: -2\r\n\r\nab",'pluslen':b"HTTP/1.1 200 OK\r\ncontent-length: +2\r\n\r\nab",'http2ver':b"HTTP/2 200 OK\r\ncontent-length: 2\r\n\r\nab",'nophrase':b"HTTP/1.1 200\r\ncontent-length: 2\r\n\r\nab",
'biglen':b"HTTP/1.1 200 OK\r\ncontent-length: 99999999999999999999999\r\n\r\nab",'status099':b"HTTP/1.1 099 X\r\ncontent-length: 2\r\n\r\nab",'teident':b"HTTP/1.1 200 OK\r\ntransfer-encoding: identity\r\n\r\nab",
'gzipchunk':b"HTTP/1.1 200 OK\r\ntransfer-encoding: gzip, chunked\r\n\r\n1\r\na\r\n0\r\n\r\n",'chunkext':b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1 ;a=\"b\"\r\na\r\n0;x\r\n\r\n",'chunklf':b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1\na\n0\n\n",
'nocolon':b"HTTP/1.1 200 OK\r\nnothing\r\ncontent-length: 2\r\n\r\nab",'latin1':b"HTTP/1.1 200 \xe9\r\nx: \xe9\r\ncontent-length: 1\r\n\r\n\xe9",
'head':b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\n"}
def h(c):
    n=0;buf=b''
    try:
        while True:
            while b'\r\n\r\n' not in buf:
                d=c.recv(65536)
                if not d: return
                buf+=d
            head,buf=buf.split(b'\r\n\r\n',1); n+=1; L=0
            for l in head.split(b'\r\n'):
                if l.lower().startswith(b'content-length:'): L=int(l.split(b':')[1])
            while len(buf)<L: buf+=c.recv(65536)
            body,buf=buf[:L],buf[L:]
            path=head.split(b' ')[1].decode()
            log.write((b'<'+str(n).encode()+b'>'+head+b'\n\n'+body+b'\n----\n').replace(str(port).encode(),b'PORT'))
            def ok(s,hs,b): c.sendall(b"HTTP/1.1 %d X\r\n%scontent-length: %d\r\n\r\n%s"%(s,hs,len(b),b))
            if path.startswith('/r/'): ok(int(path[3:6]),b"location: ../echo?r#f2\r\n",b"moved")
            elif path=='/loop': ok(302,b"location: /loop\r\n",b"")
            elif path=='/away': ok(302,b"location: http://localhost:%d/echo\r\n"%port,b"")
            elif path=='/noloc': ok(302,b"",b"stay")
            elif path=='/scheme': ok(302,b"location: ftp://x/\r\n",b"")
            elif path=='/raw/slowbody': c.sendall(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nab"); time.sleep(3); return
            elif path=='/raw/slowhead': time.sleep(3); return
            elif path.startswith('/raw/'): 
                c.sendall(RAW[path[5:]])
                return
            elif head.startswith(b'CONNECT'): ok(503,b"",b""); return
            else: ok(200,b"",b"got "+body)
    except Exception as e: log.write(repr(e).encode()+b'\n')
    finally: c.close()
while True:
    c,_=ls.accept(); threading.Thread(target=h,args=(c,),daemon=True).start()
