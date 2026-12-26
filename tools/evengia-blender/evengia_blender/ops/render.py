# SPDX-License-Identifier: GPL-3.0-or-later
"""Prévia para a IA ver o que fez."""

import os
import tempfile
from math import pi, radians, tan

import bpy
from mathutils import Euler, Vector

from .. import util
from ..registro import ErroOperacao, arg, operacao

# giro da câmera em volta do modelo, que olha para -y
ANGULOS = {"frente": 0, "tres_quartos": 35, "lado": 90, "costas": 180, "costas_quarto": 145, "cima": None}


def _motor(cena):
    """EEVEE quando há placa; Cycles na CPU serve em qualquer lugar."""
    for motor in ("BLENDER_EEVEE", "BLENDER_EEVEE_NEXT"):
        try:
            cena.render.engine = motor
            return motor
        except TypeError:
            continue
    return _cycles(cena)


def _cycles(cena):
    cena.render.engine = "CYCLES"
    cena.cycles.device = "CPU"
    cena.cycles.samples = 16
    return "CYCLES"


def _luz(cena, nome, giro, energia):
    d = bpy.data.lights.new(nome, "SUN")
    d.energy = energia
    d.angle = 0.2
    o = bpy.data.objects.new(nome, d)
    o.rotation_euler = Euler([radians(x) for x in giro])
    cena.collection.objects.link(o)
    return o


def _desenhar(cena):
    # só `scene=` não basta: o 5.3 tira o número do quadro da cena do contexto
    with bpy.context.temp_override(scene=cena, view_layer=cena.view_layers[0]):
        bpy.ops.render.render(write_still=True, scene=cena.name)


def _enquadrar(cena, malhas, instantes):
    """Centro e raio do que aparece em todos os instantes, com a pose aplicada."""
    lo, hi = Vector((1e30,) * 3), Vector((-1e30,) * 3)
    for t in instantes:
        if t is not None:
            cena.frame_set(int(t), subframe=t - int(t))
        cena.view_layers[0].update()
        dg = cena.view_layers[0].depsgraph
        for o in malhas:
            e = o.evaluated_get(dg)
            for v in e.data.vertices:
                p = e.matrix_world @ v.co
                for k in range(3):
                    lo[k], hi[k] = min(lo[k], p[k]), max(hi[k], p[k])
    return (lo + hi) / 2, max((hi - lo).length / 2, 1e-3)


