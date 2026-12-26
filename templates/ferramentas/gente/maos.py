"""Pegada das mãos: fecha os dedos em volta do cabo de verdade de cada objeto e mede o encosto de cada falange.

O objeto vem do GLB dele (sólidos convexos). A mão é a malha da pessoa, com os ossos dos dedos; tudo no descanso dela, em
metros. `resolve` devolve onde o objeto fica em relação à mão, os giros dos dedos e as medidas."""
import json,math,struct
import numpy as np

DEDOS=("index","middle","ring","pinky"); TODOS=DEDOS+("thumb",)
C=np.array([[1,0,0],[0,0,-1],[0,1,0]],float)   # eixos do arquivo (Y para cima) para os do Blender
uni=lambda v:v/np.linalg.norm(v)
def giro(eixo,ang):
    x,y,z=uni(np.asarray(eixo,float)); c,s=math.cos(ang),math.sin(ang); k=np.array([[0,-z,y],[z,0,-x],[-y,x,0]]); return np.eye(3)+s*k+(1-c)*k@k

def solidos(arq):
    """Peças convexas do objeto, em planos e pontos nos eixos do arquivo. `clarao` e `capsula` são só marcas."""
    b=open(arq,"rb").read(); n=struct.unpack("<I",b[12:16])[0]; g=json.loads(b[20:20+n]); d=b[28+n:]; saida=[]
    def le(i):
        a=g["accessors"][i]; v=g["bufferViews"][a["bufferView"]]; k=dict(SCALAR=1,VEC3=3)[a["type"]]; return np.frombuffer(d,{5126:"<f4",5125:"<u4",5123:"<u2"}[a["componentType"]],a["count"]*k,v.get("byteOffset",0)+a.get("byteOffset",0)).reshape(-1,k)
    for no in g["nodes"]:
        if "mesh" not in no: continue
        t=np.array(no.get("translation",(0,0,0)),float)
        for p in g["meshes"][no["mesh"]]["primitives"]:
            V=le(p["attributes"]["POSITION"]).astype(float)+t; F=le(p["indices"]).reshape(-1,3).astype(int); ids={}; J=np.array([ids.setdefault(tuple(np.round(x,5)),len(ids)) for x in V]); F=J[F]; P=np.array(list(ids)); pai=list(range(len(P)))
            def raiz(x):
                while pai[x]!=x: pai[x]=pai[pai[x]]; x=pai[x]
                return x
            for f in F:
                for k in f[1:]: pai[raiz(k)]=raiz(f[0])
            grupos={}
            for f in F: grupos.setdefault(raiz(f[0]),[]).append(f)
            for fs in grupos.values():
                q=P[sorted({i for f in fs for i in f})]; ce=q.mean(0); pl={}
                for f in fs:
                    m=np.cross(P[f[1]]-P[f[0]],P[f[2]]-P[f[0]]); l=np.linalg.norm(m)
                    if l<1e-12: continue
                    m=m/l; o=m@P[f[0]]
                    if m@ce>o: m,o=-m,-o
                    o=max(o,(q@m).max()); pl[tuple(np.round((*m,o*50),2))]=(*m,o)
                saida.append((np.array(list(pl.values())),q))
    return saida
def dist(P,S):
    """Distância com sinal até o sólido mais perto (negativa = dentro). Exata nas faces, por baixo nas quinas."""
    r=np.full(len(P),9.)
    for pl,_ in S: r=np.minimum(r,(P@pl[:,:3].T-pl[:,3]).max(1))
    return r

