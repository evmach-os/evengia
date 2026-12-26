# SPDX-License-Identifier: GPL-3.0-or-later
"""Entrada e saída de arquivos nas convenções da engine."""

import os
from contextlib import contextmanager, nullcontext
from math import pi

import bpy
from bpy_extras import anim_utils
from mathutils import Matrix

from .. import util
from ..registro import ErroOperacao, arg, operacao
from . import animacao
from . import material as materiais

EXTENSOES = (".glb", ".gltf", ".fbx", ".obj", ".stl", ".ply", ".blend")
# o importador converte segundos em quadros inteiros: a 24 qps cada ida e volta encurtaria os clipes
FPS_TROCA = 60
COLECOES = (
    "objects",
    "meshes",
    "materials",
    "images",
    "armatures",
    "actions",
    "curves",
    "cameras",
    "lights",
    "node_groups",
    "collections",
    "scenes",
    "worlds",
    "shape_keys",
)


def _retrato():
    return {c: set(getattr(bpy.data, c)) for c in COLECOES}


def _novos(antes, colecao):
    return [x for x in getattr(bpy.data, colecao) if x not in antes[colecao]]


def _remover_novos(antes):
    ids = [x for c in COLECOES if c != "shape_keys" for x in _novos(antes, c)]
    if ids:
        bpy.data.batch_remove(ids=ids)


def trazer(ctx, caminho):
    """Importa para a cena atual e devolve os objetos novos."""
    ext = os.path.splitext(caminho)[1].lower()
    if ext not in EXTENSOES:
        raise ErroOperacao("arquivo", f"formato não aceito: {ext or 'sem extensão'} (há: {', '.join(EXTENSOES)})")
    util.modo_objeto()
    antes = _retrato()
    if ext in (".glb", ".gltf"):
        # sem a esfera que ele cria para desenhar os ossos: ela iria para o jogo na volta
        util.chamar(bpy.ops.import_scene.gltf, {"filepath": caminho}, disable_bone_shape=True)
    elif ext == ".fbx":
        # o importador nativo é o mais rápido; o complemento antigo cobre arquivos que ele recusa
        try:
            util.chamar(bpy.ops.wm.fbx_import, {"filepath": caminho})
        except (AttributeError, ErroOperacao) as e:
            if not hasattr(bpy.types, "IMPORT_SCENE_OT_fbx"):
                raise ErroOperacao("arquivo", f"FBX não pôde ser lido: {e}") from e
            _remover_novos(antes)
            util.chamar(bpy.ops.import_scene.fbx, {"filepath": caminho})
    elif ext == ".obj":
        util.chamar(bpy.ops.wm.obj_import, {"filepath": caminho})
    elif ext == ".stl":
        util.chamar(bpy.ops.wm.stl_import, {"filepath": caminho})
    elif ext == ".ply":
        util.chamar(bpy.ops.wm.ply_import, {"filepath": caminho})
    else:
        _trazer_blend(caminho)
    bpy.context.view_layer.update()
    novos = _novos(antes, "objects")
    if not any(o.type in ("MESH", "ARMATURE", "CURVE", "SURFACE", "FONT", "META") for o in novos):
        for o in novos:
            bpy.data.objects.remove(o, do_unlink=True)
        raise ErroOperacao("arquivo", f"{os.path.basename(caminho)} não tem malha nem armadura")
    _acoes_em_trilhas(novos, _novos(antes, "actions"))
    for o in novos:
        if o.type == "MESH" and materiais.mostrar_cor_de_vertice(o):
            ctx.avisar(f"{o.name}: cor dos vértices ligada ao material")
    perdidas = [i.name for i in _novos(antes, "images") if i.source == "FILE" and not i.packed_file and i.size[0] == 0]
    if perdidas:
        ctx.avisar(f"texturas não encontradas: {', '.join(perdidas)}")
    return novos


def _trazer_blend(caminho):
    """Traz os objetos da cena de um .blend sem abrir o arquivo nem rodar scripts dele."""
    try:
        with bpy.data.libraries.load(caminho, link=False) as (de, para):
            para.scenes = de.scenes[:1]
            para.actions = de.actions
            if not de.scenes:
                para.objects = de.objects
    except (OSError, RuntimeError) as e:
        raise ErroOperacao("arquivo", f".blend não pôde ser lido: {e}") from e
    cena = next((c for c in para.scenes if c), None)
    objetos = list(cena.objects) if cena else [o for o in para.objects if o]
    for o in objetos:
        util.ligar(o)
    if cena:
        bpy.data.scenes.remove(cena)


