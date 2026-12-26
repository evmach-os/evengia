# SPDX-License-Identifier: GPL-3.0-or-later
"""Clipes prontos e redirecionamento entre armaduras. Cada clipe vira uma trilha NLA com o nome dele,
que é o que a exportação leva."""

from math import radians

import bpy
from mathutils import Euler, Quaternion, Vector

from .. import ajuste, clipes, util
from ..registro import ErroOperacao, arg, operacao


def nova_trilha(arm, nome, acao, canal=None):
    """Guarda a ação como trilha, trocando a de mesmo nome. `canal` = parte da ação que é deste dono."""
    ad = arm.animation_data_create()
    if hasattr(ad, "action_slot") and ad.action is not None:
        ad.action_slot = None
    ad.action = None
    for t in [t for t in ad.nla_tracks if t.name == nome]:
        ad.nla_tracks.remove(t)
    t = ad.nla_tracks.new()
    t.name = nome
    s = t.strips.new(nome, int(acao.frame_range[0]), acao)
    if canal is not None:
        s.action_slot = canal
    elif s.action_slot is None and acao.slots:
        s.action_slot = acao.slots[0]
    t.mute = True
    return t


def _acao(arm, nome):
    ad = arm.animation_data_create()
    chave = f"{arm.name}|{nome}"
    velha = bpy.data.actions.get(chave)
    if velha:
        bpy.data.actions.remove(velha)
    a = bpy.data.actions.new(chave)
    ad.action = a
    return a


def _ordem(arm):
    """Ossos com o pai antes do filho."""
    saida, fila = [], [b for b in arm.data.bones if b.parent is None]
    while fila:
        b = fila.pop(0)
        saida.append(b)
        fila.extend(b.children)
    return saida


def gravar(arm, nome, fps, quadros, ctx=None):
    """`quadros`: [{osso: (giro global desde o repouso, deslocamento da cabeça)}] no espaço da armadura."""
    acao = _acao(arm, nome)
    ordem = _ordem(arm)
    repouso = {b.name: b.matrix_local.to_quaternion() for b in ordem}
    pose = arm.pose.bones
    usados = set().union(*quadros) if quadros else set()
    for b in ordem:
        pose[b.name].rotation_mode = "QUATERNION"
        pose[b.name].matrix_basis.identity()
    antes = {}
    for k, q in enumerate(quadros):
        if ctx and k % 10 == 0:
            ctx.passo(k / len(quadros), nome)
        globais = {}
        for b in ordem:
            pai = globais.get(b.parent.name, Quaternion()) if b.parent else Quaternion()
            giro, desloca = q.get(b.name, (None, None))
            globais[b.name] = giro if giro is not None else pai
            if b.name not in usados:
                continue
            r = repouso[b.name]
            local = r.inverted() @ (pai.inverted() @ globais[b.name]) @ r
            if b.name in antes and antes[b.name].dot(local) < 0:
                local.negate()
            antes[b.name] = local
            pb = pose[b.name]
            pb.rotation_quaternion = local
            pb.keyframe_insert("rotation_quaternion", frame=k, group=b.name)
            if desloca is not None:
                pb.location = r.inverted() @ (pai.inverted() @ desloca)
                pb.keyframe_insert("location", frame=k, group=b.name)
    nova_trilha(arm, nome, acao)
    for b in ordem:
        pose[b.name].matrix_basis.identity()
    return {"nome": nome, "duracao": round((len(quadros) - 1) / fps, 3)}


# folga entre a junta e a pele, em alturas de quadril, para o corpo deitado não afundar
FOLGAS = {"quadril": 0.11, "coluna": 0.11, "peito": 0.11, "cabeca": 0.09, "canela": 0.06, "antebraco": 0.04}


def _pontos_de_contato(ossos, altura, baixo):
    """[(osso, ponto em repouso, folga)]: solas, mãos e as juntas que tocam o chão quando o corpo cai."""
    pontos = []
    for b in ossos:
        base = b.name.split(".")[0]
        if base in ("dedos", "dedos_mao"):
            pontos.append((b, b.tail_local.copy(), 0.0))
        elif base == "pe" or (base == "mao" and "dedos_mao.L" in ossos):
            pontos.append((b, b.tail_local.copy(), 0.0))
            # calcanhar: atrás do tornozelo, na altura da sola (a frente é -Y)
            atras = b.head_local.y + 0.4 * (b.head_local.y - b.tail_local.y)
            pontos.append((b, Vector((b.head_local.x, atras, baixo)), 0.0))
        elif base == "mao":
            pontos.append((b, b.tail_local.copy(), 0.0))
        elif base in FOLGAS:
            pontos.append((b, b.head_local.copy(), FOLGAS[base] * altura))
    return pontos