class Mao:
    def __init__(s,lado,verts,pesos,juntas):
        """`pesos`: {osso: vetor}; `juntas`: {osso: (cabeça, ponta)} no descanso."""
        s.l=lado; s.J={k:np.array(v[0],float) for k,v in juntas.items()}; s.F={k:np.array(v[1],float) for k,v in juntas.items()}
        s.V=np.asarray(verts,float); s.nomes=["hand_"+lado]+[f"{d}_0{k}_{lado}" for d in TODOS for k in(1,2,3)]; s.W=np.stack([pesos[n] for n in s.nomes],1); s.W/=s.W.sum(1,keepdims=True); s.dono=s.W.argmax(1)
        j=lambda d,k:s.J[f"{d}_0{k}_{lado}"]; s.K=np.mean([j(d,1) for d in DEDOS],0); H=s.J["hand_"+lado]
        u=uni(j("index",1)-j("pinky",1)); d=s.K-H; d=uni(d-u*(d@u)); n=np.cross(u,d) if lado=="r" else np.cross(d,u); s.u,s.d,s.n=u,d,n; s.H=H
        s.reto={}   # quanto cada junta já está dobrada no descanso
        s.eixo={}
        for f in DEDOS:   # todos dobram em volta da linha dos nós
            p=[j(f,1),j(f,2),j(f,3),s.F[f"{f}_03_{lado}"]]; g=[uni(b-a) for a,b in zip(p,p[1:])]; e=s.eixo[f]=uni(np.cross(d,n))
            a=np.unwrap([math.atan2(x@n,x@d) for x in g]); s.reto[f]=(a[0],a[1]-a[0],a[2]-a[1])
        p=[j("thumb",1),j("thumb",2),j("thumb",3),s.F["thumb_03_"+lado]]; g=[uni(b-a) for a,b in zip(p,p[1:])]; s.gt=g
        s.eixo["thumb"]=uni(np.cross(g[0],n))
        s.raio={}
        for f in TODOS:
            for k in(1,2,3):
                nm=f"{f}_0{k}_{lado}"; q=s.V[s.dono==s.nomes.index(nm)]; a,b=s.J[nm],s.F[nm] if k==3 else j(f,k+1); t=np.clip(((q-a)@(b-a))/((b-a)@(b-a)),0,1); s.raio[nm]=float(np.median(np.linalg.norm(q-a-t[:,None]*(b-a),axis=1)))
        s.fino=False; s.sel={f:np.flatnonzero(np.isin(s.dono,[s.nomes.index(f"{f}_0{k}_{lado}") for k in(1,2,3)])) for f in TODOS}; s.sel["palma"]=np.flatnonzero((s.dono==0)&((s.V-s.K)@d>-.085)&((s.V-s.K)@n>0))
    def cadeia(s,f,q):
        """Matrizes 3x4 das três falanges. `q`: dobra das três juntas (rad, a partir do descanso), leque; no polegar, mais o giro para a palma."""
        T=[];R=np.eye(3);t=np.zeros(3)
        for k in(1,2,3):
            p=s.J[f"{f}_0{k}_{s.l}"]; L=giro(s.eixo[f],q[k-1])
            if k==1: L=giro(s.n,q[3])@L if f!="thumb" else giro(s.gt[0],q[4])@giro(s.n,q[3])@L
            t=R@(p-L@p)+t; R=R@L; T.append((R,t))
        return T
    def pontos(s,f): return s.sel[f] if s.fino else s.sel[f][::3]
    def pele(s,f,T):
        i=s.pontos(f); V=s.V[i]; W=s.W[i]; b=s.nomes.index(f"{f}_01_{s.l}"); r=np.zeros_like(V); resto=np.ones(len(i))
        for k in range(3): w=W[:,b+k]; r+=w[:,None]*(V@T[k][0].T+T[k][1]); resto-=w
        return r+resto[:,None]*V
    def eixos(s,f,T):
        p=[s.J[f"{f}_0{k}_{s.l}"] for k in(1,2,3)]+[s.F[f"{f}_03_{s.l}"]]; return [T[0][0]@p[0]+T[0][1],T[0][0]@p[1]+T[0][1],T[1][0]@p[2]+T[1][1],T[2][0]@p[3]+T[2][1]]
_t=np.linspace(0,1,7)[:,None]
def amostra(E): return np.concatenate([E[i]+(E[i+1]-E[i])*_t for i in range(3)])
def cruza(m,A,fa,B,fb):
    """Quanto dois dedos entram um no outro, pelas cápsulas das falanges, m."""
    ra=np.repeat([m.raio[f"{fa}_0{i}_{m.l}"] for i in(1,2,3)],7); rb=np.repeat([m.raio[f"{fb}_0{i}_{m.l}"] for i in(1,2,3)],7); p,q=amostra(A),amostra(B); D=np.sqrt(((p[:,None]-q[None])**2).sum(2)); F=.86*(ra[:,None]+rb[None])-D
    if {fa,fb}<=set(DEDOS): F[:4,:4]=0   # na raiz os dedos são uma carne só
    return max(0.,F.max())
