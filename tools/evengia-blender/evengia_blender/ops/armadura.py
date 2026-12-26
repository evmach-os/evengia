# SPDX-License-Identifier: GPL-3.0-or-later
"""Armadura ajustada à malha e pesos."""

import bpy

from .. import ajuste, util
from ..registro import ErroOperacao, arg, operacao

PONTOS_MAX = 40000


def _pontos(malhas):
    ps = [tuple(p) for p in util.pontos_mundo(malhas)]
    passo = max(1, len(ps) // PONTOS_MAX)
    return ps[::passo]


@operacao(
    "armadura.marcos",
    "Mostra os marcos do corpo que seriam usados, para conferir na prévia e corrigir antes de ajustar.",
    objetos=arg("lista", "malhas do corpo, de frente para -y"),
    tipo=arg("texto", "corpo", "humanoide", opcoes=["humanoide", "quadrupede"]),
)
def marcos(ctx, objetos, tipo):
    malhas = util.objetos(objetos, "MESH")
    try:
        m = ajuste.marcos(tipo, _pontos(malhas))
    except ValueError as e:
        raise ErroOperacao("malha", str(e)) from e
    return {"marcos": {k: [round(x, 4) for x in v] for k, v in m.items()}}


@operacao(
    "armadura.ajustar",
    "Cria a armadura humanoide ou quadrúpede no tamanho do corpo e liga as malhas com pesos automáticos. "
    "O corpo precisa estar em pé, de frente para -y (malha.limpar cuida disso).",
    objetos=arg("lista", "malhas do corpo"),
    tipo=arg("texto", "corpo", "humanoide", opcoes=["humanoide", "quadrupede"]),
    nome=arg("texto", "nome da armadura", "Armadura"),
    marcos=arg("objeto", "correções: nome do marco → [x, y, z]", {}),
)
def ajustar(ctx, objetos, tipo, nome, marcos):
    malhas = util.objetos(objetos, "MESH")
    if not malhas:
        raise ErroOperacao("argumento", "informe ao menos uma malha")
    yield ctx.passo(0.05, "medindo o corpo")
    try:
        ossos = ajuste.ossos(tipo, ajuste.marcos(tipo, _pontos(malhas), marcos))
    except ValueError as e:
        raise ErroOperacao("malha", str(e)) from e
    for o in malhas:
        for m in [m for m in o.modifiers if m.type == "ARMATURE"]:
            o.modifiers.remove(m)
        o.vertex_groups.clear()
        util.aplicar_transformacao(o)

    dados = bpy.data.armatures.new(nome)
    arm = util.ligar(bpy.data.objects.new(nome, dados))
    arm["evengia_corpo"] = tipo
    with util.em_modo(arm, "EDIT"):
        for n, pai, a, b in ossos:
            e = dados.edit_bones.new(n)
            e.head, e.tail = a, b
            if pai:
                e.parent = dados.edit_bones[pai]
                e.use_connect = (e.parent.tail - e.head).length < 1e-5
            # rolagem previsível: o eixo Z do osso olha para a frente
            e.align_roll((0, -1, 0) if abs(e.vector.normalized().y) < 0.9 else (0, 0, 1))
    yield ctx.passo(0.3, "calculando pesos")
    sem_calor = 0
    segmentos = [(n, a, b) for n, _, a, b in ossos]
    for i, o in enumerate(malhas):
        yield ctx.passo(0.3 + 0.6 * i / len(malhas), f"pesos de {o.name}")
        util.selecionar([o, arm], arm)
        try:
            bpy.ops.object.parent_set(type="ARMATURE_AUTO")
        except RuntimeError as e:
            ctx.avisar(f"{o.name}: pesos por calor falharam ({str(e).strip()}), ficaram os por distância")
        sem_calor += _completar_pesos(o, arm, segmentos)
    if sem_calor:
        ctx.avisar(f"{sem_calor} vértices sem peso por calor receberam peso por distância")
    r = util.resumo(arm)
    r["marcos_corrigidos"] = sorted(marcos)
    return r


def _completar_pesos(o, arm, segmentos):
    """Garante modificador, quatro influências por vértice e nenhum vértice solto."""
    if o.parent != arm:
        o.parent = arm
    if not any(m.type == "ARMATURE" and m.object == arm for m in o.modifiers):
        o.modifiers.new("Armadura", "ARMATURE").object = arm
    for n, _, _ in segmentos:
        if n not in o.vertex_groups:
            o.vertex_groups.new(name=n)
    grupos = {g.index: g for g in o.vertex_groups}
    por_nome = {g.name: g for g in o.vertex_groups}
    mundo = o.matrix_world
    faltavam = 0
    for v in o.data.vertices:
        pesos = sorted(((g.weight, g.group) for g in v.groups if g.weight > 1e-4), reverse=True)
        if not pesos:
            faltavam += 1
            for n, p in ajuste.pesos_por_distancia(tuple(mundo @ v.co), segmentos):
                por_nome[n].add([v.index], p, "REPLACE")
            continue
        fica = pesos[:4]
        soma = sum(p for p, _ in fica)
        for g in [g.group for g in v.groups]:
            if g not in {i for _, i in fica}:
                grupos[g].remove([v.index])
        for p, i in fica:
            grupos[i].add([v.index], p / soma, "REPLACE")
    return faltavam


@operacao(
    "armadura.ligar",
    "Liga malhas (roupa, cabelo) a uma armadura que já existe, com pesos automáticos ou copiados de outra malha.",
    objetos=arg("lista", "malhas"),
    armadura=arg("texto", "armadura"),
    copiar_de=arg("texto", "malha já ligada de onde copiar os pesos", None),
)
def ligar(ctx, objetos, armadura, copiar_de):
    malhas = util.objetos(objetos, "MESH")
    arm = util.objeto(armadura, "ARMATURE")
    mundo = arm.matrix_world
    segmentos = [
        (b.name, tuple(mundo @ b.head_local), tuple(mundo @ b.tail_local)) for b in arm.data.bones if b.use_deform
    ]
    if not segmentos:
        raise ErroOperacao("objeto", f"{armadura} não tem ossos que deformem")
    fonte = util.objeto(copiar_de, "MESH") if copiar_de else None
    for i, o in enumerate(malhas):
        yield ctx.passo(i / max(1, len(malhas)), f"ligando {o.name}")
        o.vertex_groups.clear()
        if fonte:
            m = o.modifiers.new("pesos", "DATA_TRANSFER")
            m.object = fonte
            m.use_vert_data = True
            m.data_types_verts = {"VGROUP_WEIGHTS"}
            m.vert_mapping = "POLYINTERP_NEAREST"
            util.selecionar([o])
            util.chamar(bpy.ops.object.datalayout_transfer, {"modifier": m.name})
            util.aplicar_modificador(o, m.name)
        else:
            util.selecionar([o, arm], arm)
            try:
                bpy.ops.object.parent_set(type="ARMATURE_AUTO")
            except RuntimeError as e:
                ctx.avisar(f"{o.name}: {str(e).strip()}")
        n = _completar_pesos(o, arm, segmentos)
        if n:
            ctx.avisar(f"{o.name}: {n} vértices receberam peso por distância")
    return {"ligados": [o.name for o in malhas]}
