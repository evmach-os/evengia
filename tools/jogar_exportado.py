"""Joga um jogo exportado pelo teclado, mandando as teclas só para a janela dele (WM_KEYDOWN/UP), sem foco.
Joga uma cópia com id de teste e volumes em zero: não faz som nem mexe nas opções e nos saves do usuário.
Rode dentro de tools/isolado.py: python tools/jogar_exportado.py <exe> <roteiro.json> <pasta dos prints>"""
import atexit,ctypes,json,re,shutil,subprocess,sys,tempfile,time,os
from ctypes import wintypes as w
from PIL import Image
u=ctypes.WinDLL('user32',use_last_error=True); g=ctypes.WinDLL('gdi32')
for f in('GetDC','GetWindowDC'): getattr(u,f).restype=w.HANDLE; getattr(u,f).argtypes=[w.HANDLE]
u.PrintWindow.argtypes=[w.HANDLE,w.HANDLE,w.UINT]; u.ReleaseDC.argtypes=[w.HANDLE,w.HANDLE]
g.CreateCompatibleDC.restype=g.CreateCompatibleBitmap.restype=g.SelectObject.restype=w.HANDLE
g.CreateCompatibleDC.argtypes=[w.HANDLE]; g.CreateCompatibleBitmap.argtypes=[w.HANDLE,ctypes.c_int,ctypes.c_int]; g.SelectObject.argtypes=[w.HANDLE,w.HANDLE]
g.GetDIBits.argtypes=[w.HANDLE,w.HANDLE,w.UINT,w.UINT,ctypes.c_void_p,ctypes.c_void_p,w.UINT]
u.PostMessageW.argtypes=[w.HWND,w.UINT,w.WPARAM,w.LPARAM]
exe,rot,pasta=sys.argv[1:4]; os.makedirs(pasta,exist_ok=True)
VK={'enter':0x0D,'esc':0x1B,'espaco':0x20,'e':0x45}; VK.update({c:ord(c.upper()) for c in 'wasd'})
# Cópia muda: o jogo exportado não aceita --audio-offline.
copia=os.path.join(tempfile.mkdtemp(prefix='evengia-exportado-'),'jogo'); shutil.copytree(os.path.dirname(exe),copia)
id_teste=f'teste-isolado-{os.getpid()}'; ron=os.path.join(copia,'jogo.ron'); t=open(ron,encoding='utf-8').read()
t,n=re.subn(r'\bid: "[^"]*"',f'id: "{id_teste}"',t); assert n==1,'jogo.ron sem id'
open(ron,'w',encoding='utf-8').write(t)
opcoes=os.path.join(os.environ['APPDATA'],'Evengia',id_teste); os.makedirs(opcoes)
open(os.path.join(opcoes,'opcoes.ron'),'w').write('(volumes: (master: 0.0, musica: 0.0, efeitos: 0.0, vozes: 0.0, interface: 0.0))')
exe=os.path.join(copia,os.path.basename(exe))
def limpar():
    p.kill(); p.wait(10); shutil.rmtree(os.path.dirname(copia),ignore_errors=True); shutil.rmtree(opcoes,ignore_errors=True)
atexit.register(limpar)
p=subprocess.Popen([exe,'--janela','1280x720'],cwd=os.path.dirname(exe))
def janela():
    a=[]
    @ctypes.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
    def v(h,_):
        q=w.DWORD(); u.GetWindowThreadProcessId(h,ctypes.byref(q))
        r=w.RECT(); u.GetClientRect(h,ctypes.byref(r))
        if q.value==p.pid and u.IsWindowVisible(h) and r.right>=640: a.append(h)
        return True
    u.EnumWindows(v,0); return a[0] if a else None
for _ in range(120):
    h=janela()
    if h: break
    time.sleep(.5)
assert h,'sem janela'
def tecla(t,desce):
    v=VK[t]; sc=u.MapVirtualKeyW(v,0); u.PostMessageW(h,0x100 if desce else 0x101,v,1|sc<<16|(0 if desce else 0xC0000000))
def tira(nome):
    r=w.RECT(); u.GetClientRect(h,ctypes.byref(r)); L,A=r.right,r.bottom; d=u.GetDC(h); m=g.CreateCompatibleDC(d); b=g.CreateCompatibleBitmap(d,L,A); g.SelectObject(m,b)
    u.PrintWindow(h,m,3)
    class I(ctypes.Structure): _fields_=[('s',w.DWORD),('l',w.LONG),('a',w.LONG),('p',w.WORD),('b',w.WORD),('c',w.DWORD),('t',w.DWORD),('x',w.LONG),('y',w.LONG),('u',w.DWORD),('i',w.DWORD)]
    i=I(40,L,-A,1,32,0,0,0,0,0,0); buf=ctypes.create_string_buffer(L*A*4); g.GetDIBits(m,b,0,A,buf,ctypes.byref(i),0)
    im=Image.frombuffer('RGB',(L,A),buf,'raw','BGRX',0,1); im.save(f'{pasta}/{nome}.png'); print(nome,im.size,im.getextrema(),flush=True)
time.sleep(8); tira('menu')
for x in json.load(open(rot,encoding='utf-8'))['passos']:
    if 'menu' in x: tecla('enter',1); time.sleep(.1); tecla('enter',0); time.sleep(6)
    elif 'print' in x and x['print']!='menu': tira(x['print'])
    elif 'esperar' in x: time.sleep(.4)
    elif 'entrada' in x:
        t=x['entrada'].get('teclas',[]); [tecla(c,1) for c in t]; time.sleep(x['entrada'].get('quadros',1)/60); [tecla(c,0) for c in t]; time.sleep(.05)
time.sleep(3); tira('fim'); print('vivo',p.poll() is None); p.kill()
