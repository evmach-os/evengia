"""Pessoas dos exemplos: corpo, roupa, cabelo e níveis de longe, montados com o MPFB no Blender.

blender --background --python humanos.py -- <pasta> [nomes]     depois:
blender --background --python anima.py -- <pasta> <nome> <andar> <trotar ou 0> <correr> [altura]

Pede o Blender 5.3 com a extensão MPFB e o pacote "MakeHuman system assets" (peças em CC0).
Bento: anima com 1.4 2.6 5.0. Iara: 1.4 2.8 5.0. Visitante: 1.4 3.0 6.0. Lia: 1.4 4.0 6.5."""
import bpy,sys,os,math,json,importlib
import numpy as np
from mathutils import Vector
SAIDA=os.path.abspath(sys.argv[sys.argv.index("--")+1]); os.makedirs(SAIDA,exist_ok=True)
bpy.ops.preferences.addon_enable(module="bl_ext.blender_org.mpfb")
M="bl_ext.blender_org.mpfb.services."
S=lambda n,c: getattr(importlib.import_module(M+n),c)
HS=S("humanservice","HumanService"); TS=S("targetservice","TargetService"); LS=S("locationservice","LocationService")
D=LS.get_user_data(); T=LS.get_mpfb_data("targets")
print("dados",D,T)
def alvo(b,p,v):
    f=os.path.join(T,p+".target.gz")
    if not os.path.exists(f): f=os.path.join(T,p+".target")
    TS.load_target(b,f,weight=v,name=os.path.basename(p))
def img_np(f):
    i=bpy.data.images.load(f); a=np.empty(i.size[0]*i.size[1]*4,np.float32); i.pixels.foreach_get(a); a=a.reshape(i.size[1],i.size[0],4); bpy.data.images.remove(i); return a
def salva(nome,a,lado=1024):
    while a.shape[0]>lado: a=(a[::2,::2]+a[1::2,::2]+a[::2,1::2]+a[1::2,1::2])/4
    i=bpy.data.images.new(nome,a.shape[1],a.shape[0],alpha=True); i.pixels.foreach_set(np.clip(a,0,1).astype(np.float32).ravel()); jpg=a[...,3].min()>.99; i.filepath_raw=os.path.join(SAIDA,nome+(".jpg" if jpg else ".png")); i.file_format="JPEG" if jpg else "PNG"; i.save(**({"quality":90} if jpg else {})); i.source="FILE"; i.reload(); i.pack(); return i
def lum(a): return a[...,0]*.3+a[...,1]*.59+a[...,2]*.11
def tinge(a,cor,ganho=1.0,contraste=1.0):
    """Troca a cor guardando as dobras e a trama do desenho."""
    l=lum(a); m=l[a[...,3]>.5].mean(); f=np.clip(1+(l/m-1)*contraste,.35,1.6)*ganho; o=a.copy()
    for k in range(3): o[...,k]=cor[k]*f
    return o
CLARO=.62   # brilho médio da imagem comum; a cor de cada pessoa vem no fator do material
def fator(cor): return tuple(min(1,(max(c,0)/CLARO)**2.2) for c in cor)+(1.0,)
def neutra(nome,sub,peca,f,cor,lado,contraste=1.0):
    """Imagem sem cor, igual para todas as pessoas, e o fator que dá a cor desta."""
    return salva(nome+(f"_{int(contraste*10)}" if contraste!=1 else ""),tex(sub,peca,f,(CLARO,)*3,contraste=contraste),lado),fator(cor)
def material(nome,cor,normal=None,rug=.8,alfa=False,met=0,limiar=.45):
    m=bpy.data.materials.new(nome); m.use_nodes=True; n=m.node_tree.nodes; p=n["Principled BSDF"]; l=m.node_tree.links
    t=n.new("ShaderNodeTexImage"); t.image=cor[0] if isinstance(cor,tuple) else cor
    if isinstance(cor,tuple):
        x=n.new("ShaderNodeMix"); x.data_type="RGBA"; x.blend_type="MULTIPLY"; x.inputs[0].default_value=1; l.new(t.outputs[0],x.inputs[6]); x.inputs[7].default_value=cor[1]; l.new(x.outputs[2],p.inputs["Base Color"])
    else: l.new(t.outputs[0],p.inputs["Base Color"])
    if alfa: 
        c=n.new("ShaderNodeMath"); c.operation="GREATER_THAN"; c.inputs[1].default_value=limiar; l.new(t.outputs[1],c.inputs[0]); l.new(c.outputs[0],p.inputs["Alpha"])
    if normal:
        t2=n.new("ShaderNodeTexImage"); t2.image=normal; normal.colorspace_settings.name="Non-Color"; q=n.new("ShaderNodeNormalMap"); q.inputs[0].default_value=.8; l.new(t2.outputs[0],q.inputs[1]); l.new(q.outputs[0],p.inputs["Normal"])
    p.inputs["Roughness"].default_value=rug; p.inputs["Metallic"].default_value=met; m.use_backface_culling=not alfa
    return m
def peca(base,sub,nome,tipo="Clothes"):
    o=HS.add_mhclo_asset(os.path.join(D,sub,nome,nome+".mhclo"),base,asset_type=tipo,subdiv_levels=0,material_type="MAKESKIN"); return o
def poe(o,m): o.data.materials.clear(); o.data.materials.append(m); [setattr(p,"use_smooth",True) for p in o.data.polygons]
def so_um(o,*ms,divide):
    """Vários materiais na mesma peça; `divide(centro)` diz qual."""
    o.data.materials.clear(); [o.data.materials.append(m) for m in ms]
    for p in o.data.polygons: p.material_index=divide(o.matrix_world@p.center); p.use_smooth=True
def tex(sub,nome,f,cor=None,**k): 
    a=img_np(os.path.join(D,sub,nome,f)); return tinge(a,cor,**k) if cor else a
def arq(sub,nome,pedaco): 
    return next((f for f in sorted(os.listdir(os.path.join(D,sub,nome))) if pedaco in f and f.endswith(".png")),None)

