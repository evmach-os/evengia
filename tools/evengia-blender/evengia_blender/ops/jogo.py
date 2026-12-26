# SPDX-License-Identifier: GPL-3.0-or-later
"""Modo aberto: um objeto do jogo editado no Blender e devolvido ao projeto ao salvar."""

import os

import bpy

from .. import sessao, util
from ..registro import Contexto, ErroOperacao, arg, operacao
from . import arquivo as arquivos

PROP = "evengia_arquivo"
PASTA_FONTES = "fontes/blender"


def _exportar_cena(ctx, cena):
    """Grava os objetos da cena no arquivo do jogo, no formato dele."""
    rel = cena.get(PROP)
    if not rel:
        raise ErroOperacao("objeto", "esta cena não veio do jogo")
    ext = os.path.splitext(rel)[1].lower()
    destino = ctx.gravar(rel)
    objetos = list(cena.objects)
    if not objetos:
        raise ErroOperacao("objeto", "a cena está vazia: o arquivo do jogo não foi trocado")
    if ext == ".glb":
        arquivos.gravar_trocando(ctx, objetos, destino)
    elif ext in (".fbx", ".obj"):
        pasta, nome = os.path.split(destino)
        tmp = os.path.join(pasta, f".evengia-{os.getpid()}-{nome}")
        util.selecionar(objetos)
        try:
            if ext == ".fbx":
                util.chamar(
                    bpy.ops.export_scene.fbx,
                    {"filepath": tmp, "use_selection": True},
                    path_mode="COPY",
                    embed_textures=True,
                    add_leaf_bones=False,
                    bake_anim_use_nla_strips=True,
                    bake_anim_use_all_actions=False,
                )
                os.replace(tmp, destino)
            else:
                # o .mtl leva o nome do arquivo: grava direto, os dois são texto e pequenos
                util.chamar(bpy.ops.wm.obj_export, {"filepath": destino, "export_selected_objects": True}, path_mode="RELATIVE")
        finally:
            if os.path.exists(tmp):
                os.remove(tmp)
    else:
        raise ErroOperacao("arquivo", f"não sei gravar {ext} de volta")
    return rel


def devolver(ligacao, cena):
    """Atualiza o projeto e avisa a engine. Devolve o texto para o painel."""
    ctx = Contexto(ligacao, 0)
    rel = _exportar_cena(ctx, cena)
    ligacao.evento("atualizado", {"arquivo": rel, "avisos": ctx.avisos})
    return f"{rel} atualizado no jogo"


@operacao(
    "jogo.abrir",
    "Abre um modelo do projeto para editar. Ao salvar (Ctrl+S) ou apertar Atualizar no jogo, o arquivo do projeto é "
    "trocado e o jogo recarrega. A cena editável fica em " + PASTA_FONTES + ".",
    arquivo=arg("texto", "modelo do projeto: .glb, .fbx, .obj ou .blend"),
)
def abrir(ctx, arquivo):
    if bpy.app.background:
        raise ErroOperacao("blender", "o modo aberto precisa do Blender com janela")
    p = ctx.ler(arquivo)
    rel = ctx.relativo(p)
    ext = os.path.splitext(p)[1].lower()
    if ext not in (".glb", ".fbx", ".obj", ".blend"):
        raise ErroOperacao("arquivo", f"não dá para editar {ext} direto: importe e exporte como .glb")
    sujo = bpy.data.is_dirty and any(o.type == "MESH" for o in bpy.data.objects) and bpy.data.filepath
    fonte = ctx.gravar(f"{PASTA_FONTES}/{os.path.splitext(rel)[0].replace('/', '__')}{ext}.blend")
    if ext == ".blend" or (os.path.isfile(fonte) and os.path.getmtime(fonte) >= os.path.getmtime(p) - 5):
        if sujo:
            raise ErroOperacao("blender", "há alterações não salvas no Blender: salve antes de abrir outro objeto")
        alvo = p if ext == ".blend" else fonte

        def carregar():
            bpy.ops.wm.open_mainfile(filepath=alvo, use_scripts=False, load_ui=False)

        # fora desta operação: trocar de arquivo destrói a janela que está no contexto dela
        bpy.app.timers.register(carregar, first_interval=0.05)
        return {"arquivo": rel, "cena": alvo, "continuando": True}
    novo = not bpy.data.filepath
    cena = bpy.data.scenes.new(os.path.basename(rel))
    cena.render.fps = arquivos.FPS_TROCA
    janela = bpy.context.window
    anterior = janela.scene
    janela.scene = cena
    try:
        novos = arquivos.trazer(ctx, p)
    except Exception:
        janela.scene = anterior
        bpy.data.scenes.remove(cena)
        raise
    cena[PROP] = rel
    if novo:
        # Ctrl+S já salva no lugar certo
        with sessao.sem_devolver():
            util.chamar(bpy.ops.wm.save_as_mainfile, {"filepath": fonte}, check_existing=False)
    else:
        ctx.avisar("a cena entrou no arquivo que já estava aberto")
    return {"arquivo": rel, "cena": bpy.data.filepath, "objetos": [o.name for o in novos]}


@operacao("jogo.atualizar", "Devolve ao projeto o objeto aberto por jogo.abrir, como o botão do painel.")
def atualizar(ctx):
    return {"mensagem": devolver(ctx.ligacao, bpy.context.scene)}