def _acoes_em_trilhas(objetos, acoes):
    """Toda ação trazida vira trilha com nome: é o que a exportação leva, e não mistura com as de outros
    personagens da cena. Uma ação pode servir a vários donos (no FBX, corpo e expressões vêm juntos)."""
    for o in objetos:
        if o.type == "ARMATURE":
            _guardar_acoes(o, "OBJECT", 'pose.bones["', {b.name for b in o.data.bones}, acoes)
        else:
            _guardar_acoes(o, "OBJECT", None, set(), [])
        formas = o.data.shape_keys if o.type == "MESH" else None
        if formas:
            _guardar_acoes(formas, "KEY", 'key_blocks["', {k.name for k in formas.key_blocks}, acoes)


def _guardar_acoes(dono, tipo, prefixo, nomes, acoes):
    """Põe em trilhas a ação ativa de `dono` e as que animam os ossos ou formas dele."""
    ad = dono.animation_data
    ja = {s.action for t in ad.nla_tracks for s in t.strips} if ad else set()
    minhas = []
    if ad and ad.action:
        minhas.append((ad.action, ad.action_slot))
    for a in acoes:
        slot = _canal_para(a, tipo, prefixo, nomes)
        if slot and all(a != m for m, _ in minhas):
            minhas.append((a, slot))
    for a, slot in minhas:
        if a not in ja:
            animacao.nova_trilha(dono, _nome_clipe(a.name), a, slot)


def _nome_clipe(nome):
    """`Armadura|andar|Camada` e `Armadura|andar` → `andar`."""
    partes = [p for p in nome.split("|") if p]
    return partes[1] if len(partes) > 1 else nome


def _canal_para(acao, tipo, prefixo, nomes):
    """Canal da ação que anima algum destes ossos ou formas."""
    for slot in acao.slots:
        if slot.target_id_type not in (tipo, "UNSPECIFIED"):
            continue
        canais = anim_utils.action_get_channelbag_for_slot(acao, slot)
        for f in canais.fcurves if canais else ():
            if f.data_path.startswith(prefixo) and f.data_path.split('"')[1] in nomes:
                return slot
    return None


@contextmanager
def _modificadores_embutidos(ctx, objetos):
    """O exportador não leva formas de expressão quando aplica modificadores. Então, durante a gravação, as
    malhas sem formas trocam os dados pelos já modificados, e tudo volta ao que era no fim."""
    trocas = []
    dg = bpy.context.evaluated_depsgraph_get()
    try:
        for o in objetos:
            if o.type != "MESH":
                continue
            ativos = [m for m in o.modifiers if m.type != "ARMATURE" and m.show_viewport]
            if not ativos:
                continue
            if o.data.shape_keys:
                ctx.avisar(f"{o.name}: modificadores não aplicados saem sem efeito, porque a malha tem expressões")
                continue
            armaduras = [m for m in o.modifiers if m.type == "ARMATURE" and m.show_viewport]
            for m in armaduras:
                m.show_viewport = False
            dg.update()
            nova = bpy.data.meshes.new_from_object(o.evaluated_get(dg), preserve_all_data_layers=True, depsgraph=dg)
            for m in armaduras:
                m.show_viewport = True
            trocas.append((o, o.data, nova))
            o.data = nova
        yield
    finally:
        for o, antiga, nova in trocas:
            o.data = antiga
            bpy.data.meshes.remove(nova)


@contextmanager
def _trilhas_prontas(objetos):
    """Deixa a animação pronta para o exportador, que só leva trilhas, e desfaz tudo no fim:

    - a ação ativa que não está em trilha (feita à mão no Blender) ganha uma provisória;
    - uma trilha de cada dono fica ligada. Com todas mudas quando a cena é montada, o Blender conclui que
      nada muda no tempo, e os pesos das expressões sairiam congelados.
    """
    donos = [d for o in objetos for d in (o, o.data.shape_keys if o.type == "MESH" else None) if d]
    provisorias, mudas, valores = [], [], []
    try:
        for d in donos:
            if isinstance(d, bpy.types.Key):
                valores += [(k, k.value) for k in d.key_blocks]
            ad = d.animation_data
            if ad is None:
                continue
            a, canal = ad.action, ad.action_slot
            if a and all(s.action != a for t in ad.nla_tracks for s in t.strips):
                t = animacao.nova_trilha(d, _nome_clipe(a.name), a, canal)
                provisorias.append((ad, t, a, canal))
            if ad.nla_tracks and all(t.mute for t in ad.nla_tracks):
                ad.nla_tracks[0].mute = False
                mudas.append(ad.nla_tracks[0])
        util.refazer_dependencias()
        yield any(d.animation_data and d.animation_data.nla_tracks for d in donos)
    finally:
        for t in mudas:
            t.mute = True
        for ad, t, a, canal in provisorias:
            ad.nla_tracks.remove(t)
            ad.action = a
            if canal is not None:
                ad.action_slot = canal
        for k, v in valores:
            k.value = v
        util.refazer_dependencias()