G=math.radians
def desce(custo,x,passos,lim,voltas=60):
    """Descida por coordenadas com passo que encolhe."""
    x=np.array(x,float); c=custo(x); p=np.array(passos,float)
    for _ in range(voltas):
        melhor=False
        for i in range(len(x)):
            for s in(1,-1):
                y=x.copy(); y[i]=min(max(y[i]+s*p[i],lim[i][0]),lim[i][1]); k=custo(y)
                if k<c-1e-9: x,c,melhor=y,k,True; break
        if not melhor:
            p/=2
            if p.max()<G(.35): break
    return x,c
def fecha(m,f,S,vizinho,falanges=(1,2,3),rapido=False,de=None,veta=None,irmao=None):
    """Dobra um dedo até as `falanges` encostarem em `S` (sólidos no espaço da mão)."""
    b=m.nomes.index(f"{f}_01_{m.l}"); don=m.dono[m.pontos(f)]-b; ret=m.reto[f]
    lim=[(G(-8)-ret[0],G(95)-ret[0]),(G(0)-ret[1],G(112)-ret[1]),(G(0)-ret[2],G(80)-ret[2]),(G(-9),G(9))]
    def medida(x):
        T=m.cadeia(f,x); D=dist(m.pele(f,T),S); return T,[D[don==k].min() for k in range(3)]
    def custo(x):
        T,g=medida(x); c=0
        if veta: c+=40*(max(0,-dist(m.pele(f,T),veta).min()-.0003)*1e3)**2   # o dedo não entra onde é lugar do indicador
        for k in range(3):
            if k+1 in falanges: c+=(max(0,g[k]-.0006)*1e3)**2+20*(max(0,g[k]-.0036)*1e3)**2
            c+=12*(max(0,-g[k]-.0004)*1e3)**2+200*(max(0,-g[k]-.0014)*1e3)**2
        if vizinho: c+=20*(max(0,cruza(m,m.eixos(f,T),f,*vizinho)-.0003)*1e3)**2
        if irmao:   # dedos juntos: dobra parecida com a do vizinho e ponta encostada na dele
            E=m.eixos(f,T); c+=irmao[2]*(.010*sum(math.degrees(x[k]+ret[k]-irmao[0][k])**2 for k in range(3))+.25*sum((max(0,np.linalg.norm(E[k]-irmao[1][k])-(m.raio[f"{f}_03_{m.l}"]*2+.0045))*1e3)**2 for k in(2,3)))
        c+=.0011*max(0,190-math.degrees(x[0]+x[1]+x[2]+sum(ret)))**2*(len(falanges)==3)   # entre duas que encostam, a que mais envolve
        return c+.4*x[3]**2*30+.15*max(0,x[2]+ret[2]-(x[1]+ret[1])*.8)**2*30
    melhor=None
    if de is not None:
        for j in((0,0,0),(-9,8,0),(8,-9,0),(0,-9,9),(0,9,-9)):
            x,c=desce(custo,[min(max(v+G(w),l[0]),l[1]) for v,w,l in zip(de,(*j,0),lim)],[G(3)]*3+[G(2)],lim)
            if melhor is None or c<melhor[1]: melhor=(x,c)
        x,c=melhor; T,g=medida(x); return x,c,T,g
    for a,b_,c_ in((40,60,35),(65,75,40)) if rapido else ((25,35,20),(45,60,35),(70,85,50),(10,80,60)):
        x,c=desce(custo,[G(a)-ret[0],G(b_)-ret[1],G(c_)-ret[2],0],[G(12),G(12),G(10),G(3)],lim,14 if rapido else 60)
        if melhor is None or c<melhor[1]: melhor=(x,c)
    x,c=melhor; T,g=medida(x); return x,c,T,g
