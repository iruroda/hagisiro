import socket,threading,hashlib,base64,struct,json,sys
def frame(op,data,fin=True):
    b=bytes([(0x80 if fin else 0)|op]); n=len(data)
    if n<126: b+=bytes([n])
    elif n<65536: b+=bytes([126])+struct.pack('>H',n)
    else: b+=bytes([127])+struct.pack('>Q',n)
    return b+data
def rd(c,n):
    d=b''
    while len(d)<n:
        x=c.recv(n-len(d))
        if not x: raise EOFError
        d+=x
    return d
def handle(c):
    h=b''
    while not h.endswith(b'\r\n\r\n'): h+=c.recv(1)
    t=h.decode()
    if t.startswith('GET /json/version'):
        body=b'{"Browser":"Chrome/MOCK"}'
        c.sendall(b'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: %d\r\n\r\n'%len(body)+body); c.close(); return
    key=[l.split(': ')[1] for l in t.split('\r\n') if l.lower().startswith('sec-websocket-key')][0]
    acc=base64.b64encode(hashlib.sha1((key+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').encode()).digest()).decode()
    c.sendall(('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: %s\r\n\r\n'%acc).encode())
    try:
        while True:
            hd=rd(c,2); op=hd[0]&0xf; ln=hd[1]&0x7f; assert hd[1]&0x80, 'client frame not masked'
            if ln==126: ln=struct.unpack('>H',rd(c,2))[0]
            elif ln==127: ln=struct.unpack('>Q',rd(c,8))[0]
            m=rd(c,4); d=bytes(b^m[i%4] for i,b in enumerate(rd(c,ln)))
            if op==0xA: continue
            j=json.loads(d.decode()); i=j['id']; meth=j['method']
            if meth=='Close': c.sendall(frame(8,b'')); break
            # 알림(조각 2개) + ping + 응답
            ev=json.dumps({"method":"Page.frameNavigated","params":{}}).encode()
            c.sendall(frame(1,ev[:5],False)+frame(0,ev[5:],True)); c.sendall(frame(9,b'hi'))
            if meth=='Echo': res={"id":i,"result":{"len":len(j['params']['t'])}}
            elif j['params'].get('expression')=='big': res={"id":i,"result":{"value":"x"*70000}}
            else: res={"id":i,"result":{"value":2}}
            c.sendall(frame(1,json.dumps(res,separators=(',',':')).encode()))
    except Exception as e: print('mock err',e,file=sys.stderr)
    c.close()
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1); s.bind(('127.0.0.1',9333)); s.listen(5)
while True:
    c,_=s.accept(); threading.Thread(target=handle,args=(c,),daemon=True).start()
