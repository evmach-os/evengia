# SPDX-License-Identifier: GPL-3.0-or-later
"""`blender [--background] --python iniciar.py`: liga o add-on só nesta execução, sem tocar nas
preferências. O convite vem em EVENGIA_BLENDER_CONVITE."""

import os
import sys
import traceback

import bpy

AQUI = os.path.dirname(os.path.abspath(__file__))
# tirado do ambiente para não passar a programas que o Blender abrir
CONVITE = os.environ.pop("EVENGIA_BLENDER_CONVITE", "")
INSTALADO = "bl_ext.user_default.evengia_blender"


def esvaziar_cena_nova():
    """Tira o cubo, a luz e a câmera da cena de abertura, que iriam junto na exportação."""
    objetos = bpy.data.objects
    if not bpy.data.filepath and {o.name for o in objetos} <= {"Cube", "Light", "Camera"}:
        for o in list(objetos):
            objetos.remove(o, do_unlink=True)


def oculto():
    import evengia_blender.ops  # noqa: F401 - registra as operações
    from evengia_blender import protocolo, registro

    esvaziar_cena_nova()
    registro.servir(protocolo.Ligacao(CONVITE, bpy.app.version_string))


def visivel():
    if INSTALADO in sys.modules:
        # o add-on também está instalado: vale o que veio com a engine, e um painel só
        import addon_utils

        addon_utils.disable(INSTALADO, default_set=False)
    import evengia_blender
    from evengia_blender import sessao, util

    evengia_blender.register()
    telas = bpy.context.preferences.view
    abertura = telas.show_splash
    telas.show_splash = False

    def comecar():
        # a tela de abertura taparia o modelo; a preferência do usuário volta em seguida
        telas.show_splash = abertura
        esvaziar_cena_nova()
        try:
            sessao.ligar(CONVITE)
        except Exception as e:  # noqa: BLE001 - o motivo aparece no painel e no log
            sessao.mensagem = str(e)
            print("Evengia:", e, flush=True)
        util.redesenhar()

    bpy.app.timers.register(comecar, first_interval=0.5)


if AQUI not in sys.path:
    sys.path.insert(0, AQUI)
try:
    if bpy.app.background:
        oculto()
    else:
        visivel()
except Exception:  # noqa: BLE001 - o código de saída conta à engine que falhou
    traceback.print_exc()
    if bpy.app.background:
        sys.stdout.flush()
        sys.stderr.flush()
        os._exit(3)