def _mais_baixo(ordem, quadro, contatos):
    """Altura do ponto de contato mais baixo num quadro."""
    giro, cabeca = {}, {}
    for b in ordem:
        g, d = quadro[b.name]
        giro[b.name] = g
        if b.parent:
            pai = b.parent
            cabeca[b.name] = cabeca[pai.name] + giro[pai.name] @ (b.head_local - pai.head_local)
        else:
            cabeca[b.name] = b.head_local + (d or Vector())
    return min(
        (cabeca[b.name] + giro[b.name] @ (p - b.head_local)).z - folga for b, p, folga in contatos
    )


@operacao(
    "animacao.gerar",
    "Cria clipes prontos na armadura da engine: " + ", ".join(clipes.NOMES) + ".",
    armadura=arg("texto", "armadura feita por armadura.ajustar"),
    clipes=arg("lista", "quais; vazia = todos", []),
    fps=arg("inteiro", "quadros por segundo", 30),
)
def gerar(ctx, armadura, fps, **resto):
    arm = util.objeto(armadura, "ARMATURE")
    nomes = resto["clipes"] or list(clipes.NOMES)
    ruins = [n for n in nomes if n not in clipes.NOMES]
    if ruins:
        raise ErroOperacao("argumento", f"clipe desconhecido: {ruins} (há: {', '.join(clipes.NOMES)})")
    if not 10 <= fps <= 120:
        raise ErroOperacao("argumento", "fps precisa ficar entre 10 e 120")
    tipo = arm.get("evengia_corpo")
    ossos = arm.data.bones
    if tipo is None:
        tipo = ajuste.QUADRUPEDE if "cauda1" in ossos else ajuste.HUMANOIDE
    faltam = [n for n in ("quadril", "coluna", "coxa.L", "canela.L", "braco.L") if n not in ossos]
    if faltam:
        raise ErroOperacao(
            "objeto",
            f"{armadura} não tem os ossos {', '.join(faltam)}: use armadura.ajustar ou animacao.redirecionar",
        )
    bpy.context.scene.render.fps = fps
    # os braços da receita partem de pendentes; a malha pode estar em T ou em A
    alinhar = {}
    if tipo == ajuste.HUMANOIDE:
        for lado, s in ajuste.LADOS:
            for n in ("braco", "antebraco", "mao"):
                b = ossos.get(f"{n}.{lado}")
                if b:
                    d = (b.tail_local - b.head_local).normalized()
                    alinhar[b.name] = d.rotation_difference(Vector((-s * 0.1, 0, -1)).normalized())
            for n in ("coxa", "canela"):
                # malha de pernas abertas: fecha só o afastamento lateral
                d = (ossos[f"{n}.{lado}"].tail_local - ossos[f"{n}.{lado}"].head_local).normalized()
                alinhar[f"{n}.{lado}"] = d.rotation_difference(Vector((d.x * 0.3, d.y, d.z)).normalized())
    # altura do quadril ao chão: escala dos deslocamentos
    baixo = min(min(b.head_local.z, b.tail_local.z) for b in ossos)
    altura = ossos["quadril"].head_local.z - baixo
    ordem = _ordem(arm)
    contatos = _pontos_de_contato(ossos, altura, baixo)
    feitos = []

    def posar(pose):
        corpo, q = {}, {}
        for b in ordem:
            pai = corpo.get(b.parent.name, Quaternion()) if b.parent else Quaternion()
            x, y, z = pose.get(b.name, (0, 0, 0))
            corpo[b.name] = pai @ Euler((radians(x), radians(y), radians(z)), "XYZ").to_quaternion()
            desloca = Vector(pose.get("raiz", (0, 0, 0))) * altura if b.name == "quadril" else None
            q[b.name] = (corpo[b.name] @ alinhar.get(b.name, Quaternion()), desloca)
        return q

    def fundo_do_agachamento():
        """Profundidade que põe o alto da cabeça na altura da cápsula agachada da engine."""
        topo = [(ossos["cabeca"], ossos["cabeca"].tail_local.copy(), 0.0)]
        # folga: com a cabeça inclinada a nuca passa da ponta do osso, e a respiração ainda sobe o tronco
        alvo = (clipes.FRACAO_AGACHADO - 0.025) * (topo[0][1].z - baixo)
        raso, fundo = 0.4, 1.25
        for _ in range(14):
            meio = (raso + fundo) / 2
            q = posar(clipes.quadros(tipo, "agachar", 10, meio)[0][1])
            if _mais_baixo(ordem, q, topo) - _mais_baixo(ordem, q, contatos) > alvo:
                raso = meio
            else:
                fundo = meio
        return fundo

    for i, nome in enumerate(nomes):
        yield ctx.passo(i / len(nomes), nome)
        fundo = fundo_do_agachamento() if nome == "agachar" and tipo == ajuste.HUMANOIDE else 1.0
        quadros = [posar(pose) for _, pose in clipes.quadros(tipo, nome, fps, fundo)]
        for k, q in enumerate(quadros):
            peso = clipes.contato(nome, k / (len(quadros) - 1))
            if peso == 0.0:
                continue
            falta = baixo - _mais_baixo(ordem, q, contatos)
            giro, d = q["quadril"]
            q["quadril"] = (giro, d + Vector((0, 0, max(falta, 0.0) if peso is None else falta * peso)))
        feitos.append(gravar(arm, nome, fps, quadros))
    return {"clipes": feitos}