@operacao(
    "render.previa",
    "Desenha o modelo de vários lados numa imagem só (PNG no projeto), para conferir forma, material, pose ou clipe.",
    arquivo=arg("texto", "destino .png no projeto"),
    objetos=arg("lista", "nomes; vazia = todos", []),
    angulos=arg("lista", f"lados: {', '.join(ANGULOS)}", ["frente", "tres_quartos", "lado", "costas"]),
    tamanho=arg("inteiro", "lado de cada quadro, px", 512),
    armadura=arg("texto", "armadura do clipe", None),
    clipe=arg("texto", "clipe a mostrar; cada ângulo é repetido em quatro instantes", None),
    estilo=arg("texto", "como desenhar", "material", opcoes=["material", "argila", "arame"]),
)
def previa(ctx, arquivo, objetos, angulos, tamanho, armadura, clipe, estilo):
    import numpy as np

    destino = ctx.gravar(arquivo, (".png",))
    if not angulos or any(a not in ANGULOS for a in angulos):
        raise ErroOperacao("argumento", f"angulos aceita: {', '.join(ANGULOS)}")
    if not 64 <= tamanho <= 2048 or len(angulos) > 8:
        raise ErroOperacao("argumento", "tamanho de 64 a 2048 e no máximo 8 ângulos")
    alvos = util.objetos(objetos) if objetos else [o for o in util.visiveis() if not o.hide_get()]
    # colisor e nível de detalhe por cima do modelo atrapalham a leitura
    if not objetos:
        alvos = [o for o in alvos if not o.name.endswith(util.SUFIXO_COLISOR) and "_lod" not in o.name]
    malhas = [o for o in alvos if o.type == "MESH"]
    if not malhas:
        raise ErroOperacao("objeto", "nenhuma malha para mostrar")
    arm = trilha = None
    if clipe:
        arm = util.objeto(armadura, "ARMATURE") if armadura else next((a for o in malhas if (a := o.find_armature())), None)
        trilha = arm and arm.animation_data and arm.animation_data.nla_tracks.get(clipe)
        if not trilha:
            raise ErroOperacao("objeto", f"clipe não encontrado: {clipe}")
    ocultos = [o for o in malhas if o.hide_render]
    pose = [(b, b.matrix_basis.copy()) for b in arm.pose.bones] if arm else []
    cena = bpy.data.scenes.new("Evengia prévia")
    criados, temporarios = [], []
    antes = None
    pasta = tempfile.mkdtemp(prefix="evengia-previa-")
    quadros = []
    try:
        for o in malhas:
            cena.collection.objects.link(o)
            # colisor pedido pelo nome também aparece
            o.hide_render = False
        if arm:
            cena.collection.objects.link(arm)
        mundo = bpy.data.worlds.new("Evengia prévia")
        temporarios.append((bpy.data.worlds, mundo))
        if mundo.node_tree is None:
            mundo.use_nodes = True
        fundo = next((n for n in mundo.node_tree.nodes if n.type == "BACKGROUND"), None)
        if fundo:
            fundo.inputs[0].default_value = (0.32, 0.34, 0.38, 1)
            fundo.inputs[1].default_value = 0.8
        cena.world = mundo
        criados += [_luz(cena, "sol", (50, 0, -30), 2.2), _luz(cena, "contra", (60, 0, 140), 0.8)]
        dc = bpy.data.cameras.new("Evengia prévia")
        cam = bpy.data.objects.new("Evengia prévia", dc)
        criados.append(cam)
        cena.collection.objects.link(cam)
        cena.camera = cam
        dc.angle = radians(35)
        r = cena.render
        r.resolution_x = r.resolution_y = tamanho
        r.resolution_percentage = 100
        r.image_settings.file_format = "PNG"
        r.image_settings.color_mode = "RGB"
        r.use_file_extension = False
        cena.view_settings.view_transform = "Standard"
        motor = _motor(cena)
        if estilo != "material":
            m = bpy.data.materials.new("Evengia argila")
            temporarios.append((bpy.data.materials, m))
            if estilo == "arame":
                from . import material as materiais

                p = materiais.no_principal(m)
                t = m.node_tree
                fio, mistura = t.nodes.new("ShaderNodeWireframe"), t.nodes.new("ShaderNodeMix")
                fio.use_pixel_size = True
                fio.inputs[0].default_value = 1.0
                mistura.data_type = "RGBA"
                cores = [s for s in mistura.inputs if s.type == "RGBA"]
                cores[0].default_value, cores[1].default_value = (0.7, 0.7, 0.7, 1), (0.02, 0.02, 0.05, 1)
                t.links.new(fio.outputs[0], mistura.inputs[0])
                t.links.new(next(s for s in mistura.outputs if s.type == "RGBA"), p.inputs["Base Color"])
            cena.view_layers[0].material_override = m
        instantes = [None]
        if trilha:
            ad = arm.animation_data
            tira = trilha.strips[0]
            antes = (ad.action, getattr(ad, "action_slot", None), ad.use_nla)
            # a ação direto, e não a trilha: com todas mudas o Blender não vê a cena mudar no tempo
            ad.use_nla = False
            ad.action = tira.action
            ad.action_slot = tira.action_slot
            a, b = trilha.strips[0].frame_start, trilha.strips[-1].frame_end
            instantes = [a + (b - a) * k / 4 for k in range(4)]
        centro, raio = _enquadrar(cena, malhas, instantes)
        dist = raio / tan(dc.angle / 2) * 1.12
        dc.clip_start, dc.clip_end = dist / 1000, dist * 10
        total = len(instantes) * len(angulos)
        for i, inst in enumerate(instantes):
            if inst is not None:
                cena.frame_set(int(inst), subframe=inst - int(inst))
            for j, nome in enumerate(angulos):
                ctx.passo((i * len(angulos) + j) / total, f"desenhando {nome}")
                giro = ANGULOS[nome]
                e = Euler((0, 0, 0)) if giro is None else Euler((radians(78), 0, giro * pi / 180))
                cam.rotation_euler = e
                cam.location = centro + e.to_quaternion() @ Vector((0, 0, dist))
                p = os.path.join(pasta, f"{i}_{j}.png")
                r.filepath = p
                try:
                    _desenhar(cena)
                except RuntimeError as erro:
                    if motor == "CYCLES":
                        raise ErroOperacao("blender", str(erro).strip()) from erro
                    # sem placa disponível no modo oculto
                    motor = _cycles(cena)
                    _desenhar(cena)
                if not os.path.isfile(p):
                    raise ErroOperacao("blender", "o Blender não gerou a imagem")
                quadros.append(p)
        colunas = len(angulos)
        folha = np.ones((tamanho * len(instantes), tamanho * colunas, 4), dtype=np.float32)
        for k, p in enumerate(quadros):
            img = bpy.data.images.load(p)
            try:
                px = np.empty(tamanho * tamanho * 4, dtype=np.float32)
                img.pixels.foreach_get(px)
            finally:
                bpy.data.images.remove(img)
            i, j = divmod(k, colunas)
            # as linhas do Blender começam embaixo
            y = (len(instantes) - 1 - i) * tamanho
            folha[y : y + tamanho, j * tamanho : (j + 1) * tamanho] = px.reshape(tamanho, tamanho, 4)
        saida = bpy.data.images.new("Evengia folha", folha.shape[1], folha.shape[0], alpha=False)
        temporarios.append((bpy.data.images, saida))
        saida.pixels.foreach_set(folha.ravel())
        saida.filepath_raw = destino
        saida.file_format = "PNG"
        saida.save()
    finally:
        if antes:
            ad.action = antes[0]
            if antes[0] is not None and antes[1] is not None:
                ad.action_slot = antes[1]
            ad.use_nla = antes[2]
        for o in ocultos:
            o.hide_render = True
        for b, m in pose:
            b.matrix_basis = m
        bpy.data.scenes.remove(cena)
        for o in criados:
            dado = o.data
            bpy.data.objects.remove(o)
            (bpy.data.cameras if isinstance(dado, bpy.types.Camera) else bpy.data.lights).remove(dado)
        for grupo, x in temporarios:
            grupo.remove(x)
        for p in os.listdir(pasta):
            os.remove(os.path.join(pasta, p))
        os.rmdir(pasta)
    return {
        "arquivo": ctx.relativo(destino),
        "colunas": angulos,
        "linhas": [round(x, 1) if x is not None else None for x in instantes],
        "motor": motor,
    }