def polegar(m,S,outros,lado_oposto,ref):
    """Polegar por cima do cabo, do lado oposto ao dos dedos: as duas falanges de fora encostam."""
    f="thumb"; b=m.nomes.index(f"thumb_01_{m.l}"); don=m.dono[m.pontos(f)]-b; lim=[(G(-35),G(55)),(G(-15),G(60)),(G(-15),G(70)),(G(-60),G(60)),(G(-50),G(50))]
    def medida(x):
        T=m.cadeia(f,x); D=dist(m.pele(f,T),S); return T,[D[don==k].min() if (don==k).any() else 9 for k in range(3)]
    def custo(x):
        T,g=medida(x); E=m.eixos(f,T); c=sum((max(0,g[k]-.0006)*1e3)**2 for k in(1,2))+30*sum((max(0,-v-.0004)*1e3)**2 for v in g)
        for fb,B in outros: c+=20*(max(0,cruza(m,E,f,B,fb)-.0003)*1e3)**2
        c+=60*max(0,.55-uni(E[3]-ref)@lado_oposto)**2*10
        return c+3*(x[3]**2+x[4]**2+x[0]**2)
    melhor=None
    for a in(-20,10,35):
        for l in(-35,0,35):
            for t in(-25,25):
                x,c=desce(custo,[G(a),G(15),G(20),G(l),G(t)],[G(14)]*5,lim,40)
                if melhor is None or c<melhor[1]: melhor=(x,c)
    m.fino=True; don=m.dono[m.pontos(f)]-b; x,c=desce(custo,melhor[0],[G(3)]*5,lim);  T,g=medida(x); m.fino=False; return x,c,T,g
def no_espaco(S,R,t,perto,alcance=.13):
    """Sólidos do objeto levados à mão: ponto = R·p + t. Só os que ficam ao alcance dela."""
    r=[]
    for pl,q in S:
        N=pl[:,:3]@R.T; o=pl[:,3]+N@t; m=(N,o); P=np.c_[N,o]
        if (perto@P[:,:3].T-P[:,3]).max(1).min()<alcance: r.append((P,q@R.T+t))
    return r
def quadro(m,theta,phi=0):
    """Eixo do cabo na mão, em diagonal: da base do indicador ao calcanhar. Devolve (cabo, frente, palma)."""
    a=math.cos(theta)*m.u+math.sin(theta)*m.d; f=-math.sin(theta)*m.u+math.cos(theta)*m.d; return a,f,m.n
