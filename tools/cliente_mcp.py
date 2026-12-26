"""Cliente MCP pequeno, só biblioteca padrão. Fica no ar e recebe chamadas por uma porta local.
  python cliente.py servir <porta> <registro.jsonl> stdio <comando...>
  python cliente.py servir <porta> <registro.jsonl> http <url>
  python cliente.py <porta> <ferramenta|metodo/x> [json | @arquivo]
"""
import base64,json,os,queue,socketserver,socket,subprocess,sys,threading,time,urllib.request,urllib.error
PV='2025-06-18'
class Stdio:
    def __init__(s,cmd,log):
        s.p=subprocess.Popen(cmd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=open(log+'.stderr','ab'))
        s.esp={}; s.notas=[]; threading.Thread(target=s.ler,daemon=True).start()
    def ler(s):
        for l in s.p.stdout:
            m=json.loads(l)
            if 'id' in m and 'method' not in m:
                q=s.esp.pop(m['id'],None); q and q.put((m,len(l)))
            else: s.notas.append(m)
        for q in list(s.esp.values()): q.put(({'error':{'message':'servidor fechou o stdout'}},0))
    def pedir(s,m,t):
        q=queue.Queue()
        if 'id' in m: s.esp[m['id']]=q
        s.p.stdin.write((json.dumps(m,ensure_ascii=False)+'\n').encode()); s.p.stdin.flush()
        if 'id' in m:
            try: return q.get(timeout=t)
            except queue.Empty: return {'error':{'message':'sem resposta em %ss'%t}},0
class Http:
    def __init__(s,url): s.url=url; s.sid=None; s.notas=[]
    def pedir(s,m,t):
        h={'Content-Type':'application/json','Accept':'application/json, text/event-stream'}
        if s.sid: h['Mcp-Session-Id']=s.sid; h['MCP-Protocol-Version']=PV
        try:
            r=urllib.request.urlopen(urllib.request.Request(s.url,json.dumps(m).encode(),h),timeout=t)
            s.sid=r.headers.get('Mcp-Session-Id') or s.sid; b=r.read()
        except urllib.error.HTTPError as e: return {'error':{'message':'HTTP %s %s'%(e.code,e.read().decode('utf8','replace'))}},0
        except Exception as e: return {'error':{'message':repr(e)}},0
        if 'id' not in m: return
        if 'event-stream' in (r.headers.get('Content-Type') or ''):
            for l in b.decode().splitlines():
                if l.startswith('data:') and l[5:].strip():
                    x=json.loads(l[5:])
                    if x.get('id')==m['id']: return x,len(b)
        return json.loads(b),len(b)
def servir(porta,log,modo,resto):
    c=Stdio(resto,log) if modo=='stdio' else Http(resto[0]); n=[0]; trava=threading.Lock()
    def rpc(met,par,t=900):
        with trava: n[0]+=1; i=n[0]
        t0=time.time(); r,b=c.pedir({'jsonrpc':'2.0','id':i,'method':met,'params':par},t); ms=int((time.time()-t0)*1000)
        im=0
        for bl in (r.get('result') or {}).get('content') or []:
            if bl.get('type')=='image':
                im+=1; f='%s-%03d-%d.%s'%(log[:-6],i,im,bl['mimeType'].split('/')[1])
                open(f,'wb').write(base64.b64decode(bl['data'])); bl['data']='<'+f+'>'
        with trava: open(log,'a',encoding='utf8').write(json.dumps({'n':i,'metodo':met,'params':par,'ms':ms,'bytes':b,'resposta':r},ensure_ascii=False)+'\n')
        return r,b,ms
    r=rpc('initialize',{'protocolVersion':PV,'capabilities':{},'clientInfo':{'name':'cliente-externo','version':'1'}}); print(json.dumps(r,ensure_ascii=False),flush=True)
    c.pedir({'jsonrpc':'2.0','method':'notifications/initialized'},30)
    class H(socketserver.StreamRequestHandler):
        def handle(s):
            q=json.loads(s.rfile.readline())
            if q['m']=='sair': os._exit(0)
            if q['m']=='notas': a=(c.notas,0,0)
            elif '/' in q['m']: a=rpc(q['m'],q['a'])
            else: a=rpc('tools/call',{'name':q['m'],'arguments':q['a']})
            s.wfile.write((json.dumps(a,ensure_ascii=False)+'\n').encode())
    class T(socketserver.ThreadingTCPServer): daemon_threads=True; allow_reuse_address=True
    T(('127.0.0.1',porta),H).serve_forever()
def chamar(porta,m,a):
    s=socket.create_connection(('127.0.0.1',porta)); s.sendall((json.dumps({'m':m,'a':a})+'\n').encode())
    return json.loads(s.makefile('rb').readline())
if __name__=='__main__':
    sys.stdout.reconfigure(encoding='utf8')
    if sys.argv[1]=='servir': servir(int(sys.argv[2]),sys.argv[3],sys.argv[4],sys.argv[5:])
    else:
        a=sys.argv[3] if len(sys.argv)>3 else '{}'
        if a.startswith('@'): a=open(a[1:],encoding='utf8').read()
        lim=int(os.environ.get('LIM','3500'))
        r,b,ms=chamar(int(sys.argv[1]),sys.argv[2],json.loads(a))
        x=r.get('result',r) if isinstance(r,dict) else r
        if isinstance(x,dict) and 'content' in x:
            t='\n'.join(q.get('text') or q.get('data') or str(q) for q in x['content'])
            print('[%s] %dms %dB %s'%(sys.argv[2],ms,b,'*** ERRO' if x.get('isError') else 'ok')); print(t[:lim]+(' …(%d)'%len(t) if len(t)>lim else ''))
        else: t=json.dumps(x,ensure_ascii=False); print('%dms %dB'%(ms,b)); print(t[:lim])