# nomes comuns de outras armaduras, sem prefixo, lado nem separador
SINONIMOS = {
    "quadril": {"hips", "hip", "pelvis", "root"},
    "coluna": {"spine", "spine01", "lowerback"},
    "peito": {"spine2", "spine3", "chest", "upperchest", "spine03"},
    "pescoco": {"neck", "neck1", "neck01"},
    "cabeca": {"head"},
    "clavicula": {"shoulder", "clavicle", "collar"},
    "braco": {"arm", "upperarm"},
    "antebraco": {"forearm", "lowerarm"},
    "mao": {"hand", "wrist"},
    "coxa": {"upleg", "thigh", "upperleg"},
    "canela": {"leg", "calf", "shin", "lowerleg"},
    "pe": {"foot", "ankle"},
    "dedos": {"toebase", "toe", "ball"},
}


def reconhecer(nome):
    """Osso de outra armadura → nome da engine, ou None."""
    n = nome.split(":")[-1].split("|")[-1].lower()
    lado = ""
    for marca, s in (("left", "L"), ("right", "R")):
        if marca in n:
            n, lado = n.replace(marca, ""), s
    for fim, s in ((".l", "L"), ("_l", "L"), ("-l", "L"), (".r", "R"), ("_r", "R"), ("-r", "R")):
        if not lado and n.endswith(fim):
            n, lado = n[: -len(fim)], s
    n = "".join(c for c in n if c.isalnum())
    for nosso, outros in SINONIMOS.items():
        if n == nosso or n in outros:
            return f"{nosso}.{lado}" if lado else nosso
    return None


