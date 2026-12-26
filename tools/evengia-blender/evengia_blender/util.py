# SPDX-License-Identifier: GPL-3.0-or-later
"""Apoio às operações: achar e escolher objetos, chamar operadores, malha por bmesh."""

import json
from contextlib import contextmanager, nullcontext

import bmesh
import bpy
from mathutils import Matrix, Vector

from .registro import ErroOperacao

SUFIXO_COLISOR = "_col"


def viewport():
    """(janela, área, região) do primeiro viewport 3D, ou None sem janela."""
    wm = bpy.context.window_manager
    for janela in wm.windows if wm else ():
        for area in janela.screen.areas:
            if area.type == "VIEW_3D":
                regiao = next((r for r in area.regions if r.type == "WINDOW"), None)
                if regiao is not None:
                    return janela, area, regiao
    return None


def contexto():
    """Timer roda sem janela no contexto, e os operadores (inclusive o desfazer) precisam dela.
    Caso resolvido antes no mb-blender (ModBridge, GPL-3.0-or-later), de onde vem esta solução."""
    v = None if bpy.app.background else viewport()
    if v is None:
        return nullcontext()
    return bpy.context.temp_override(window=v[0], area=v[1], region=v[2])


def redesenhar():
    wm = bpy.context.window_manager
    for janela in wm.windows if wm else ():
        for area in janela.screen.areas:
            if area.type == "VIEW_3D":
                area.tag_redraw()


def visiveis():
    """Objetos da camada ativa. Depois de apagar, a lista do Blender traz vazios até ser atualizada."""
    bpy.context.view_layer.update()
    return [o for o in bpy.context.view_layer.objects if o is not None]


def objeto(nome, tipo=None):
    """Objeto pelo nome, conferindo o tipo (`MESH`, `ARMATURE`)."""
    o = bpy.data.objects.get(nome)
    na_camada = visiveis()
    if o is None or o not in na_camada:
        nomes = ", ".join(x.name for x in na_camada) or "nenhum"
        raise ErroOperacao("objeto", f"objeto não existe na cena: {nome} (há: {nomes})")
    if tipo and o.type != tipo:
        raise ErroOperacao("objeto", f"{nome} é {o.type}, a operação precisa de {tipo}")
    return o


def objetos(nomes, tipo=None):
    if not all(isinstance(n, str) for n in nomes):
        raise ErroOperacao("argumento", "a lista de objetos precisa ter só nomes")
    return [objeto(n, tipo) for n in nomes]


def modo_objeto():
    if bpy.context.object is not None and bpy.context.object.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")


def selecionar(lista, ativo=None):
    modo_objeto()
    for o in visiveis():
        o.select_set(False)
    for o in lista:
        o.hide_set(False)
        o.select_set(True)
    bpy.context.view_layer.objects.active = ativo or (lista[0] if lista else None)


@contextmanager
def em_modo(o, modo):
    """Entra num modo de edição e sai dele mesmo com erro."""
    selecionar([o])
    bpy.ops.object.mode_set(mode=modo)
    try:
        yield
    finally:
        bpy.ops.object.mode_set(mode="OBJECT")


def refazer_dependencias():
    """Obriga o Blender a remontar o grafo da cena; mudar uma trilha NLA não basta para isso."""
    o = bpy.data.objects.new("Evengia provisório", None)
    bpy.context.scene.collection.objects.link(o)
    bpy.context.view_layer.update()
    bpy.data.objects.remove(o)
    bpy.context.view_layer.update()


@contextmanager
def pose_guardada(armaduras):
    """Tocar um clipe deixa os ossos na última pose; aqui ela volta ao que era."""
    antes = [(b, b.matrix_basis.copy()) for a in armaduras for b in a.pose.bones]
    try:
        yield
    finally:
        for b, m in antes:
            b.matrix_basis = m
        bpy.context.view_layer.update()


def chamar(op, obrigatorios, **opcionais):
    """Chama um operador deixando de fora as opções que esta versão do Blender não tem."""
    aceitos = op.get_rna_type().properties.keys()
    args = {**obrigatorios, **{k: v for k, v in opcionais.items() if k in aceitos}}
    try:
        r = op(**args)
    except RuntimeError as e:
        raise ErroOperacao("blender", str(e).strip()) from e
    if "FINISHED" not in r:
        raise ErroOperacao("blender", f"o Blender não concluiu {op.idname()}")


