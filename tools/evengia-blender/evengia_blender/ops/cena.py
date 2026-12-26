# SPDX-License-Identifier: GPL-3.0-or-later
"""Cena e objetos."""

from math import radians

import bpy
from mathutils import Euler, Matrix

from .. import util
from ..registro import ErroOperacao, arg, operacao


@operacao("cena.listar", "Lista os objetos da cena com tamanho, triângulos, materiais e clipes.")
def listar(ctx):
    return {
        "objetos": [util.resumo(o) for o in util.visiveis()],
        "materiais": [m.name for m in bpy.data.materials],
        "versao": bpy.app.version_string,
    }


@operacao("cena.limpar", "Apaga todos os objetos da cena e os dados sem uso.")
def limpar(ctx):
    util.modo_objeto()
    for o in list(bpy.context.scene.objects):
        bpy.data.objects.remove(o, do_unlink=True)
    bpy.data.orphans_purge(do_recursive=True)
    return {}


@operacao(
    "objeto.transformar",
    "Move, gira (graus) e escala um objeto. Os valores são absolutos; o que faltar fica como está.",
    objeto=arg("texto", "nome"),
    posicao=arg("vetor3", "m, Z para cima", None),
    rotacao=arg("vetor3", "graus, eixos X Y Z", None),
    escala=arg("vetor3", "fator por eixo", None),
    aplicar=arg("logico", "passa a transformação para a malha", False),
)
def transformar(ctx, objeto, posicao, rotacao, escala, aplicar):
    o = util.objeto(objeto)
    if posicao:
        o.location = posicao
    if rotacao:
        o.rotation_mode = "XYZ"
        o.rotation_euler = Euler([radians(x) for x in rotacao])
    if escala:
        if any(abs(x) < 1e-6 for x in escala):
            raise ErroOperacao("argumento", "a escala não pode ser zero")
        o.scale = escala
    bpy.context.view_layer.update()
    if aplicar:
        if o.type != "MESH":
            raise ErroOperacao("objeto", "aplicar só vale para malhas")
        util.aplicar_transformacao(o)
    return util.resumo(o)


@operacao(
    "objeto.duplicar",
    "Copia um objeto com os dados dele.",
    objeto=arg("texto", "nome"),
    nome=arg("texto", "nome da cópia"),
    posicao=arg("vetor3", "posição da cópia", None),
)
def duplicar(ctx, objeto, nome, posicao):
    o = util.objeto(objeto)
    c = o.copy()
    if o.data is not None:
        c.data = o.data.copy()
    c.name = nome
    util.ligar(c)
    if posicao:
        c.location = posicao
    bpy.context.view_layer.update()
    return util.resumo(c)


@operacao("objeto.apagar", "Apaga objetos.", objetos=arg("lista", "nomes"))
def apagar(ctx, objetos):
    util.modo_objeto()
    alvos = util.objetos(objetos)
    util.apagar(alvos)
    return {"apagados": len(alvos)}


@operacao(
    "objeto.juntar",
    "Une malhas numa só; o primeiro nome fica.",
    objetos=arg("lista", "nomes, ao menos dois"),
)
def juntar(ctx, objetos):
    alvos = util.objetos(objetos, "MESH")
    if len(set(objetos)) < 2:
        raise ErroOperacao("argumento", "informe ao menos dois objetos diferentes")
    util.selecionar(alvos, alvos[0])
    util.chamar(bpy.ops.object.join, {})
    return util.resumo(alvos[0])


@operacao(
    "objeto.nomear",
    "Troca o nome. Terminar em _col marca colisor; em _lod1, _lod2... níveis de detalhe.",
    objeto=arg("texto", "nome atual"),
    nome=arg("texto", "nome novo"),
)
def nomear(ctx, objeto, nome):
    o = util.objeto(objeto)
    o.name = nome
    if o.name != nome:
        ctx.avisar(f"o nome {nome} já existia: ficou {o.name}")
    return {"nome": o.name}


@operacao(
    "objeto.pendurar",
    "Prende um objeto a outro ou a um osso, sem tirá-lo do lugar.",
    objeto=arg("texto", "nome"),
    pai=arg("texto", "objeto ou armadura"),
    osso=arg("texto", "osso da armadura, por exemplo mao.R", None),
)
def pendurar(ctx, objeto, pai, osso):
    o, p = util.objeto(objeto), util.objeto(pai)
    if o == p or p in o.children_recursive:
        raise ErroOperacao("argumento", "um objeto não pode ficar preso a si mesmo")
    mundo = o.matrix_world.copy()
    if osso:
        if p.type != "ARMATURE" or osso not in p.data.bones:
            raise ErroOperacao("argumento", f"{pai} não tem o osso {osso}")
        o.parent, o.parent_type, o.parent_bone = p, "BONE", osso
    else:
        o.parent, o.parent_type = p, "OBJECT"
    o.matrix_parent_inverse = Matrix.Identity(4)
    bpy.context.view_layer.update()
    o.matrix_world = mundo
    return util.resumo(o)


@operacao(
    "objeto.encaixe",
    "Cria um ponto vazio (encaixe de arma, saída de tiro), que vira um nó com nome no jogo.",
    nome=arg("texto", "nome do nó"),
    posicao=arg("vetor3", "m, Z para cima"),
    pai=arg("texto", "objeto ou armadura", None),
    osso=arg("texto", "osso da armadura", None),
)
def encaixe(ctx, nome, posicao, pai, osso):
    o = util.ligar(bpy.data.objects.new(nome, None))
    o.empty_display_size = 0.05
    o.location = posicao
    bpy.context.view_layer.update()
    if pai:
        pendurar(ctx, o.name, pai, osso)
    return {"nome": o.name}


@operacao("cena.desfazer", "Desfaz a última operação no Blender com janela.")
def desfazer(ctx):
    if bpy.app.background or not bpy.ops.ed.undo.poll():
        raise ErroOperacao("blender", "não há o que desfazer")
    bpy.ops.ed.undo()
    return {"objetos": [o.name for o in util.visiveis()]}
