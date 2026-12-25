import base64,hashlib,socket,struct,sys,threading,time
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
def frame(op,data=b'',fin=1,mask=0,rsv=0,size=None):
    n=len(data) if size is None else size; m=0x80 if mask else 0
    h=bytes([fin<<7|rsv<<4|op])+(bytes([m|n]) if n<126 else bytes([m|126])+struct.pack('>H',n) if n<65536 else bytes([m|127])+struct.pack('>Q',n))
    return h+(b'\0\0\0\0' if mask else b'')+data
F=frame; BYE=F(8,struct.pack('>H',1000)+b'bye')
WS={'text':F(1,b'hi')+BYE,'frag':F(1,b'a',0)+F(0,b'b',0)+F(0,b'c')+BYE,'ping':F(9,b'\1\2')+BYE,'pingfrag':F(1,b'a',0)+F(9,b'x')+F(0,b'b')+BYE,'binary':F(2,b'\0\xff')+BYE,
'len16':F(1,b'x'*300)+BYE,'len64':F(1,b'y'*70000)+BYE,'close':BYE,'closenone':F(8),'closebad':F(8,struct.pack('>H',1005)),'closeone':F(8,b'\1'),'closeutf8':F(8,b'\x03\xe8\xff'),
'masked':F(1,b'hi',mask=1),'rsv':F(1,b'hi',rsv=4),'ctlfrag':F(9,b'',0),'ctlbig':F(9,b'z'*126),'badop':F(3,b'a'),'badctl':F(11,b'a'),'contfirst':F(0,b'a'),'newfrag':F(1,b'a',0)+F(1,b'b'),
'toobig':F(1,b'',size=90000),'toobigfrag':F(1,b'a'*50000,0)+F(0,b'a'*50000),'utf8bad':F(1,b'\xff'),'utf8split':F(1,b'\xc3',0)+F(0,b'\xa9')+BYE,'cut':F(1,b'hi',size=5),'end':b'','afterclose':BYE+F(1,b'late'),'pong':F(10,b'q')+BYE,'empty':F(1)+F(2)+BYE,'early':F(1,b'early')+BYE}
def ws(c,head,buf):
    name=head.split(b'/ws/')[1].split(b'?')[0].decode(); key=[l.split(b': ')[1] for l in head.split(b'\r\n') if l.lower().startswith(b'sec-websocket-key')][0]
    seen=b'WS '+head.replace(key,b'KEY').replace(str(port).encode(),b'PORT')+b'\n\n'
    accept=base64.b64encode(hashlib.sha1(key+b'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest())
    lines={'s403':b'HTTP/1.1 403 No\r\n','s302':b'HTTP/1.1 302 Go\r\nlocation: /x\r\n','s200':b'HTTP/1.1 200 OK\r\n'}.get(name,b'HTTP/1.1 101 Switching\r\n')
    if name!='noupgrade': lines+=b'Upgrade: WebSocket\r\n'
    lines+=b'Connection: keep-alive, Upgrade\r\n' if name=='badconn' else b'Connection: upgrade\r\n'
    lines+=b'Sec-WebSocket-Accept: '+(b'x' if name=='badkey' else accept)+b'\r\n'
    if name!='noproto': lines+=b'Sec-WebSocket-Protocol: '+(b'p3' if name=='wrongproto' else b'p2')+b'\r\n'
    if name=='early': c.sendall(lines+b'\r\n'+WS[name])
    else:
        c.sendall(lines+b'\r\n')
        if name not in WS: log.write(seen+b'\n----\n'); return
        time.sleep(0.02); c.sendall(WS[name])
    if name in('cut','end'): c.shutdown(socket.SHUT_WR)
    c.settimeout(0.5)
    def need(n):
        nonlocal buf
        while len(buf)<n:
            d=c.recv(65536)
            if not d: raise EOFError
            buf+=d
        r,buf=buf[:n],buf[n:]; return r
    try:
        while True:
            a,b=need(2); n=b&127
            if n==126: n=struct.unpack('>H',need(2))[0]
            m=need(4) if b&128 else None; p=need(n)
            seen+=(b'%02x %s %r\n'%(a,b'masked' if m else b'plain',bytes(x^m[i%4] for i,x in enumerate(p)) if m else p))
            if a==0x88: return
    except (EOFError,OSError): pass
    finally: log.write(seen+b'\n----\n')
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
            if b' /ws/' in head: return ws(c,head,buf)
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