RNG=np.random.default_rng(7)
def trama(lado,fio=4,forca=.10):
    """Tecido de fio grosso: fios cruzados e manchas largas."""
    y,x=np.mgrid[0:lado,0:lado]; f=np.sin(x*math.pi*2/fio)*np.sin(y*math.pi*2/fio)
    linhas=RNG.normal(0,1,(lado,1))*.5+RNG.normal(0,1,(1,lado))*.5
    m=RNG.normal(0,1,(lado//64,lado//64)); m=np.kron(m,np.ones((64,64))); 
    for _ in range(3):
        for e in (0,1): m=sum(np.roll(m,s,e) for s in range(-32,33,8))/9
    return (1+forca*(f*.6+linhas*.5)+m*.10).astype(np.float32)
def pano(nome,cor,ao=None,lado=1024,fio=4,forca=.10,onde="liso"):
    global RNG; RNG=np.random.default_rng(7+fio)
    a=np.ones((lado,lado,4),np.float32); w=trama(lado,fio,forca)
    if ao is not None:
        q=ao; 
        while q.shape[0]>lado: q=q[::2,::2]
        s=np.clip(lum(q)*1.0,0,1)**1.3; w=w*(.35+.75*s)
    for k in range(3): a[...,k]=CLARO*w
    return salva(f"pano_{onde}_{fio}_{int(forca*100)}",a,lado),fator(tuple(x+.09*(1-passo(max(cor),.12,.42)) for x in cor))
def ossos(o,pesos):
    for g in o.vertex_groups[:]: o.vertex_groups.remove(g)
    for v in o.data.vertices:
        for n,w in pesos(o.matrix_world@v.co).items():
            if w>1e-3: (o.vertex_groups.get(n) or o.vertex_groups.new(name=n)).add([v.index],w,"REPLACE")
def malha(nome,vs,fs,uv):
    me=bpy.data.meshes.new(nome); me.from_pydata(vs,[],fs); l=me.uv_layers.new(name="UVMap")
    for p in me.polygons:
        p.use_smooth=True
        for i in p.loop_indices: l.data[i].uv=uv[p.index][i-p.loop_start]
    me.update(); o=bpy.data.objects.new(nome,me); bpy.context.scene.collection.objects.link(o); return o
def passo(x,a,b): t=min(max((x-a)/(b-a),0),1); return t*t*(3-2*t)
def contorno(base,z,n):
    """Raio do corpo em volta do eixo, por ângulo, na altura z."""
    r=np.zeros(n)
    for v in base.data.vertices[:13380]:
        p=v.co
        if abs(p.z-z)<.03 and abs(p.x)<.26:
            k=int((math.atan2(p.y,p.x)/(2*math.pi)%1)*n)%n; h=math.hypot(p.x,p.y)
            for d in (-2,-1,0,1,2): r[(k+d)%n]=max(r[(k+d)%n],h*math.cos(d*2*math.pi/n))
    return r
def saia(base,n,cor,cintura,barra,avental=None,so_avental=False):
    N=96;K=22;j=joelho=base.data.vertices; zq=cintura-.17; cin=contorno(base,cintura,N)+.012; qua=np.maximum(contorno(base,zq,N),contorno(base,zq-.06,N))+.018
    liso=lambda r:sum(np.roll(r,d)*w for d,w in zip(range(-6,7),np.hanning(15)[1:-1]))/np.hanning(15).sum()
    cin=np.maximum(cin,liso(cin)); qua=liso(liso(np.maximum(qua,cin)))+.006
    def raio(z,k):
        a=2*math.pi*k/N; t=(cintura-z)/(cintura-zq)
        if z>zq: r=cin[k]+(qua[k]-cin[k])*passo(t,0,1); q=0
        else: q=(zq-z)/(zq-barra); r=qua[k]+(.20-qua[k])*passo(q,0,.8)*.8+q*.095
        r+= (math.sin(a*13+.6*math.sin(a*3))*.5+math.sin(a*7+1.3)*.5)*.022*(q**.8 if q>0 else 0)+.003*math.sin(a*26)*(t<1)
        return r
    def tira(nome,ks,topo,fim,fora,fecha):
        vs=[];fs=[];uv=[];m=len(ks)
        for i in range(K):
            z=topo+(fim-topo)*i/(K-1)
            for k in ks:
                a=2*math.pi*k/N; r=raio(z,k%N)+fora*(1+1.2*i/(K-1)); vs.append((r*math.cos(a),r*math.sin(a),z+(.07*abs(2*(k-ks[0])/(m-1)-1)**4*i/(K-1) if so_avental and not fecha else 0)))
        for i in range(K-1):
            for s in range(m if fecha else m-1):
                e=(s+1)%m; fs.append((i*m+s,(i+1)*m+s,(i+1)*m+e,i*m+e)); u=lambda q:q*3/N; y=lambda q:1-q/(K-1)*1.6
                uv.append(((u(s),y(i)),(u(s),y(i+1)),(u(s+1),y(i+1)),(u(s+1),y(i))))
        o=malha(nome,vs,fs,uv); mo=o.modifiers.new("s","SOLIDIFY"); mo.thickness=.004; mo.offset=1 if fora else 0; bpy.context.view_layer.objects.active=o; bpy.ops.object.modifier_apply(modifier="s"); return o
    def pesos(p):
        d=passo(cintura-p.z,.04,.42); l=passo(p.x,-.24-.16*so_avental,.24+.16*so_avental); b=passo(-p.z,-.52,-.30)*.75
        d*=.85+.15*passo(-p.z,-.66,-.52); w={"pelvis":1-d}   # no máximo quatro ossos por vértice: onde a canela entra, a bacia já saiu
        for s,x in (("l",l),("r",1-l)): w["thigh_"+s]=d*x*(1-b); w["calf_"+s]=d*x*b
        return w
    o=[tira(n+"_saia",list(range(N)),cintura,barra,0,True)]
    o[0].data.materials.append(material("saia",pano(n+"_saia",cor,forca=.13),rug=.93)); o[0].data.materials[0].use_backface_culling=False
    if avental:
        c=int(N*.75); o.append(tira(n+"_avental",list(range(c-13+4*so_avental,c+14-4*so_avental)),cintura+.012,barra+.20,.022 if so_avental else .007,False)); o[1].data.materials.append(material("avental",pano(n+"_avental",avental,fio=5,forca=.12),rug=.92))
    if so_avental:   # avental de couro com a cinta, sobre a calça
        bpy.data.objects.remove(o[0]); o[0]=tira(n+"_cinta",list(range(N)),cintura+.014,cintura-.03,.010,True); o[0].data.materials.append(o[1].data.materials[0]); o[1].data.materials[0].node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value=.6
    [ossos(x,pesos) for x in o]; return o
def colete(base,camisa,n,cor,corte,medida=False):
    """Colete liso: o tronco do corpo afastado até passar por fora da camisa, aberto na frente e sem mangas."""
    import bmesh
    from mathutils.bvhtree import BVHTree
    e_=max(v.co.z for v in base.data.vertices[:13380])/1.763 if medida else 1.0   # as alturas daqui são as do aldeão
    o=base.copy(); o.data=base.data.copy(); o.name=n+"_colete"; bpy.context.scene.collection.objects.link(o)
    for m in [m for m in o.modifiers if m.type!="ARMATURE"]: o.modifiers.remove(m)
    if o.data.shape_keys: o.shape_key_clear()
    b=bmesh.new(); b.from_mesh(o.data); b.verts.ensure_lookup_table()
    bmesh.ops.delete(b,geom=[v for v in b.verts if v.index>=13380 or not corte-.12<v.co.z/e_<1.56],context="VERTS")
    faixa={}   # meio do tronco, da barriga às costas, por altura: a abertura fica só na frente (a cintura funda furava as costas)
    for v in b.verts:
        if abs(v.co.x)<.05: k=int(v.co.z/e_/.03); u=faixa.setdefault(k,[9,-9]); u[0]=min(u[0],v.co.y); u[1]=max(u[1],v.co.y)
    def frente(p):
        u=faixa.get(int(p.z/.03)) if p.z<1.32 else None; return p.y*e_<((u[0]+u[1])/2 if u else .02)
    def g(p):
        p=p/e_; meio=.024+passo(p.z,1.16,1.44)*.062
        return min(p.z-(corte-.05),.200-.058*passo(p.z,1.20,1.40)-abs(p.x),(abs(p.x)-meio) if frente(p) else 1,(math.hypot(p.x,p.y-.03)-.092) if p.z>(1.36 if p.y<.03 else 1.445) else 9)
    q={v:g(v.co) for v in b.verts}
    for e in list(b.edges):
        x,y=e.verts; u,w=q[x],q[y]
        if (u>0)!=(w>0) and min(abs(u),abs(w))>1e-5: _,v=bmesh.utils.edge_split(e,x,u/(u-w)); q[v]=0.0
    bmesh.ops.connect_verts(b,verts=[v for v in b.verts if q[v]==0.0])
    bmesh.ops.delete(b,geom=[f for f in b.faces if sum(q[v] for v in f.verts)<=0],context="FACES"); bmesh.ops.delete(b,geom=[v for v in b.verts if not v.link_faces],context="VERTS")
    for _ in range(12):   # o tecido estica por cima do relevo do corpo
        c={v:sum((e.other_vert(v).co for e in v.link_edges),Vector())/len(v.link_edges) for v in b.verts if not v.is_boundary}
        for v,k in c.items(): v.co=v.co.lerp(k,.5)
    if medida:   # nas costas o pano vai de uma omoplata à outra e cai reto: não entra no sulco da coluna nem cola na cintura
        tras=[v for v in b.verts if not frente(v.co/e_)]; lados={}
        for v in tras:
            if .045<abs(v.co.x)/e_<.105: k=int(v.co.z/.02); lados[k]=max(lados.get(k,-9),v.co.y)
        ks=sorted(lados); L=[lados[k] for k in ks]
        for _ in range(3): L=[(L[max(i-1,0)]+2*L[i]+L[min(i+1,len(L)-1)])/4 for i in range(len(L))]
        alto_=max(range(len(L)),key=lambda i:L[i] if ks[i]*.02/e_>1.2 else -9); pe_=max(L[:3])
        for i in range(alto_): r=pe_+(L[alto_]-pe_)*i/alto_; L[i]+=max(0,r-L[i])*.65
        def reta(z):
            f=min(max(z/.02-.5-ks[0],0),len(L)-1.001); i=int(f); return L[i]+(L[i+1]-L[i])*(f-i)
        for v in tras:
            x=abs(v.co.x)/e_; f=(1-passo(x,.075,.150))*(1-passo(v.co.z/e_,1.38,1.44)); v.co.y+=max(0,reta(v.co.z)-v.co.y)*f
        for _ in range(10):
            c={v:sum((e.other_vert(v).co for e in v.link_edges),Vector())/len(v.link_edges) for v in tras if not v.is_boundary}
            for v,k in c.items(): v.co=v.co.lerp(k,.5)
        for _ in range(4):   # gola, cavas e barra sem dentes
            c={}
            for v in b.verts:
                vz=[e.other_vert(v).co for e in v.link_edges if e.is_boundary] if v.is_boundary else []
                if len(vz)==2: c[v]=(vz[0]+vz[1])/2
            for v,k in c.items(): v.co=v.co.lerp(k,.5)
        for v in tras:   # ondas leves de pano solto, mais fortes na barra
            z=v.co.z/e_; v.co.y+=(1-passo(z,corte,1.28))*.0020*math.sin(v.co.x*45+z*9)
    b.normal_update(); arv=BVHTree.FromObject(camisa,bpy.context.evaluated_depsgraph_get()); inv=camisa.matrix_world.inverted(); d={}
    for v in b.verts:
        h=arv.ray_cast(inv@(v.co+v.normal*.12),-v.normal,.12); d[v]=.010+min(.12-h[3] if h[0] is not None else .01,.045)
    for _ in range(4): d={v:max(d[v],sum(d[e.other_vert(v)] for e in v.link_edges)/len(v.link_edges)) for v in d}
    for _ in range(5): d={v:.5*d[v]+.5*sum(d[e.other_vert(v)] for e in v.link_edges)/len(v.link_edges) for v in d}
    d={v:d[v]*(1-.45*passo(v.co.z,1.36,1.46)*(1-passo(v.co.y,-.02,.03))) for v in d}
    b.verts.ensure_lookup_table(); anel={v:0 for v in b.verts if v.is_boundary}; fila=list(anel)
    while fila:
        v=fila.pop(0)
        if anel[v]<3:
            for e in v.link_edges:
                u=e.other_vert(v)
                if u not in anel: anel[u]=anel[v]+1; fila.append(u)
    zc=min((v.co.z for v in b.verts if v.is_boundary and v.co.z>corte*e_+.05 and abs(v.co.x)>.12),default=1.17)-.10 if medida else 1.12   # logo abaixo da cava
    for v,k in anel.items():
        if v.co.z>1.12: d[v]*=(.92,.96,1,1)[k]
        if medida and zc<v.co.z<1.34 and abs(v.co.x)>.12: d[v]=min(d[v],.012+.005*k)   # na axila o raio acha a manga: sem o limite nasce um bico
    nn={v:v.normal.copy() for v in d}
    for v in d: v.co+=nn[v]*d[v]
    if medida:   # o que da camisa ainda passar por fora empurra o colete
        f={}
        for v in d: h=arv.ray_cast(inv@(v.co+nn[v]*.07),-nn[v],.078); f[v]=max(0,.078-h[3]) if h[0] is not None and h[1].dot(nn[v])>.2 and v.co.z<1.32 and (anel.get(v,9)>1 or v.co.z<zc) else 0
        for _ in range(2): f={v:max(f[v],.8*sum(f[e.other_vert(v)] for e in v.link_edges)/len(v.link_edges)) for v in f}
        for v in f: v.co+=nn[v]*min(f[v],0 if v.co.z>1.32 or anel.get(v,9)<2 and v.co.z>zc else .012 if v in anel and v.co.z>zc else .05)
        ax=[v for v in b.verts if zc<v.co.z<1.34 and abs(v.co.x)>.12]
        for _ in range(5):
            c={}
            for v in ax:
                vz=[e.other_vert(v).co for e in v.link_edges if e.is_boundary or not v.is_boundary]
                if vz: c[v]=sum(vz,Vector())/len(vz)
            for v,q in c.items(): v.co=v.co.lerp(q,.5)
        print('CAVA',n,zc); lx=max(abs(v.co.x) for v in b.verts if zc-.06<v.co.z<zc)   # a cava não passa da largura do tronco
        for v in ax: x=abs(v.co.x); v.co.x*=(lx+(x-lx)*.12)/x if x>lx else 1
    # trama contínua em volta do tronco: as emendas do mapa do corpo riscavam as costas de cima a baixo
    uv=b.loops.layers.uv.active; cy=sum(v.co.y for v in b.verts)/len(b.verts)
    for f in b.faces:
        for l in f.loops: p=l.vert.co; l[uv].uv=(.5+math.atan2(p.x,p.y-cy)*.15/.5,p.z/.5)
    b.normal_update(); b.to_mesh(o.data); b.free()
    if medida:   # o colete acompanha o tronco, não o braço: senão a cava vira um bico quando o braço desce
        gs={x.index:x.name for x in o.vertex_groups}; tr_=o.vertex_groups.get("spine_03")
        for v in o.data.vertices:
            for x in [(g_.group,g_.weight) for g_ in v.groups if gs[g_.group].startswith("upperarm")]: o.vertex_groups[x[0]].add([v.index],x[1]*.15,"REPLACE"); tr_.add([v.index],x[1]*.85,"ADD")
    m=material("colete",pano(n+"_colete",cor,fio=9,forca=.05),rug=.62); m.use_backface_culling=False; poe(o,m)
    # a camisa coberta pelo colete sai: nada fura o couro quando o corpo dobra
    c=bmesh.new(); c.from_mesh(camisa.data); w=camisa.matrix_world
    bmesh.ops.delete(c,geom=[f for f in c.faces if all(g(w@v.co)>.016 and (w@v.co).z>(corte-.022)*e_ for v in f.verts)],context="FACES"); c.to_mesh(camisa.data); c.free()
    m=o.modifiers.new("s","SOLIDIFY"); m.thickness=.0035; m.offset=1; bpy.context.view_layer.objects.active=o
    while o.modifiers[0]!=m: bpy.ops.object.modifier_move_up(modifier="s")
    bpy.ops.object.modifier_apply(modifier="s"); return o
def pinta_barba(b,a,forca,cor):
    """Barba curta na textura da pele: máscara pelo lugar do rosto, com fios."""
    H,W=a.shape[:2]; me=b.data; vs=me.vertices; z=np.array([v.co.z for v in vs[:13380]]); topo=z.max(); uv=me.uv_layers[0].data
    ys=[v.co for v in vs[:13380] if v.co.z>topo-.26 and abs(v.co.x)<.012]; nariz=min((p for p in ys if p.z>topo-.17),key=lambda p:p.y); queixo=min((p for p in ys if p.z<nariz.z-.055),key=lambda p:p.y)
    d=nariz.z-queixo.z; zb=nariz.z-d*.53; M=np.zeros((H,W),np.float32)
    def mask(p):
        t=abs(p.x); baixo=passo(p.z,queixo.z-.045,queixo.z-.015); y=nariz.y+.035
        cima=nariz.z-d*.24-passo(t,.022,.040)*d*.10+passo(t,.050,.072)*.055
        m=baixo*(1-passo(p.z,cima-.004,cima+.012)); m*=1-passo(p.y,y+.075,y+.10)
        boca=((t/.027)**2+((p.z-zb)/.0095)**2); m*=passo(boca,.8,1.5)
        return m
    for p in me.polygons:
        ps=[vs[i].co for i in p.vertices]
        if max(p.vertices)>=13380 or ps[0].z<queixo.z-.09 or ps[0].z>nariz.z+.06: continue
        us=[(uv[l].uv[0]*W,uv[l].uv[1]*H) for l in p.loop_indices]
        for tr in ((0,1,2),(0,2,3))[:len(ps)-2]:
            A,B,C=[np.array(us[i]) for i in tr]; P=[ps[i] for i in tr]; x0,y0=np.floor(np.minimum(np.minimum(A,B),C)).astype(int); x1,y1=np.ceil(np.maximum(np.maximum(A,B),C)).astype(int)
            det=(B[0]-A[0])*(C[1]-A[1])-(C[0]-A[0])*(B[1]-A[1])
            if abs(det)<1e-6: continue
            for yy in range(max(y0,0),min(y1+1,H)):
                for xx in range(max(x0,0),min(x1+1,W)):
                    q=(xx+.5-A[0],yy+.5-A[1]); u=(q[0]*(C[1]-A[1])-(C[0]-A[0])*q[1])/det; v=((B[0]-A[0])*q[1]-q[0]*(B[1]-A[1]))/det
                    if u>-.02 and v>-.02 and u+v<1.02: M[yy,xx]=mask(P[0]*(1-u-v)+P[1]*u+P[2]*v)
    fio=RNG.random((H,W)); fio=(fio+np.roll(fio,1,0)+np.roll(fio,1,1)+np.roll(fio,2,0))/4; M=M*forca*np.clip(.72+(fio-.5)*1.3,0,1)
    for k in range(3): a[...,k]=a[...,k]*(1-M)+cor[k]*M
    return a

def cheio(alto,desce):
    """Cabelo preso com volume no alto e a linha da testa mais baixa."""
    def f(b,pecas,n):
        o=next(x for x in pecas if any(h in x.name for h in ("ponytail","short","bob","braid","long0","afro"))); vs=o.data.vertices; w=o.matrix_world; i=w.inverted()
        P=[w@v.co for v in vs]; topo=max(p.z for p in P); frente=min(p.y for p in P if p.z>topo-.12); N=[(w.to_3x3()@v.normal).normalized() for v in vs]
        for v,p,m in zip(vs,P,N):
            cabeca=passo(p.z,topo-.15,topo-.06); testa=(1-passo(p.y,frente,frente+.045))*passo(p.z,topo-.13,topo-.07)
            fora=Vector((m.x*.6,m.y*.5,max(m.z,.35))); q=p+fora*(alto*cabeca*(1-.75*testa)); arco=desce*(.15+1.5*passo(abs(p.x),.004,.062))+.0028*math.sin(p.x*210)+.0022*math.sin(p.x*95+1); q+=Vector((0,-.006,-arco))*testa; v.co=i@q
        return []
    return f
def crespo(cor,alto=.013):
    """Cabelo crespo curto: uma casca só, fechada e fosca, que nasce rente na linha da testa. Sem cartões."""
    def f(b,pecas,n):
        import bmesh
        i_=next(i for i,x in enumerate(pecas) if "afro" in x.name); velho=pecas[i_]; w=b.matrix_world; q=bmesh.new(); q.from_mesh(b.data); q.transform(w); q.verts.ensure_lookup_table()
        for l in list(q.verts.layers.deform.values()): q.verts.layers.deform.remove(l)
        topo=max(v.co.z for v in q.verts if v.index<13380); bmesh.ops.delete(q,geom=[v for v in q.verts if v.index>=13380 or v.co.z<topo-.27],context="VERTS")
        cab=[v.co for v in q.verts if v.co.z>topo-.11]; cy=(min(p.y for p in cab)+max(p.y for p in cab))/2
        # a orelha fica de fora: na altura dela só conta o que está rente ao crânio
        ore=[max((v.co.copy() for v in q.verts if topo-.20<v.co.z<topo-.08),key=lambda p:p.x*s) for s in(1,-1)]
        CH=((0,.052),(22,.050),(40,.056),(56,.082),(68,.108),(82,.122),(96,.105),(112,.135),(135,.166),(180,.176))
        def linha(a):
            for (a0,z0),(a1,z1) in zip(CH,CH[1:]):
                if a<=a1: return z0+(z1-z0)*passo(a,a0,a1)
            return CH[-1][1]
        def g(p):
            a=math.degrees(math.atan2(abs(p.x),-(p.y-cy))); o=ore[0 if p.x>0 else 1]
            return min(p.z-(topo-linha(a)),math.hypot((p.y-o.y+.012)/.62,p.z-o.z+.012)-.036)
        bmesh.ops.subdivide_edges(q,edges=[e for e in q.edges if min(g(v.co) for v in e.verts)>-.03],cuts=2,use_grid_fill=True,smooth=.6)
        G={v:g(v.co) for v in q.verts}
        for e in list(q.edges):
            x,y=e.verts; u,k=G[x],G[y]
            if (u>0)!=(k>0) and min(abs(u),abs(k))>1e-5: _,v=bmesh.utils.edge_split(e,x,u/(u-k)); G[v]=0.0
        bmesh.ops.connect_verts(q,verts=[v for v in q.verts if G[v]==0.0])
        bmesh.ops.delete(q,geom=[f_ for f_ in q.faces if sum(G[v] for v in f_.verts)<=1e-7],context="FACES"); bmesh.ops.delete(q,geom=[v for v in q.verts if not v.link_faces],context="VERTS")
        bmesh.ops.triangulate(q,faces=q.faces[:]); q.normal_update(); N={v:v.normal.copy() for v in q.verts}
        for _ in range(4): N={v:(N[v]+sum((N[e.other_vert(v)] for e in v.link_edges),Vector())).normalized() for v in N}
        from mathutils import noise
        for v in N:
            r=passo(G[v],-.004,.030); v.co+=N[v]*(.0006+alto*r*(.3+.7*passo(v.co.z,topo-.20,topo-.12))*(1+.14*noise.noise(v.co*70)+.22*noise.noise(v.co*190)))
        for _ in range(1):
            c={v:sum((e.other_vert(v).co for e in v.link_edges),Vector())/len(v.link_edges) for v in q.verts if not v.is_boundary}
            for v,k in c.items(): v.co=v.co.lerp(k,.2)
        r=bmesh.ops.extrude_edge_only(q,edges=[e for e in q.edges if e.is_boundary])   # a borda vira para dentro: não sobra fresta
        for v in [v for v in r["geom"] if isinstance(v,bmesh.types.BMVert)]:
            vz=[N[e.other_vert(v)] for e in v.link_edges if e.other_vert(v) in N]; v.co-=(vz[0] if vz else Vector())*.012
        for l in list(q.loops.layers.uv.values()): q.loops.layers.uv.remove(l)
        uv=q.loops.layers.uv.new("UVMap"); ce=Vector((0,cy,topo-.10))
        for f_ in q.faces:
            for l in f_.loops: d=l.vert.co-ce; r=math.acos(max(-1,min(1,d.normalized().z)))*.1/.44; a=math.atan2(d.y,d.x); l[uv].uv=(.5+r*math.cos(a),.5+r*math.sin(a))
        me=bpy.data.meshes.new(n+"_afro"); q.transform(w.inverted()); q.to_mesh(me); q.free(); nome=velho.name; o=bpy.data.objects.new("x",me); bpy.context.scene.collection.objects.link(o); o.matrix_world=w; o.parent=velho.parent
        bpy.data.objects.remove(velho); o.name=nome; o["casca"]=1
        cb=o.vertex_groups.new(name="head"); pc=o.vertex_groups.new(name="neck_01"); zn=topo-.15
        for v in me.vertices: z=(w@v.co).z; k=passo(z,zn-.07,zn); cb.add([v.index],k,"REPLACE"); pc.add([v.index],1-k,"REPLACE")
        # caracóis: pontos soltos de uns 3 mm, com o vão entre eles escuro
        L=1024; rng=np.random.default_rng(11); m=np.zeros((L,L),np.float32); yy,xx=np.mgrid[-7:8,-7:8]
        for x,y,r,h in zip(rng.integers(0,L,26000),rng.integers(0,L,26000),rng.uniform(2.5,5.5,26000),rng.uniform(.45,1,26000)):
            d=np.sqrt(xx**2+yy**2)/r; k=h*np.clip(1-d**2,0,1)*(.72+.28*np.cos(d*5)); I=np.ix_((y+yy[:,0])%L,(x+xx[0])%L); m[I]=np.maximum(m[I],k)
        a=np.ones((L,L,4),np.float32)
        for k in range(3): a[...,k]=np.clip(cor[k]*(.42+1.05*m),0,1)
        gy,gx=np.gradient(m); no=np.ones((L,L,4),np.float32); nz=1/np.sqrt((gx*2.2)**2+(gy*2.2)**2+1); no[...,0]=.5-gx*2.2*nz*.5; no[...,1]=.5-gy*2.2*nz*.5; no[...,2]=.5+nz*.5
        poe(o,material("cabelo",salva(n+"_crespo",a,L),salva(n+"_crespo_n",no,L),rug=.97)); pecas[i_]=o
        for p in o.data.polygons: p.use_smooth=True
        return []
    return f
def pinta_couro(b,cabelo,a,cor,raio=.013):
    """Fios que nascem na pele em volta do cabelo: a linha some aos poucos em vez de acabar num corte."""
    from mathutils.kdtree import KDTree
    H,W=a.shape[:2]; me=b.data; vs=me.vertices; w=cabelo.matrix_world; tx=next(q.image for q in cabelo.data.materials[0].node_tree.nodes if q.type=="TEX_IMAGE"); tw,th=tx.size; al=np.empty(tw*th*4,np.float32); tx.pixels.foreach_get(al); al=al.reshape(th,tw,4)[...,3]
    cheios=set(); luv=cabelo.data.uv_layers[0].data   # só onde o cabelo é opaco: as pontas transparentes passam por cima da testa
    for p in cabelo.data.polygons:
        for l in p.loop_indices:
            x,y=luv[l].uv
            if al[int(y%1*th)%th,int(x%1*tw)%tw]>.6: cheios.add(cabelo.data.loops[l].vertex_index)
    ps=[w@cabelo.data.vertices[i].co for i in sorted(cheios)]; k=KDTree(len(ps)); [k.insert(p,i) for i,p in enumerate(ps)]; k.balance()
    topo=max(p.z for p in ps); uv=me.uv_layers[0].data; M=np.zeros((H,W),np.float32); fio=RNG.random((H,W)); fio=(fio+np.roll(fio,1,0)+np.roll(fio,2,0))/3
    for p in me.polygons:
        if max(p.vertices)>=13380: continue
        c=[vs[i].co for i in p.vertices]
        if c[0].z<topo-.17 or min(k.find(x)[2] for x in c)>raio*2: continue
        us=[np.array((uv[l].uv[0]*W,uv[l].uv[1]*H)) for l in p.loop_indices]; ds=[k.find(x)[2] for x in c]
        for tr in ((0,1,2),(0,2,3))[:len(c)-2]:
            A,B,C=[us[i] for i in tr]; d=[ds[i] for i in tr]; det=(B[0]-A[0])*(C[1]-A[1])-(C[0]-A[0])*(B[1]-A[1])
            if abs(det)<1e-6: continue
            x0,y0=np.floor(np.minimum(np.minimum(A,B),C)).astype(int); x1,y1=np.ceil(np.maximum(np.maximum(A,B),C)).astype(int)
            for yy in range(max(y0,0),min(y1+1,H)):
                for xx in range(max(x0,0),min(x1+1,W)):
                    q=(xx+.5-A[0],yy+.5-A[1]); u=(q[0]*(C[1]-A[1])-(C[0]-A[0])*q[1])/det; v=((B[0]-A[0])*q[1]-q[0]*(B[1]-A[1]))/det
                    if u>-.02 and v>-.02 and u+v<1.02: M[yy,xx]=1-passo(d[0]*(1-u-v)+d[1]*u+d[2]*v,raio*.15,raio*1.25)
    M=np.clip(M*1.35-(1-M)*fio*1.6,0,.92)
    for c in range(3): a[...,c]=a[...,c]*(1-M)+cor[c]*M
    return a
def pessoa(q):
    bpy.ops.wm.read_factory_settings(use_empty=True); bpy.ops.preferences.addon_enable(module="bl_ext.blender_org.mpfb")
    n=q["nome"]; b=HS.create_human(mask_helpers=True,detailed_helpers=True,extra_vertex_groups=True,feet_on_ground=True,scale=.1,macro_detail_dict=q["macro"])
    for p,v in q["alvos"].items():
        if p.startswith("*"):
            pasta,r=p[1:].split("/"); alvo(b,pasta+"/l-"+r,v); alvo(b,pasta+"/r-"+r,v)
        else: alvo(b,p,v)
    rig=HS.add_builtin_rig(b,"game_engine")
    b.name=n+"_corpo"
    # pele
    a=img_np(os.path.join(D,"skins",q["pele"],arq("skins",q["pele"],"diffuse") or arq("skins",q["pele"],""))); a=a*np.array(q["tom"]+[1.0],np.float32)
    pecas=[b]
    for sub,nome,mat,tipo in q["pecas"]:
        o=peca(b,sub,nome,tipo); mat(o,n); pecas.append(o)
    # sem subdivisão nem formas: a malha vai pronta
    dep=bpy.context.evaluated_depsgraph_get()
    TS.bake_targets(b)
    while a.shape[0]>2048: a=(a[::2,::2]+a[1::2,::2]+a[::2,1::2]+a[1::2,1::2])/4
    if q.get("barba"): a=pinta_barba(b,a,*q["barba"])
    if q.get("cheio"): cheio(*q["cheio"])(b,pecas,n)
    if q.get("crespo"): crespo(*q["crespo"])(b,pecas,n)
    a=pinta_couro(b,next(x for x in pecas if any(h in x.name for h in ("ponytail","short","bob","braid","long0","afro"))),a,q["couro"],q.get("raiz",.013))
    poe(b,material("pele",salva(n+"_pele",a,2048),rug=.58))
    for f in q.get("extras",[]): pecas+=f(b,pecas,n)
    return rig,pecas

def bainha(o,zc,sobra=.03,fora=.007):
    """Corta a camisa da calça num plano, na altura `zc`, e desce uma barra reta por cima do cós."""
    import bmesh
    b=bmesh.new(); b.from_mesh(o.data); b.transform(o.matrix_world)
    bmesh.ops.bisect_plane(b,geom=b.verts[:]+b.edges[:]+b.faces[:],plane_co=(0,0,zc),plane_no=(0,0,1),dist=1e-4)
    mao=lambda f:abs(f.calc_center_median().x)>.24 and f.calc_center_median().z>zc-.38   # punhos e mãos descem abaixo do cinto: continuam camisa
    for f in b.faces: f.material_index=0 if f.calc_center_median().z>zc or mao(f) else 1
    bmesh.ops.split_edges(b,edges=[e for e in b.edges if len({f.material_index for f in e.link_faces})>1])
    b.normal_update(); cam=[v for v in b.verts if v.link_faces and v.link_faces[0].material_index==0 and zc-1e-3<v.co.z<zc+.06 and abs(v.co.x)<.24]
    d={v:Vector((v.normal.x,v.normal.y,0)).normalized()*fora*(1-passo(v.co.z,zc,zc+.06)) for v in cam}
    for v,x in d.items(): v.co+=x
    r=bmesh.ops.extrude_edge_only(b,edges=[e for e in b.edges if e.is_boundary and all(abs(v.co.z-zc)<1e-3 and v in d for v in e.verts)])
    for v in r["geom"]:
        if isinstance(v,bmesh.types.BMVert): v.co.z-=sobra
    for f in b.faces: f.smooth=True
    b.transform(o.matrix_world.inverted()); b.to_mesh(o.data); b.free()
def mangas(t,osso="lowerarm_",junto=-.03,dobra=1.0):
    """Mangas cortadas em `t` do osso (antebraço: arregaçadas, com a dobra)."""
    def f(b,p,n):
        import bmesh
        o=p[5]; rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); q=bmesh.new(); q.from_mesh(o.data); q.transform(o.matrix_world)
        for s in "lr":
            k=rig.data.bones[osso+s]; a=rig.matrix_world@k.head_local; e=((rig.matrix_world@k.tail_local)-a); c=a+e*t; e.normalize(); lado=1 if a.x>0 else -1
            braco=lambda v:v.co.x*lado>abs(a.x)+junto and v.co.z>a.z-.5
            for m in b.modifiers:   # a pele que a manga cobria volta a aparecer
                if m.type=="MASK" and m.invert_vertex_group and (g:=b.vertex_groups.get(m.vertex_group)): g.remove([v.index for v in b.data.vertices if (w:=b.matrix_world@v.co).x*lado>abs(a.x)+junto and (w-c).dot(e)>-.03])
            bmesh.ops.bisect_plane(q,geom=[x for x in q.verts if braco(x)]+[x for x in q.edges if all(map(braco,x.verts))]+[x for x in q.faces if all(map(braco,x.verts))],plane_co=c,plane_no=e,dist=1e-4)
            bmesh.ops.delete(q,geom=[x for x in q.faces if all(map(braco,x.verts)) and (x.calc_center_median()-c).dot(e)>0],context="FACES")
            anel=[x for x in q.edges if x.is_boundary and all(braco(v) and abs((v.co-c).dot(e))<1e-3 for v in x.verts)]
            for fora,volta in ((.009*dobra,.004),(.002*dobra,-.055*dobra-.012*(1-dobra)),(-.006*dobra,.0)):
                g=bmesh.ops.extrude_edge_only(q,edges=anel)["geom"]
                for v in [x for x in g if isinstance(x,bmesh.types.BMVert)]: d=v.co-c; d-=e*d.dot(e); v.co+=d.normalized()*fora+e*volta
                anel=[x for x in g if isinstance(x,bmesh.types.BMEdge) and x.is_boundary]
        for x in q.faces: x.smooth=True
        bmesh.ops.recalc_face_normals(q,faces=q.faces[:]); q.transform(o.matrix_world.inverted()); q.to_mesh(o.data); q.free()
        for m in o.data.materials: m.use_backface_culling=False
        return []
    return f
def sob_chapeu(b,p,n):
    import bmesh
    h=next(x for x in p if "fedora" in x.name); c=next(x for x in p if "short" in x.name); aba=min((h.matrix_world@v.co).z for v in h.data.vertices)+.006
    q=bmesh.new(); q.from_mesh(c.data); bmesh.ops.delete(q,geom=[v for v in q.verts if (c.matrix_world@v.co).z>aba],context="VERTS"); q.to_mesh(c.data); q.free(); return []
def pescoco(b,p,n):
    """A pele do pescoço que a gola larga deixa à mostra."""
    rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); z=(rig.matrix_world@rig.data.bones["neck_01"].head_local).z-.05
    for m in b.modifiers:
        if m.type=="MASK" and m.invert_vertex_group and (g:=b.vertex_groups.get(m.vertex_group)): g.remove([v.index for v in b.data.vertices if (w:=b.matrix_world@v.co).z>z and abs(w.x)<.11])
    return []
