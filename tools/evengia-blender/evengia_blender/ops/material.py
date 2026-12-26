# SPDX-License-Identifier: GPL-3.0-or-later
"""Materiais PBR que o glTF e a engine entendem."""

import bpy

from .. import util
from ..registro import ErroOperacao, arg, operacao

GRUPO_OCLUSAO = "glTF Material Output"


def grupo_oclusao():
    """Grupo que o exportador glTF reconhece para levar a oclusão."""
    g = bpy.data.node_groups.get(GRUPO_OCLUSAO)
    if g is None:
        g = bpy.data.node_groups.new(GRUPO_OCLUSAO, "ShaderNodeTree")
        g.interface.new_socket("Occlusion", in_out="INPUT", socket_type="NodeSocketFloat")
        g.nodes.new("NodeGroupInput")
        g.nodes.new("NodeGroupOutput")
    return g


def no_principal(mat):
    """Nó Principled do material, criado se faltar."""
    if mat.node_tree is None:
        mat.use_nodes = True
    nos = mat.node_tree.nodes
    p = next((n for n in nos if n.type == "BSDF_PRINCIPLED"), None)
    if p is None:
        p = nos.new("ShaderNodeBsdfPrincipled")
    saida = next((n for n in nos if n.type == "OUTPUT_MATERIAL"), None) or nos.new("ShaderNodeOutputMaterial")
    if not saida.inputs["Surface"].is_linked:
        mat.node_tree.links.new(p.outputs["BSDF"], saida.inputs["Surface"])
    return p


def imagem(ctx, caminho, dado):
    img = bpy.data.images.load(ctx.ler(caminho), check_existing=True)
    if img.size[0] == 0:
        raise ErroOperacao("arquivo", f"não é uma imagem legível: {caminho}")
    if dado and img.colorspace_settings.name != "Non-Color":
        if img.users:
            # a mesma imagem já serve de cor em outro lugar
            img = img.copy()
        img.colorspace_settings.name = "Non-Color"
    return img


def montar(mat, valores, imagens):
    """Refaz os nós. `imagens`: cor, metal_rug (G = rugosidade, B = metálico), normal, oclusao (R), emissao."""
    if mat.node_tree is None:
        mat.use_nodes = True
    t = mat.node_tree
    t.nodes.clear()
    p = no_principal(mat)
    e = p.inputs

    def textura(img, y):
        n = t.nodes.new("ShaderNodeTexImage")
        n.image = img
        n.location = (-700, y)
        return n

    e["Base Color"].default_value = valores["cor"]
    e["Metallic"].default_value = valores["metalico"]
    e["Roughness"].default_value = valores["rugosidade"]
    e["Alpha"].default_value = valores["cor"][3]
    alfa = None
    if imagens.get("cor"):
        n = textura(imagens["cor"], 400)
        t.links.new(n.outputs["Color"], e["Base Color"])
        alfa = n.outputs["Alpha"]
    if imagens.get("cor_vertice"):
        n = t.nodes.new("ShaderNodeVertexColor")
        n.layer_name = imagens["cor_vertice"]
        n.location = (-700, 700)
        t.links.new(n.outputs["Color"], e["Base Color"])
        alfa = n.outputs["Alpha"]
    if valores["transparencia"] != "opaco":
        if alfa and valores["transparencia"] == "recorte":
            corte = t.nodes.new("ShaderNodeMath")
            corte.operation = "GREATER_THAN"
            corte.inputs[1].default_value = valores["limiar"]
            t.links.new(alfa, corte.inputs[0])
            alfa = corte.outputs[0]
        if alfa:
            t.links.new(alfa, e["Alpha"])
    separados = {}

    def canais(img, y):
        if img not in separados:
            s = t.nodes.new("ShaderNodeSeparateColor")
            s.location = (-400, y)
            t.links.new(textura(img, y).outputs["Color"], s.inputs[0])
            separados[img] = s
        return separados[img].outputs

    if imagens.get("metal_rug"):
        c = canais(imagens["metal_rug"], 100)
        t.links.new(c["Green"], e["Roughness"])
        t.links.new(c["Blue"], e["Metallic"])
    if imagens.get("oclusao"):
        g = t.nodes.new("ShaderNodeGroup")
        g.node_tree = grupo_oclusao()
        t.links.new(canais(imagens["oclusao"], -500)["Red"], g.inputs["Occlusion"])
    if imagens.get("normal"):
        n = t.nodes.new("ShaderNodeNormalMap")
        n.location = (-400, -200)
        n.inputs["Strength"].default_value = valores["forca_normal"]
        t.links.new(textura(imagens["normal"], -200).outputs["Color"], n.inputs["Color"])
        t.links.new(n.outputs["Normal"], e["Normal"])
    e["Emission Color"].default_value = valores["emissao"]
    e["Emission Strength"].default_value = valores["forca_emissao"]
    if imagens.get("emissao"):
        t.links.new(textura(imagens["emissao"], -800).outputs["Color"], e["Emission Color"])
        e["Emission Strength"].default_value = valores["forca_emissao"] or 1.0
    mat.use_backface_culling = not valores["dois_lados"]
    if hasattr(mat, "surface_render_method"):
        mat.surface_render_method = "BLENDED" if valores["transparencia"] == "mistura" else "DITHERED"