def gravar_glb(ctx, objetos, caminho, animacoes=True, girar=False, cena_inteira=False):
    """Exporta os objetos com os filhos. Os colisores e níveis escondidos vão junto."""
    todos = list(dict.fromkeys(x for o in objetos for x in (o, *o.children_recursive)))
    # a malha com pele não sai sem a armadura dela
    for o in list(todos):
        arm = o.find_armature() if o.type == "MESH" else None
        if arm and arm not in todos:
            todos.append(arm)
    if not any(o.type in ("MESH", "CURVE", "SURFACE", "FONT", "META", "ARMATURE", "LIGHT") for o in todos):
        raise ErroOperacao("objeto", "nada para exportar")
    escondidos = [o for o in todos if o.hide_get()]
    raizes = [o for o in todos if o.parent not in todos]
    mundos = [(o, o.matrix_world.copy()) for o in raizes]
    com_formas = [o for o in todos if o.type == "MESH" and o.data.shape_keys]
    selecao = [o for o in util.visiveis() if o.select_get()]
    ativo = bpy.context.view_layer.objects.active
    try:
        if girar:
            meia = Matrix.Rotation(pi, 4, "Z")
            for o, m in mundos:
                o.matrix_world = meia @ m
            bpy.context.view_layer.update()
        util.selecionar(todos)
        embutir = _modificadores_embutidos(ctx, todos) if com_formas else nullcontext()
        armaduras = [o for o in todos if o.type == "ARMATURE"]
        with util.pose_guardada(armaduras), _trilhas_prontas(todos) as com_trilhas, embutir:
            util.chamar(
                bpy.ops.export_scene.gltf,
                {"filepath": caminho, "export_format": "GLB"},
                use_selection=not cena_inteira,
                use_active_scene=True,
                export_yup=True,
                export_apply=not com_formas,
                export_texcoords=True,
                export_normals=True,
                export_tangents=True,
                export_materials="EXPORT",
                export_image_format="AUTO",
                export_vertex_color="ACTIVE",
                export_all_vertex_colors=False,
                export_active_vertex_color_when_no_material=True,
                export_extras=True,
                export_cameras=False,
                export_lights=True,
                export_import_convert_lighting_mode="SPEC",
                export_skins=True,
                export_influence_nb=4,
                export_morph=True,
                export_morph_normal=True,
                export_morph_tangent=False,
                export_morph_animation=True,
                export_animations=animacoes and com_trilhas,
                export_animation_mode="NLA_TRACKS",
                export_force_sampling=True,
                export_anim_slide_to_zero=True,
                export_optimize_animation_size=True,
                export_reset_pose_bones=True,
                export_draco_mesh_compression_enable=False,
            )
    finally:
        if girar:
            for o, m in mundos:
                o.matrix_world = m
        util.selecionar(selecao, ativo)
        for o in escondidos:
            o.hide_set(True)
    if not os.path.isfile(caminho):
        raise ErroOperacao("arquivo", "o Blender não gravou o GLB")


