# SPDX-License-Identifier: GPL-3.0-or-later
"""Painel Evengia na barra lateral do viewport."""

import bpy

from . import protocolo, sessao


class EVENGIA_OT_ligar(bpy.types.Operator):
    bl_idname = "evengia.ligar"
    bl_label = "Ligar à Evengia"
    bl_description = "Usa o convite copiado do editor da Evengia (só nesta máquina, vale uma vez)"

    def execute(self, context):
        try:
            sessao.ligar(context.window_manager.clipboard)
        except protocolo.ErroProtocolo as e:
            self.report({"ERROR"}, f"{e}. Copie um convite novo no editor da Evengia.")
            return {"CANCELLED"}
        return {"FINISHED"}


class EVENGIA_OT_controle(bpy.types.Operator):
    bl_idname = "evengia.controle"
    bl_label = "Controle"
    acao: bpy.props.StringProperty(options={"HIDDEN"})

    def execute(self, _context):
        a = sessao.atendente
        if a is None:
            return {"CANCELLED"}
        if self.acao == "pausar":
            a.pausado = not a.pausado
        elif self.acao == "parar":
            a.parar()
        elif self.acao == "desligar":
            sessao.desligar()
        return {"FINISHED"}


class EVENGIA_OT_atualizar(bpy.types.Operator):
    bl_idname = "evengia.atualizar"
    bl_label = "Atualizar no jogo"
    bl_description = "Grava este objeto no projeto; o jogo aberto recarrega"

    @classmethod
    def poll(cls, context):
        from .ops import jogo

        a = sessao.atendente
        return a is not None and a.ligacao.aberta and jogo.PROP in context.scene

    def execute(self, context):
        from .ops import jogo
        from .registro import ErroOperacao

        try:
            sessao.mensagem = jogo.devolver(sessao.atendente.ligacao, context.scene)
        except ErroOperacao as e:
            self.report({"ERROR"}, str(e))
            return {"CANCELLED"}
        self.report({"INFO"}, sessao.mensagem)
        return {"FINISHED"}


class EVENGIA_PT_painel(bpy.types.Panel):
    bl_label = "Evengia"
    bl_idname = "EVENGIA_PT_painel"
    bl_space_type = "VIEW_3D"
    bl_region_type = "UI"
    bl_category = "Evengia"

    def draw(self, _context):
        c = self.layout.column()
        a = sessao.atendente
        if a is None:
            c.label(text=sessao.mensagem or "Desligado", icon="UNLINKED")
            c.label(text="Copie o convite no editor e clique:")
            c.operator("evengia.ligar", icon="LINKED")
            return
        c.label(text=sessao.mensagem, icon="LINKED")
        c.operator("evengia.atualizar", icon="EXPORT")
        r = c.row(align=True)
        r.operator("evengia.controle", text="Continuar" if a.pausado else "Pausar").acao = "pausar"
        r.operator("evengia.controle", text="Parar").acao = "parar"
        c.operator("evengia.controle", text="Desligar").acao = "desligar"


CLASSES = (EVENGIA_OT_ligar, EVENGIA_OT_controle, EVENGIA_OT_atualizar, EVENGIA_PT_painel)