PADRAO = {
    "cor": (1.0, 1.0, 1.0, 1.0),
    "metalico": 0.0,
    "rugosidade": 0.8,
    "emissao": (0.0, 0.0, 0.0, 1.0),
    "forca_emissao": 0.0,
    "forca_normal": 1.0,
    "transparencia": "opaco",
    "limiar": 0.5,
    "dois_lados": False,
}


@operacao(
    "material.pbr",
    "Cria ou refaz um material PBR e o aplica. Cores lineares; texturas por caminho do projeto.",
    nome=arg("texto", "nome do material"),
    objetos=arg("lista", "malhas que recebem o material no lugar dos atuais", []),
    cor=arg("cor", "cor base linear, com alfa opcional", [1, 1, 1, 1]),
    metalico=arg("numero", "0 a 1", 0.0),
    rugosidade=arg("numero", "0 a 1", 0.8),
    emissao=arg("cor", "cor da luz própria", [0, 0, 0, 1]),
    forca_emissao=arg("numero", "força da luz própria", 0.0),
    tex_cor=arg("texto", "imagem de cor", None),
    tex_metal_rug=arg("texto", "imagem com rugosidade no verde e metálico no azul", None),
    tex_normal=arg("texto", "mapa de normais (OpenGL, Y para cima)", None),
    tex_oclusao=arg("texto", "oclusão no vermelho", None),
    tex_emissao=arg("texto", "imagem de emissão", None),
    forca_normal=arg("numero", "força do relevo", 1.0),
    transparencia=arg("texto", "uso do alfa", "opaco", opcoes=["opaco", "recorte", "mistura"]),
    limiar=arg("numero", "limiar do recorte", 0.5),
    dois_lados=arg("logico", "desenha o avesso", False),
    cor_vertice=arg("logico", "usa a cor pintada nos vértices como cor base", False),
)
def pbr(ctx, nome, objetos, cor_vertice, **v):
    for k in ("metalico", "rugosidade", "limiar"):
        if not 0 <= v[k] <= 1:
            raise ErroOperacao("argumento", f"{k} precisa ficar entre 0 e 1")
    alvos = util.objetos(objetos, "MESH")
    imagens = {
        "cor": v["tex_cor"] and imagem(ctx, v["tex_cor"], False),
        "metal_rug": v["tex_metal_rug"] and imagem(ctx, v["tex_metal_rug"], True),
        "normal": v["tex_normal"] and imagem(ctx, v["tex_normal"], True),
        "oclusao": v["tex_oclusao"] and imagem(ctx, v["tex_oclusao"], True),
        "emissao": v["tex_emissao"] and imagem(ctx, v["tex_emissao"], False),
    }
    if any(imagens.values()):
        for o in alvos:
            if not o.data.uv_layers:
                ctx.avisar(f"{o.name} não tem UV: rode uv.abrir para as texturas aparecerem")
    if cor_vertice:
        ativa = next((o.data.color_attributes.active_color for o in alvos if o.data.color_attributes.active_color), None)
        if ativa is None:
            raise ErroOperacao("malha", "nenhum dos objetos tem cor de vértice")
        imagens["cor_vertice"] = ativa.name
    mat = bpy.data.materials.get(nome) or bpy.data.materials.new(nome)
    valores = {**PADRAO, **{k: v[k] for k in PADRAO}}
    if valores["forca_emissao"] == 0 and any(valores["emissao"][:3]):
        valores["forca_emissao"] = 1.0
    montar(mat, valores, imagens)
    for o in alvos:
        o.data.materials.clear()
        o.data.materials.append(mat)
    return {"nome": mat.name, "objetos": [o.name for o in alvos]}