@operacao(
    "animacao.redirecionar",
    "Passa os clipes de outra armadura (por exemplo do Mixamo) para a armadura da engine.",
    origem=arg("texto", "armadura animada"),
    destino=arg("texto", "armadura que recebe"),
    mapa=arg("objeto", "correções: osso da origem → osso do destino", {}),
    nome=arg("texto", "nome do clipe, quando a origem tem um só", None),
    fps=arg("inteiro", "quadros por segundo", 30),
    sem_avanco=arg("logico", "tira o deslocamento horizontal, para andar no lugar", True),
)
def redirecionar(ctx, origem, destino, mapa, nome, fps, sem_avanco):
    a, b = util.objeto(origem, "ARMATURE"), util.objeto(destino, "ARMATURE")
    if a == b:
        raise ErroOperacao("argumento", "origem e destino são a mesma armadura")
    pares = {}
    for osso in a.data.bones:
        alvo = mapa.get(osso.name) or (osso.name if osso.name in b.data.bones else reconhecer(osso.name))
        if alvo in b.data.bones and alvo not in pares:
            pares[alvo] = osso.name
    if "quadril" not in pares or len(pares) < 5:
        raise ErroOperacao(
            "objeto",
            f"poucos ossos reconhecidos ({', '.join(sorted(pares)) or 'nenhum'}): informe o mapa",
        )
    ad = a.animation_data
    acoes = []
    if ad:
        acoes = [(t.name, s.action, getattr(s, "action_slot", None)) for t in ad.nla_tracks for s in t.strips if s.action]
        if ad.action and all(ad.action != x[1] for x in acoes):
            acoes.append((ad.action.name.split("|")[-1], ad.action, getattr(ad, "action_slot", None)))
    if not acoes:
        raise ErroOperacao("objeto", f"{origem} não tem animação")
    if nome and len(acoes) > 1:
        ctx.avisar("a origem tem mais de um clipe: os nomes dela foram mantidos")
        nome = None

    cena = bpy.context.scene
    quadro_antes = cena.frame_current
    fps_origem = cena.render.fps / cena.render.fps_base
    mudos = [(t, t.mute) for t in ad.nla_tracks]
    acao_antes, slot_antes = ad.action, getattr(ad, "action_slot", None)
    giro_a = a.matrix_world.to_quaternion()
    giro_b = b.matrix_world.to_quaternion()
    escala_a = sum(a.matrix_world.to_scale()) / 3
    escala_b = sum(b.matrix_world.to_scale()) / 3
    rep_a = {o.name: giro_a @ o.matrix_local.to_quaternion() for o in a.data.bones}
    alinhar = {}
    for alvo, fonte in pares.items():
        da = giro_a @ (a.data.bones[fonte].tail_local - a.data.bones[fonte].head_local)
        db = giro_b @ (b.data.bones[alvo].tail_local - b.data.bones[alvo].head_local)
        # tronco e pés mudam de desenho entre armaduras: neles vale o giro, não a direção
        membro = alvo.split(".")[0] in ("braco", "antebraco", "mao", "coxa", "canela")
        alinhar[alvo] = db.rotation_difference(da) if membro else Quaternion()
    q_fonte = a.data.bones[pares["quadril"]]
    alt_a = max((a.matrix_world.to_3x3() @ q_fonte.head_local).z, 1e-4)
    alt_b = max((b.matrix_world.to_3x3() @ b.data.bones["quadril"].head_local).z, 1e-4)
    feitos = []
    try:
        for t in ad.nla_tracks:
            t.mute = True
        for i, (n, acao, slot) in enumerate(acoes):
            ad.action = acao
            if slot is not None:
                ad.action_slot = slot
            ini, fim = acao.frame_range
            total = max(1, round((fim - ini) / fps_origem * fps))
            quadros = []
            for k in range(total + 1):
                if k % 10 == 0:
                    ctx.passo((i + k / total) / len(acoes), n)
                f = min(ini + k * fps_origem / fps, fim)
                cena.frame_set(int(f), subframe=f - int(f))
                q = {}
                for alvo, fonte in pares.items():
                    pb = a.pose.bones[fonte]
                    # giro no mundo desde o repouso, levado ao espaço da armadura de destino
                    w = giro_a @ pb.matrix.to_quaternion() @ rep_a[fonte].inverted()
                    g = giro_b.inverted() @ (w @ alinhar[alvo]) @ giro_b
                    desloca = None
                    if alvo == "quadril":
                        d = giro_a @ (pb.head - q_fonte.head_local) * escala_a * (alt_b / alt_a)
                        if sem_avanco:
                            d.x = d.y = 0.0
                        desloca = giro_b.inverted() @ d / max(escala_b, 1e-9)
                    q[alvo] = (g, desloca)
                quadros.append(q)
            feitos.append(gravar(b, nome or n.split("|")[-1], fps, quadros))
    finally:
        ad.action = acao_antes
        if slot_antes is not None:
            ad.action_slot = slot_antes
        for t, m in mudos:
            t.mute = m
        cena.frame_set(quadro_antes)
    cena.render.fps = fps
    cena.render.fps_base = 1.0
    return {"clipes": feitos, "ossos": len(pares)}


@operacao(
    "animacao.apagar",
    "Apaga clipes de uma armadura.",
    armadura=arg("texto", "armadura"),
    clipes=arg("lista", "nomes; vazia = todos", []),
)
def apagar(ctx, armadura, **resto):
    arm = util.objeto(armadura, "ARMATURE")
    ad = arm.animation_data
    n = 0
    for t in list(ad.nla_tracks) if ad else []:
        if not resto["clipes"] or t.name in resto["clipes"]:
            ad.nla_tracks.remove(t)
            n += 1
    return {"apagados": n}