def resolve(m,S0,cabo):
    """`cabo`: tipo, centro, eixo (para o lado do polegar), frente (para onde apontam os nós dos dedos), no espaço do Blender."""
    ce=np.array(cabo["centro"],float); ax=uni(np.array(cabo["eixo"],float)); fr=np.array(cabo["frente"],float); fr=uni(fr-ax*(fr@ax)); pa=np.cross(ax,fr) if m.l=="r" else np.cross(fr,ax); B=np.stack([ax,fr,pa],1); tipo=cabo["tipo"]; corda=tipo=="corda"; seg=DEDOS[:3] if corda else DEDOS[1:] if tipo=="punho" else DEDOS
    P=m.V[m.sel["palma"]]; longe=[(np.array([[0,0,1,-9.]]),None)]; up=C@_Y
    q=P-m.K; cd=np.clip(((q@m.d+.085)/.027).astype(int),0,2); cu=np.clip((q@m.u/.029+1.5).astype(int),0,2); casa=cd*3+cu; meio=(m.J["thumb_02_"+m.l]+m.J["index_01_"+m.l])/2; web=np.argsort(np.linalg.norm(P-meio,axis=1))[:14]
    veta0=None
    if "zona" in cabo:   # onde só o indicador pode entrar: o vão do guarda-mato e o que fica acima dele
        a,b=(np.array(v,float) for v in cabo["zona"]); N=np.concatenate([np.c_[np.eye(3),b],np.c_[-np.eye(3),-a]]); N[:,:3]=N[:,:3]@C.T; veta0=[(N,np.zeros((1,3)))]
    def encosta(D): return np.sort([D[casa==k].min() if (casa==k).any() else 9 for k in range(9)])
    def poe(th,ao,ro,sb):
        a,f,n=quadro(m,G(th)); R=np.stack([a,f,n],1)@(giro(ax,G(ro))@B).T; t0=m.K+m.d*ao-R@(ce+ax*sb)
        if corda: return R,t0,n
        lo,hi=-.02,.09
        for _ in range(14):
            md=(lo+hi)/2
            if dist(P,no_espaco(S0,R,t0+n*md,m.V) or longe).min()<-.0010: lo=md
            else: hi=md
        return R,t0+n*hi,n
    def nota(R,t):
        """Palma encostada em três lugares, membrana do polegar no alto do punho, e pulso e cotovelo no lugar."""
        c=cabo["posto"](R,t) if "posto" in cabo else 0
        if corda: return c
        D=dist(P,no_espaco(S0,R,t,m.V) or longe); c+=4*(max(0,encosta(D)[2]-.0025)*1e3)**2
        if tipo=="punho": c+=4*(max(0,D[web].min()-.003)*1e3)**2
        if "guarda" in cabo:   # o dedo médio cruza a frente do punho por baixo do guarda-mato
            y=(C.T@(R.T@(m.J["middle_01_"+m.l]+m.d*.045-t)))[1]; c+=6*(max(0,y+m.raio["middle_02_"+m.l]-cabo["guarda"])*1e3)**2
        return c
    def tenta(th,ao,alt,ro,sb,rapido):
        R,t,n=poe(th,ao,ro,sb); t=t+n*alt; S=no_espaco(S0,R,t,m.V); V_=no_espaco(veta0,R,t,m.V,9) if veta0 else None; Sd=S if "peca" not in cabo else [s for s in S if not any(dist((R@(C@np.array(p,float))+t)[None],[s])[0]<.0012 for p in(*cabo["peca"],*cabo["barra"]))]; junto=cabo.get("juntos",0); abs_=lambda q:res[q][0][:3]+np.array(m.reto[q]); viz=None; tot=nota(R,t)+(1.2*((max(cabo["sobe"])-sb)*1e3/4)**2 if tipo=="punho" else 0); res={}
        for q in ("middle","ring","pinky","index"):
            if q in seg:
                v=(res["middle"][3],"middle") if q=="index" else viz
                irm=(abs_(v[1]),v[0],junto) if v and junto else None; x,c,T,g=fecha(m,q,Sd,v,(2,3) if corda else (1,2,3),rapido,veta=V_,irmao=irm); E=m.eixos(q,T); res[q]=(x,c,list(g),E,T); tot+=c; viz=(E,q)
        if tipo=="punho" and not rapido:
            Q=no_espaco(S0,R,t,m.V,9); al=R@cabo["gatilho"]+t; dentro=lambda s,p:dist((R@(C@np.array(p,float))+t)[None],[s])[0]<.0012; Sg=[s for s in Q if any(dentro(s,p) for p in cabo["peca"])]; Sb=[s for s in Q if any(dentro(s,p) for p in cabo["barra"])]; fora_=[s for s in Q if not any(s is z for z in Sg+Sb)]
            i=res["index"]=no_gatilho(m,fora_,al,R@cabo["cano"],res["middle"],Sg,Sb); tot+=min(i[1],400)*.5+30*(max(0,i[5]-.002)*1e3)**2
        return tot,th,ao,alt,ro,sb,R,t,S,res,V_,Sd
    alturas=cabo.get("altura",(.004,.012,.020)) if corda else cabo.get("folga",(0,.002))
    lugares=[(th,ao,ro,sb) for ro in cabo.get("rola",(0,)) for th in cabo.get("diagonal",(8,15,22)) for ao in cabo.get("ao_longo",(-.030,-.022,-.014,-.004,.006)) for sb in cabo.get("sobe",(0,))]
    lugares=sorted(lugares,key=lambda l:nota(*poe(*l)[:2])+(1.2*((max(cabo["sobe"])-l[3])*1e3/4)**2 if tipo=="punho" else 0))[:14]
    ops=sorted((tenta(th,ao,alt,ro,sb,True) for th,ao,ro,sb in lugares for alt in alturas),key=lambda x:x[0])[:4 if tipo=="punho" else 3]
    tot,th,ao,alt,ro,sb,R,t,S,res,V_,Sd=min((tenta(*o[1:6],False) for o in ops),key=lambda x:x[0])
    m.fino=True   # acerto final com a pele toda
    junto=cabo.get("juntos",0)
    for q in seg:
        viz=next(((res[v][3],v) for v in ("middle","ring") if abs(DEDOS.index(v)-DEDOS.index(q))==1),None); irm=(res[viz[1]][0][:3]+np.array(m.reto[viz[1]]),viz[0],junto) if viz and junto and q!="middle" else None
        x,c,T,g=fecha(m,q,Sd,viz,(2,3) if corda else (1,2,3),de=res[q][0],veta=V_,irmao=irm); res[q]=(x,c,list(g),m.eixos(q,T),T)
    m.fino=False
    if corda:
        ret=m.reto["pinky"]; x=np.array([G(35)-ret[0],G(60)-ret[1],G(35)-ret[2],0]); T=m.cadeia("pinky",x); res["pinky"]=(x,0,[9,9,9],m.eixos("pinky",T),T); x=np.zeros(5); T=m.cadeia("thumb",x); res["thumb"]=(x,0,[9,9,9],m.eixos("thumb",T),T)
    else:
        outros=[(q,res[q][3]) for q in DEDOS]
        x,c,T,g=deitado(m,S,R@cabo["cano"],outros,R@(C@_X)*(-1 if cabo["polegar"]=="junto" else 1),R@ce+t) if "polegar" in cabo else polegar(m,S,outros,uni(m.d*.75+m.n*.65),m.J["thumb_01_"+m.l]); res["thumb"]=(x,c,list(g),m.eixos("thumb",T),T)
    D=dist(P,S); no=lambda v:C.T@(R.T@(v-t)); med=m.pele("middle",res["middle"][4]); med_y=max((no(v)[1] for v in med),default=9)
    return dict(R=R,t=t,S=S,dedos=res,rola=ro,diagonal=th,ao_longo=ao,sobe=sb,gatilho=[round(res["index"][k_]*1e3,1) for k_ in(5,6)] if len(res["index"])>5 else None,medio_alto=round(float(med_y)*1e3,1),seguram=seg,custo=tot,palma=[float(v)*1e3 for v in encosta(D)[:3]],membrana=float(D[web].min())*1e3,altura={"membrana":float(no(P[web].mean(0))[1])*1e3,**{q:float(no((res[q][3][1]+res[q][3][2])/2)[1])*1e3 for q in DEDOS}})
