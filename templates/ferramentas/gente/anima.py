"""Prende os clipes do protagonista: corpo novo com os mesmos 17 clipes do explorador antigo, refeitos.
blender --background --python anima.py -- <pasta> <nome> [andar trotar correr altura] [guarda=espada|machado|rifle arma=<glb> outras=<glb>,<glb>] [escala=1.3]
Roda depois de humanos.py exportar <nome>.gltf. `guarda` é a postura de quem anda armado; `arma` vai na mão direita, no osso
`arma_mao`, que some nas quedas e dá lugar à arma do jogo. `outras`: o que a pessoa também pode empunhar; cada objeto ganha o
nó `arma_mao_<nome>` e as poses `pega_<nome>` (dedos) e `bracos_<nome>`, que a engine põe por cima do clipe. Ver maos.py."""
import bpy,sys,math,importlib.util,os
from mathutils import Quaternion,Matrix,Vector,Euler
SAIDA=os.path.abspath(sys.argv[sys.argv.index("--")+1]); NOME=sys.argv[sys.argv.index("--")+2]
sp=importlib.util.spec_from_file_location("gm",os.path.join(os.path.dirname(os.path.abspath(__file__)),"..","gerar_modelos.py")); gm=importlib.util.module_from_spec(sp); sp.loader.exec_module(gm)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=f"{SAIDA}/{NOME}.gltf",bone_heuristic="BLENDER")
rig=next(o for o in bpy.data.objects if o.type=="ARMATURE"); vl=bpy.context.view_layer
_x=sys.argv[sys.argv.index("--")+3:]; OP=dict(x.split("=",1) for x in _x if "=" in x); GUARDA=OP.get("guarda"); ESC=float(OP.get("escala",1))
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import maos,json
import numpy as np
objeto=lambda f:os.path.basename(f)[:-4].removeprefix("arma_")
ARQS={objeto(f):f for f in ([OP["arma"]] if "arma" in OP else [])+[f for f in OP.get("outras","").split(",") if f]}; PEGA={}
if ARQS: MAOS={l:maos.da_pessoa(rig,bpy.data.objects[NOME+"_corpo"],l) for l in "lr"}   # no tamanho natural, como os objetos
if ESC!=1: rig.scale*=ESC; vl.update()
_v=[float(x) for x in _x if "=" not in x]   # velocidades de andar, trotar (0 = sem) e correr, e a altura
VEL=dict(zip(("andar","trotar","correr"),_v[:3] or (1.4,3.0,6.0)))
ALT=_v[3] if len(_v)>3 else 1.75   # `altura` do personagem no jogo
DE={"quadril":"pelvis","coluna":"spine_01","peito":"spine_02","cabeca":"head"}
for l,s in (("e","l"),("d","r")): DE|={f"braco_{l}":f"upperarm_{s}",f"antebraco_{l}":f"lowerarm_{s}",f"mao_{l}":f"hand_{s}",f"coxa_{l}":f"thigh_{s}",f"canela_{l}":f"calf_{s}",f"pe_{l}":f"foot_{s}"}
PAI={n:p for n,(p,_) in gm.OSSOS.items()}; ORDEM=list(gm.OSSOS)
R0={b.name:(rig.matrix_world@b.matrix_local) for b in rig.data.bones}
# descanso do corpo antigo: braços e pernas retos para baixo. Aqui: giro que leva cada membro a essa direção
CAB={b.name:(rig.matrix_world@b.matrix_local).translation for b in rig.data.bones}
def reto(a,b,alvo): return (CAB[b]-CAB[a]).normalized().rotation_difference(Vector(alvo).normalized())
BASE={}
for s,x in (("l",1),("r",-1)):
    BASE["upperarm_"+s]=reto("upperarm_"+s,"lowerarm_"+s,(.10*x,0,-1)); BASE["lowerarm_"+s]=reto("lowerarm_"+s,"hand_"+s,(.03*x,-.06,-1))
    # a palma olha para a coxa: a mão gira junto do antebraço
    BASE["hand_"+s]=Quaternion(Vector((0,0,1)),math.radians(-20*x))@BASE["lowerarm_"+s]
    BASE["thigh_"+s]=reto("thigh_"+s,"calf_"+s,(.015*x,0,-1)); BASE["calf_"+s]=reto("calf_"+s,"foot_"+s,(.0,.02,-1))
from mathutils import Matrix as _M
from mathutils.bvhtree import BVHTree
_C=_M(((1,0,0),(0,0,-1),(0,1,0))); corda_=lambda n:maos.CABOS[n].get("r",{}).get("tipo")=="corda"; LADO={n:"l" if corda_(n) else "r" for n in ARQS}; lamina=lambda n:not corda_(n) and "cano" not in maos.CABOS[n]["r"]
def _enc(R,t): return _M.LocRotScale(Vector(t)*ESC,(_M(R)@_C).to_quaternion(),(ESC,)*3)
def encaixe(n,l): return _enc(PEGA[n][l]["R"],PEGA[n][l]["t"])   # objeto (eixos do arquivo) com a mão no descanso
SO_MAO={"hand_","lower","upper"}|{d[:5] for d in maos.DEDOS}|{"thumb","index","pinky","ring_","middl"}
def tronco():
    """O corpo sem os braços, com roupa e mochila: o que a arma e as mãos não podem atravessar. O ombro fica: é onde a coronha apoia."""
    vs=[];fs=[]
    for o in bpy.data.objects:
        if o.type!="MESH" or "_lod" in o.name or not o.name.startswith(NOME) or "low-poly" in o.name or "eye" in o.name or "_arma" in o.name: continue
        gi={g.index for g in o.vertex_groups if g.name[:5] in SO_MAO}; b=len(vs); vs+=[o.matrix_world@v.co for v in o.data.vertices]; braco={v.index for v in o.data.vertices if sum(g.weight for g in v.groups if g.group in gi)>.35 and min((o.matrix_world@v.co-CAB["upperarm_"+l]).length for l in "lr")>.095*ALT/1.75}; fs+=[[b+i for i in p.vertices] for p in o.data.polygons if not any(i in braco for i in p.vertices)]
    return vs,fs
if ARQS: _vs,_fs=tronco(); TRONCO=BVHTree.FromPolygons(_vs,_fs)
_dirs=[Vector(d).normalized() for d in((1,.13,.07),(-1,.21,-.11),(.17,1,.09),(-.12,-1,.19),(.23,-.15,1))]
def fora(p):
    """Distância de `p` ao corpo, m; negativa = dentro (na maioria das direções, sai mais vezes do que entra)."""
    c,n_,_,d=TRONCO.find_nearest(p,.25)
    if c is None: return .25
    if d>.16: return d
    votos=0
    for r_ in _dirs:
        o=p; s=0
        for _ in range(24):
            q,m,_,_=TRONCO.ray_cast(o,r_)
            if q is None: break
            s+=1 if m.dot(r_)>0 else -1; o=q+r_*1e-4
        votos+=s>0
    return -d if votos>2 else d