def curvado(quanto):
    """Costas de velho: do meio das costas para cima tudo vai para a frente e desce um pouco."""
    def f(b,p,n):
        topo=max((b.matrix_world@v.co).z for v in b.data.vertices[:13380])
        for o in p:
            w=o.matrix_world; i=w.inverted()
            for v in o.data.vertices:
                q=w@v.co; k=passo(q.z,topo*.62,topo*.90)
                if k>0: q.y-=quanto*k; q.z-=quanto*.3*k; v.co=i@q
        return []
    return f
def mochila(lona,couro):
    """Mochila de lona nas costas, com tampa e alças de couro que contornam os ombros. Vai com o peito."""
    def f(b,p,n):
        import bmesh
        from mathutils.bvhtree import BVHTree
        rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); zn=(rig.matrix_world@rig.data.bones["neck_01"].head_local).z
        arv=[]
        for x in [p[5],b]+[x for x in bpy.data.objects if x.name==n+"_colete"]:   # por cima do colete, se houver
            q=bmesh.new(); q.from_mesh(x.data); q.transform(x.matrix_world); arv.append(BVHTree.FromBMesh(q)); q.free()
        def fora(o,d,m=.6):   # superfície mais de fora na direção d
            h=[a.ray_cast(o+d*m,-d,m) for a in arv]; h=[x for x in h if x[0] is not None]
            return max(h,key=lambda x:(x[0]-o).dot(d))[:2] if h else (o,d)
        zc=zn-.235; ya=max(fora(Vector((x,0,z)),Vector((0,1,0)))[0].y for x in (-.09,0,.09) for z in (zc-.16,zc,zc+.14))-.004
        ml=material("lona",pano(n+"_lona",lona,fio=5,forca=.12),rug=.9); mc=material("couro",pano(n+"_couro",couro,fio=9,forca=.05),rug=.55); mf=material("fivela",pano(n+"_fivela",(.50,.42,.28),fio=9,forca=.05),rug=.35,met=.9)
        for m in (ml,mc,mf): m.use_backface_culling=False
        partes=[]
        def fecha(q,nome,m,liso=2):
            me=bpy.data.meshes.new(nome); q.normal_update(); q.to_mesh(me); q.free(); o=bpy.data.objects.new(nome,me); bpy.context.scene.collection.objects.link(o)
            vl=bpy.context.view_layer; bpy.ops.object.select_all(action="DESELECT"); vl.objects.active=o; o.select_set(True)
            if liso: s=o.modifiers.new("s","SUBSURF"); s.levels=liso; bpy.ops.object.modifier_apply(modifier="s")
            bpy.ops.object.mode_set(mode="EDIT"); bpy.ops.mesh.select_all(action="SELECT"); bpy.ops.uv.cube_project(cube_size=.35); bpy.ops.object.mode_set(mode="OBJECT"); o.data.uv_layers[0].name="UVMap"
            poe(o,m); partes.append(o); return o
        def bloco(c,meia,nome,m,quina=.032,forma=None,liso=2):
            q=bmesh.new(); bmesh.ops.create_cube(q,size=2)
            for v in q.verts: v.co=Vector((v.co.x*meia[0],v.co.y*meia[1],v.co.z*meia[2]))
            bmesh.ops.bevel(q,geom=q.edges[:],offset=min(quina,min(meia)*.7),segments=2,affect="EDGES",profile=.6)
            bmesh.ops.subdivide_edges(q,edges=[e for e in q.edges if e.calc_length()>.08],cuts=2,use_grid_fill=True)
            for v in q.verts:
                if forma: v.co=forma(v.co.copy())
                v.co+=Vector(c)
            return fecha(q,nome,m,liso)
        L,A,P=.150,.205,.075   # meia largura, meia altura, meia fundura
        def corpo(v):   # mais cheia embaixo, com o pano cedendo
            h=v.z/A; v.x*=1-.10*max(h,0)+.03*math.cos(h*2.2); 
            if v.y>0: v.y*=1.12-.24*max(h,0)+.10*(1-(v.x/L)**2)*(1-h*h)
            v.x+=.004*math.sin(v.z*46+v.y*20); return v
        y0=ya+P; bloco((0,y0,zc),(L,P,A),n+"_mochila",ml,.045,corpo)
        def tampa(v):
            if v.z<0 and v.y>0: v.z-=.012*(1-(v.x/L)**2)
            v.y+=.012 if v.y>0 else 0; return v
        bloco((0,y0+.006,zc+A-.052),(L*.955,P+.006,.066),n+"_mochila_tampa",ml,.036,tampa)
        bloco((0,y0+P*1.12+.016,zc-.085),(L*.66,.026,.082),n+"_mochila_bolso",ml,.022)
        bloco((0,y0+P*1.12+.022,zc-.028),(L*.68,.030,.030),n+"_mochila_aba",ml,.016)
        for s in (-1,1): bloco((s*(L+.012),y0-.004,zc-.075),(.026,.046,.085),n+f"_mochila_lado{s}",ml,.020)
        def faixa(pts,larg,esp,nome,m,fechada=False):   # pts: (ponto, normal, lado)
            q=bmesh.new(); an=[]
            for c,nn,la in pts: an.append([q.verts.new(c+la*(larg/2*x)+nn*(esp*y)) for x,y in ((-1,0),(-.96,1),(.96,1),(1,0))])
            for i in range(len(an) if fechada else len(an)-1):
                a,d=an[i],an[(i+1)%len(an)]
                for k in range(4): q.faces.new((a[k],a[(k+1)%4],d[(k+1)%4],d[k]))
            bmesh.ops.recalc_face_normals(q,faces=q.faces[:]); return fecha(q,nome,m,0)
        X=Vector((1,0,0)); Y=Vector((0,1,0)); Z=Vector((0,0,1))
        for s in (-1,1):   # tiras da tampa, com fivela
            x=s*.078; cam=[(y0+P*.6,zc+A+.020),(y0+P*1.08,zc+A+.006),(y0+P*1.30+.010,zc+A-.045),(y0+P*1.34+.012,zc+A-.11),(y0+P*1.36+.008,zc+.02),(y0+P*1.30,zc-.02)]
            pts=[]
            for i,(y,z) in enumerate(cam):
                a,d=cam[max(i-1,0)],cam[min(i+1,len(cam)-1)]; t_=Vector((0,d[0]-a[0],d[1]-a[1])).normalized(); pts.append((Vector((x,y,z)),Vector((0,-t_.z,t_.y)),X))
            faixa(pts,.026,.006,n+f"_mochila_tira{s}",mc)
            bloco((x,y0+P*1.36+.018,zc+.055),(.018,.005,.015),n+f"_mochila_fivela{s}",mf,.003,liso=0)
        for s in (-1,1):   # alças: de cima da mochila, por cima do ombro, pelo peito e por baixo do braço até as costas
            pts=[]; co=Vector((0,.02,zn-.20))
            for i in range(26):
                a=math.radians(48-175*i/25); d=Vector((0,math.sin(a),math.cos(a))); x=.120+.012*passo(i/25,.35,1)
                h,nn=fora(co+X*(s*x),d,.27); pts.append((h,nn if nn.dot(d)>0 else -nn))
            z0=pts[-1][0].z; f0=math.atan2(-(pts[-1][0].y-.01),abs(pts[-1][0].x))
            for i in range(1,15):
                k=i/14; a=f0+(-1.05-f0)*k; d=Vector((s*math.cos(a),-math.sin(a),0)); h,nn=fora(Vector((0,.01,z0-.05*k)),d,.24); pts.append((h,nn if nn.dot(d)>0 else -nn))
            for _ in range(5): pts=[pts[0]]+[((pts[i-1][0]+pts[i][0]*2+pts[i+1][0])/4,(pts[i-1][1]+pts[i][1]+pts[i+1][1]).normalized()) for i in range(1,len(pts)-1)]+[pts[-1]]
            saida=[]
            for i,(h,nn) in enumerate(pts):
                t_=(pts[min(i+1,len(pts)-1)][0]-pts[max(i-1,0)][0]).normalized(); la=t_.cross(nn).normalized(); saida.append((h+nn*.008,nn,la))
            faixa(saida,.042,.008,n+f"_mochila_alca{s}",mc)
        # tudo numa peça só, presa ao peito; a alça da frente acompanha um pouco a cintura
        bpy.ops.object.select_all(action="DESELECT"); [o.select_set(True) for o in partes]; bpy.context.view_layer.objects.active=partes[0]; bpy.ops.object.join(); o=partes[0]
        ossos(o,lambda v:{"spine_02":1.0}); return [o]
    return f