def no_gatilho(m,S,alvo,frente,medio,Sg,Sb):
    """Indicador dobrado com a polpa da ponta em `alvo`, a face da frente do gatilho. `Sg`: o gatilho; `Sb`: o guarda-mato, que
    ele pode raspar; `S`: o resto da arma. Devolve também a distância da ponta ao gatilho."""
    f="index"; b=m.nomes.index(f"index_01_{m.l}"); ret=m.reto[f]; lim=[(G(-20)-ret[0],G(80)-ret[0]),(G(0)-ret[1],G(105)-ret[1]),(G(0)-ret[2],G(70)-ret[2]),(G(-22),G(22))]; r3=m.raio["index_03_"+m.l]
    def medida(x):
        don=m.dono[m.pontos(f)]-b; T=m.cadeia(f,x); V=m.pele(f,T); D=dist(V,S); return T,[D[don==k].min() for k in range(3)],V[don==2],float(dist(V,Sb).min()) if Sb else 9
    def custo(x):
        T,g,V,gb=medida(x); E=m.eixos(f,T); polpa=(E[2]*.35+E[3]*.65); c=(np.linalg.norm(polpa-(alvo+frente*r3*.85))*1e3)**2*1.5+30*(max(0,dist(V,Sg).min()-.001)*1e3)**2*.2+20*(max(0,-dist(V,Sg).min()-.001)*1e3)**2
        c+=60*sum((max(0,-v-.0008)*1e3)**2 for v in g)+2*(max(0,-gb-.0010)*1e3)**2+20*(max(0,cruza(m,E,f,medio[3],"middle")-.0003)*1e3)**2
        return c+20*x[3]**2+8*max(0,x[2]+ret[2]-(x[1]+ret[1])*.8)**2
    melhor=None
    for a,b_,c_ in((20,40,25),(40,60,35),(5,70,40),(55,30,20)):
        x,c=desce(custo,[G(a)-ret[0],G(b_)-ret[1],G(c_)-ret[2],0],[G(12),G(12),G(10),G(6)],lim)
        if melhor is None or c<melhor[1]: melhor=(x,c)
    m.fino=True; x,c=desce(custo,melhor[0],[G(3)]*4,lim); T,g,V,gb=medida(x); toque=float(dist(V,Sg).min()); m.fino=False; return x,c,list(g),m.eixos(f,T),T,toque,gb