def amostras(n):
    """Pontos do objeto nos eixos do arquivo."""
    P=[]
    for _,q in maos.solidos(ARQS[n]): P+=list(q[::max(1,len(q)//6)]); a,b=q[q@(q.max(0)-q.min(0))==(q@(q.max(0)-q.min(0))).max()][0],q[q@(q.max(0)-q.min(0))==(q@(q.max(0)-q.min(0))).min()][0]; P+=[a+(b-a)*u for u in(.12,.25,.38,.5,.62,.75,.88)]
    P=np.array(P); return [Vector(p) for p in P[::max(1,len(P)//70)]]
def cerca(P,T):
    """Quantas voltas a malha dá em cada ponto (ângulo sólido): perto de 1 ou mais = dentro, mesmo com aberturas na roupa."""
    s=np.zeros(len(P))
    for k,p in enumerate(P):
        a,b,c=(T[:,i]-p for i in range(3)); A,B,C=(np.linalg.norm(x,axis=1) for x in(a,b,c)); s[k]=np.arctan2(np.einsum("ij,ij->i",a,np.cross(b,c)),A*B*C+(a*b).sum(1)*C+(b*c).sum(1)*A+(c*a).sum(1)*B).sum()/(2*math.pi)
    return s
_partes=[]
def mede_pose(n,todos=None):
    """Na pose atual, a menor distância (m; negativa = dentro) da mão esquerda e do objeto `n` ao tronco, às pernas e à cabeça.
    Com `todos` (lista de objetos): mão esquerda, mão direita e o pior dos objetos."""
    if not _partes:
        for o in bpy.data.objects:
            if o.type!="MESH" or "_lod" in o.name or not o.name.startswith(NOME) or "low-poly" in o.name or "eye" in o.name or "_arma" in o.name: continue
            gi={g.index:g.name for g in o.vertex_groups}; som=lambda v,s:sum(g.weight for g in v.groups if gi[g.group][:5] in s and not gi[g.group].startswith("spine")); braco={v.index for v in o.data.vertices if som(v,SO_MAO)>.35}
            _partes.append((o,[(q[0],q[k],q[k+1]) for f in o.data.polygons if not any(i in braco for i in f.vertices) for q in(tuple(f.vertices),) for k in range(1,len(q)-1)],*([v.index for v in o.data.vertices if (v.co.x>0)==(l=="l") and som(v,SO_MAO-{"lower","upper"})>.6][::7] if o.name.endswith("_corpo") else [] for l in "lr")))
    vl.update(); dep=bpy.context.evaluated_depsgraph_get(); vs=[];fs=[];mao=[];mao_r=[]
    for o,F,m,mr in _partes:
        e=o.evaluated_get(dep); b=len(vs); co=[o.matrix_world@v.co for v in e.data.vertices]; vs+=co; fs+=[(b+x,b+y,b+z) for x,y,z in F]; mao+=[co[i] for i in m]; mao_r+=[co[i] for i in mr]
    arv=BVHTree.FromPolygons(vs,fs); T=np.array(vs)[np.array(fs)]; X=lambda k:rig.matrix_world@rig.pose.bones["hand_"+LADO[k]].matrix@R0["hand_"+LADO[k]].inverted()@encaixe(k,LADO[k]); saida=[]; obj=lambda k:(lambda x:[x@p for p in _am.setdefault(k,amostras(k))])(X(k))
    for P in((mao,obj(n)) if todos is None else (mao,mao_r,*(obj(k) for k in todos))):
        d=np.array([arv.find_nearest(p,.3)[3] or .3 for p in P]); perto=np.flatnonzero(d<.12)
        if len(perto): d[perto]*=np.where(cerca([np.array(P[k]) for k in perto],T)>.6,-1,1)
        saida.append(float(d.min()))
    return saida if todos is None else saida[:2]+[min(saida[2:],default=9)]
def alvo_da_mao(e,l,W): return W@e.inverted()@R0["hand_"+l]
def cotovelo(l,H,polo,S):
    """Cotovelo e dobra do pulso (graus) para a mão `H`, com o cotovelo girado `polo` rad em volta do eixo ombro-mão, a partir de baixo."""
    T=H.translation; L1=(CAB["lowerarm_"+l]-CAB["upperarm_"+l]).length; L2=(CAB["hand_"+l]-CAB["lowerarm_"+l]).length; v=T-S; d=v.length; falta=max(0,d-(L1+L2)*.985); d=min(d,(L1+L2)*.985); d=max(d,abs(L1-L2)*1.05); v.normalize(); c=(L1*L1+d*d-L2*L2)/(2*L1*d); s=math.sqrt(max(0,1-c*c))
    b=Vector((0,0,-1)); b=(b-v*b.dot(v)); b=b.normalized() if b.length>1e-3 else Vector((0,1,0)); E=S+(v*c+Quaternion(v,polo)@b*s)*L1; f=(T-E).normalized(); neutro=(H.to_quaternion()@R0["hand_"+l].to_quaternion().inverted())@(CAB["hand_"+l]-CAB["lowerarm_"+l]).normalized(); return E,math.degrees(f.angle(neutro)),falta
def lugar(e,ref):
    """Objeto no espaço do peito em pé: `e` = (para dentro, à frente, abaixo do ombro; guinada para dentro, subida, tombo)."""
    n,l=ref; x=1 if l=="r" else -1; Z=Quaternion((0,0,1),e[3]*x)
    if lamina(n):   # a lâmina sobe `e[4]` da horizontal, com o fio para a frente e para baixo
        b=Vector((0,-math.cos(e[4]),math.sin(e[4]))); f=Vector((0,-math.sin(e[4]),-math.cos(e[4]))); q=Z@Quaternion(b,e[5])@_M((f,b,f.cross(b))).transposed().to_quaternion()
    else:
        q=Z@Quaternion((1,0,0),-e[4])@Quaternion((0,1,0),e[5]*x)
        if corda_(n): q=q@Quaternion((0,0,1),math.pi)   # o arco do arquivo tem a corda na frente
        q=q@_C.to_quaternion()
    return _M.LocRotScale(CAB["upperarm_"+l]+Vector((e[0]*x,-e[1],-e[2]))*ALT/1.75-q@(Vector(maos.CABOS[n][l]["centro"])*ESC),q,(ESC,)*3)
# (preferência; folga de cada valor: m e rad; distância mínima do objeto ao corpo). porta: pronta, à frente do corpo; mira: no ombro
VIRA=math.radians(24)   # ao mirar arma longa, o peito vira para o lado da coronha e a arma segue apontada para a frente
POSTURA={"porta":((.07,.26,.24,.35,-.25,0),(.05,.05,.06,.30,.25,.30),.03),"mira":((.05,.36,.00,VIRA,0,0),(.03,.05,.03,.015,.015,.10),-.004),"arco":((-.02,.55,.20,-.2,-.10,.30),(.08,.05,.08,.4,.25,.25),.03),
 "uma":((-.02,.34,.24,.05,-.20,0),(.05,.06,.05,.2,.2,.1),.03),"lamina":((-.05,.20,.42,.0,.70,0),(.04,.06,.06,.15,.20,.25),.03),"lanca":((-.09,.20,.38,-.05,.55,0),(.04,.07,.06,.10,.15,.4),.03)}
postura_de=lambda n:"arco" if corda_(n) else "lanca" if n=="lanca" else "lamina" if lamina(n) else "uma" if len(maos.CABOS[n])==1 else "porta"
_am={}
def acha(n,nome,de=None,enc=None,rapido=False):
    """Lugar do objeto e dos cotovelos que menos dobra os pulsos sem encostar no corpo, perto da postura pedida e, com `de`, dos cotovelos dela."""
    pref,solto,folga=POSTURA[nome]; peso=6; enc=enc or {l:encaixe(n,l) for l in PEGA[n]}; ls=[l for l in "rl" if l in enc]; ref=(n,LADO[n]); A=_am.setdefault(n,amostras(n)); A=A[::3] if rapido else A
    PM={l:[Vector(p)*ESC for p in MAOS[l].V[::len(MAOS[l].V)//(8 if rapido else 40)]] for l in ls}; gi={l:R0["hand_"+l].inverted() for l in ls}
    if nome=="mira":   # a chapa da coronha encosta no ombro: a mão fica à frente dele quanto a coronha é comprida
        z=[(q@np.array([0,0,1.])).min() for _,q in maos.solidos(ARQS[n])]; pref=(pref[0],(maos.CABOS[n]["r"]["centro"][2]-min(z))*ESC*1.75/ALT+.075,*pref[2:]); peso=30
    def conta(x,ver=False):
        W=lugar(x[:6],ref); c=sum(((a-b)/s)**2 for a,b,s in zip(x,pref,solto))*peso; m1=min(fora(W@p) for p in A); m2=m3=9
        c+=(max(0,folga+.004-m1)*700)**2; pul={}
        if nome=="porta": c+=sum(30*max(0,abs(v)-.8)**2 for v in x[6:])   # cotovelo caído, não aberto
        if nome in("porta","mira") and "l" in ls: c+=150*max(0,abs(x[6+ls.index("l")])-.35)**2   # mão de apoio por baixo, cotovelo apontando para o chão
        if de: c+=sum(40*(x[6+k]-de[0][l])**2 for k,l in enumerate(ls))
        for k,l in enumerate(ls):
            H=alvo_da_mao(enc[l],l,W); S=CAB["upperarm_"+l]; E,b,f=cotovelo(l,H,x[6+k],S); lado=1 if l=="l" else -1; T=H.translation; pul[l]=round(b)
            c+=b*b/14+max(0,b-22)**2*2+(f*400)**2+(max(0,abs(S.x)*.90-E.x*lado)*200)**2+(max(0,E.z-S.z+(.12 if nome=="mira" else .06))*(110 if nome=="mira" else 60))**2+(max(0,E.y-S.y-.22)*80)**2
            X=H@gi[l]; m=min(fora(X@p) for p in PM[l]); a_=min(fora(E+(T-E)*u)-.040*ESC for u in(.35,.7,1)); m2=min(m2,m); m3=min(m3,a_); c+=(max(0,(.036 if nome!="mira" else .010)-m)*500)**2+(max(0,.004-a_)*400)**2
        return (c,pul,m1,m2,m3) if ver else c
    m=None
    for a in((0,) if rapido else (-.9,0,.9)):
        for b in((0,) if rapido or len(ls)==1 else (-.9,0,.9)):
            x,c=maos.desce(conta,[*pref,a,b],[.03,.03,.03,.12,.12,.12,.3,.3],[(-.25,.25),(.0,.66),(-.1,.55),(-.9,.9),(-.9,1.2),(-.8,.8),(-2,2),(-2,2)],10 if rapido else 60)
            if m is None or c<m[1]: m=(x,c)
    if rapido: return m[1]
    x=[float(v) for v in m[0]]; _,p,m1,m2,m3=conta(x,True); print("POSTURA",NOME,n,nome,[round(v,2) for v in x],"pulso",p,"corpo mm: objeto",round(m1*1e3),"maos",round(m2*1e3),"antebracos",round(m3*1e3)); return dict(zip(ls,x[6:])),lugar(x[:6],ref)
if ARQS:   # o resultado fica guardado enquanto a malha não mudar
    guarda_=f"{SAIDA}/pega-{NOME}.json"; velha=json.load(open(guarda_)) if os.path.exists(guarda_) and os.path.getmtime(guarda_)>os.path.getmtime(f"{SAIDA}/{NOME}.bin") else {}
    so_=os.environ.get("PEGA_SO")   # `arma:lado`: resolve só essa mão, num arquivo à parte, para fazer várias ao mesmo tempo
    for n in ARQS:
        for l in maos.CABOS[n]:
            p_=f"{SAIDA}/pega-{NOME}.{n}-{l}.json"
            if os.path.exists(p_) and not so_: velha.setdefault(n,{})[l]=json.load(open(p_)); os.remove(p_)
    if velha and not so_: json.dump(velha,open(guarda_,"w"))
    for n,f in ARQS.items():
        if set(velha.get(n,{}))!=set(maos.CABOS[n]):
            velha.setdefault(n,{}); memo={}
            for l in sorted(maos.CABOS[n],key=lambda l:l!=LADO[n]):
                if l in velha[n] or (so_ and so_!=f"{n}:{l}"): continue
                memo={}
                def posto(R,t):
                    k=tuple(np.round(R,2).ravel()); 
                    if k not in memo: memo[k]=sum((1.4 if q_=="mira" and "guarda" not in maos.CABOS[n]["r"] else .4)*acha(n,q_,None,{l:_enc(R.tolist(),t.tolist())},True) for q_ in((postura_de(n),"mira") if postura_de(n)=="porta" else (postura_de(n),)) if not(l=="r" and corda_(n)))
                    return memo[k]
                x=maos.pega(MAOS[l],n,maos.solidos(f),posto); velha[n][l]=dict(R=x["R"].tolist(),t=x["t"].tolist(),dedos={k:[float(v) for v in d[0]] for k,d in x["dedos"].items()},folga=maos.confere(MAOS[l],x),palma=[round(v,1) for v in x["palma"]],membrana=round(x["membrana"],1),altura={k:round(v) for k,v in x["altura"].items()},rola=x["rola"],diagonal=x["diagonal"],sobe=x["sobe"])
                json.dump(velha[n][l] if so_ else velha,open(f"{SAIDA}/pega-{NOME}.{n}-{l}.json" if so_ else guarda_,"w")); print("PEGA",NOME,n,l,{k:v for k,v in velha[n][l].items() if k not in("R","t","dedos")},flush=True)
        PEGA[n]=velha[n]
    if so_: sys.exit()
if PEGA:
    vl.objects.active=rig; rig.select_set(True); bpy.ops.object.mode_set(mode="EDIT")
    for k,n in enumerate(PEGA):
        for nome in (["arma_mao"] if k==0 else [])+["arma_mao_"+n]:
            b=rig.data.edit_bones.new(nome); b.parent=rig.data.edit_bones["hand_"+LADO[n]]; b.head=(0,0,0); b.tail=(0,.1/rig.scale.x,0); e=encaixe(n,LADO[n]); b.matrix=rig.matrix_world.inverted()@_M.LocRotScale(e.translation,e.to_quaternion()@Quaternion((math.sqrt(.5),-math.sqrt(.5),0,0)),None); b.length=.1/rig.scale.x
    for n in PEGA:
        if corda_(n): b=rig.data.edit_bones.new("corda"); b.parent=rig.data.edit_bones["hand_r"]; b.head=(0,0,0); b.tail=(0,.1/rig.scale.x,0); b.matrix=rig.matrix_world.inverted()@_M.Translation(encaixe(n,"r")@Vector(maos.CABOS[n]["r"]["centro"])); b.length=.1/rig.scale.x
    for no_ in("segura",*(["afasta"] if len(PEGA)>1 else [])): b=rig.data.edit_bones.new(no_); b.parent=rig.data.edit_bones["pelvis"]; b.head=b.parent.head; b.tail=b.parent.head+Vector((0,.1/rig.scale.x,0))
    bpy.ops.object.mode_set(mode="OBJECT")
    n0=next(iter(PEGA)); antes=set(bpy.data.objects); bpy.ops.import_scene.gltf(filepath=os.path.abspath(ARQS[n0])); novos_=[o for o in bpy.data.objects if o not in antes]; vl.update()
    partes=[o for o in novos_ if o.type=="MESH"]; E=encaixe(n0,LADO[n0])@_C.to_4x4().inverted()
    for o in partes: m=o.matrix_world.copy(); o.parent=None; o.data=o.data.copy(); o.data.transform(rig.matrix_world.inverted()@E@m); o.matrix_basis=_M(); o.parent=rig; o.animation_data_clear()
    [bpy.data.objects.remove(o) for o in novos_ if o not in partes]; bpy.ops.object.select_all(action="DESELECT"); [o.select_set(True) for o in partes]; vl.objects.active=partes[0]
    if len(partes)>1: bpy.ops.object.join()
    o=vl.objects.active; o.name=NOME+"_arma"; [o.vertex_groups.remove(g) for g in o.vertex_groups[:]]; o.vertex_groups.new(name="arma_mao").add(range(len(o.data.vertices)),1,"REPLACE"); o.modifiers.new("Armature","ARMATURE").object=rig
glb=lambda e:Quaternion((e[3],e[0],-e[2],e[1]))   # glTF (Y para cima, +Z frente) para o Blender (Z para cima, -Y frente)
def suave(p,t):
    """Curva periódica por poucos valores: Fourier curto (sem quina entre os quadros)."""
    n=len(p); r=0
    for k in range(0,min(4,n//2)+1):
        a=sum(p[i]*math.cos(2*math.pi*k*i/n) for i in range(n))*2/n; b=sum(p[i]*math.sin(2*math.pi*k*i/n) for i in range(n))*2/n
        if k==0: r+=a/2
        else: r+=a*math.cos(2*math.pi*k*t)+b*math.sin(2*math.pi*k*t)
    return r
# ângulos por fração do ciclo, desde o toque do calcanhar (graus; quadril + = perna à frente, joelho + = dobra, pé + = ponta para baixo)
# passada da simulação (crates/world/src/ext/rigidos/passo.rs: PASSADA, ANDA, APOIO, FROUDE): o clipe tem o mesmo tamanho
def volta(v): return 2*ALT*min(.8,max(.12,.4*(v/(1.4*math.sqrt(ALT/1.75)))**.42))
def corre(v): return min(1,max(0,(v*v/(9.81*.53*ALT)-.35)/.65))
def passo(v):
    """Clipe de deslocamento na velocidade v: de andar (corre 0) a correr."""
    k=corre(v); m=lambda a,b:a+(b-a)*k; f=max(0,min(1,(v-3)/3))   # f: do trote à corrida
    return dict(volta=volta(v),apoio=m(.62,.35),voa=k>.5,alto=m(.975,.982-.012*f),quica=m(-.014,.022+.010*f),sobe=m(.06,.22+.16*f),
      braco=m(20,24+8*f),cot=(m(12,80+4*f),m(16,48)),atras=m(2,10),frente=m(.75,.40),incl=m(3,7+5*f),giro=m(7,9+3*f),bac=m(4,6+3*f),lado=m(.018,.010),bate=m(-16,-6),solta=m(40,48+10*f))
P1=(CAB["thigh_l"]-CAB["calf_l"]).length; P2=(CAB["calf_l"]-CAB["foot_l"]).length; TORN=CAB["foot_l"].z; PONTA=.125*ALT/1.75; ZQ=CAB["thigh_l"].z
def liso(u): u=min(1,max(0,u)); return u*u*(3-2*u)
def perna(c,tt,alt):
    """Coxa, joelho e pé (graus) no instante tt da perna (0 = pisa), com a ponta do pé em velocidade constante no chão."""
    L=c["volta"]; a=c["apoio"]; D=L*a; m0=PONTA+.5*D
    if tt<a:
        u=tt/a; x=m0-D*u; z=0; fi=c["bate"]*(1-liso(u/.22))+c["solta"]*liso((u-.55)/.45)
    else:
        u=(tt-a)/(1-a); v=-L*(1-a); h=(2*u**3-3*u*u+1)*(m0-D)+(u**3-2*u*u+u)*v+(3*u*u-2*u**3)*m0+(u**3-u*u)*v
        x=h; z=c["sobe"]*math.sin(math.pi*u**.72)**1.3; fi=c["solta"]*(1-liso(u/.5))+c["bate"]*liso((u-.5)/.5)
    f=math.radians(fi); ax=x-PONTA*math.cos(f)+TORN*math.sin(f); az=z+PONTA*math.sin(max(f,0))+TORN*math.cos(f)
    dx,dz=ax,alt-az; d=min(math.hypot(dx,dz),(P1+P2)*.997); jo=math.acos(max(-1,min(1,(P1*P1+P2*P2-d*d)/(2*P1*P2)))); jo=math.pi-jo
    b=math.asin(max(-1,min(1,P2*math.sin(jo)/d))); cx=math.atan2(dx,dz)+b
    cx,jo=math.degrees(cx),math.degrees(jo); return cx,jo,fi-(jo-cx)
def ik(ax,h,fi):
    """Ângulos da perna com o tornozelo ax à frente e h abaixo do quadril, sola inclinada fi."""
    d=min(math.hypot(ax,h),(P1+P2)*.997); jo=math.pi-math.acos(max(-1,min(1,(P1*P1+P2*P2-d*d)/(2*P1*P2)))); b=math.asin(max(-1,min(1,P2*math.sin(jo)/d)))
    cx,jo=math.degrees(math.atan2(ax,h)+b),math.degrees(jo); return cx,jo,fi-(jo-cx)
# (instante, quadril desce m, pé sobe m, pé à frente m, sola graus) por perna; tronco; braço (+ trás), abertura, cotovelo
PE=(0,0,.0,0)
_A=(.27,((0,-.05,6),(0,-.05,6)),34,48,8,18); _E=(-.05,((.0,-.04,42),(.0,-.02,46)),5,-85,14,24); _R=(.0,((.17,.12,14),(.10,-.12,34)),9,-112,24,38); _D=(.02,((.05,.10,-2),(.03,-.04,10)),6,-38,44,34); _B=(.19,((0,-.02,0),(0,-.02,0)),24,14,18,26); _P=(.0,((0,0,0),(0,0,0)),0,2,5,12)
SALTOS={"preparar_pulo":((0,_P),(.10,_A)),"pular":((0,_A),(.08,_E),(.26,_R),(.45,_R)),"cair":((0,_R),(.18,_D),(.30,_D)),"aterrissar":((0,_D),(.07,_B),(.28,_P))}
def salto(qs,n=6):
    mix=lambda a,b,u:tuple(mix(x,y,u) for x,y in zip(a,b)) if isinstance(a,tuple) else a+(b-a)*u
    q=[]
    for k,((t0,a),(t1,b)) in enumerate(zip(qs,qs[1:])):
        for i in range(n+(k==len(qs)-2)):
            u=i/n; dq,pes,tr,br,ab,co=mix(a,b,u*u*(3-2*u)); p={"quadril":(tr*.45,0,0),"coluna":(tr*.3,0,0),"peito":(tr*.25,0,0),"cabeca":(-tr*.7,0,0)}
            alt=ZQ*.992-dq
            for (l,x),(sobe,fr,fi) in zip((("e",1),("d",-1)),pes):
                f=math.radians(fi); az=sobe+PONTA*math.sin(max(f,0))+TORN*math.cos(f); cx,jo,pe=ik(fr+PONTA*(1-math.cos(f)),alt-az,fi)
                p[f"coxa_{l}"]=(-cx-tr*.45,0,-2*x); p[f"canela_{l}"]=(jo,0,0); p[f"pe_{l}"]=(pe,0,0)
                p[f"braco_{l}"]=(br,0,-ab*x); p[f"antebraco_{l}"]=(-co,0,0); p[f"mao_{l}"]=(-4,0,0)
            q.append((t0+(t1-t0)*u,(alt-ZQ)/(CAB["pelvis"].z/.95),p,0))
    return q
def ciclo(c,dur,n=32):
    q=[]
    for i in range(n+1):
        t=i/n; s=math.cos(2*math.pi*t); g=c["giro"]*s; bac=c["bac"]*s; i35=c["incl"]*.35
        alt=ZQ*c["alto"]-c["quica"]*math.cos(4*math.pi*(t-c["apoio"]/2))
        p={"quadril":(i35,-bac,0),"coluna":(i35,bac+g*.4,0),"peito":(c["incl"]*.3,g*.6,0),"cabeca":(-c["incl"]*.7,-g*.95,0)}
        for l,tt,x in (("e",t%1,1),("d",(t+.5)%1,-1)):
            cx,jo,pe=perna(c,tt,alt); f=math.cos(2*math.pi*tt)
            p[f"coxa_{l}"]=(-cx-i35,0,-1.5*x); p[f"canela_{l}"]=(jo,0,0); p[f"pe_{l}"]=(pe,0,0)
            p[f"braco_{l}"]=(c["braco"]*f*(1.0 if f>0 else c["frente"])+c["atras"],0,-5*x); p[f"antebraco_{l}"]=(-(c["cot"][0]+c["cot"][1]*(1-f)/2),0,-6*x if c["cot"][0]>40 else 0); p[f"mao_{l}"]=(-4,0,0)
        q.append((dur*t,(alt-ZQ)/(CAB["pelvis"].z/.95),p,c["lado"]*math.sin(2*math.pi*t)))
    return q
def nadar(dur=1.2,n=24):
    """Crawl: braçadas alternadas, tronco rolando, pernada curta de seis batidas, cabeça acima da água."""
    q=[]
    for i in range(n+1):
        t=i/n; rolo=22*math.sin(2*math.pi*t); p={"quadril":(62,0,0),"coluna":(6,-rolo*.5,0),"peito":(2,-rolo*.5,0),"cabeca":(-52,rolo*.6,0)}
        for l,tt,x in (("e",t,1),("d",(t+.5)%1,-1)):
            a=-172+360*tt; volta=max(0,math.sin(2*math.pi*(tt-.52)))    # tt 0: braço estendido à frente; puxa por baixo; volta pelo alto, cotovelo dobrado
            p[f"braco_{l}"]=(a,0,-(10+22*volta)*x); p[f"antebraco_{l}"]=(-(12+30*max(0,math.sin(2*math.pi*tt))+58*volta),0,0); p[f"mao_{l}"]=(0,0,0)
            k=math.sin(2*math.pi*(3*t)+(0 if x>0 else math.pi)); p[f"coxa_{l}"]=(4+11*k,0,-2*x); p[f"canela_{l}"]=(10+10*math.sin(2*math.pi*3*t+(0 if x>0 else math.pi)-1),0,0); p[f"pe_{l}"]=(38,0,0)
        q.append((dur*t,-.10+.012*math.sin(4*math.pi*t),p,0))
    return q
def densa(quadros,n=8):
    """Quadros-chave antigos com aceleração suave entre eles e respiração de quem se move."""
    q=[]
    for a,b in zip(quadros,quadros[1:]):
        for i in range(n):
            u=i/n; q.append((a[0]+(b[0]-a[0])*u,("mistura",a,b,u*u*(3-2*u))))
    return q+[(quadros[-1][0],("mistura",quadros[-1],quadros[-1],0))]
def cru(o,x): return glb(gm.euler(*x.get(o,(0,0,0))))
pele=[o for o in bpy.data.objects if o.type=="MESH" and o.find_armature()]; todas=pele; pele=[o for o in pele if "_lod" not in o.name and "_arma" not in o.name]
rig.animation_data_create()
for b in rig.pose.bones: b.rotation_mode="QUATERNION"
zq=CAB["pelvis"].z/.95; M=rig.matrix_world.to_3x3().normalized()
ABRE=0; ABRE_D=0; VIRA_MAO=(0,0); VIRA_E=(0,0)   # quanto cada braço solto se afasta do corpo e quanto a mão da arma vira (sobe, abre), rad
def aplica(rots,desce,lado,apoia=False):
    """rots: giro local de cada osso no corpo antigo (referencial do mundo) -> pose do corpo novo."""
    G={}
    for o in ORDEM: G[o]=(G[PAI[o]] if PAI[o] else Quaternion())@rots[o]
    alvo={}
    for o,n in DE.items(): alvo[n]=(G[o]@BASE.get(n,Quaternion())@R0[n].to_quaternion())
    alvo["neck_01"]=(G["peito"].slerp(G["cabeca"],.45))@R0["neck_01"].to_quaternion()
    for b in rig.data.bones:   # do pai para o filho
        if b.name not in alvo: continue
        w=alvo[b.name]; p=b.parent
        rel0=(R0[p.name].to_quaternion().inverted()@R0[b.name].to_quaternion()) if p else R0[b.name].to_quaternion(); rel=(alvo[p.name].inverted()@w) if p else w
        rig.pose.bones[b.name].rotation_quaternion=rel0.inverted()@rel
    d=Vector((lado,0,desce*zq)); rig.pose.bones["pelvis"].location=R0["pelvis"].to_3x3().normalized().inverted()@d/rig.matrix_world.to_scale().x
    if apoia: parte(apoia)
    for nm,eixo,a in(("upperarm_l",(0,1,0),-ABRE),("upperarm_r",(0,1,0),ABRE_D),("hand_r",(1,0,0),VIRA_MAO[0]),("hand_r",(0,0,1),VIRA_MAO[1]),("hand_l",(1,0,0),VIRA_E[0]),("hand_l",(0,0,1),VIRA_E[1])):
        if a: vl.update(); b=rig.pose.bones[nm]; w=(rig.matrix_world@b.matrix).to_quaternion(); e_=(rig.matrix_world@rig.pose.bones["spine_02"].matrix).to_quaternion()@R0["spine_02"].to_quaternion().inverted()@Vector(eixo); b.rotation_quaternion=b.rotation_quaternion@(w.inverted()@Quaternion(e_,a)@w)
def rot(v,e,a): return Quaternion(e,a)@v
def dedos(n,lados="lr"):
    """Põe os dedos na pegada de `n` (None = mão solta) nas mãos em `lados`."""
    for l in lados:
        x=PEGA[n].get(l) if n else None
        for f in maos.TODOS:
            T=MAOS[l].cadeia(f,x["dedos"][f]) if x else None; ant=Quaternion()
            for k in(1,2,3):
                nm=f"{f}_0{k}_{l}"; q=Quaternion()
                if T: g=_M(T[k-1][0].tolist()).to_quaternion(); d=R0[nm].to_quaternion(); q=d.inverted()@(ant.inverted()@g)@d; ant=g
                rig.pose.bones[nm].rotation_quaternion=q
def empunha(n,lados,polos,W):
    """Leva os braços em `lados` ao objeto `n`, em `W` no espaço do peito em pé; o peito da pose carrega tudo."""
    vl.update(); w=rig.matrix_world; P=rig.pose.bones; mw=lambda x:(w@P[x].matrix); s=mw("spine_02"); D=_M.LocRotScale(s.translation,s.to_quaternion(),None)@_M.LocRotScale(R0["spine_02"].translation,R0["spine_02"].to_quaternion(),None).inverted()
    for l in lados:
        H=D@alvo_da_mao(encaixe(n,l),l,W if not isinstance(W,dict) else W[l]); S=mw("upperarm_"+l).translation; Dr=D.to_quaternion(); Hp=_M.LocRotScale(Dr.inverted()@H.translation,Dr.inverted()@H.to_quaternion(),None); E,_,_=cotovelo(l,Hp,polos[l],Dr.inverted()@S); E=Dr@E; T=H.translation
        for nm,fi,para in(("upperarm_"+l,"lowerarm_"+l,E),("lowerarm_"+l,"hand_"+l,T)):
            h=mw(nm).translation; g=(mw(fi).translation-h).rotation_difference(para-h); q=g@mw(nm).to_quaternion()
            if nm.startswith("lower"):   # o antebraço leva parte do giro da mão
                f=(para-h).normalized(); rl=R0["lowerarm_"+l].to_quaternion().inverted()@R0["hand_"+l].to_quaternion(); z=H.to_quaternion()@(q@rl).inverted(); v=Vector((z.x,z.y,z.z)).dot(f); a=2*math.atan2(v,z.w); a=(a+math.pi)%(2*math.pi)-math.pi; q=Quaternion(f,a*.65)@q
            pai=P[nm].parent; P[nm].rotation_quaternion=(mw(pai.name).to_quaternion()@(R0[pai.name].to_quaternion().inverted()@R0[nm].to_quaternion())).inverted()@q; vl.update()
        P["hand_"+l].rotation_quaternion=(mw("lowerarm_"+l).to_quaternion()@(R0["lowerarm_"+l].to_quaternion().inverted()@R0["hand_"+l].to_quaternion())).inverted()@H.to_quaternion(); vl.update()
def entre_(a,b,u): return ({l:a[0][l]+(b[0][l]-a[0][l])*u for l in a[0]},a[1].lerp(b[1],u))
if GUARDA:
    POSE={"porta":acha(n0,postura_de(n0))}
    if GUARDA=="rifle": POSE["mira"]=acha(n0,"mira",POSE["porta"]); p_,w_=POSE["mira"]; POSE["recuo"]=(p_,_M.Translation((0,.025*ESC,0))@w_)
def sobe_porta(n,k): return (k[0],_M.Translation(Vector((0,-.012,.024))*ALT/1.75)@k[1]) if postura_de(n)=="porta" else k   # um pouco acima, para agachar sem tocar o joelho
OUTRAS={n:sobe_porta(n,acha(n,postura_de(n))) for n in PEGA if n!=n0} if PEGA else {}
RASCUNHO=bool(os.environ.get("RASCUNHO"))   # só as poses, para foto rápida: sem afastar nado, quedas e pulos
DE_PERTO=("correr","trotar","agachar","preparar_pulo","pular","aterrissar","cair"); perto_=[]   # clipes em que as pernas sobem até as mãos
BR=[f"{o}_{l}" for l in "rl" for o in("upperarm","lowerarm","hand")]
def parte(ap):
    """Braços entre o clipe (0) e a pegada (1)."""
    if not ap: return
    *q,w=ap; P=rig.pose.bones; antes_={b:P[b].rotation_quaternion.copy() for b in BR}; empunha(*q)
    if w<1:
        for b in BR: P[b].rotation_quaternion=antes_[b].slerp(P[b].rotation_quaternion,w)
def chao():
    dep=bpy.context.evaluated_depsgraph_get(); return min((o.matrix_world@v.co).z for o in (x.evaluated_get(dep) for x in pele) for v in o.data.vertices)
FPS=60; bpy.context.scene.render.fps=FPS
velho=gm.clipes(GUARDA); novos={n:ciclo(passo(v),volta(v)/v) for n,v in VEL.items() if v}|{"nadar":nadar()}|{n:salto(q) for n,q in SALTOS.items()}
for n in SALTOS: velho.setdefault(n,(False,velho["pular"][1]))
if "trotar" in novos: velho["trotar"]=(True,velho["andar"][1])
if GUARDA:   # o braço da arma (os dois, no rifle) fica na postura; o outro acompanha o passo
    G_=velho["parado"][1][0][2]; preso=("braco_d","antebraco_d","mao_d")+(("braco_e","antebraco_e") if GUARDA=="rifle" else ())
    for n,qs in novos.items():
        if n!="nadar": [q[2].update({o:G_[o] for o in preso if o in G_}) for q in qs]
for nome,(rep,quadros) in velho.items():
    ac=bpy.data.actions.new(nome); rig.animation_data.action=ac; antes={}
    if nome in novos: lista=[(q[0],{o:cru(o,q[2]) for o in ORDEM},q[1],q[3]) for q in novos[nome]]
    else:
        guarda=velho["parado"][1][0][2]; qs=[(q[0],q[1],q[2] or guarda) for q in quadros]; lista=[]
        for t,(_,a,b,u) in densa(qs,10 if nome=="parado" else 6):
            dz=None if a[1] is None or b[1] is None else a[1]+(b[1]-a[1])*u; lista.append((t,{o:cru(o,a[2]).slerp(cru(o,b[2]),u) for o in ORDEM},dz,0))
    no_chao=nome in("parado","agachar","ferido","apontar","acenar","recarregar","atacar","comemorar","mirar")
    if GUARDA=="rifle" and nome in("mirar","atacar"):
        def perfil_(t,rots):
            a=VIRA*(1 if nome=="mirar" else 1-liso((t-.2)/.25)); z=Quaternion((0,0,1),-a); return rots|{"coluna":z@rots["coluna"],"cabeca":z.inverted()@rots["cabeca"]}
        lista=[(t,perfil_(t,rots),dz,lado) for t,rots,dz,lado in lista]
    livre_=nome in gm.QUEDAS or nome in("nadar","comemorar"); duas=GUARDA=="rifle" and not livre_; esq=nome not in("recarregar","apontar","acenar")
    def ap(t):
        if not GUARDA or livre_: return False
        if not duas:   # arma de uma mão: o golpe é do clipe, com entrada e saída suaves
            w=1 if nome!="atacar" else 1-liso(t/.08) if t<.3 else liso((t-.36)/.19); return n0,("r",),POSE["porta"][0],SOBE@POSE["porta"][1],w
        k=[(0,"mira"),(.04,"recuo"),(.2,"mira"),(.45,"porta")] if nome=="atacar" else [(0,"mira" if nome=="mirar" else "porta")]; a=k[-1]; b=a
        for x,y in zip(k,k[1:]):
            if x[0]<=t<y[0]: a,b=x,y
        u=(t-a[0])/(b[0]-a[0]) if b[0]>a[0] else 0; polos,W=entre_(POSE[a[1]],POSE[b[1]],u)
        if nome=="atacar" and b[1]=="porta": v_=u if a[1]=="mira" else 1; W=_M.Translation(Vector((0,-.16*v_*(1-v_)-.18*v_*v_*(1-v_)-.014*v_*v_,0))+Vector(DESCE)*v_)@W   # a arma desce pela frente do peito
        return n0,("r","l") if esq else ("r",),polos,SOBE@W,1
    ABRE=0; ABRE_D=0; VIRA_MAO=VIRA_E=(0,0); SOBE=_M.Identity(4); solto_=None; BASE_D=0; DESCE=(0,0,0); perto__=nome in DE_PERTO; afasta_=perto__ or nome=="andar" and "pistola" in PEGA   # com a pistola, a esquerda pende solta e o passo a alcança
    if PEGA and not livre_:   # a mão solta e a arma passam por fora do corpo no clipe inteiro: um só ajuste para todos os quadros
        am=[lista[i] for i in sorted({round(k*(len(lista)-1)/11) for k in range(12)})] if not perto__ else lista[::max(1,len(lista)//40)]; piso=.008 if perto__ else .006
        def pior():
            m=[9,9]
            for t,rots,dz,lado in am: aplica(rots,dz or 0,lado,ap(t)); dedos(n0,"r"); dedos(n0 if duas and esq else None,"l"); v=mede_pose(n0) if not perto__ else (lambda v:[v[0],min(v[1:])])(mede_pose(n0,[n0])); m=[min(x) for x in zip(m,v)]
            return m
        a_=pior(); m=a_
        for k in range(1,13):
            m0=m; falta=(m[0]<piso and not(duas and esq),min(m[1],m[0] if duas and esq else 9)<piso and nome not in("atacar","mirar"))
            if not any(falta): break
            if falta[0]: ABRE+=math.radians(3)
            if falta[1]: SOBE=_M.Translation(Vector((0,-.012,.022))*ALT/1.75)@SOBE
            m=pior()
        print("CORPO",NOME,nome,"mao esq e objeto mm: antes",[round(x*1e3) for x in a_],"depois",[round(x*1e3) for x in m],"abre",round(math.degrees(ABRE)),"sobe",[round(x*1e3) for x in SOBE.translation],flush=True)
        if afasta_: perto_+=[(rots,dz or 0,lado,ABRE) for t,rots,dz,lado in am]
        if nome=="atacar" and duas:   # volta do tiro: a arma passa mais longe do peito até nada encostar
            fins=[q for q in lista if q[0]>=.2]
            for DESCE in [(0,0,0)]+[tuple(.012*k*x for x in d) for k in range(1,8) for d in((0,-1,0),(-1,0,0),(0,0,-1),(0,-.7,-.7),(-.7,-.7,0),(-.7,0,-.7),(0,-.7,.7),(0,0,1))]:
                m=9
                for t,rots,dz,lado in fins: aplica(rots,dz or 0,lado,ap(t)); dedos(n0); m=min(m,mede_pose(n0)[1])
                if m>=.012: break
            print("CORPO",NOME,"volta do tiro, objeto mm",round(m*1e3),"desvio",[round(x*1e3) for x in DESCE],flush=True)
    elif PEGA and not RASCUNHO:   # nado, comemoração e quedas: os braços são do clipe; eles se afastam e, na água, a mão da arma vira até nada entrar no corpo
        queda=nome in gm.QUEDAS; solto_=lambda t:liso(t/.35) if queda else 1; fim_=lista[-1][0]; qs_=[(t,rots,dz or 0,lado) for t,rots,dz,lado in lista]; qs_=qs_[::max(1,len(qs_)//40)]+([qs_[-1]] if queda else [])
        qs_=qs_[::max(1,len(qs_)//24)]+([qs_[-1]] if queda else [])
        def regula(t,e,ve,d,v): u=solto_(t); globals().update(ABRE=e,VIRA_E=(ve[0]*u,ve[1]*u),ABRE_D=max(d*u,BASE_D),VIRA_MAO=(v[0]*u,v[1]*u))
        def nota(aj,corta,quais):
            """Pior vão (mão esquerda, mão direita, armas de `quais`); para no primeiro quadro abaixo de `corta`, que passa a ser o primeiro da fila."""
            m=[9,9,9]
            for k,(t,rots,dz,lado) in enumerate(qs_):
                regula(t,*aj); aplica(rots,dz,lado); com=not queda or t<=.05; dedos(n0 if com else None,"r"); dedos(None,"l"); m=[min(x) for x in zip(m,mede_pose(n0,quais if com else []))]
                if any(a<b for a,b in zip(m,corta)): qs_.insert(0,qs_.pop(k)); break
            return m
        g=math.radians; z0=(0,0); a_=nota((0,z0,0,z0),(-9,)*3,list(PEGA)); folga_=.003; arma_=0 if queda else folga_; faltou=[]
        def procura(lado_):
            """O menor afastamento do braço e a menor virada da mão que servem para um lado."""
            quais=[n for n in PEGA if LADO[n]==lado_]; giros=(0,) if queda or not quais else (-45,-30,-15,0,15,30,45); mao=(folga_,-9) if lado_=="l" else (-9,folga_)
            global BASE_D
            for base_d,(_,d,x,z) in ((b_,o_) for b_ in((0,) if lado_=="l" or not queda else (0,4,8,12)) for o_ in sorted((d/5+(abs(x)+abs(z))/12,d,x,z) for d in range(0,61,4) for x in giros for z in giros)):
                BASE_D=g(base_d)
                v=(g(d),(g(x),g(z))); m=nota((*v,0,z0) if lado_=="l" else (0,z0,*v),(*mao,arma_),quais)
                if min(m[0 if lado_=="l" else 1]-folga_,m[2]-arma_)>=0: return v
            faltou.append(lado_); return 0,z0
        LIVRE=(*procura("l"),*procura("r")); m=nota(LIVRE,(-9,)*3,list(PEGA)); e,d=(round(math.degrees(LIVRE[k])) for k in(0,2)); x,z=([round(math.degrees(v)) for v in LIVRE[k]] for k in(1,3)); achou=not faltou
        print("CORPO",NOME,nome,"mao esq, mao dir e armas mm: antes",[round(v*1e3) for v in a_],"depois",[round(v*1e3) for v in m],"abre esq",e,"dir",d,"vira a mao",x,z,"" if achou else "SEM SOLUCAO",flush=True)
    for t,rots,dz,lado in lista:
        if solto_: regula(t,*LIVRE)
        aplica(rots,dz or 0,lado,ap(t)); vl.update()
        if dz is None or (no_chao and nome!="comemorar"):   # o ponto mais baixo encosta no chão: pé não afunda nem flutua
            aplica(rots,(dz or 0)-(chao()-.004)/zq,lado,ap(t)); vl.update()
        if PEGA: dedos(None if nome in gm.QUEDAS and t>.05 else n0,"r"); dedos(n0 if duas and esq else None,"l")
        for b in rig.pose.bones:
            q=b.rotation_quaternion.copy()
            if b.name in antes and antes[b.name].dot(q)<0: q.negate()
            antes[b.name]=q; b.rotation_quaternion=q; b.keyframe_insert("rotation_quaternion",frame=t*FPS)
        rig.pose.bones["pelvis"].keyframe_insert("location",frame=t*FPS)
        if GUARDA: a=rig.pose.bones["segura"]; q_=ap(t); w=max(.001,q_[-1]) if q_ and (esq or not duas) else .001; a.scale=(w,)*3; a.keyframe_insert("scale",frame=t*FPS)
        if "corda" in rig.pose.bones: a=rig.pose.bones["corda"]; a.scale=(1 if q_ and esq and q_[-1]>.5 else .001,)*3; a.keyframe_insert("scale",frame=t*FPS)
        if OUTRAS: a=rig.pose.bones["afasta"]; a.scale=(1 if afasta_ else .001,)*3; a.keyframe_insert("scale",frame=t*FPS)
        if GUARDA: a=rig.pose.bones["arma_mao"]; a.scale=(.001 if nome in gm.QUEDAS and t>.05 else 1,)*3; a.keyframe_insert("scale",frame=t*FPS)
    if nome in("andar","trotar","correr"):   # o ponto mais baixo do ciclo encosta; no ar, sobe
        ys=[]
        for t,rots,dz,lado in lista: aplica(rots,dz,lado); vl.update(); ys.append(chao())
        baixo=min(ys); print("CORRER chao",[round(y,3) for y in ys])
        for t,rots,dz,lado in lista: aplica(rots,dz-(baixo-.004)/zq,lado); rig.pose.bones["pelvis"].keyframe_insert("location",frame=t*FPS)
    if nome in("pular","cair"): vl.update(); print("MAOS",nome,[[round(x,2) for x in (rig.matrix_world@rig.pose.bones["hand_"+s].matrix).translation] for s in "lr"])
    f=(ac.fcurves if hasattr(ac,"fcurves") else [c for l in ac.layers for s in l.strips for g in s.channelbags for c in g.fcurves])
    for c in f:
        for k in c.keyframe_points: k.interpolation="LINEAR"
    tr=rig.animation_data.nla_tracks.new(); tr.name=nome; tr.strips.new(nome,0,ac); rig.animation_data.action=None; tr.mute=True
    print("CLIPE",nome,round(lista[-1][0],2),len(lista))
    if nome in("andar","trotar","correr"):   # confere: a ponta da sola apoiada anda para trás na velocidade do corpo
        rig.animation_data.action=ac; T=lista[-1][0]; c=passo(VEL[nome]); N=40; pt={}
        alvo=Vector((CAB["foot_l"].x,CAB["foot_l"].y-PONTA,0)); ob,iv=min(((o,v.index) for o in pele for v in o.data.vertices),key=lambda a:((a[0].matrix_world@a[0].data.vertices[a[1]].co)-alvo).length)
        for i in range(N+1):
            f=T*FPS*c["apoio"]*i/N; bpy.context.scene.frame_set(int(f),subframe=f%1); e=ob.evaluated_get(bpy.context.evaluated_depsgraph_get()); pt[i]=e.matrix_world@e.data.vertices[iv].co
        y=[p.y for p in pt.values()]; reta=[y[0]+(y[-1]-y[0])*i/N for i in range(N+1)]
        print("PASSADA",nome,"alvo",round(VEL[nome],2),"m/s; pé",round((y[-1]-y[0])/(T*c["apoio"]),2),"m/s; desvio máx cm",round(100*max(abs(a-b) for a,b in zip(y,reta)),1),"altura cm",round(100*min(p.z for p in pt.values()),1),round(100*max(p.z for p in pt.values()),1)); rig.animation_data.action=None
ABRE=0; ABRE_D=0; VIRA_MAO=VIRA_E=(0,0)
def pose_fixa(nome,quadros=(0,2),faixa=True):
    ac=rig.animation_data.action or bpy.data.actions.new(nome); rig.animation_data.action=ac
    for b in rig.pose.bones:
        for fr in quadros: b.keyframe_insert("rotation_quaternion",frame=fr)
    if not faixa: return
    tr=rig.animation_data.nla_tracks.new(); tr.name=nome; tr.strips.new(nome,0,ac); rig.animation_data.action=None; tr.mute=True; print("CLIPE",nome)
def atira(n):
    """Tiro de arco: corpo de perfil, braço do arco estendido para o alvo e a mão da corda no queixo; solta, segura um instante e volta."""
    P=rig.pose.bones; perfil={o:cru(o,{"quadril":(0,-28,0),"coluna":(0,-20,0),"peito":(0,-18,0),"cabeca":(0,60,0),"coxa_e":(-6,14,-5),"coxa_d":(8,-10,6)}) for o in ORDEM}
    aplica(perfil,-.01,0); vl.update(); w=rig.matrix_world; mw=lambda x:w@P[x].matrix; s=mw("spine_02"); D=_M.LocRotScale(s.translation,s.to_quaternion(),None)@_M.LocRotScale(R0["spine_02"].translation,R0["spine_02"].to_quaternion(),None).inverted()
    S=mw("upperarm_l").translation; cb=mw("head"); Hd=cb.to_quaternion()@R0["head"].to_quaternion().inverted(); queixo=cb.translation+Hd@(Vector((-.060,-.118,-.054))*ALT/1.75)   # canto da boca, do lado da corda
    dentro=Vector((0,-1,0)); base_=lugar((0,0,0,0,0,.10),(n,"l")); q=base_.to_quaternion(); c_=lambda l:Vector(maos.CABOS[n][l]["centro"])*ESC; melhor=None
    for alto in(-.06,-.03,0,.03):
        for lat in(-.05,-.02,.01,.04):
            for longe_ in(.50,.54,.57,.60):
                W=_M.LocRotScale(Vector((S.x+lat,S.y-longe_*ALT/1.75,S.z+alto))-q@c_("l"),q,(ESC,)*3)
                for polo in(-.6,0,.6,1.2):
                    E,b,f=cotovelo("l",_M.LocRotScale(D.to_quaternion().inverted()@alvo_da_mao(encaixe(n,"l"),"l",W).translation,D.to_quaternion().inverted()@alvo_da_mao(encaixe(n,"l"),"l",W).to_quaternion(),None),polo,D.to_quaternion().inverted()@S); mira=(W@Vector(maos.CABOS[n]["l"]["centro"])-queixo).normalized(); c=b*b+(f*2e3)**2+(math.degrees(mira.angle(dentro))*2)**2
                    if melhor is None or c<melhor[0]: melhor=(c,W,polo,b)
    _,W,pl,bl=melhor; Wr=_M.Translation(queixo-W@Vector(maos.CABOS[n]["r"]["centro"]))@W; Di=D.inverted(); mr=None; Dr=D.to_quaternion().inverted(); fio=(Wr.to_3x3()@Vector((0,1,0))).normalized(); no_=Wr@Vector(maos.CABOS[n]["r"]["centro"])
    for vira in range(-32,33,8):   # a mão pode girar em volta da corda; o cotovelo fica atrás, na altura do ombro
        W_=_M.Translation(no_)@Quaternion(fio,math.radians(vira)).to_matrix().to_4x4()@_M.Translation(-no_)@Wr
        for polo in np.linspace(-3,3,31):
            H=alvo_da_mao(encaixe(n,"r"),"r",W_); S=mw("upperarm_r").translation; E,b,f=cotovelo("r",_M.LocRotScale(Dr@H.translation,Dr@H.to_quaternion(),None),float(polo),Dr@S); E=D.to_quaternion()@E; c=b*b/4+vira*vira/10+(f*2e3)**2+(max(0,S.z-.03-E.z)*300)**2+(max(0,E.z-S.z-.05)*250)**2+(max(0,no_.y+.25*ALT/1.75-E.y)*130)**2   # no rumo da flecha
            if mr is None or c<mr[0]: mr=(c,float(polo),b,f,W_,vira,E.z-S.z)
    Wr=mr[4]
    print("TIRO",NOME,"pulso l",round(bl),"r",round(mr[2]),"falta mm",round(mr[3]*1e3),"giro na corda",mr[5],"cotovelo acima do ombro mm",round(mr[6]*1e3)); polos={"l":pl,"r":mr[1]}; ch=None
    porta=acha(n,"arco")
    for t,u,preso in((0,1,1),(.05,1,1),(.08,1,0),(.32,1,0),(.37,.8,0),(.42,.6,0),(.46,.45,0),(.50,.3,0),(.55,.12,0),(.60,0,1)):
        rots={o:cru(o,neutra).slerp(perfil[o],u) for o in ORDEM}; aplica(rots,0,0); vl.update()
        if ch is None: ch=0
        aplica(rots,-(chao()-.004)/zq,0); vl.update()
        if 0<u<1: W_={"l":Di@W,"r":Di@Wr}; empunha(n,["l","r"],{l:polos[l]*u+porta[0][l]*(1-u) for l in "lr"},{l:_M.Translation(Vector((0,-.40*u*(1-u),-.12*u*(1-u))))@W_[l].lerp(porta[1],1-u) for l in "lr"})   # passa por fora do rosto
        elif u: empunha(n,["l","r"],polos,{"l":Di@W,"r":Di@(_M.Translation(Vector((-.03,.05,-.01))*(1-preso))@Wr)})
        else: empunha(n,["l","r"],*porta)
        dedos(n); fr=t*FPS; pose_fixa("atirar_arco",(fr,),False); P["pelvis"].keyframe_insert("location",frame=fr)
        for b,v in(("segura",.001),("afasta",.001),("corda",1 if preso and u else .001),("arma_mao",1)): P[b].scale=(v,)*3; P[b].keyframe_insert("scale",frame=fr)
    pose_fixa("atirar_arco",(fr,)); 
    for b in("segura","corda","afasta"): P[b].scale=(1,1,1)
if PEGA:
    neutra=gm.clipes("espada" if GUARDA=="rifle" else GUARDA)["parado"][1][0][2]; livre=gm.clipes(None)["parado"][1][0][2]; base=lambda:aplica({o:cru(o,neutra|{k:livre[k] for k in("braco_e","antebraco_e")}) for o in ORDEM},0,0)
    base(); dedos(None); pose_fixa("pega_vazia"); base(); dedos(None); aplica({o:cru(o,livre) for o in ORDEM},0,0); pose_fixa("bracos_vazia")
    for n in PEGA:
        if n==n0: continue
        base(); dedos(n); pose_fixa("pega_"+n); k=OUTRAS[n]; empunha(n,[l for l in "rl" if l in PEGA[n]],*k); pose_fixa("bracos_"+n)
        ls_=[l for l in "rl" if l in PEGA[n]]; livre_e=n=="pistola"; so_d=not livre_e and ls_==["r"]; x_=0 if len(ls_)>1 else -.010; achou=None; prim=None
        neutra_={b:rig.pose.bones[b].rotation_quaternion.copy() for b in BR}
        for k_ in range(0,1 if RASCUNHO else 17):   # correndo, agachando e pulando: a pose mais perto da de `parado` que não toca as pernas
            W_=_M.Translation(Vector((x_,-.010,.018))*k_*ALT/1.75)@k[1]; m=9
            for i_,(rots,dz,lado,e) in enumerate(perto_):
                ABRE=e if so_d else 0; aplica(rots,dz,lado)
                if livre_e:
                    for b in BR[3:]: rig.pose.bones[b].rotation_quaternion=neutra_[b]
                empunha(n,ls_,k[0],W_)
                if livre_e and k_: ABRE_=math.radians(2.5*k_); vl.update(); b=rig.pose.bones["upperarm_l"]; w=(rig.matrix_world@b.matrix).to_quaternion(); e_=(rig.matrix_world@rig.pose.bones["spine_02"].matrix).to_quaternion()@R0["spine_02"].to_quaternion().inverted()@Vector((0,1,0)); b.rotation_quaternion=b.rotation_quaternion@(w.inverted()@Quaternion(e_,-ABRE_)@w)
                dedos(n); v=mede_pose(n0,[n]); m=min(m,*(v[1:] if so_d else v))
                if m<.004: perto_.insert(0,perto_.pop(i_)); break
            if prim is None: prim=m
            if m>=.004: achou=k_; break
        ABRE=0; print("CORPO",NOME,"bracos_"+n,"de perto mm: antes",round(prim*1e3),"depois",round(m*1e3),"passos",k_,"" if achou is not None else "SEM SOLUCAO",flush=True)
        if achou:
            guarda_br={b:rig.pose.bones[b].rotation_quaternion.copy() for b in BR}; base(); dedos(n)
            for b in BR: rig.pose.bones[b].rotation_quaternion=guarda_br[b]
            pose_fixa(f"bracos_{n}_longe")
        if corda_(n): atira(n)
    vl.update()
bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{NOME}-anim.gltf",export_format="GLTF_SEPARATE",export_texture_dir="tex",export_animations=True,export_animation_mode="NLA_TRACKS",export_force_sampling=True,export_yup=True,export_optimize_animation_size=True)
if os.environ.get("SEMFOTO"): sys.exit()
for o in todas: o.hide_render="_lod" in o.name
# folha de fotos: de costas em terceira pessoa e de lado
sc=bpy.context.scene; cam=bpy.data.objects.new("c",bpy.data.cameras.new("c")); sc.collection.objects.link(cam); sc.camera=cam; cam.data.lens=50
sol=bpy.data.objects.new("s",bpy.data.lights.new("s","SUN")); sol.data.energy=3; sol.rotation_euler=(.8,.2,2.6); sc.collection.objects.link(sol)
w=bpy.data.worlds.new("w"); sc.world=w; w.use_nodes=True; w.node_tree.nodes["Background"].inputs[0].default_value=(.55,.60,.66,1); w.node_tree.nodes["Background"].inputs[1].default_value=.8
bpy.ops.mesh.primitive_plane_add(size=30); sc.render.engine="BLENDER_EEVEE"; sc.render.resolution_x=300; sc.render.resolution_y=360
for nome in ("parado",*(["mirar"] if GUARDA=="rifle" else []),"atacar","andar",*(["trotar"] if "trotar" in novos else []),"correr","preparar_pulo","pular","cair","aterrissar","nadar","agachar","morrer"):
    for tr in rig.animation_data.nla_tracks: tr.mute=tr.name!=nome
    fim=(novos[nome][-1][0] if nome in novos else velho[nome][1][-1][0])
    for k in range(6):
        sc.frame_set(fim*FPS*k/6 if 0 else int(round(fim*FPS*k/6))) if nome!="morrer" else sc.frame_set(int(round(fim*FPS*k/5)))
        for v,(p) in {"costas":(1.3,4.2,1.9),"lado":(4.4,0,1.2)}.items():
            cam.location=p; cam.rotation_euler=(Vector((0,0,.9))-Vector(p)).to_track_quat("-Z","Y").to_euler(); sc.render.filepath=f"{SAIDA}/q/{NOME}-{nome}-{v}-{k}.png"; bpy.ops.render.render(write_still=True)
print("FIM ANIMA")