def cinto(couro):
    def f(b,p,n):
        N=96; rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); o=p[5]; zs=[(o.matrix_world@v.co).z for q in o.data.polygons if q.material_index==1 for v in (o.data.vertices[i] for i in q.vertices)]; z=max(zs)-.052
        r=np.zeros(N)
        for i in {i for q in o.data.polygons if q.material_index==1 for i in q.vertices}:
            q=o.matrix_world@o.data.vertices[i].co
            if abs(q.z-z)<.03 and abs(q.x)<.24:
                k=int((math.atan2(q.y,q.x)/(2*math.pi)%1)*N)%N
                for d in (-2,-1,0,1,2): r[(k+d)%N]=max(r[(k+d)%N],math.hypot(q.x,q.y))
        r=sum(np.roll(r,d) for d in range(-3,4))/7; vs=[];fs=[];uv=[]
        for zz,f_ in ((z-.02,.000),(z-.019,.004),(z+.019,.004),(z+.02,.000)):
            for k in range(N): a=2*math.pi*(k+.5)/N; vs.append(((r[k]+f_)*math.cos(a),(r[k]+f_)*math.sin(a),zz))
        for i in range(3):
            for k in range(N): e=(k+1)%N; fs.append((i*N+k,i*N+e,(i+1)*N+e,(i+1)*N+k)); uv.append(((k/8,i/3),((k+1)/8,i/3),((k+1)/8,(i+1)/3),(k/8,(i+1)/3)))
        c=malha(n+"_cinto",vs,fs,uv); m=material("couro",pano(n+"_cinto",couro,fio=9,forca=.05),rug=.55); m.use_backface_culling=False; poe(c,m); ossos(c,lambda v:{"pelvis":1.0}); return [c]
    return f