def deitado(m,S,cano,outros,lado,centro):
    """Polegar deitado ao longo da arma, apontando para a frente, do lado `lado` dela (o oposto ao dos dedos)."""
    f="thumb"; b=m.nomes.index(f"thumb_01_{m.l}"); don=m.dono[m.pontos(f)]-b; lim=[(G(-45),G(60)),(G(-15),G(55)),(G(-20),G(60)),(G(-70),G(70)),(G(-60),G(60))]
    def medida(x): T=m.cadeia(f,x); D=dist(m.pele(f,T),S); return T,[D[don==k].min() if (don==k).any() else 9 for k in range(3)]
    def custo(x):
        T,g=medida(x); E=m.eixos(f,T); c=sum((max(0,g[k]-.0006)*1e3)**2 for k in(1,2))+30*sum((max(0,-v-.0004)*1e3)**2 for v in g)
        for fb,B in outros: c+=20*(max(0,cruza(m,E,f,B,fb)-.0003)*1e3)**2
        c+=4*sum((max(0,f_-(E[k]-centro)@lado)*1e3)**2 for k,f_ in((2,.012),(3,.016)))
        return c+160*max(0,.97-uni(E[3]-E[1])@cano)*2+1.5*(x[0]**2+x[3]**2+x[4]**2)
    melhor=None
    for a in(-30,0,25,50):
        for l in(-45,0,45):
            for g_ in(-45,0,45):
                x,c=desce(custo,[G(a),G(8),G(8),G(l),G(g_)],[G(14)]*5,lim,40)
                if melhor is None or c<melhor[1]: melhor=(x,c)
    m.fino=True; don=m.dono[m.pontos(f)]-b; x,c=desce(custo,melhor[0],[G(3)]*5,lim); T,g=medida(x); m.fino=False; return x,c,T,g
def confere(m,r):
    """Folga (mm; negativa = atravessa) de cada falange, com todos os pontos da pele, e o pior cruzamento entre dedos."""
    m.fino=True
    for f,d in r["dedos"].items():
        b=m.nomes.index(f"{f}_01_{m.l}"); don=m.dono[m.sel[f]]-b; D=dist(m.pele(f,d[4]),r["S"]); d[2][:]=[D[don==k].min() for k in range(3)]
    m.fino=False
    q={f:[round(v*1e3,1) for v in d[2]] for f,d in r["dedos"].items()}; pior=max(cruza(m,r["dedos"][a][3],a,r["dedos"][b][3],b) for i,a in enumerate(TODOS) for b in TODOS[:i]); return {k:[float(x) for x in v] for k,v in q.items()},round(float(pior)*1e3,1)
# onde cada mão pega cada objeto, nos eixos do arquivo (cano +Z, lâmina +Y, direita de quem segura -X). `rola`: a palma gira em volta
# do cabo (graus), para o antebraço chegar sem dobrar o pulso; `sobe`: ao longo dele; `guarda`: altura do fundo do guarda-mato
_X,_Y,_Z=np.eye(3)
_P=dict(tipo="punho",juntos=.6,eixo=_Y,frente=_Z,cano=_Z,polegar="deitado",rola=(5,-5,-15),diagonal=(4,12,20),sobe=(-.012,-.006,0,.006,.012,.018)); _F=dict(tipo="cabo",juntos=1.2,eixo=_Z,frente=-_X,cano=_Z,polegar="deitado",rola=(-10,5,20),diagonal=(28,38,48),ao_longo=(-.020,-.030,-.040)); _L=dict(tipo="cabo",eixo=_Y,frente=_X,diagonal=(10,18,26))
def _G(alto,baixo,tras,frente,z,punho):
    """O guarda-mato de `gerar_maos.guarda_mato`: onde o indicador toca, a peça do gatilho, as barras e o que é só dele."""
    v=alto-baixo; e=.0017; return dict(gatilho=(0,alto-v*.60,z+.0026),peca=((0,alto-v*.60,z+.0004),(0,alto-v*.22,z)),barra=((0,baixo-e,(tras+frente)/2),(0,(alto+baixo)/2,frente+e)),zona=((-.045,baixo-2*e-.0003,punho-.004),(.045,.05,.10)),guarda=baixo-2*e)
