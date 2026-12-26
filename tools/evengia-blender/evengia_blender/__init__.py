# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Evmach Tecnologia Ltda.
"""Add-on da engine Evengia: a engine comanda este Blender por operações nomeadas, só nesta máquina.

Roda sempre em processo separado da engine. Partes indicadas nos arquivos vêm do mb-blender, do
ModBridge, também GPL-3.0-or-later.
"""


def register():
    import bpy

    from . import ops, painel, sessao  # noqa: F401 - ops registra as operações

    for c in painel.CLASSES:
        bpy.utils.register_class(c)
    if sessao.ao_salvar not in bpy.app.handlers.save_post:
        bpy.app.handlers.save_post.append(sessao.ao_salvar)


def unregister():
    import bpy

    from . import painel, sessao

    sessao.desligar()
    if sessao.ao_salvar in bpy.app.handlers.save_post:
        bpy.app.handlers.save_post.remove(sessao.ao_salvar)
    for c in reversed(painel.CLASSES):
        bpy.utils.unregister_class(c)