def casca(b,n,nome,linha,alto,cor=None,mat=None,liso=6):
    """Peça que veste a cabeça: o crânio acima de `linha(ângulo desde a testa)` (m abaixo do topo) afastado `alto` m, com a borda dobrada."""
    import bmesh
    w=b.matrix_world; q=bmesh.new(); q.from_mesh(b.data); q.transform(w); q.verts.ensure_lookup_table()
    topo=max(v.co.z for v in q.verts if v.index<13380); bmesh.ops.delete(q,geom=[v for v in q.verts if v.index>=13380 or v.co.z<topo-.24],context="VERTS")
    cab=[v.co for v in q.verts if v.co.z>topo-.11]; cy=(min(p.y for p in cab)+max(p.y for p in cab))/2; ce=Vector((0,cy,topo-.115))
    # a orelha não entra: forma lisa pelo raio do crânio em cada direção
    N=72; K=20; R=[]
    from mathutils.bvhtree import BVHTree
    arv=BVHTree.FromBMesh(q); q.free()
    for k in range(N):
        a=2*math.pi*k/N; ang=math.degrees(abs((a+math.pi/2+math.pi)%(2*math.pi)-math.pi)); zb=topo-linha(ang); e0=math.atan2(zb-ce.z,.095); linha_=[]
        for i in range(K+1):
            e=e0+(math.pi/2-e0)*i/K; d=Vector((math.cos(e)*math.cos(a),math.cos(e)*math.sin(a),math.sin(e))); h=arv.ray_cast(ce+d*.3,-d,.3); r=(h[0]-ce).length if h[0] is not None else .10
            linha_.append(min(r,.118) if ang<150 and abs(abs(ang)-95)<35 and e<.1 else r)
        R.append(linha_)
    R=np.array(R)
    for _ in range(liso): R=(np.roll(R,1,0)+2*R+np.roll(R,-1,0))/4; R[:,1:-1]=(R[:,:-2]+2*R[:,1:-1]+R[:,2:])/4
    R[:,-1]=R[:,-1].mean(); vs=[];fs=[];uv=[]
    def ponto(k,i,mais):
        a=2*math.pi*k/N; ang=math.degrees(abs((a+math.pi/2+math.pi)%(2*math.pi)-math.pi)); e0=math.atan2(-linha(ang)+.115,.095); e=e0+(math.pi/2-e0)*i/K; r=R[k%N][i]+mais
        return ce+Vector((math.cos(e)*math.cos(a),math.cos(e)*math.sin(a),math.sin(e)))*r
    filas=[(0,-.004),(0,alto*1.25),(1,alto*1.35),(2,alto*1.35),(2,alto)]+[(i,alto*(1+.25*math.sin(math.pi*i/K))) for i in range(3,K+1)]
    for i,m in filas:
        for k in range(N): vs.append(tuple(ponto(k,i,m)))
    for i in range(len(filas)-1):
        for k in range(N): e=(k+1)%N; fs.append((i*N+k,i*N+e,(i+1)*N+e,(i+1)*N+k)); uv.append(tuple(((x)/18,y/8) for x,y in((k,i),(k+1,i),(k+1,i+1),(k,i+1))))
    o=malha(n+"_"+nome,vs,fs,uv); poe(o,mat or material(nome,pano(n+"_"+nome,cor,fio=5,forca=.12),rug=.92)); o.data.materials[0].use_backface_culling=False; ossos(o,lambda v:{"head":1.0}); o["casca"]=1; return o,topo
def apara(p,z):
    """O cabelo que sobraria por cima da peça sai."""
    import bmesh
    c=next((x for x in p if any(h in x.name for h in("short","pony","afro","bob","braid","long0"))),None)
    if not c: return
    q=bmesh.new(); q.from_mesh(c.data); bmesh.ops.delete(q,geom=[v for v in q.verts if (c.matrix_world@v.co).z>z((c.matrix_world@v.co))],context="VERTS"); q.to_mesh(c.data); q.free()
BORDA=lambda a:.062+.050*passo(a,25,110)+.018*passo(a,110,180)   # da testa à nuca, por cima da orelha
def gorro(cor,alto=.006):
    """Gorro ou lenço amarrado, de pano grosso."""
    def f(b,p,n):
        o,topo=casca(b,n,"gorro",BORDA,alto,cor); cy=sum(v.co.y for v in o.data.vertices)/len(o.data.vertices)
        L=lambda q:math.degrees(math.atan2(abs(q.x),-(q.y-cy)))
        apara(p,lambda q:-9 if L(q)<62 else topo-BORDA(L(q))-.002); return [o]   # na testa não sobra franja
    return f
def ferro(n,cor): return material("ferro",pano(n+"_ferro",cor,fio=9,forca=.05),rug=.42,met=.85)
def elmo(cor,aro=(.42,.30,.13)):
    """Elmo de ferro que sobe em ponta, com aro de latão e nasal."""
    def f(b,p,n):
        m=ferro(n,cor); L=lambda a:.070+.070*passo(a,30,120); o,topo=casca(b,n,"elmo",L,.013,mat=m,liso=14); co=[v.co for v in o.data.vertices]; cy=sum(v.y for v in co)/len(co)
        apara(p,lambda q:topo-L(math.degrees(math.atan2(abs(q.x),-(q.y-cy))))-.004)
        for v in o.data.vertices: k=max(0,1-math.hypot(v.co.x,v.co.y-cy)/.085); v.co.z+=.050*k**1.5*(v.co.z>topo-.06)
        N=72; borda=[Vector(co[N+k]) for k in range(N)]; ce=Vector((0,cy,0)); vs=[];fs=[]
        for z,d in((-.004,.001),(-.003,.006),(.017,.006),(.019,.001)):
            for q in borda: r=(q-ce); r.z=0; r.normalize(); vs.append(tuple(q+r*d+Vector((0,0,z))))
        for a in range(3):
            for k in range(N): e=(k+1)%N; fs.append((a*N+k,a*N+e,(a+1)*N+e,(a+1)*N+k))
        fr=min(borda,key=lambda q:q.y); nb=len(vs); P=((.016,.013,.006),(-.012,.012,.004),(-.040,.010,-.004),(-.062,.007,-.012))
        for z,l,d in P:
            for x,y in((-l,.004),(-l*.6,-.002),(l*.6,-.002),(l,.004)): vs.append((x,fr.y-d+y,fr.z+z))
        for a in range(3):
            for k in range(3): fs.append((nb+a*4+k,nb+a*4+k+4,nb+a*4+k+5,nb+a*4+k+1))
        k=malha(n+"_aro",vs,fs,[((0,0),(.1,0),(.1,.1),(0,.1))]*len(fs)); ma=material("aro",pano(n+"_ferro",aro,fio=9,forca=.05),rug=.38,met=.85); ma.use_backface_culling=False; poe(k,ma); ossos(k,lambda v:{"head":1.0}); return [o,k]
    return f
def ombreiras(cor,raio=.088):
    """Uma placa abaulada em cada ombro, com três lâminas."""
    def f(b,p,n):
        rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); m=ferro(n,cor); m.use_backface_culling=False; saida=[]
        for s in "lr":
            c=rig.matrix_world@rig.data.bones["upperarm_"+s].head_local; x=1 if c.x>0 else -1; vs=[];fs=[];uv=[]; N=20; K=9
            for l,(baixa,r) in enumerate(((0,1.0),(.034,1.05),(.066,1.02))):
                o0=len(vs)
                for i in range(K):
                    e=(1-.72*i/(K-1) if l==0 else .42-.36*i/(K-1))*math.pi/2
                    for k in range(N): a=2*math.pi*k/N; vs.append((c.x+x*(.012+baixa*.45)+math.cos(e)*math.cos(a)*raio*r*1.02,c.y+math.cos(e)*math.sin(a)*raio*r*1.08,c.z-.012-baixa+math.sin(e)*raio*r*.95))
                for i in range(K-1):
                    for k in range(N): e=(k+1)%N; fs.append((o0+i*N+k,o0+(i+1)*N+k,o0+(i+1)*N+e,o0+i*N+e)); uv.append(((k/9,i/9),(k/9,(i+1)/9),((k+1)/9,(i+1)/9),((k+1)/9,i/9)))
            o=malha(n+"_ombreira_"+s,vs,fs,uv); poe(o,m); ossos(o,lambda v,s=s:{"upperarm_"+s:.55,"spine_02":.45}); saida.append(o)
        return saida
    return f
arq_obj=lambda nome:next(f for f in os.listdir(os.path.join(D,"clothes",nome)) if f.endswith(".obj"))
def lisa(nome,cima,baixo,corte):
    def f(o,n):
        ao=tex("clothes",nome,arq("clothes",nome,"_ao")); r=arq("clothes",nome,"normal"); rn=salva(f"{nome}_n",tex("clothes",nome,r),1024) if r else None
        if baixo is None:
            import bmesh
            b=bmesh.new(); b.from_mesh(o.data); bmesh.ops.delete(b,geom=[x for x in b.faces if (o.matrix_world@x.calc_center_median()).z<corte and abs((o.matrix_world@x.calc_center_median()).x)<.24],context="FACES"); b.to_mesh(o.data); b.free()
        ms=[material(k,pano(f"{n}_{k}",c,ao,onde=nome),rn,.92) for k,c in (("camisa",cima),("calca",baixo)) if c]
        if isinstance(corte,str):   # altura no arquivo da peça: o cinto cai nas mesmas faces em qualquer corpo
            L=[l.split() for l in open(os.path.join(D,"clothes",nome,arq_obj(nome)))]; ys=[float(p[2]) for p in L if p and p[0]=="v"]; F=[[ys[int(x.split("/")[0])-1] for x in p[1:]] for p in L if p and p[0]=="f"]
            assert len(ys)==len(o.data.vertices); so_um(o,*ms,divide=lambda c:0)
            z=[(o.matrix_world@v.co).z for v,y in zip(o.data.vertices,ys) if abs(y-float(corte))<.12]; bainha(o,sum(z)/len(z))
        else: so_um(o,*ms,divide=lambda c:0 if c.z>corte or len(ms)==1 else 1)
    return ("clothes",nome,f)
def simples(sub,nome,cor=None,rug=.8,alfa=False,lado=1024,limiar=.45,**k):
    def f(o,n):
        d=arq(sub,nome,"diffuse") or arq(sub,nome,""); r=arq(sub,nome,"normal")
        poe(o,material(nome,neutra(nome,sub,nome,d,cor,lado,**k),salva(f"{nome}_n",tex(sub,nome,r),lado) if r else None,rug,alfa,limiar=limiar))
    return (sub,nome,f)
def duas(nome,cima,baixo,corte,rug=.9):
    def f(o,n):
        d=arq("clothes",nome,"diffuse"); r=arq("clothes",nome,"normal"); rn=salva(f"{nome}_n",tex("clothes",nome,r),1024) if r else None
        ms=[material(k,neutra(nome,"clothes",nome,d,c,1024,ct),rn,rug) for k,c,ct in (("camisa",*cima),("calca",*baixo))]
        so_um(o,*ms,divide=lambda c:0 if c.z>corte else 1)
    return ("clothes",nome,f)
C=lambda t,tipo="Clothes":(*t,tipo)
def olhos(cor,branco=.80):
    def f(o,n):
        fs=os.path.join(D,"eyes","materials"); a=img_np(os.path.join(fs,cor)); mx=a[...,:3].max(-1); u=np.clip((mx-a[...,:3].min(-1))/np.maximum(mx,.02)*2.2-.3,0,1)[...,None]; a[...,:3]*=1-u+u*np.array([.50,.40,.36],np.float32); a[...,:3]*=1-(1-u)*(1-branco); vv,uu=np.mgrid[0:a.shape[0],0:a.shape[1]].astype(np.float32)/a.shape[0]; a[...,:3]*=(1-.5*np.clip((vv-np.where(uu+vv<1,.2975,.705)-.03)/.10,0,1))[...,None]; poe(o,material("olhos",salva(n+"_olhos",a,512),rug=.12))
    return ("eyes","low-poly",f)
GENTE=[
 dict(nome="aldeao",couro=(.105,.066,.042),macro=dict(gender=1.0,age=.58,muscle=.62,weight=.48,proportions=.55,height=.52,cupsize=.5,firmness=.5,race=dict(asian=.1,caucasian=.7,african=.2)),
  alvos={"head/head-rectangular":.45,"chin/chin-width-incr":.35,"chin/chin-prominent-incr":.25,"nose/nose-hump-incr":.35,"*cheek/cheek-bones-incr":.4,"expression/units/caucasian/eyebrows-left-inner-up":0.55,"expression/units/caucasian/eyebrows-right-inner-up":0.55,"expression/units/caucasian/mouth-corner-puller":.10,"expression/units/caucasian/mouth-compression":.75,"mouth/mouth-angles-up":.35,"eyebrows/eyebrows-angle-down":.25},
  pele="middleage_caucasian_male",barba=(.62,(.085,.055,.036)),extras=[lambda b,p,n:[colete(b,p[5],n,(.19,.105,.058),1.0)]],tom=[.86,.76,.68],
  pecas=[C(olhos("brownlight_eye.png"),"Eyes"),C(simples("eyebrows","eyebrow012",(.17,.108,.068),alfa=True,lado=512,limiar=.3),"Eyebrows"),C(simples("eyelashes","eyelashes01",(.03,.02,.02),alfa=True,lado=512),"Eyelashes"),
   C(simples("hair","short02",(.20,.128,.078),rug=.72,alfa=True),"Hair"),
   C(lisa("male_casualsuit01",(.52,.45,.33),(.17,.125,.085),"1.45")),C(simples("clothes","shoes03",(.15,.09,.05),rug=.55))]),
 dict(nome="alde",couro=(.085,.048,.03),cheio=(.024,.012),macro=dict(gender=0.0,age=.52,muscle=.5,weight=.48,proportions=.6,height=.5,cupsize=.5,firmness=.6,race=dict(asian=.15,caucasian=.6,african=.25)),
  alvos={"head/head-oval":.5,"*cheek/cheek-bones-incr":.35,"torso/measure-shoulder-dist-decr":.7,"*arms/upperarm-shoulder-muscle-decr":.6,"expression/units/caucasian/eyebrows-left-inner-up":0.45,"expression/units/caucasian/eyebrows-right-inner-up":0.45,"expression/units/caucasian/mouth-corner-puller":0.35,"mouth/mouth-angles-up":.35,"eyebrows/eyebrows-angle-down":.25},
  pele="young_caucasian_female",extras=[lambda b,p,n:saia(b,n,(.27,.08,.058),1.0,.09,(.50,.45,.36))],tom=[.84,.72,.62],
  pecas=[C(olhos("brownlight_eye.png"),"Eyes"),C(simples("eyebrows","eyebrow001",(.12,.072,.045),alfa=True,lado=512,limiar=.3),"Eyebrows"),C(simples("eyelashes","eyelashes02",(.03,.02,.02),alfa=True,lado=512),"Eyelashes"),
   C(simples("hair","ponytail01",(.15,.085,.05),rug=.62,alfa=True,contraste=.6),"Hair"),
   C(lisa("female_elegantsuit01",(.30,.37,.43),None,.985)),C(simples("clothes","shoes03",(.17,.10,.055),rug=.55))]),
]
def folga(b,p,n):
    """Afasta a roupa da pele uns milímetros (corpo pequeno: a pele furava a camisa)."""
    for v in p[5].data.vertices: v.co+=v.normal*(.007/p[5].matrix_world.to_scale().x)
    return []
