# SPDX-License-Identifier: GPL-3.0-or-later
"""Peça gerada de uma imagem, pronta para o jogo: de pé no chão, alinhada e leve, com o relevo na textura."""

import os
import random
import shutil

import bmesh
import bpy
from mathutils import Matrix, Vector

from .. import aprumar, util
from ..registro import ErroOperacao, arg, operacao
from . import arquivo as arquivos
from . import material as materiais
from .malha import colisor, reduzir_para
from .peca import imagem_leve
from .uv import assar

ORIGINAIS = "fontes/3d"


def _pontos(o):
    return [tuple(v.co) for v in o.data.vertices]


def _centro(o):
    """Meio da superfície, pesado pela área: aproxima o centro de massa."""
    soma, area = Vector(), 0.0
    for f in o.data.polygons:
        soma += f.center * f.area
        area += f.area
    return tuple(soma / area) if area else (0.0, 0.0, 0.0)


def _pes(o):
    a, b = util.caixa([o])
    altura = b.z - a.z
    return [round(z, 4) for *_, z in aprumar.apoios(_pontos(o), altura, 0.2 * max(b.x - a.x, b.y - a.y))]


def _por_de_pe(ctx, o, alinhar):
    """Endireita e põe a origem no meio da base. Devolve o que foi feito, em graus."""
    r = {"tombo": 0.0, "giro": 0.0}
    plano = aprumar.chao(_pontos(o), _centro(o))
    tombo = aprumar.tombo(plano) if plano else None
    if tombo is None or tombo > aprumar.TOMBO_MAX:
        ctx.avisar("a peça não para de pé sozinha: ficou como veio")
    elif tombo > 0.05:
        o.data.transform(Matrix(aprumar.rotacao(plano)).to_4x4())
        r["tombo"] = round(tombo, 2)
    if alinhar:
        giro = aprumar.girar_para_a_frente(_pontos(o))
        o.data.transform(Matrix.Rotation(giro * 3.141592653589793 / 180, 4, "Z"))
        r["giro"] = round(giro, 1)
    a, b = util.caixa([o])
    o.data.transform(Matrix.Translation((-(a.x + b.x) / 2, -(a.y + b.y) / 2, -a.z)))
    o.data.update()
    return r


def _distancia(de, ate, amostras=6000):
    """Quanto a malha leve se afasta da detalhada: média e percentil 99, em fração do tamanho."""
    from mathutils.bvhtree import BVHTree

    arvore = BVHTree.FromPolygons([v.co for v in ate.data.vertices], [p.vertices for p in ate.data.polygons])
    vs = de.data.vertices
    sorte = random.Random(5)
    quais = range(len(vs)) if len(vs) <= amostras else sorted(sorte.sample(range(len(vs)), amostras))
    d = sorted(arvore.find_nearest(vs[i].co)[3] for i in quais)
    t = max(de.dimensions) or 1.0
    return {"media": round(sum(d) / len(d) / t, 5), "p99": round(d[int(len(d) * 0.99)] / t, 5)}