@contextmanager
def malha_bm(o, gravar=True):
    """bmesh do objeto, gravado de volta na saída sem erro."""
    modo_objeto()
    bm = bmesh.new()
    try:
        bm.from_mesh(o.data)
        yield bm
        if gravar:
            bm.normal_update()
            bm.to_mesh(o.data)
            o.data.update()
    finally:
        bm.free()


def criar_malha(nome, vertices, faces):
    m = bpy.data.meshes.new(nome)
    m.from_pydata(vertices, [], faces)
    if m.validate():
        m.update()
    return ligar(bpy.data.objects.new(nome, m))


def ligar(o, colecao=None):
    (colecao or bpy.context.collection or bpy.context.scene.collection).objects.link(o)
    return o


def triangulos(o):
    return sum(len(p.vertices) - 2 for p in o.data.polygons)


def pontos_mundo(lista):
    bpy.context.view_layer.update()
    return [o.matrix_world @ v.co for o in lista for v in o.data.vertices]


def caixa(lista):
    ps = pontos_mundo([o for o in lista if o.type == "MESH"])
    if not ps:
        return Vector((0, 0, 0)), Vector((0, 0, 0))
    return (
        Vector([min(p[i] for p in ps) for i in range(3)]),
        Vector([max(p[i] for p in ps) for i in range(3)]),
    )


def arestas_abertas(o):
    with malha_bm(o, gravar=False) as bm:
        return sum(1 for e in bm.edges if len(e.link_faces) != 2)


def resumo(o):
    """Descrição curta de um objeto, para a IA saber o que tem na mão."""
    r = {"nome": o.name, "tipo": o.type.lower()}
    if o.parent:
        r["pai"] = o.parent.name
    if "evengia_peca" in o:
        # feita por receita: dá para mudar por medida
        r["peca"] = json.loads(o["evengia_peca"])
    if o.type == "MESH":
        a, b = caixa([o])
        r.update(
            {
                "vertices": len(o.data.vertices),
                "triangulos": triangulos(o),
                "materiais": [m.name for m in o.data.materials if m],
                "uvs": len(o.data.uv_layers),
                "cores": [c.name for c in o.data.color_attributes],
                "arestas_abertas": arestas_abertas(o),
                "minimo": [round(x, 4) for x in a],
                "maximo": [round(x, 4) for x in b],
                "modificadores": [m.type for m in o.modifiers],
                "formas": [k.name for k in o.data.shape_keys.key_blocks[1:]] if o.data.shape_keys else [],
            }
        )
    elif o.type == "ARMATURE":
        r["ossos"] = [b.name for b in o.data.bones]
        if o.animation_data:
            r["clipes"] = [t.name for t in o.animation_data.nla_tracks]
    return r


def aplicar_transformacao(o):
    """Passa a transformação do objeto para a malha, sem mexer nos filhos."""
    filhos = [(f, f.matrix_world.copy()) for f in o.children]
    if o.data.users > 1:
        o.data = o.data.copy()
    m = o.matrix_world.copy()
    o.data.transform(m, shape_keys=True)
    if m.determinant() < 0:
        o.data.flip_normals()
    o.parent = None
    o.matrix_world = Matrix.Identity(4)
    bpy.context.view_layer.update()
    for f, mundo in filhos:
        f.matrix_world = mundo


def aplicar_modificador(o, nome):
    if o.data.shape_keys:
        o.modifiers.remove(o.modifiers[nome])
        raise ErroOperacao("malha", f"{o.name} tem expressões: aplique os modificadores antes de criá-las")
    selecionar([o])
    if o.data.users > 1:
        o.data = o.data.copy()
    chamar(bpy.ops.object.modifier_apply, {"modifier": nome})


def apagar(lista):
    for o in lista:
        dado = o.data
        bpy.data.objects.remove(o, do_unlink=True)
        if dado is not None and dado.users == 0 and isinstance(dado, bpy.types.Mesh):
            bpy.data.meshes.remove(dado)