def _limites_na_camera(cena, malhas, instantes, giro):
    """Menor e maior coordenada do que aparece, nos eixos da câmera, em todos os instantes."""
    lo, hi = Vector((1e30,) * 3), Vector((-1e30,) * 3)
    volta = giro.inverted()
    for t in instantes:
        if t is not None:
            cena.frame_set(int(t), subframe=t - int(t))
        cena.view_layers[0].update()
        dg = cena.view_layers[0].depsgraph
        for o in malhas:
            e = o.evaluated_get(dg)
            m = volta.to_matrix().to_4x4() @ e.matrix_world
            for v in e.data.vertices:
                p = m @ v.co
                for k in range(3):
                    lo[k], hi[k] = min(lo[k], p[k]), max(hi[k], p[k])
    return lo, hi


def _sangrar(px, voltas=4):
    """Estende a cor da borda para os pontos transparentes: sem isto o filtro da textura puxa preto e
    o sprite ganha um contorno escuro."""
    import numpy as np

    cheio = px[..., 3] > 0
    for _ in range(voltas):
        soma, quantos = np.zeros_like(px[..., :3]), np.zeros(cheio.shape, dtype=np.float32)
        for eixo, passo in ((0, 1), (0, -1), (1, 1), (1, -1)):
            viz = np.roll(cheio, passo, eixo)
            soma += np.roll(px[..., :3], passo, eixo) * viz[..., None]
            quantos += viz
        novos = ~cheio & (quantos > 0)
        px[novos, :3] = soma[novos] / quantos[novos][:, None]
        cheio = cheio | novos