@operacao(
    "material.por_faces",
    "Dá um material já criado às faces voltadas para uma direção ou dentro de uma caixa.",
    objeto=arg("texto", "nome"),
    material=arg("texto", "nome do material"),
    direcao=arg("vetor3", "direção local; pega faces a até 45 graus", None),
    minimo=arg("vetor3", "canto da caixa, local", None),
    maximo=arg("vetor3", "canto oposto, local", None),
)
def por_faces(ctx, objeto, material, direcao, minimo, maximo):
    from mathutils import Vector

    o = util.objeto(objeto, "MESH")
    mat = bpy.data.materials.get(material)
    if mat is None:
        raise ErroOperacao("objeto", f"material não existe: {material}")
    if direcao is None and (minimo is None or maximo is None):
        raise ErroOperacao("argumento", "informe a direção ou os dois cantos da caixa")
    d = Vector(direcao).normalized() if direcao else None
    materiais = o.data.materials
    if mat.name not in [m.name for m in materiais if m]:
        materiais.append(mat)
    i = [m.name if m else "" for m in materiais].index(mat.name)
    n = 0
    for f in o.data.polygons:
        if d is not None and f.normal.dot(d) < 0.7071:
            continue
        if minimo and maximo and not all(minimo[k] <= f.center[k] <= maximo[k] for k in range(3)):
            continue
        f.material_index = i
        n += 1
    if n == 0:
        ctx.avisar("nenhuma face atendeu à escolha")
    return {"faces": n}


@operacao(
    "malha.pintar",
    "Pinta a cor dos vértices, inteira ou em degradê pela altura.",
    objeto=arg("texto", "nome"),
    cor=arg("cor", "cor linear"),
    cor_topo=arg("cor", "cor no topo, para degradê", None),
    camada=arg("texto", "nome da camada", "Cor"),
)
def pintar(ctx, objeto, cor, cor_topo, camada):
    o = util.objeto(objeto, "MESH")
    d = o.data
    a = d.color_attributes.get(camada) or d.color_attributes.new(camada, "FLOAT_COLOR", "POINT")
    if a.domain != "POINT":
        d.color_attributes.remove(a)
        a = d.color_attributes.new(camada, "FLOAT_COLOR", "POINT")
    zs = [v.co.z for v in d.vertices]
    lo, hi = min(zs), max(zs)
    vao = (hi - lo) or 1.0
    fim = cor_topo or cor
    dados = []
    for z in zs:
        t = (z - lo) / vao
        dados.extend(x + (y - x) * t for x, y in zip(cor, fim, strict=True))
    a.data.foreach_set("color", dados)
    d.color_attributes.active_color = a
    d.update()
    return {"camada": a.name}


def mostrar_cor_de_vertice(o):
    """Malha gerada costuma trazer a cor nos vértices e nenhuma textura, e o Blender não a liga ao
    material: sem isto o objeto aparece branco. Devolve se mudou algo."""
    ativa = o.data.color_attributes.active_color
    if ativa is None:
        return False
    for m in o.data.materials:
        if m and m.node_tree and no_principal(m).inputs["Base Color"].is_linked:
            return False
    base = next((m for m in o.data.materials if m), None)
    p = no_principal(base) if base else None
    valores = dict(PADRAO)
    if p:
        valores["metalico"] = p.inputs["Metallic"].default_value
        valores["rugosidade"] = p.inputs["Roughness"].default_value
    novo = bpy.data.materials.new(base.name if base else o.name)
    montar(novo, valores, {"cor_vertice": ativa.name})
    o.data.materials.clear()
    o.data.materials.append(novo)
    return True
