# SPDX-License-Identifier: GPL-3.0-or-later
"""UV e assar texturas."""

import os
from contextlib import contextmanager
from math import radians

import bpy

from .. import util
from ..registro import ErroOperacao, arg, operacao
from . import material as materiais

MAPAS = ("cor", "normal", "rugosidade", "metalico", "oclusao", "emissao")


@operacao(
    "uv.abrir",
    "Abre a UV da malha automaticamente.",
    objeto=arg("texto", "nome"),
    metodo=arg("texto", "jeito de abrir", "inteligente", opcoes=["inteligente", "cubo", "cilindro", "esfera"]),
    angulo=arg("numero", "ângulo limite do inteligente, graus", 66),
    margem=arg("numero", "folga entre ilhas, 0 a 1", 0.005),
    camada=arg("texto", "camada de UV; vazia = a ativa, criada se faltar", None),
)
def abrir(ctx, objeto, metodo, angulo, margem, camada):
    o = util.objeto(objeto, "MESH")
    if not o.data.polygons:
        raise ErroOperacao("malha", "a malha não tem faces")
    camadas = o.data.uv_layers
    if camada:
        c = camadas.get(camada) or camadas.new(name=camada)
        if c is None:
            raise ErroOperacao("malha", "a malha já tem o máximo de camadas de UV")
        camadas.active = c
    elif not camadas:
        camadas.new(name="UVMap")
    with util.em_modo(o, "EDIT"):
        bpy.ops.mesh.reveal()
        bpy.ops.mesh.select_all(action="SELECT")
        if metodo == "inteligente":
            util.chamar(
                bpy.ops.uv.smart_project,
                {},
                angle_limit=radians(min(max(angulo, 1), 89)),
                island_margin=margem,
                correct_aspect=True,
                scale_to_bounds=False,
            )
        else:
            op = {
                "cubo": bpy.ops.uv.cube_project,
                "cilindro": bpy.ops.uv.cylinder_project,
                "esfera": bpy.ops.uv.sphere_project,
            }[metodo]
            util.chamar(op, {}, scale_to_bounds=True)
    return {"camada": o.data.uv_layers.active.name}


@contextmanager
def _cycles(amostras):
    """Cena preparada para assar, devolvida como estava."""
    c = bpy.context.scene
    motor = c.render.engine
    try:
        c.render.engine = "CYCLES"
    except TypeError:
        raise ErroOperacao("blender", "o Cycles está desligado neste Blender: ligue o complemento Cycles") from None
    antes = (c.cycles.samples, c.cycles.use_denoising)
    c.cycles.samples, c.cycles.use_denoising = amostras, False
    try:
        yield
    finally:
        c.cycles.samples, c.cycles.use_denoising = antes
        c.render.engine = motor


@contextmanager
def _como_emissao(mats, entrada):
    """Liga a entrada do Principled direto na saída como emissão, para assar o valor puro."""
    refazer = []
    try:
        for m in mats:
            p = materiais.no_principal(m)
            t = m.node_tree
            saida = next(n for n in t.nodes if n.type == "OUTPUT_MATERIAL")
            antigo = [link.from_socket for link in saida.inputs["Surface"].links]
            e = t.nodes.new("ShaderNodeEmission")
            s = p.inputs[entrada]
            if s.is_linked:
                t.links.new(s.links[0].from_socket, e.inputs["Color"])
            elif s.type == "RGBA":
                e.inputs["Color"].default_value = s.default_value
            else:
                e.inputs["Color"].default_value = (*(s.default_value,) * 3, 1)
            if entrada == "Emission Color":
                e.inputs["Strength"].default_value = min(p.inputs["Emission Strength"].default_value, 1.0)
            t.links.new(e.outputs[0], saida.inputs["Surface"])
            refazer.append((t, e, saida, antigo))
        yield
    finally:
        for t, e, saida, antigo in refazer:
            t.nodes.remove(e)
            for s in antigo:
                t.links.new(s, saida.inputs["Surface"])


@contextmanager
def _alvo(mats, img):
    """Nó de imagem ativo em cada material: é nele que o Blender grava."""
    nos = []
    try:
        for m in mats:
            t = m.node_tree
            n = t.nodes.new("ShaderNodeTexImage")
            n.image = img
            for x in t.nodes:
                x.select = False
            n.select = True
            t.nodes.active = n
            nos.append((t, n))
        yield
    finally:
        for t, n in nos:
            t.nodes.remove(n)


def _materiais(o):
    """Materiais usados, trocando os vazios por um neutro."""
    if not o.data.materials:
        o.data.materials.append(bpy.data.materials.new(o.name))
    for i, m in enumerate(o.data.materials):
        if m is None:
            o.data.materials[i] = bpy.data.materials.new(o.name)
    unicos = []
    for m in o.data.materials:
        if m not in unicos:
            materiais.no_principal(m)
            unicos.append(m)
    return unicos


def _gravar(img, caminho):
    img.filepath_raw = caminho
    img.file_format = "PNG"
    img.save()