@operacao(
    "modelo.tratar",
    "Prepara um GLB gerado de imagem para o jogo: endireita pelos pés no chão, alinha, reduz a malha e assa cor e "
    "relevo na textura, com colisor. O original fica em " + ORIGINAIS + ".",
    arquivo=arg("texto", "modelo .glb do projeto; é trocado pelo tratado"),
    triangulos=arg("inteiro", "meta; 0 = não reduz", 4500),
    alinhar=arg("logico", "gira para ficar de frente (móveis); falso para bichos e plantas", True),
    textura=arg("inteiro", "lado das imagens, px", 1024),
)
def tratar(ctx, arquivo, triangulos, alinhar, textura):
    if triangulos and not 200 <= triangulos <= 200000:
        raise ErroOperacao("argumento", "triangulos precisa ficar entre 200 e 200000, ou 0")
    p = ctx.ler(arquivo)
    if os.path.splitext(p)[1].lower() != ".glb":
        raise ErroOperacao("arquivo", "só trata .glb")
    yield ctx.passo(0.05, "abrindo o modelo")
    novos = arquivos.trazer(ctx, p)
    criados = list(novos)
    try:
        if any(o.type == "ARMATURE" for o in novos):
            raise ErroOperacao("objeto", "modelo com esqueleto não é tratado aqui")
        malhas = [o for o in novos if o.type == "MESH" and not o.name.endswith(util.SUFIXO_COLISOR)]
        if not malhas:
            raise ErroOperacao("objeto", "o arquivo não tem malha")
        for o in malhas:
            util.aplicar_transformacao(o)
        alta = malhas[0]
        if len(malhas) > 1:
            util.selecionar(malhas, alta)
            util.chamar(bpy.ops.object.join, {})
        criados = [o for o in criados if o in util.visiveis()]
        nome = os.path.splitext(os.path.basename(p))[0]
        antes = {"triangulos": util.triangulos(alta), "bytes": os.path.getsize(p), "pes": _pes(alta)}
        yield ctx.passo(0.15, "pondo de pé")
        feito = _por_de_pe(ctx, alta, alinhar)
        final, perda = alta, None
        if triangulos and antes["triangulos"] > triangulos * 1.2:
            yield ctx.passo(0.25, "reduzindo a malha")
            baixa = util.ligar(bpy.data.objects.new(f"{nome}_leve", alta.data.copy()))
            criados.append(baixa)
            # as emendas da textura abrem a malha, e a redução a rasgaria ali
            with util.malha_bm(baixa) as bm:
                bmesh.ops.remove_doubles(bm, verts=bm.verts[:], dist=max(alta.dimensions) * 1e-5)
            if baixa.data.has_custom_normals:
                util.selecionar([baixa])
                bpy.ops.mesh.customdata_custom_splitnormals_clear()
            reduzir_para(baixa, triangulos)
            baixa.data.shade_smooth()
            baixa.data.set_sharp_from_angle(angle=1.05)
            while baixa.data.uv_layers:
                baixa.data.uv_layers.remove(baixa.data.uv_layers[0])
            baixa.data.uv_layers.new(name="UVMap")
            with util.em_modo(baixa, "EDIT"):
                bpy.ops.mesh.select_all(action="SELECT")
                util.chamar(bpy.ops.uv.smart_project, {}, angle_limit=1.15, island_margin=0.004, correct_aspect=True)
            perda = _distancia(alta, baixa)
            pasta = f"{ORIGINAIS}/{nome}_texturas"
            alcance = min(max(perda["p99"] * 2, 0.008), 0.04)
            yield from assar(
                ctx, baixa.name, pasta, alta.name, ["cor", "normal", "rugosidade", "metalico"], textura, 6, alcance, 1, False
            )
            for n in baixa.data.materials[0].node_tree.nodes:
                if n.type == "TEX_IMAGE" and n.image:
                    n.image = imagem_leve(n.image, f"{nome}_{n.image.name.rsplit('_', 1)[-1]}")
            final = baixa
        yield ctx.passo(0.9, "gravando")
        final.name = nome
        colisor(ctx, final.name, "reduzido", 200)
        criados += list(final.children)
        # a redução deixa triângulos sem área, que o exportador estranha
        for o in (final, *final.children):
            o.data.validate()
        guardado = ctx.gravar(f"{ORIGINAIS}/{nome}.glb")
        if not os.path.isfile(guardado):
            shutil.copyfile(p, guardado)
        arquivos.gravar_trocando(ctx, [final], p, False)
        return {
            "arquivo": ctx.relativo(p),
            "original": ctx.relativo(guardado),
            "antes": antes,
            "depois": {"triangulos": util.triangulos(final), "bytes": os.path.getsize(p), "pes": _pes(final)},
            "endireitou_graus": feito["tombo"],
            "girou_graus": feito["giro"],
            "perda": perda,
        }
    finally:
        util.apagar([o for o in dict.fromkeys(criados) if o in util.visiveis()])