@operacao(
    "arquivo.importar",
    "Traz GLB, glTF, FBX, OBJ, STL, PLY ou .blend do projeto para a cena. Com juntar, vira uma malha só, que é o "
    "melhor começo para modelo gerado por IA (depois use malha.limpar).",
    arquivo=arg("texto", "caminho no projeto"),
    juntar=arg("logico", "une todas as malhas e descarta a hierarquia", False),
    nome=arg("texto", "nome do resultado, com juntar", None),
)
def importar(ctx, arquivo, juntar, nome):
    novos = trazer(ctx, ctx.ler(arquivo))
    if juntar:
        nomes = {o.name for o in novos}
        # colisor e nível de detalhe repetem a forma do modelo
        malhas = [
            o
            for o in novos
            if o.type == "MESH"
            and not o.name.endswith(util.SUFIXO_COLISOR)
            and not ("_lod" in o.name and o.name.rsplit("_lod", 1)[0] in nomes)
        ]
        if not malhas:
            raise ErroOperacao("arquivo", "o arquivo não tem malhas para juntar")
        for o in malhas:
            o.modifiers.clear()
            o.vertex_groups.clear()
            util.aplicar_transformacao(o)
            # o join casa as camadas de UV pelo nome
            if o.data.uv_layers.active:
                o.data.uv_layers.active.name = "UVMap"
        util.apagar([o for o in novos if o not in malhas])
        util.selecionar(malhas, malhas[0])
        if len(malhas) > 1:
            util.chamar(bpy.ops.object.join, {})
        novos = [malhas[0]]
        novos[0].name = nome or os.path.splitext(os.path.basename(arquivo))[0]
    return {"objetos": [util.resumo(o) for o in novos]}


@operacao(
    "arquivo.exportar",
    "Grava um GLB pronto para o jogo, com texturas, pele, expressões, clipes, luzes, colisores (_col) e níveis "
    "(_lodN).",
    arquivo=arg("texto", "destino .glb no projeto"),
    objetos=arg("lista", "nomes; os filhos vão junto; vazia = a cena toda", []),
    animacoes=arg("logico", "leva os clipes", True),
    frente=arg("texto", "para onde o modelo olha na cena; o normal é -y", "-y", opcoes=["-y", "+y"]),
)
def exportar(ctx, arquivo, objetos, animacoes, frente):
    destino = ctx.gravar(arquivo, (".glb",))
    alvos = util.objetos(objetos) if objetos else util.visiveis()
    yield ctx.passo(0.1, "exportando")
    gravar_trocando(ctx, alvos, destino, animacoes, frente == "+y")
    return {"arquivo": ctx.relativo(destino), "bytes": os.path.getsize(destino)}


def gravar_trocando(ctx, objetos, destino, animacoes=True, girar=False):
    """Exporta ao lado e troca de uma vez: o observador do jogo nunca vê arquivo pela metade."""
    pasta, nome = os.path.split(destino)
    tmp = os.path.join(pasta, f".evengia-{os.getpid()}-{os.path.splitext(nome)[0]}.glb")
    try:
        gravar_glb(ctx, objetos, tmp, animacoes, girar)
        os.replace(tmp, destino)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)


@operacao(
    "arquivo.converter",
    "Converte um arquivo em GLB numa cena à parte, sem mexer na atual. É o que a importação da engine usa "
    "para FBX, OBJ e .blend.",
    origem=arg("texto", "arquivo do projeto"),
    destino=arg("texto", "GLB do projeto"),
)
def converter(ctx, origem, destino):
    de, para = ctx.ler(origem), ctx.gravar(destino, (".glb",))
    janela = bpy.context.window or (bpy.context.window_manager.windows[0] if bpy.context.window_manager.windows else None)
    if janela is None:
        raise ErroOperacao("blender", "o Blender está sem janela de trabalho para montar a cena")
    util.modo_objeto()
    cena_antes, antes = janela.scene, _retrato()
    cena = bpy.data.scenes.new("Evengia conversão")
    cena.render.fps = FPS_TROCA
    try:
        # sem devolver o controle no meio: a tela do usuário não chega a mostrar esta cena
        with bpy.context.temp_override(window=janela):
            janela.scene = cena
            ctx.passo(0.1, "lendo")
            novos = trazer(ctx, de)
            ctx.passo(0.6, "gravando")
            gravar_trocando(ctx, novos, para)
    finally:
        janela.scene = cena_antes
        _remover_novos(antes)
    return {"arquivo": ctx.relativo(para), "bytes": os.path.getsize(para)}


@operacao(
    "arquivo.salvar",
    "Guarda a cena num .blend do projeto, para continuar depois.",
    arquivo=arg("texto", "destino .blend"),
)
def salvar(ctx, arquivo):
    p = ctx.gravar(arquivo, (".blend",))
    util.chamar(bpy.ops.wm.save_as_mainfile, {"filepath": p}, copy=True, check_existing=False)
    return {"arquivo": ctx.relativo(p)}