@operacao(
    "uv.assar",
    "Assa materiais, cor de vértice ou uma malha detalhada em texturas e troca o material do objeto por "
    "um PBR com elas.",
    objeto=arg("texto", "malha que recebe as texturas, com UV sem sobreposição"),
    pasta=arg("texto", "pasta do projeto para as imagens"),
    origem=arg("texto", "malha detalhada de onde tirar os dados; vazia = o próprio objeto", None),
    mapas=arg("lista", f"quais: {', '.join(MAPAS)}", ["cor", "rugosidade", "metalico"]),
    tamanho=arg("inteiro", "lado da imagem, px", 1024),
    margem=arg("inteiro", "sangria, px", 8),
    distancia=arg("numero", "alcance dos raios com origem, fração do tamanho", 0.02),
    amostras=arg("inteiro", "qualidade da oclusão", 32),
    cor_vertice=arg("logico", "a cor vem da pintura dos vértices", False),
)
def assar(ctx, objeto, pasta, origem, mapas, tamanho, margem, distancia, amostras, cor_vertice):
    import numpy as np

    o = util.objeto(objeto, "MESH")
    fonte = util.objeto(origem, "MESH") if origem else o
    if fonte == o and origem:
        raise ErroOperacao("argumento", "a origem precisa ser outra malha")
    ruins = [m for m in mapas if m not in MAPAS]
    if ruins or not mapas:
        raise ErroOperacao("argumento", f"mapas aceitos: {', '.join(MAPAS)}")
    if not 16 <= tamanho <= 8192:
        raise ErroOperacao("argumento", "tamanho precisa ficar entre 16 e 8192")
    if not o.data.uv_layers:
        raise ErroOperacao("malha", "a malha não tem UV: rode uv.abrir antes")
    base = os.path.basename(o.name).replace(" ", "_")
    mats_o, mats_f = _materiais(o), _materiais(fonte)
    if cor_vertice:
        ativa = fonte.data.color_attributes.active_color
        if ativa is None:
            raise ErroOperacao("malha", f"{fonte.name} não tem cor de vértice")
        for m in mats_f:
            p = materiais.no_principal(m)
            n = m.node_tree.nodes.new("ShaderNodeVertexColor")
            n.layer_name = ativa.name
            m.node_tree.links.new(n.outputs["Color"], p.inputs["Base Color"])

    def assar_um(tipo, nome, srgb, **mais):
        img = bpy.data.images.new(f"{base}_{nome}", tamanho, tamanho, alpha=False)
        img.colorspace_settings.name = "sRGB" if srgb else "Non-Color"
        util.selecionar([o] if fonte == o else [fonte, o], o)
        with _alvo(mats_o, img):
            util.chamar(
                bpy.ops.object.bake,
                {"type": tipo},
                margin=margem,
                use_clear=True,
                use_selected_to_active=fonte != o,
                cage_extrusion=distancia * max(o.dimensions),
                **mais,
            )
        return img

    entradas = {
        "cor": ("Base Color", True),
        "emissao": ("Emission Color", True),
        "rugosidade": ("Roughness", False),
        "metalico": ("Metallic", False),
    }
    prontas = {}
    for i, mapa in enumerate(mapas):
        yield ctx.passo(i / len(mapas), f"assando {mapa}")
        with _cycles(amostras if mapa == "oclusao" else 1):
            if mapa in entradas:
                entrada, srgb = entradas[mapa]
                with _como_emissao(mats_f, entrada):
                    prontas[mapa] = assar_um("EMIT", mapa, srgb)
            elif mapa == "normal":
                prontas[mapa] = assar_um("NORMAL", mapa, False, normal_space="TANGENT")
            else:
                prontas[mapa] = assar_um("AO", mapa, False)
    yield ctx.passo(0.95, "gravando")

    # oclusão, rugosidade e metálico numa imagem só, nos canais do glTF
    p = materiais.no_principal(mats_f[0])
    canais = {"oclusao": (0, 1.0), "rugosidade": (1, 1.0), "metalico": (2, 1.0)}
    imagens = {}
    if any(c in prontas for c in canais):
        orm = np.ones((tamanho * tamanho, 4), dtype=np.float32)
        for c, (k, _) in canais.items():
            if c in prontas:
                px = np.empty(tamanho * tamanho * 4, dtype=np.float32)
                prontas[c].pixels.foreach_get(px)
                orm[:, k] = px.reshape(-1, 4)[:, 0]
        img = bpy.data.images.new(f"{base}_orm", tamanho, tamanho, alpha=False)
        img.colorspace_settings.name = "Non-Color"
        img.pixels.foreach_set(orm.ravel())
        if "oclusao" in prontas:
            imagens["oclusao"] = img
        if "rugosidade" in prontas or "metalico" in prontas:
            imagens["metal_rug"] = img
            # canal que não foi assado leva o valor do material
            for c, entrada in (("rugosidade", "Roughness"), ("metalico", "Metallic")):
                if c not in prontas:
                    orm[:, canais[c][0]] = p.inputs[entrada].default_value
            img.pixels.foreach_set(orm.ravel())
        for c in canais:
            if c in prontas:
                bpy.data.images.remove(prontas.pop(c))
    imagens.update(prontas)
    arquivos = {}
    for uso, img in imagens.items():
        nome = f"{base}_{'orm' if uso in ('oclusao', 'metal_rug') else uso}.png"
        caminho = ctx.gravar(f"{pasta}/{nome}", (".png",))
        if img.filepath_raw != caminho:
            _gravar(img, caminho)
        arquivos[uso] = ctx.relativo(caminho)

    valores = {
        **materiais.PADRAO,
        "cor": (1, 1, 1, 1) if "cor" in imagens else tuple(p.inputs["Base Color"].default_value),
        "metalico": p.inputs["Metallic"].default_value,
        "rugosidade": p.inputs["Roughness"].default_value,
        "emissao": tuple(p.inputs["Emission Color"].default_value),
        "forca_emissao": p.inputs["Emission Strength"].default_value,
        "dois_lados": not mats_f[0].use_backface_culling,
    }
    novo = bpy.data.materials.new(f"{o.name}_assado")
    materiais.montar(novo, valores, imagens)
    o.data.materials.clear()
    o.data.materials.append(novo)
    if "cor" in imagens:
        # a pintura já está na textura: no glTF ela multiplicaria a cor de novo
        for c in list(o.data.color_attributes):
            o.data.color_attributes.remove(c)
    return {"material": novo.name, "texturas": arquivos}
