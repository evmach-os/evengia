"""Roda um programa (e os filhos) numa área de trabalho própria do Windows, que o usuário não vê: a janela não
aparece, não toma o foco e não disputa o teclado. Também não faz som: o runtime da Evengia que os filhos abrirem
(EVENGIA_RUNTIME) passa pelo lançador mudo.rs, que o liga com --audio-offline. Um jogo EXPORTADO não aceita essa
opção: abra-o com jogar_exportado.py, que zera os volumes. Um job fecha tudo no fim ou se este processo morrer.
python tools/isolado.py <segundos> <comando...>"""
import ctypes, msvcrt, os, subprocess, sys, tempfile
from ctypes import wintypes as w
u=ctypes.WinDLL('user32',use_last_error=True); k=ctypes.WinDLL('kernel32',use_last_error=True)
u.CreateDesktopW.restype=w.HANDLE; u.CreateDesktopW.argtypes=[w.LPCWSTR,w.LPCWSTR,ctypes.c_void_p,w.DWORD,w.DWORD,ctypes.c_void_p]
k.CreateJobObjectW.restype=w.HANDLE; k.SetInformationJobObject.argtypes=[w.HANDLE,ctypes.c_int,ctypes.c_void_p,w.DWORD]
k.AssignProcessToJobObject.argtypes=[w.HANDLE,w.HANDLE]; k.ResumeThread.argtypes=[w.HANDLE]; k.WaitForSingleObject.argtypes=[w.HANDLE,w.DWORD]
k.GetExitCodeProcess.argtypes=[w.HANDLE,ctypes.POINTER(w.DWORD)]; k.CloseHandle.argtypes=[w.HANDLE]; k.GetStdHandle.restype=w.HANDLE
class SI(ctypes.Structure):
    _fields_=[('cb',w.DWORD),('r',w.LPWSTR),('desktop',w.LPWSTR),('t',w.LPWSTR)]+[(n,w.DWORD) for n in('x','y','xs','ys','xc','yc','fa','flags')]+[('show',w.WORD),('cr2',w.WORD),('lp2',ctypes.c_void_p),('i',w.HANDLE),('o',w.HANDLE),('e',w.HANDLE)]
class PI(ctypes.Structure): _fields_=[('p',w.HANDLE),('t',w.HANDLE),('pid',w.DWORD),('tid',w.DWORD)]
class B(ctypes.Structure): _fields_=[('a',ctypes.c_int64),('b',ctypes.c_int64),('f',w.DWORD),('c',ctypes.c_size_t),('d',ctypes.c_size_t),('n',w.DWORD),('af',ctypes.c_size_t),('pr',w.DWORD),('es',w.DWORD)]
class X(ctypes.Structure): _fields_=[('b',B),('io',ctypes.c_uint64*6),('m',ctypes.c_size_t*4)]
def erro(): raise ctypes.WinError(ctypes.get_last_error())
def mudo():
    """Troca EVENGIA_RUNTIME pelo lançador sem som, compilado uma vez. Sem ele, não abre nada."""
    fonte=os.path.join(os.path.dirname(os.path.abspath(__file__)),'mudo.rs')
    pasta=os.path.join(tempfile.gettempdir(),'evengia-mudo'); exe=os.path.join(pasta,'evengia-runtime.exe')
    os.makedirs(pasta,exist_ok=True)
    if not os.path.exists(exe) or os.path.getmtime(exe)<os.path.getmtime(fonte):
        subprocess.run(['rustc','--edition','2024','-O','-o',exe,fonte],check=True)
    real=os.environ.get('EVENGIA_RUNTIME')
    if real and os.path.abspath(real)!=os.path.abspath(exe): os.environ['EVENGIA_RUNTIME_REAL']=os.path.abspath(real)
    # Sem runtime dito, o lançador falha com aviso: melhor que abrir um jogo com som.
    os.environ['EVENGIA_RUNTIME']=exe
def casa():
    """Pasta de usuário de teste: consentimentos, controles e jogos salvos não vão para a do usuário. O Windows
    ignora APPDATA trocada, mas acha a pasta a partir de USERPROFILE, desde que ela já exista."""
    pasta=os.environ.get('EVENGIA_CASA_DE_TESTE') or os.path.join(tempfile.gettempdir(),'evengia-casa')
    for n in('Roaming','Local'): os.makedirs(os.path.join(pasta,'AppData',n),exist_ok=True)
    real=os.path.expanduser('~')
    os.environ.setdefault('CARGO_HOME',os.path.join(real,'.cargo')); os.environ.setdefault('RUSTUP_HOME',os.path.join(real,'.rustup'))
    os.environ.update(USERPROFILE=pasta,APPDATA=os.path.join(pasta,'AppData','Roaming'),LOCALAPPDATA=os.path.join(pasta,'AppData','Local'))
    # O que a Evengia grava; a pasta de usuário acima cobre os outros programas e versões antigas dela.
    dados=os.path.join(pasta,'dados'); os.makedirs(dados,exist_ok=True); os.environ.setdefault('EVENGIA_DADOS',dados)
def main():
    mudo(); casa()
    limite=float(sys.argv[1]); cmd=subprocess.list2cmdline(sys.argv[2:]); nome=f'evengia-teste-{os.getpid()}'
    d=u.CreateDesktopW(nome,None,None,0,0x10000000,None) or erro()
    j=k.CreateJobObjectW(None,None); x=X(); x.b.f=0x2000
    k.SetInformationJobObject(j,9,ctypes.byref(x),ctypes.sizeof(x)) or erro()
    s=SI(); s.cb=ctypes.sizeof(s); s.desktop=nome; s.flags=0x100
    for f in(1,2): 
        k.SetHandleInformation(w.HANDLE(msvcrt.get_osfhandle(f)),1,1)
    s.o=msvcrt.get_osfhandle(1); s.e=msvcrt.get_osfhandle(2); p=PI()
    k.CreateProcessW(None,ctypes.create_unicode_buffer(cmd),None,None,True,0x4,None,None,ctypes.byref(s),ctypes.byref(p)) or erro()
    k.AssignProcessToJobObject(j,p.p) or erro(); k.ResumeThread(p.t)
    r=k.WaitForSingleObject(p.p,int(limite*1000)); c=w.DWORD(124)
    if r==0: k.GetExitCodeProcess(p.p,ctypes.byref(c))
    else: print('passou do limite: fechado',file=sys.stderr)
    k.CloseHandle(j); sys.exit(c.value)
main()