@operacao(
    "render.imagem",
    "Desenha os objetos num PNG para usar no jogo: ícone, sprite, folha de quadros de um clipe ou, com `camera`, uma ilustração da cena montada. Devolve o tamanho em metros que o quadro cobre.",
    arquivo=arg("texto", "destino .png no projeto"),
    objetos=arg("lista", "nomes; vazia = todos", []),
    largura=arg("inteiro", "largura de um quadro, px", 512),
    altura=arg("inteiro", "altura de um quadro, px", 512),
    giro=arg("numero", "graus em volta do modelo: 0 = frente, 90 = lado, 180 = costas", 0),
    inclinacao=arg("numero", "graus acima do horizonte: 0 = de lado, 30 = isométrico, 90 = de cima", 0),
    perspectiva=arg("logico", "câmera em perspectiva em vez de ortográfica", False),
    transparente=arg("logico", "fundo transparente", True),
    fundo=arg("cor", "cor linear do fundo, se não for transparente", [0.32, 0.34, 0.38]),
    margem=arg("numero", "espaço em volta, fração do quadro", 0.04),
    luz=arg("numero", "força das luzes prontas; 0 usa só as da cena", 1.0),
    camera=arg("texto", "câmera da cena; ignora giro, inclinacao, perspectiva e margem", None),
    armadura=arg("texto", "armadura do clipe", None),
    clipe=arg("texto", "clipe a desenhar em folha de quadros", None),
    quadros=arg("inteiro", "quadros do clipe, igualmente espaçados", 8),
    colunas=arg("inteiro", "colunas da folha; 0 = uma linha só", 0),
    amostras=arg("inteiro", "qualidade", 32),
)
def imagem(
    ctx, arquivo, objetos, largura, altura, giro, inclinacao, perspectiva, transparente, fundo, margem, luz,
    camera, armadura, clipe, quadros, colunas, amostras,
):
    import numpy as np

    destino = ctx.gravar(arquivo, (".png",))
    if not (8 <= largura <= 4096 and 8 <= altura <= 4096):
        raise ErroOperacao("argumento", "largura e altura de 8 a 4096")
    if not (0 <= margem <= 0.45 and 1 <= amostras <= 4096 and 0 <= luz <= 100):
        raise ErroOperacao("argumento", "margem de 0 a 0.45, amostras de 1 a 4096 e luz de 0 a 100")
    alvos = util.objetos(objetos) if objetos else [o for o in util.visiveis() if not o.hide_get()]
    if not objetos:
        alvos = [o for o in alvos if not o.name.endswith(util.SUFIXO_COLISOR) and "_lod" not in o.name]
    malhas = [o for o in alvos if o.type == "MESH"]
    if not malhas:
        raise ErroOperacao("objeto", "nenhuma malha para desenhar")
    da_cena = util.objeto(camera, "CAMERA") if camera else None
    arm = trilha = None
    if clipe:
        arm = util.objeto(armadura, "ARMATURE") if armadura else next((a for o in malhas if (a := o.find_armature())), None)
        trilha = arm and arm.animation_data and arm.animation_data.nla_tracks.get(clipe)
        if not trilha:
            raise ErroOperacao("objeto", f"clipe não encontrado: {clipe}")
        if not 1 <= quadros <= 64:
            raise ErroOperacao("argumento", "quadros de 1 a 64")
    total = quadros if trilha else 1
    colunas = min(colunas, total) if colunas > 0 else total
    linhas = (total + colunas - 1) // colunas
    if largura * colunas > 8192 or altura * linhas > 8192:
        raise ErroOperacao("argumento", "a folha passa de 8192 px; diminua o quadro ou use mais linhas com `colunas`")
    origem = bpy.context.scene
    ocultos = [o for o in malhas if o.hide_render]
    pose = [(b, b.matrix_basis.copy()) for b in arm.pose.bones] if arm else []
    cena = bpy.data.scenes.new("Evengia imagem")
    criados, temporarios, partes = [], [], []
    antes = None
    pasta = tempfile.mkdtemp(prefix="evengia-imagem-")
    try:
        for o in malhas:
            cena.collection.objects.link(o)
            o.hide_render = False
        if arm:
            cena.collection.objects.link(arm)
        for o in origem.objects:
            if o.type == "LIGHT" and not o.hide_render:
                cena.collection.objects.link(o)
        if da_cena and origem.world:
            cena.world = origem.world
        else:
            mundo = bpy.data.worlds.new("Evengia imagem")
            temporarios.append((bpy.data.worlds, mundo))
            if mundo.node_tree is None:
                mundo.use_nodes = True
            no = next((n for n in mundo.node_tree.nodes if n.type == "BACKGROUND"), None)
            if no:
                no.inputs[0].default_value = (*fundo[:3], 1)
                no.inputs[1].default_value = 0.8 if transparente else 1.0
            cena.world = mundo
        r = cena.render
        r.resolution_x, r.resolution_y, r.resolution_percentage = largura, altura, 100
        r.image_settings.file_format = "PNG"
        r.image_settings.color_mode = "RGBA" if transparente else "RGB"
        r.film_transparent = transparente
        r.use_file_extension = False
        cena.view_settings.view_transform = "Standard"
        motor = _motor(cena)
        if motor != "CYCLES" and hasattr(cena.eevee, "taa_render_samples"):
            cena.eevee.taa_render_samples = amostras
        instantes = [None]
        if trilha:
            ad = arm.animation_data
            antes = (ad.action, getattr(ad, "action_slot", None), ad.use_nla)
            ad.use_nla = False
            ad.action = trilha.strips[0].action
            ad.action_slot = trilha.strips[0].action_slot
            a, b = trilha.strips[0].frame_start, trilha.strips[-1].frame_end
            # o último instante é igual ao primeiro nos clipes em laço
            instantes = [a + (b - a) * k / total for k in range(total)]
        metros = None
        if da_cena:
            cena.collection.objects.link(da_cena)
            cena.camera = da_cena
        else:
            dc = bpy.data.cameras.new("Evengia imagem")
            cam = bpy.data.objects.new("Evengia imagem", dc)
            criados.append(cam)
            cena.collection.objects.link(cam)
            cena.camera = cam
            euler = Euler((radians(90 - inclinacao), 0, radians(giro)))
            q = euler.to_quaternion()
            cam.rotation_euler = euler
            if perspectiva:
                centro, raio = _enquadrar(cena, malhas, instantes)
                dc.angle = radians(35)
                dist = raio / tan(dc.angle / 2) / (1 - 2 * margem) * max(largura, altura) / min(largura, altura)
                cam.location = centro + q @ Vector((0, 0, dist))
                dc.clip_start, dc.clip_end = dist / 1000, dist * 10
            else:
                lo, hi = _limites_na_camera(cena, malhas, instantes, q)
                folga = 1 - 2 * margem
                por_px = max((hi.x - lo.x) / largura, (hi.y - lo.y) / altura, 1e-6) / folga
                dc.type = "ORTHO"
                # vale para o maior lado do quadro
                dc.ortho_scale = por_px * max(largura, altura)
                fundo_z = max(hi.z - lo.z, 0.01)
                cam.location = q @ Vector(((lo.x + hi.x) / 2, (lo.y + hi.y) / 2, hi.z + fundo_z))
                dc.clip_start, dc.clip_end = fundo_z / 1000, fundo_z * 4
                metros = [round(por_px * largura, 4), round(por_px * altura, 4)]
        if luz > 0:
            criados += [
                _luz(cena, "sol", (50, 0, giro - 30), 2.2 * luz),
                _luz(cena, "contra", (60, 0, giro + 140), 0.8 * luz),
            ]
        for i, t in enumerate(instantes):
            ctx.passo(i / total, f"desenhando {i + 1} de {total}")
            if t is not None:
                cena.frame_set(int(t), subframe=t - int(t))
            p = os.path.join(pasta, f"{i}.png")
            r.filepath = p
            try:
                _desenhar(cena)
            except RuntimeError as erro:
                if motor == "CYCLES":
                    raise ErroOperacao("blender", str(erro).strip()) from erro
                motor = _cycles(cena)
                _desenhar(cena)
            if not os.path.isfile(p):
                raise ErroOperacao("blender", "o Blender não gerou a imagem")
            partes.append(p)
        folha = np.zeros((altura * linhas, largura * colunas, 4), dtype=np.float32)
        for k, p in enumerate(partes):
            img = bpy.data.images.load(p)
            try:
                px = np.empty(largura * altura * 4, dtype=np.float32)
                img.pixels.foreach_get(px)
            finally:
                bpy.data.images.remove(img)
            px = px.reshape(altura, largura, 4)
            if transparente:
                _sangrar(px)
            linha, col = divmod(k, colunas)
            # as linhas do Blender começam embaixo
            y = (linhas - 1 - linha) * altura
            folha[y : y + altura, col * largura : (col + 1) * largura] = px
        vazio = transparente and not bool((folha[..., 3] > 0).any())
        saida = bpy.data.images.new("Evengia folha", folha.shape[1], folha.shape[0], alpha=transparente)
        temporarios.append((bpy.data.images, saida))
        saida.pixels.foreach_set(folha.ravel())
        saida.filepath_raw = destino
        saida.file_format = "PNG"
        saida.save()
    finally:
        if antes:
            ad.action = antes[0]
            if antes[0] is not None and antes[1] is not None:
                ad.action_slot = antes[1]
            ad.use_nla = antes[2]
        for o in ocultos:
            o.hide_render = True
        for b, m in pose:
            b.matrix_basis = m
        bpy.data.scenes.remove(cena)
        for o in criados:
            dado = o.data
            bpy.data.objects.remove(o)
            (bpy.data.cameras if isinstance(dado, bpy.types.Camera) else bpy.data.lights).remove(dado)
        for grupo, x in temporarios:
            grupo.remove(x)
        for p in os.listdir(pasta):
            os.remove(os.path.join(pasta, p))
        os.rmdir(pasta)
    if vazio:
        raise ErroOperacao("argumento", "a imagem saiu vazia: a câmera não enquadra os objetos")
    return {
        "arquivo": ctx.relativo(destino),
        "folha": [colunas, linhas],
        "quadros": total,
        "tamanho_m": metros,
        "motor": motor,
    }