def alguem(nome,sexo,idade,alt,peso,musc,raca,pele,tom,cab,ccor,camisa,baixo,olho="brownlight_eye.png",corte=1.0,barba=None,alvos=None,vest=None,extras=(),sobr=None,contr=1.0,branco=.78,chapeu=None,cilio=None,**k):
    """Pessoa montada com as mesmas peças e panos dos dois primeiros."""
    f=sexo<.5; a={"expression/units/caucasian/eyebrows-left-inner-up":.45,"expression/units/caucasian/eyebrows-right-inner-up":.45,"mouth/mouth-angles-up":.35,"eyebrows/eyebrows-angle-down":.25,"expression/units/caucasian/mouth-corner-puller":.2}
    if f: a|={"torso/measure-shoulder-dist-decr":.6}
    a|=alvos or {}; sc=sobr or tuple(x*.8 for x in ccor); e=list(extras)
    if vest: e.append(lambda b,p,n:saia(b,n,vest[0],vest[1],vest[2],vest[3]))
    return dict(nome=nome,couro=tuple(x*.55 for x in ccor),macro=dict(gender=sexo,age=idade,muscle=musc,weight=peso,proportions=.55,height=alt,cupsize=.5,firmness=.5,race=dict(zip(("asian","caucasian","african"),raca))),alvos=a,pele=pele,tom=list(tom),extras=e,**({"barba":barba} if barba else {}),**k,
     pecas=[C(olhos(olho,branco),"Eyes"),C(simples("eyebrows","eyebrow001" if f else "eyebrow012",sc,alfa=True,lado=512,limiar=.3),"Eyebrows"),C(simples("eyelashes","eyelashes02" if f else "eyelashes01",cilio or (.03,.02,.02),alfa=True,lado=512,limiar=.8 if cilio else .45),"Eyelashes"),
      C(simples("hair",cab,ccor,rug=.68,alfa=True,contraste=contr),"Hair"),C(lisa("female_elegantsuit01",camisa,None,corte-.015) if f and vest else lisa("male_casualsuit01",camisa,baixo,"1.45")),C(simples("clothes","shoes03",(.15,.09,.05),rug=.55))]+([C(simples("clothes","fedora01",chapeu,rug=.9))] if chapeu else []))
GENTE+=[
 alguem("idoso",1.0,.93,.45,.52,.42,(.05,.9,.05),"old_caucasian_male",(.90,.80,.73),"short04",(.62,.60,.57),(.55,.52,.46),(.22,.21,.20),barba=(.7,(.50,.48,.45)),extras=[curvado(.045),lambda b,p,n:[colete(b,p[5],n,(.29,.28,.26),1.0)]]),
 alguem("idosa",0.0,.90,.42,.60,.40,(.85,.1,.05),"old_asian_female",(.90,.82,.74),"ponytail01",(.50,.49,.48),(.36,.31,.36),None,corte=.93,extras=[curvado(.05)],cheio=(.02,.010),contr=.6,vest=((.17,.18,.23),.915,.08,(.40,.37,.32))),
 alguem("ferreiro",1.0,.52,.53,.58,.85,(.0,.05,.95),"young_african_male",(.95,.92,.90),"short04",(.035,.028,.025),(.33,.19,.13),(.12,.10,.085),branco=.55,extras=[mangas(.12),lambda b,p,n:saia(b,n,(.1,.1,.1),1.03,.42,(.20,.115,.065),True)],barba=(.55,(.03,.022,.02))),
 alguem("tecela",0.0,.50,.55,.55,.5,(.05,.05,.9),"young_african_female",(.95,.92,.90),"afro01",(.04,.03,.026),(.50,.37,.17),None,branco=.55,vest=((.13,.20,.17),1.01,.09,None)),
 alguem("pescador",1.0,.56,.48,.42,.55,(.9,.05,.05),"middleage_asian_male",(.90,.84,.78),"short01",(.05,.042,.04),(.20,.26,.27),(.24,.20,.14),chapeu=(.52,.42,.25),extras=[mangas(.45),sob_chapeu]),
 alguem("menino",1.0,.18,.50,.36,.42,(.3,.5,.2),"young_caucasian_male",(.86,.74,.64),"short04",(.16,.09,.05),(.40,.28,.17),(.18,.15,.11),cilio=(.14,.09,.06),extras=[folga,pescoco],alvos={"eyebrows/eyebrows-angle-down":0.0,"expression/units/caucasian/eyebrows-left-inner-up":.55,"expression/units/caucasian/eyebrows-right-inner-up":.55,"mouth/mouth-angles-up":.2,"head/head-round":.7,"head/head-age-decr":.8,"head/head-fat-incr":.12,
  "head/head-scale-horiz-incr":.15,"head/head-scale-vert-incr":.40,"head/head-scale-depth-incr":.45,"*cheek/cheek-volume-incr":.5,"*eyes/eye-scale-incr":.7,"nose/nose-volume-decr":.4,"torso/measure-shoulder-dist-decr":1.0,"torso/torso-scale-horiz-decr":.7}),
]
def luz(e,r,p,t):
    l=bpy.data.lights.new("l","AREA"); l.energy=e; l.size=t; o=bpy.data.objects.new("l",l); o.location=p; o.rotation_euler=(Vector((0,0,1.2))-Vector(p)).to_track_quat("-Z","Y").to_euler(); bpy.context.scene.collection.objects.link(o)
def fotos(n,alt,vistas=None):
    s=bpy.context.scene; s.render.engine="BLENDER_EEVEE"; s.render.resolution_x=600; s.render.resolution_y=900
    w=bpy.data.worlds.new("w"); s.world=w; w.use_nodes=True; w.node_tree.nodes["Background"].inputs[0].default_value=(.35,.38,.42,1); s.view_settings.view_transform="AgX"
    [bpy.data.objects.remove(o) for o in list(bpy.data.objects) if o.type in("LIGHT","CAMERA")]
    luz(260,0,(2,-3,3.2),1.2); luz(90,0,(-3,-2,1.6),2); luz(150,0,(0,3,3),1.5)
    c=bpy.data.cameras.new("c"); o=bpy.data.objects.new("c",c); s.collection.objects.link(o); s.camera=o
    for nome,g,d,z,l in vistas or (("frente",0,4.6,alt*.5,70),("lado",90,4.6,alt*.5,70),("costas",180,4.6,alt*.5,70),("rosto",0,1.1,alt*.925,75),("rosto34",38,1.1,alt*.925,75)):
        a=math.radians(g); o.location=(math.sin(a)*d,-math.cos(a)*d,z); c.lens=l; o.rotation_euler=(math.pi/2,0,a); s.render.filepath=f"{SAIDA}/{n}-{nome}.png"; bpy.ops.render.render(write_still=True)
OSSO={"spine_03":"spine_02","clavicle_l":"spine_02","clavicle_r":"spine_02","ball_l":"foot_l","ball_r":"foot_r","Root":"pelvis","root":"pelvis"}
CORPO=("pelvis","spine_01","spine_02","neck_01","head")+tuple(f"{x}_{l}" for x in ("upperarm","lowerarm","hand","thigh","calf","foot") for l in "lr")
DEDOS=tuple(f"{d}_0{k}_{l}" for d in ("thumb","index","middle","ring","pinky") for k in (1,2,3) for l in "lr"); FICA=CORPO
def destino(n):
    if n in FICA: return n
    return OSSO.get(n) or ("hand_"+n[-1] if n[-2:] in ("_l","_r") else None)
def pele_coberta(corpo,roupas,saia_=False,calca=False,cabelos=()):
    """Tira a pele que a roupa cobre por inteiro (com um anel de folga): ela furaria o pano ao dobrar."""
    import bmesh
    from mathutils.bvhtree import BVHTree
    arvs=[]
    for r in roupas:
        q=bmesh.new(); q.from_mesh(r.data); q.transform(r.matrix_world); arvs.append(BVHTree.FromBMesh(q)); q.free()
    alto=[]   # couro cabeludo debaixo do cabelo ou do chapéu: de longe, com menos triângulos, ele furava
    for r in cabelos:
        if "fedora" not in r.name and not r.get("casca"):   # 4 mm para fora do crânio
            m=r.matrix_world; i=m.inverted(); ps_=[m@v.co for v in r.data.vertices]; zt=max(p.z for p in ps_); ce=Vector((0,sum(p.y for p in ps_ if p.z>zt-.12)/max(1,sum(p.z>zt-.12 for p in ps_)),zt-.11))
            for v,p in zip(r.data.vertices,ps_):
                if p.z>zt-.24: v.co=i@(p+(p-ce).normalized()*.004)
        q=bmesh.new(); q.from_mesh(r.data); q.transform(r.matrix_world); alto.append(BVHTree.FromBMesh(q)); q.free()
    b=bmesh.new(); b.from_mesh(corpo.data); b.verts.ensure_lookup_table(); b.normal_update(); w=corpo.matrix_world
    rig=next(x for x in bpy.data.objects if x.type=="ARMATURE"); zp=(rig.matrix_world@rig.data.bones["neck_01"].head_local).z-.03   # a gola larga mostra o pescoço
    def tapa(v):
        p=w@v.co
        return p.z<zp and any(a.ray_cast(p-v.normal*.012,v.normal,.06)[0] is not None for a in arvs)
    t={v:tapa(v) for v in b.verts}
    topo=max((w@v.co).z for v in b.verts)
    orelha=[max((w@v.co for v in b.verts if topo-.20<(w@v.co).z<topo-.08),key=lambda p:p.x*s) for s in(1,-1)]   # ponta de cada orelha
    c={v:(w@v.co).z>topo-.20 and (w@v.co).y>-.07 and all((w@v.co-o).length>.050 for o in orelha) and any(a.ray_cast(w@v.co-v.normal*.004,v.normal,.05)[0] is not None for a in alto) for v in b.verts}
    # o que resta debaixo do cabelo afunda, com borda suave: de longe a malha simples não o deixa aparecer
    fundo={v:float(c[v]) for v in b.verts}
    for _ in range(3): fundo={v:(sum(fundo[e.other_vert(v)] for e in v.link_edges)/len(v.link_edges) if fundo[v] else 0.) for v in b.verts}
    ch=next((r for r in cabelos if "fedora" in r.name),None); chapeu=ch is not None; esc=w.to_scale().x
    if ch:   # dentro da copa não sobra pele: a testa acaba na aba
        aba=min((ch.matrix_world@v.co).z for v in ch.data.vertices)+.022
        for v in b.verts:
            if (w@v.co).z>aba: c[v]=True; fundo[v]=1.
    # debaixo do pano, perto da gola: afunda só um pouco
    gola={v:float((w@v.co).z>zp-.12 and any(a.ray_cast(w@v.co-v.normal*.004,v.normal,.03)[0] is not None for a in arvs)) for v in b.verts}
    for _ in range(2): gola={v:(sum(gola[e.other_vert(v)] for e in v.link_edges)/len(v.link_edges) if gola[v] else 0.) for v in b.verts}
    for v,k in gola.items():
        if k>0: v.co-=v.normal*k*.007/esc
    novo={v:v.co-v.normal*fundo[v]*(.014 if chapeu else .009)/esc for v in b.verts if fundo[v]>0}
    for v,p in novo.items(): v.co=p
    for _ in range(2): c={v:c[v] and all(c[e.other_vert(v)] for e in v.link_edges) for v in b.verts}
    for _ in range(2): t={v:t[v] and all(t[e.other_vert(v)] for e in v.link_edges) for v in b.verts}
    t={v:t[v] or c[v] for v in t}
    f=[x for x in b.faces if all(t[v] for v in x.verts) or calca and all(.11<(w@v.co).z<.80 and abs((w@v.co).x)<.34 for v in x.verts) and (rig.matrix_world@rig.data.bones["hand_l"].head_local).x>.36 or saia_ and all(.52<(w@v.co).z<.95 and abs((w@v.co).x)<.30 for v in x.verts) and max(abs((w@v.co).x) for v in x.verts)<.27]; print("PELE COBERTA",corpo.name,len(f),"de",len(b.faces))
    bmesh.ops.delete(b,geom=f,context="FACES"); bmesh.ops.delete(b,geom=[v for v in b.verts if not v.link_faces],context="VERTS"); b.to_mesh(corpo.data); b.free()
def tri(ps): return sum(len(p.vertices)-2 for o in ps for p in o.data.polygons)
def dos_dedos(o):
    """Triângulos dos dedos: ficam inteiros e não entram na conta do alvo, para não tirar triângulos do rosto."""
    gi={g.index for g in o.vertex_groups if g.name in DEDOS}; nos={v.index for v in o.data.vertices if sum(g.weight for g in v.groups if g.group in gi)>.05} if gi else ()
    return sum(len(p.vertices)-2 for p in o.data.polygons if all(i in nos for i in p.vertices)) if nos else 0
