"""Prende os clipes do protagonista: corpo novo com os mesmos 17 clipes do explorador antigo, refeitos.
blender --background --python anima.py -- <pasta> <nome>   (roda depois de humanos.py exportar <nome>.gltf)"""
import bpy,sys,math,importlib.util,os
from mathutils import Quaternion,Matrix,Vector,Euler
SAIDA=os.path.abspath(sys.argv[sys.argv.index("--")+1]); NOME=sys.argv[sys.argv.index("--")+2]
sp=importlib.util.spec_from_file_location("gm",os.path.join(os.path.dirname(os.path.abspath(__file__)),"..","gerar_modelos.py")); gm=importlib.util.module_from_spec(sp); sp.loader.exec_module(gm)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=f"{SAIDA}/{NOME}.gltf",bone_heuristic="BLENDER")
rig=next(o for o in bpy.data.objects if o.type=="ARMATURE"); vl=bpy.context.view_layer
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
_v=[float(x) for x in sys.argv[sys.argv.index("--")+3:]]   # velocidades de andar, trotar (0 = sem) e correr, e a altura
VEL=dict(zip(("andar","trotar","correr"),_v[:3] or (1.4,3.0,6.0)))
ALT=_v[3] if len(_v)>3 else 1.75   # `altura` do personagem no jogo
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
pele=[o for o in bpy.data.objects if o.type=="MESH" and o.find_armature()]; todas=pele; pele=[o for o in pele if "_lod" not in o.name]
rig.animation_data_create()
for b in rig.pose.bones: b.rotation_mode="QUATERNION"
zq=CAB["pelvis"].z/.95; M=rig.matrix_world.to_3x3().normalized()
def aplica(rots,desce,lado):
    """rots: giro local de cada osso no corpo antigo (referencial do mundo) -> pose do corpo novo."""
    G={}
    for o in ORDEM: G[o]=(G[PAI[o]] if PAI[o] else Quaternion())@rots[o]
    alvo={}
    for o,n in DE.items(): alvo[n]=(G[o]@BASE.get(n,Quaternion())@R0[n].to_quaternion())
    alvo["neck_01"]=(G["peito"].slerp(G["cabeca"],.45))@R0["neck_01"].to_quaternion()
    for b in rig.data.bones:   # do pai para o filho
        w=alvo[b.name]; p=b.parent
        rel0=(R0[p.name].to_quaternion().inverted()@R0[b.name].to_quaternion()) if p else R0[b.name].to_quaternion(); rel=(alvo[p.name].inverted()@w) if p else w
        rig.pose.bones[b.name].rotation_quaternion=rel0.inverted()@rel
    d=Vector((lado,0,desce*zq)); rig.pose.bones["pelvis"].location=R0["pelvis"].to_3x3().normalized().inverted()@d/rig.matrix_world.to_scale().x
def chao():
    dep=bpy.context.evaluated_depsgraph_get(); return min((o.matrix_world@v.co).z for o in (x.evaluated_get(dep) for x in pele) for v in o.data.vertices)
FPS=60; bpy.context.scene.render.fps=FPS
velho=gm.clipes(None); novos={n:ciclo(passo(v),volta(v)/v) for n,v in VEL.items() if v}|{"nadar":nadar()}|{n:salto(q) for n,q in SALTOS.items()}
for n in SALTOS: velho.setdefault(n,(False,velho["pular"][1]))
if "trotar" in novos: velho["trotar"]=(True,velho["andar"][1])
for nome,(rep,quadros) in velho.items():
    ac=bpy.data.actions.new(nome); rig.animation_data.action=ac; antes={}
    if nome in novos: lista=[(q[0],{o:cru(o,q[2]) for o in ORDEM},q[1],q[3]) for q in novos[nome]]
    else:
        guarda=velho["parado"][1][0][2]; qs=[(q[0],q[1],q[2] or guarda) for q in quadros]; lista=[]
        for t,(_,a,b,u) in densa(qs,10 if nome=="parado" else 6):
            dz=None if a[1] is None or b[1] is None else a[1]+(b[1]-a[1])*u; lista.append((t,{o:cru(o,a[2]).slerp(cru(o,b[2]),u) for o in ORDEM},dz,0))
    no_chao=nome in("parado","agachar","ferido","apontar","acenar","recarregar","atacar","comemorar")
    for t,rots,dz,lado in lista:
        aplica(rots,dz or 0,lado); vl.update()
        if dz is None or (no_chao and nome!="comemorar"):   # o ponto mais baixo encosta no chão: pé não afunda nem flutua
            aplica(rots,(dz or 0)-(chao()-.004)/zq,lado); vl.update()
        for b in rig.pose.bones:
            q=b.rotation_quaternion.copy()
            if b.name in antes and antes[b.name].dot(q)<0: q.negate()
            antes[b.name]=q; b.rotation_quaternion=q; b.keyframe_insert("rotation_quaternion",frame=t*FPS)
        rig.pose.bones["pelvis"].keyframe_insert("location",frame=t*FPS)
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
bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{NOME}-anim.gltf",export_format="GLTF_SEPARATE",export_texture_dir="tex",export_animations=True,export_animation_mode="NLA_TRACKS",export_force_sampling=True,export_yup=True,export_optimize_animation_size=True)
if os.environ.get("SEMFOTO"): sys.exit()
for o in todas: o.hide_render="_lod" in o.name
# folha de fotos: de costas em terceira pessoa e de lado
sc=bpy.context.scene; cam=bpy.data.objects.new("c",bpy.data.cameras.new("c")); sc.collection.objects.link(cam); sc.camera=cam; cam.data.lens=50
sol=bpy.data.objects.new("s",bpy.data.lights.new("s","SUN")); sol.data.energy=3; sol.rotation_euler=(.8,.2,2.6); sc.collection.objects.link(sol)
w=bpy.data.worlds.new("w"); sc.world=w; w.use_nodes=True; w.node_tree.nodes["Background"].inputs[0].default_value=(.55,.60,.66,1); w.node_tree.nodes["Background"].inputs[1].default_value=.8
bpy.ops.mesh.primitive_plane_add(size=30); sc.render.engine="BLENDER_EEVEE"; sc.render.resolution_x=300; sc.render.resolution_y=360
for nome in ("parado","andar",*(["trotar"] if "trotar" in novos else []),"correr","preparar_pulo","pular","cair","aterrissar","nadar","agachar","morrer"):
    for tr in rig.animation_data.nla_tracks: tr.mute=tr.name!=nome
    fim=(novos[nome][-1][0] if nome in novos else velho[nome][1][-1][0])
    for k in range(6):
        sc.frame_set(fim*FPS*k/6 if 0 else int(round(fim*FPS*k/6))) if nome!="morrer" else sc.frame_set(int(round(fim*FPS*k/5)))
        for v,(p) in {"costas":(1.3,4.2,1.9),"lado":(4.4,0,1.2)}.items():
            cam.location=p; cam.rotation_euler=(Vector((0,0,.9))-Vector(p)).to_track_quat("-Z","Y").to_euler(); sc.render.filepath=f"{SAIDA}/q/{nome}-{v}-{k}.png"; bpy.ops.render.render(write_still=True)
print("FIM ANIMA")