CABOS={
 "pistola":{"r":dict(_P,centro=(0,-.0200,-.0271),**_G(.0245,.0010,.002,.0450,.0300,.000))},
 "rifle":{"r":dict(_P,centro=(0,-.0300,-.0353),**_G(.0245,.0010,-.003,.0520,.0270,-.004)),"l":dict(_F,centro=(0,.050,.255))},
 "escopeta":{"r":dict(_P,polegar="junto",centro=(0,-.0270,-.0874),**_G(.0135,-.0100,-.045,.0080,-.0180,-.053)),"l":dict(_F,centro=(0,.026,.305))},
 "mosquete":{"r":dict(dict(tipo="punho",juntos=.6,centro=(0,.030,-.118),eixo=_Z,frente=-_Y,cano=_Z,rola=(5,14,23),diagonal=(32,40,48),sobe=(-.018,-.009,0,.009),folga=(0,.002,.004)),**{k:v for k,v in _G(.0085,-.0150,-.062,-.006,-.034,0).items() if k not in("zona","guarda")},zona=((-.045,-.06,-.064),(.045,.010,.05))),"l":dict(_F,centro=(0,.030,.070))},
 "arco":{"l":dict(tipo="cabo",centro=(0,0,-.10),eixo=_Y,frente=-_Z),"r":dict(tipo="corda",centro=(0,0,.229),eixo=_Y,frente=-_Z,diagonal=(0,8),ao_longo=(.030,.040,.050,.060))},
 "espada":{"r":dict(_L,centro=(0,-.012,0))},"facao":{"r":dict(_L,centro=(0,-.010,0))},"machado":{"r":dict(_L,centro=(0,-.10,0))},"lanca":{"r":dict(_L,centro=(0,0,0))},
}
def pega(m,nome,S,posto=None):
    """Resolve a mão `m` no objeto `nome`, de sólidos `S` (eixos do arquivo)."""
    c=dict(CABOS[nome][m.l]); ce=np.array(c["centro"],float); q=max((q for _,q in S if dist(ce[None],[(_,q)])[0]<.004),key=lambda q:np.ptp(q@c["eixo"]))
    v=np.linalg.eigh(np.cov((q-q.mean(0)).T))[1][:,2]; ax=v*np.sign(v@c["eixo"]); fr=np.array(c["frente"],float); fr=uni(fr-ax*(fr@ax))
    return resolve(m,[(np.c_[p[:,:3]@C.T,p[:,3]],q@C.T) for p,q in S],c|dict(centro=C@ce,eixo=C@ax,frente=C@fr,cano=C@c.get("cano",_Z),**({"gatilho":C@np.array(c["gatilho"],float)} if "gatilho" in c else {}))|({"posto":posto} if posto else {}))
def da_pessoa(rig,corpo,l):
    """`Mao` da malha `corpo`: vértices, meios de aresta e centros de face da mão, com os pesos."""
    n=["hand_"+l]+[f"{d}_0{k}_{l}" for d in TODOS for k in(1,2,3)]; gi={g.index:g.name for g in corpo.vertex_groups}; W=rig.matrix_world; pw={}
    for v in corpo.data.vertices:
        w={gi[g.group]:g.weight for g in v.groups}; q=[w.get(x,0) for x in n]
        if sum(q)>.5: pw[v.index]=(np.array(corpo.matrix_world@v.co),np.array(q))
    pts=list(pw.values()); vis=set()
    for p in corpo.data.polygons:
        i=[k for k in p.vertices]
        if not all(k in pw for k in i): continue
        pts.append((np.mean([pw[k][0] for k in i],0),np.mean([pw[k][1] for k in i],0)))
        for a,b in zip(i,i[1:]+i[:1]):
            if (min(a,b),max(a,b)) not in vis: vis.add((min(a,b),max(a,b))); pts.append(((pw[a][0]+pw[b][0])/2,(pw[a][1]+pw[b][1])/2))
    P=np.stack([x[1] for x in pts]); return Mao(l,np.stack([x[0] for x in pts]),{k:P[:,i] for i,k in enumerate(n)},{x:(W@rig.data.bones[x].head_local,W@rig.data.bones[x].tail_local) for x in n})