def reduz(ps,alvo_,cabeca=True,minimo=300):
    """Tira triângulos por igual, menos no rosto e nas mãos, até o alvo."""
    vl=bpy.context.view_layer
    for _ in range(4):
        dd={o.name:dos_dedos(o) if cabeca and "corpo" in o.name and "." not in o.name else 0 for o in ps}; total=tri(ps)-sum(dd.values())
        if total<=alvo_*1.03: return
        cab=lambda o:any(x in o.name for x in("hair","short","pony","afro","bob","braid","long0","fedora"))
        mexe=[o for o in ps if tri([o])>(minimo if not cab(o) else 10**9 if "_lod1" in o.name else 700)]; fixo=total-tri(mexe)+sum(dd[o.name] for o in mexe); r=max((alvo_-fixo)/(total-fixo),.02)
        for o in mexe:
            vl.objects.active=o; m=o.modifiers.new("d","DECIMATE"); m.ratio=max(r,.80) if "_lod1" in o.name and "_corpo" in o.name and not any(x in o.name for x in("suit","shoes","saia","colete","mochila","avental","cinto")) else r; T_=tri([o]); m.ratio=(m.ratio*(T_-dd[o.name])+dd[o.name])/T_; m.use_collapse_triangulate=True
            if cabeca and "corpo" in o.name and "." not in o.name:
                g=o.vertex_groups.get("solto") or o.vertex_groups.new(name="solto"); nomes={x.index:x.name for x in o.vertex_groups}
                for v in o.data.vertices: w=sum(q.weight for q in v.groups if nomes[q.group] in("head","hand_l","hand_r")); d=sum(q.weight for q in v.groups if nomes[q.group] in DEDOS); g.add([v.index],1-min(w+d,(.90 if "_lod1" in o.name else 1) if d>.05 else .97 if "_lod1" in o.name else .75),"REPLACE")
                m.vertex_group="solto"; m.vertex_group_factor=2
            while o.modifiers[0]!=m: bpy.ops.object.modifier_move_up(modifier=m.name)
            bpy.ops.object.modifier_apply(modifier=m.name)
            if o.vertex_groups.get("solto"): o.vertex_groups.remove(o.vertex_groups["solto"])
BRACO=((.17,.03,-1),(.05,-.20,-1),(-.02,-.16,-1)); PERNA=((.045,0,-1),(.03,.05,-1))
# por lado (esquerdo, direito): braço, antebraço, mão; coxa, canela. Frente = -Y
POSES={"parado":((BRACO,PERNA),(BRACO,PERNA)),
 "andando":((((.14,.42,-1),(.05,.05,-1),(0,-.05,-1)),((.045,-.50,-1),(.03,-.12,-1))),(((.14,-.40,-1),(.05,-.95,-1),(-.02,-.9,-1)),((.045,.28,-1),(.03,1.05,-1)))),
 "dobrado":((((.95,-.35,.25),(.10,-.75,1),(0,-.3,1)),((.10,-1,-.12),(.05,.10,-1))),(((.12,-1,.05),(-.65,-.6,.15),(-.8,-.5,.1)),((.045,.05,-1),(.03,.12,-1))))}
def posa(rig,ps,nome,pose):
    """GLB parado numa pose, só para foto: a malha sai com o esqueleto aplicado."""
    from mathutils import Matrix
    vl=bpy.context.view_layer
    for b in rig.pose.bones: b.matrix_basis=Matrix.Identity(4)
    def aponta(osso,d,s_):
        p=rig.pose.bones[osso]; vl.update(); c=p.matrix.translation.copy(); f=(p.tail-p.head).normalized()
        p.matrix=Matrix.Translation(c)@f.rotation_difference(Vector((d[0]*s_,d[1],d[2])).normalized()).to_matrix().to_4x4()@Matrix.Translation(-c)@p.matrix
    for (l,s_),(braco,perna) in zip((("l",1),("r",-1)),POSES[pose]):
        for o,d in zip(("upperarm_","lowerarm_","hand_"),braco): aponta(o+l,d,s_)
        if pose=="parado" and nome.startswith("alde") and not nome.startswith("aldeao"): continue
        pe=rig.pose.bones["foot_"+l]; vl.update(); giro=pe.matrix.to_quaternion()
        for o,d in zip(("thigh_","calf_"),perna): aponta(o+l,d,s_)
        vl.update(); pe.matrix=Matrix.LocRotScale(pe.matrix.translation.copy(),giro,None)
    vl.update(); cs=[]
    for o in ps:
        c=o.copy(); c.data=o.data.copy(); bpy.context.scene.collection.objects.link(c); cs.append(c); vl.objects.active=c
        bpy.ops.object.modifier_apply(modifier="Armature"); c.parent=None
    chao=min((c.matrix_world@v.co).z for c in cs for v in c.data.vertices)
    for c in cs: c.data.transform(Matrix.Translation((0,0,-chao)))
    ns=[]
    if "-" not in nome:
        for c in cs: c.name="foto_"+c.name.replace(".","_")
        ns=niveis(cs)
    bpy.ops.object.select_all(action="DESELECT"); [c.select_set(True) for c in cs+ns]
    bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{nome}-{pose}.gltf",use_selection=True,export_format="GLTF_SEPARATE",export_texture_dir="tex",export_animations=False,export_yup=True)
    for c in ns: bpy.data.objects.remove(c)
    if "-" not in nome:
        [setattr(o,"hide_render",True) for o in ps]; fotos(f"{nome}-{pose}",max((c.matrix_world@v.co).z for c in cs for v in c.data.vertices),(("frente",0,4.6,.95,70),("tres",40,4.6,.95,70),("lado",90,4.6,.95,70),("tras",215,4.6,.95,70))); [setattr(o,"hide_render",False) for o in ps]
    for c in cs: bpy.data.objects.remove(c)
    for b in rig.pose.bones: b.matrix_basis=Matrix.Identity(4)
    vl.update()
def niveis(ps,leve=False):
    """Níveis de média e longa distância de cada malha (`nome_lod1`, `nome_lod2`), no mesmo arquivo."""
    todos=[]
    for k,alvo_ in ((1,6500),(2,1900)) if leve else ((1,15500),(2,2600)):
        cs=[]
        for o in ps:
            if "eyelashes" in o.name or k==2 and "eyebrow" in o.name: continue
            c=o.copy(); c.data=o.data.copy(); c.name=o.name.replace(".","_")+f"_lod{k}"; bpy.context.scene.collection.objects.link(c); cs.append(c)
        reduz(cs,alvo_,k==1); print("NIVEL",k,"TRIANGULOS",tri(cs)); todos+=cs
    return todos
def longe(rig,ps,n):
    """Versões de média e longa distância: menos triângulos, sem cílios, texturas menores."""
    for nome,alvo_,lado in (("medio",13000,512),("longe",1800,128)):
        cs=[]; feitas={}
        for o in ps:
            if any(x in o.name for x in ("eyelashes","eyebrow") if nome=="longe") or "eyelashes" in o.name: continue
            c=o.copy(); c.data=o.data.copy(); bpy.context.scene.collection.objects.link(c); cs.append(c)
            for k,m in enumerate(c.data.materials):
                m=m.copy(); c.data.materials[k]=m
                for q in m.node_tree.nodes:
                    if q.type!="TEX_IMAGE": continue
                    i=q.image
                    if i.name not in feitas:
                        j=bpy.data.images.load(i.filepath_raw,check_existing=False); f=min(1,lado/max(i.size)); j.scale(max(int(i.size[0]*f),4),max(int(i.size[1]*f),4)); e=os.path.splitext(i.filepath_raw)[1] or ".png"
                        j.filepath_raw=os.path.join(SAIDA,f"{nome}_{os.path.basename(i.filepath_raw)}"); j.save(); j.source="FILE"; j.reload(); j.pack(); feitas[i.name]=j
                    q.image=feitas[i.name]
        reduz(cs,alvo_,nome=="medio")
        bpy.ops.object.select_all(action="DESELECT"); rig.select_set(True); [c.select_set(True) for c in cs]
        bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{n}-{nome}.gltf",use_selection=True,export_format="GLTF_SEPARATE",export_texture_dir="tex",export_animations=False,export_yup=True)
        posa(rig,cs,n+"-"+nome,"parado")
        print("VERSAO",n,nome,"TRIANGULOS",tri(cs)); [bpy.data.objects.remove(c) for c in cs]
def fecha_dedos(rig):
    """Dedos um pouco dobrados, como numa mão solta."""
    from mathutils import Matrix
    vl=bpy.context.view_layer; pb=rig.pose.bones; w=rig.matrix_world; achou=0
    for s in "lr":
        if "index_01_"+s not in pb or "pinky_01_"+s not in pb: print("DEDOS nomes",[b.name for b in pb]); return
        eixo=(pb["index_01_"+s].head-pb["pinky_01_"+s].head).normalized(); f=pb["middle_01_"+s]; d=(f.tail-f.head).normalized()
        if (w.to_3x3()@eixo.cross(d)).z>0: eixo=-eixo
        dedos=(("index",(34,42,26)),("middle",(40,46,28)),("ring",(44,48,28)),("pinky",(46,48,28)),("thumb",(10,18,18)))
        for dedo,ang in dedos:
            for k,a in enumerate(ang,1):
                p=pb.get(f"{dedo}_0{k}_{s}")
                if not p: continue
                vl.update(); c=p.matrix.translation.copy(); p.matrix=Matrix.Translation(c)@Matrix.Rotation(math.radians(a),4,eixo)@Matrix.Translation(-c)@p.matrix; achou+=1
    vl.update(); print("DEDOS",achou)
def exporta(rig,ps,n,solta=False,dedos=False,leve=False):
    """GLB com os 17 ossos do corpo, sem a malha escondida; e outro parado, de braços baixos, só para foto."""
    from mathutils import Matrix
    global FICA
    vl=bpy.context.view_layer; ossos_={b.name for b in rig.data.bones}|set(FICA); FICA=CORPO+(DEDOS if dedos else ())   # quem segura algo guarda os dedos
    if solta: fecha_dedos(rig)
    for o in ps:
        vl.objects.active=o
        for m in list(o.modifiers):
            if m.type=="ARMATURE" and solta: bpy.ops.object.modifier_apply(modifier=m.name)
            elif m.type=="ARMATURE": o.modifiers.remove(m)
            elif m.show_viewport: bpy.ops.object.modifier_apply(modifier=m.name)
            else: o.modifiers.remove(m)
        nomes={g.index:g.name for g in o.vertex_groups}; pes=[]
        for v in o.data.vertices:
            w={}
            for g in v.groups:
                d=destino(nomes[g.group]) if nomes[g.group] in ossos_ else None
                if d and g.weight>1e-4: w[d]=w.get(d,0)+g.weight
            m4=sorted(w.items(),key=lambda x:-x[1])[:4]; s_=sum(x for _,x in m4) or 1; pes.append([(k,x/s_) for k,x in m4] or [("pelvis",1.0)])
        for g in o.vertex_groups[:]: o.vertex_groups.remove(g)
        for i,l in enumerate(pes):
            for k,x in l: (o.vertex_groups.get(k) or o.vertex_groups.new(name=k)).add([i],x,"REPLACE")
    # tira os ossos fundidos
    bpy.ops.object.select_all(action="DESELECT"); vl.objects.active=rig; rig.select_set(True)
    if solta: bpy.ops.object.mode_set(mode="POSE"); bpy.ops.pose.armature_apply()
    bpy.ops.object.mode_set(mode="EDIT")
    for b_ in list(rig.data.edit_bones):
        if b_.name in FICA: 
            p=b_.parent
            while p and p.name not in FICA: p=p.parent
            b_.use_connect=False; b_.parent=p
    for b_ in list(rig.data.edit_bones):
        if b_.name not in FICA: rig.data.edit_bones.remove(b_)
    bpy.ops.object.mode_set(mode="OBJECT")
    for o in ps: m=o.modifiers.new("Armature","ARMATURE"); m.object=rig; o.select_set(True)
    if any('male_casualsuit' in o.name and 'fe' not in o.name for o in ps):   # o cano do sapato furava a barra da calça
        import bmesh
        for o in (o for o in ps if 'shoes' in o.name): q=bmesh.new(); q.from_mesh(o.data); bmesh.ops.delete(q,geom=[f for f in q.faces if all((o.matrix_world@v.co).z>.125 for v in f.verts)],context="FACES"); q.to_mesh(o.data); q.free()
    pele_coberta(ps[0],[o for o in ps[1:] if any(x in o.name for x in('suit','shoes','colete'))],any('saia' in o.name for o in ps),any('male_casualsuit' in o.name and 'fe' not in o.name for o in ps),[o for o in ps[1:] if any(x in o.name for x in('hair','short','pony','afro','bob','braid','long0','fedora','gorro','elmo'))])
    for o in ps:   # a mochila não gasta os triângulos do rosto
        if "mochila" in o.name: reduz([o],3400,False)
    reduz(ps,14000 if leve else 24500,True,1800 if leve else 3600)   # `leve`: figurante, visto de alguns metros
    print("OSSOS",sorted(b_.name for b_ in rig.data.bones),"TRIANGULOS",sum(len(p.vertices)-2 for o in ps for p in o.data.polygons))
    for o in ps: o.name=o.name.replace(".","_")
    ns=niveis(ps,leve); [c.select_set(True) for c in ns]
    bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{n}.gltf",use_selection=True,export_format="GLTF_SEPARATE",export_texture_dir="tex",export_animations=False,export_image_format="AUTO",export_yup=True)
    for c in ns: bpy.data.objects.remove(c)
    if os.environ.get("LONGE"): longe(rig,ps,n)
    for pose in POSES: posa(rig,ps,n,pose)
GENTE+=[
 alguem("visitante",1.0,.50,.56,.46,.62,(.15,.65,.20),"young_caucasian_male",(.88,.75,.66),"short02",(.13,.085,.055),(.62,.48,.20),(.30,.26,.20),alvos={"chin/chin-prominent-incr":.2,"head/head-rectangular":.25},barba=(.28,(.09,.06,.04)),extras=[mangas(.12),cinto((.13,.09,.06)),mochila((.36,.27,.16),(.20,.12,.07))],solta=True),
 alguem("joao",1.0,.47,.58,.50,.62,(.33,.34,.33),"young_caucasian_male",(.86,.74,.65),"short04",(.07,.05,.04),(.13,.24,.43),(.13,.12,.12),extras=[mangas(.55,"upperarm_",.05,.35)],solta=True),
 # fase-3d
 alguem("bento",1.0,.44,.46,.50,.58,(.08,.42,.50),"young_african_male",(1.25,1.18,1.10),"afro01",(.075,.05,.035),(.70,.62,.48),(.34,.27,.18),branco=.65,barba=(.6,(.05,.035,.028)),alvos={"head/head-oval":.4},extras=[mangas(.12),lambda b,p,n:[colete(b,p[5],n,(.50,.37,.16),.965,True)],mochila((.27,.31,.20),(.24,.14,.08))],solta=True,crespo=((.118,.090,.072),.012)),
 alguem("iara",0.0,.50,.47,.48,.60,(.62,.30,.08),"young_asian_female",(.86,.72,.60),"ponytail01",(.06,.04,.032),(.44,.25,.33),(.24,.23,.21),contr=.6,alvos={"head/head-round":.25},extras=[mangas(.12),cinto((.20,.12,.07)),lambda b,p,n:[colete(b,p[5],n,(.24,.30,.20),1.0,True)]],solta=True),
 # fase-2d
 alguem("lia",0.0,.42,.45,.44,.55,(.05,.75,.20),"young_caucasian_female",(.90,.78,.70),"ponytail01",(.30,.15,.085),(.55,.27,.38),(.25,.22,.24),extras=[mangas(.12),cinto((.13,.09,.06))],solta=True),
 alguem("tome",1.0,.86,.50,.58,.50,(.05,.55,.40),"old_caucasian_male",(.80,.66,.56),"short04",(.60,.59,.57),(.42,.50,.40),(.24,.23,.24),barba=(.85,(.58,.57,.55)),extras=[mangas(.45),cinto((.16,.10,.06)),curvado(.035)],solta=True),
 alguem("nina",0.0,.30,.50,.42,.45,(.10,.20,.70),"young_african_female",(1.22,1.12,1.02),"ponytail01",(.07,.045,.032),(.62,.48,.20),(.30,.26,.20),branco=.65,extras=[folga,mangas(.12)],solta=True),

 # jogos de templates/jogos. Posto Avançado
 alguem("sargento",0.0,.48,.54,.46,.68,(.10,.62,.28),"young_caucasian_female",(.90,.77,.68),"ponytail01",(.085,.055,.04),(.25,.29,.17),(.20,.21,.15),contr=.6,alvos={"head/head-oval":.3,"chin/chin-prominent-incr":.15},extras=[mangas(.12),cinto((.10,.08,.055)),lambda b,p,n:[colete(b,p[5],n,(.13,.15,.095),1.0,True)],mochila((.21,.24,.14),(.10,.085,.06))],solta=True,dedos=True),
 alguem("guarda",1.0,.50,.55,.50,.70,(.05,.85,.10),"middleage_caucasian_male",(.88,.76,.67),"short01",(.10,.07,.05),(.17,.17,.18),(.12,.12,.13),alvos={"head/head-square":.5,"chin/chin-width-incr":.4,"nose/nose-hump-incr":.4},barba=(.35,(.07,.05,.035)),extras=[cinto((.07,.06,.05)),lambda b,p,n:[colete(b,p[5],n,(.33,.085,.06),1.0,True)],gorro((.13,.13,.14))],solta=True,dedos=True),
 alguem("batedor",1.0,.42,.50,.42,.66,(.10,.15,.75),"young_african_male",(1.12,1.05,.98),"short04",(.04,.03,.027),(.36,.11,.085),(.15,.145,.13),branco=.6,alvos={"head/head-diamond":.4,"*cheek/cheek-bones-incr":.4},extras=[mangas(.12),cinto((.09,.07,.05))],solta=True,dedos=True),
 alguem("comandante",1.0,.68,.62,.58,.95,(.02,.93,.05),"middleage_caucasian_male",(.92,.76,.68),"short04",(.30,.29,.28),(.14,.13,.14),(.10,.10,.105),alvos={"head/head-rectangular":.6,"chin/chin-width-incr":.6,"chin/chin-prominent-incr":.4,"nose/nose-hump-incr":.5,"expression/units/caucasian/eyebrows-left-inner-up":0.0,"expression/units/caucasian/eyebrows-right-inner-up":0.0,"eyebrows/eyebrows-angle-down":.7},barba=(.8,(.27,.25,.24)),extras=[mangas(.12),cinto((.20,.09,.04)),lambda b,p,n:[colete(b,p[5],n,(.34,.115,.05),1.0,True)],ombreiras((.24,.24,.26))],solta=True,dedos=True),
 # O Medalhão do Vale
 alguem("caio",1.0,.42,.54,.46,.66,(.10,.72,.18),"young_caucasian_male",(.90,.77,.68),"short02",(.27,.155,.08),(.15,.27,.48),(.20,.17,.13),alvos={"head/head-oval":.35,"chin/chin-prominent-incr":.15},extras=[mangas(.12),cinto((.17,.10,.06)),lambda b,p,n:[colete(b,p[5],n,(.24,.14,.08),1.0,True)]],solta=True,dedos=True),
 alguem("saqueador",1.0,.54,.50,.50,.68,(.20,.60,.20),"middleage_caucasian_male",(.78,.64,.54),"short02",(.07,.05,.04),(.33,.13,.10),(.19,.15,.11),alvos={"head/head-triangular":.4,"nose/nose-hump-incr":.6,"*cheek/cheek-bones-incr":.5,"eyebrows/eyebrows-angle-down":.6},barba=(.85,(.06,.043,.034)),extras=[mangas(.45),cinto((.12,.075,.045)),gorro((.40,.10,.075))],solta=True,dedos=True),
 alguem("mosqueteiro",1.0,.60,.56,.48,.60,(.75,.15,.10),"middleage_asian_male",(.86,.77,.69),"short01",(.05,.04,.036),(.29,.20,.13),(.15,.13,.12),chapeu=(.17,.12,.085),barba=(.45,(.05,.04,.034)),extras=[sob_chapeu,cinto((.22,.13,.07)),lambda b,p,n:[colete(b,p[5],n,(.34,.11,.085),1.0,True)]],solta=True,dedos=True),
 alguem("senhor",1.0,.62,.62,.60,1.0,(.03,.90,.07),"middleage_caucasian_male",(.86,.72,.63),"short04",(.09,.07,.06),(.15,.12,.17),(.10,.09,.10),alvos={"head/head-square":.6,"chin/chin-width-incr":.6,"chin/chin-prominent-incr":.4,"nose/nose-hump-incr":.3,"expression/units/caucasian/eyebrows-left-inner-up":0.0,"expression/units/caucasian/eyebrows-right-inner-up":0.0,"eyebrows/eyebrows-angle-down":.8},barba=(.95,(.075,.055,.045)),extras=[cinto((.30,.08,.05)),lambda b,p,n:[colete(b,p[5],n,(.10,.085,.09),1.0,True)],ombreiras((.33,.33,.36),.094),lambda b,p,n:saia(b,n,(.1,.1,.1),1.05,.48,(.30,.05,.045),True),elmo((.38,.38,.41))],solta=True,dedos=True),
 alguem("mercador",1.0,.70,.48,.78,.45,(.06,.76,.18),"middleage_caucasian_male",(.92,.76,.66),"short04",(.25,.19,.14),(.60,.54,.40),(.22,.18,.15),chapeu=(.30,.21,.13),alvos={"head/head-round":.6,"*cheek/cheek-volume-incr":.5},barba=(.75,(.22,.17,.13)),extras=[sob_chapeu,mangas(.12),lambda b,p,n:[colete(b,p[5],n,(.14,.30,.22),1.0,True)]],solta=True),
 alguem("jacira",0.0,.90,.43,.52,.42,(.70,.15,.15),"old_asian_female",(.82,.70,.60),"ponytail01",(.55,.54,.53),(.45,.17,.13),None,corte=.93,extras=[curvado(.045)],cheio=(.02,.010),contr=.6,vest=((.20,.17,.28),.945,.08,(.55,.50,.40))),
 alguem("davi",1.0,.18,.50,.38,.42,(.55,.25,.20),"young_asian_male",(.84,.71,.60),"short04",(.07,.048,.036),(.24,.36,.27),(.22,.17,.12),cilio=(.08,.055,.04),extras=[folga,pescoco],alvos={"eyebrows/eyebrows-angle-down":0.0,"expression/units/caucasian/eyebrows-left-inner-up":.55,"expression/units/caucasian/eyebrows-right-inner-up":.55,"mouth/mouth-angles-up":.2,"head/head-round":.7,"head/head-age-decr":.8,"head/head-fat-incr":.12,"head/head-scale-horiz-incr":.15,"head/head-scale-vert-incr":.40,"head/head-scale-depth-incr":.45,"*cheek/cheek-volume-incr":.5,"*eyes/eye-scale-incr":.7,"nose/nose-volume-decr":.4,"torso/measure-shoulder-dist-decr":1.0,"torso/torso-scale-horiz-decr":.7}),
 # Ilha do Sinal
 alguem("naufraga",0.0,.45,.50,.42,.60,(.15,.25,.60),"young_african_female",(1.20,1.10,1.0),"afro01",(.055,.04,.032),(.62,.29,.13),(.27,.24,.19),branco=.65,extras=[mangas(.55,"upperarm_",.05,.35),cinto((.17,.11,.07)),mochila((.33,.31,.24),(.18,.11,.07))],crespo=((.085,.062,.050),.030),solta=True,dedos=True),
 alguem("ilheu",1.0,.80,.49,.50,.55,(.35,.25,.40),"old_african_male",(.88,.90,.90),"short04",(.62,.61,.60),(.42,.50,.42),(.23,.24,.26),chapeu=(.62,.52,.33),branco=.62,barba=(.6,(.50,.49,.47)),extras=[mangas(.45),sob_chapeu,cinto((.16,.10,.06)),curvado(.03)],solta=True),
 alguem("ilhoa",0.0,.56,.48,.60,.48,(.55,.30,.15),"middleage_asian_female",(.88,.74,.64),"braid01",(.09,.055,.04),(.55,.25,.36),None,contr=.6,vest=((.20,.29,.36),1.01,.09,(.60,.54,.43)),alvos={"head/head-round":.4},raiz=.003),
 # Corrida e A Represa
 alguem("torcedor",1.0,.38,.55,.55,.50,(.05,.90,.05),"young_caucasian_male",(.95,.82,.75),"short02",(.36,.21,.10),(.10,.24,.50),(.17,.19,.24),alvos={"head/head-oval":.4,"mouth/mouth-angles-up":.5},extras=[mangas(.55,"upperarm_",.05,.35)],solta=True,raiz=.005),
 alguem("torcedora",0.0,.40,.50,.46,.50,(.05,.10,.85),"young_african_female",(1.0,.95,.92),"afro01",(.045,.033,.028),(.70,.52,.12),(.18,.20,.26),branco=.6,extras=[mangas(.55,"upperarm_",.05,.35),cinto((.10,.08,.06))],solta=True),
 alguem("exploradora",0.0,.44,.49,.44,.56,(.12,.70,.18),"young_caucasian_female2",(.92,.80,.72),"braid01",(.17,.105,.068),(.66,.50,.18),(.29,.25,.19),contr=.6,extras=[mangas(.12),cinto((.15,.095,.06)),mochila((.24,.29,.27),(.21,.13,.08))],solta=True,sobr=(.12,.078,.052),raiz=.003),
 alguem("zelador",1.0,.84,.52,.56,.50,(.03,.94,.03),"old_caucasian_male",(.93,.81,.74),"short01",(.70,.69,.67),(.30,.37,.42),(.21,.22,.24),barba=(.35,(.62,.61,.59)),alvos={"head/head-rectangular":.4},extras=[cinto((.12,.085,.06)),lambda b,p,n:[colete(b,p[5],n,(.42,.36,.23),1.0,True)],curvado(.03)],solta=True),
]
# vistos de alguns metros: menos triângulos que os protagonistas
FIGURANTES={"guarda","batedor","comandante","saqueador","mosqueteiro","senhor","mercador","jacira","davi","ilheu","ilhoa","torcedor","torcedora","zelador"}
if __name__=="__main__":
    so=sys.argv[sys.argv.index("--")+2:] 
    for q in GENTE:
        if so and q["nome"] not in so: continue
        rig,ps=pessoa(q); alt=max((o.matrix_world@v.co).z for o in ps[:1] for v in o.data.vertices)
        print("ALTURA",q["nome"],alt,[ (o.name,len(o.data.vertices)) for o in ps]); exporta(rig,ps,q["nome"],q.get("solta",False),q.get("dedos",False),q["nome"] in FIGURANTES); fotos(q["nome"],alt)
