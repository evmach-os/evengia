# SPDX-License-Identifier: GPL-3.0-or-later
"""Estado da ligação dentro do Blender com janela: timer, desfazer e devolução ao salvar."""

import traceback
from contextlib import contextmanager

import bpy

from . import protocolo, registro, util

INTERVALO_OCUPADO = 0.02
INTERVALO_PARADO = 0.1
# não mexem na cena: não merecem ponto de desfazer
SEM_DESFAZER = {
    "cena.listar",
    "cena.desfazer",
    "armadura.marcos",
    "render.previa",
    "arquivo.exportar",
    "arquivo.converter",
    "arquivo.salvar",
    "jogo.abrir",
    "jogo.atualizar",
}

atendente = None
mensagem = ""
_calado = 0


@contextmanager
def sem_devolver():
    """Salvar por dentro de uma operação não reexporta para o jogo."""
    global _calado
    _calado += 1
    try:
        yield
    finally:
        _calado -= 1


def ligar(convite):
    """Liga à engine e começa a atender."""
    global atendente, mensagem
    if atendente and atendente.ligacao.aberta:
        raise protocolo.ErroProtocolo("já está ligado")
    atendente = registro.Atendente(
        protocolo.Ligacao(convite, bpy.app.version_string), util.contexto, _ponto_de_desfazer
    )
    mensagem = "Ligado à Evengia"
    if not bpy.app.timers.is_registered(_passo):
        # persistente: abrir outro arquivo não derruba a ligação
        bpy.app.timers.register(_passo, first_interval=INTERVALO_PARADO, persistent=True)


def desligar(motivo="Desligado"):
    global atendente, mensagem
    a, atendente = atendente, None
    mensagem = motivo
    if a:
        a.ligacao.fechar()


def _ponto_de_desfazer(nome):
    if nome in SEM_DESFAZER:
        return
    try:
        bpy.ops.ed.undo_push(message=f"Evengia: {nome}")
    except RuntimeError:
        pass


def _passo():
    a = atendente
    if a is None:
        return None
    try:
        continua = a.passo()
    except Exception:  # noqa: BLE001 - o timer não pode morrer
        traceback.print_exc()
        continua = a.ligacao.aberta
    if not continua:
        desligar(a.ligacao.motivo or "Desligado")
        util.redesenhar()
        return None
    if a.ocupado:
        util.redesenhar()
        return INTERVALO_OCUPADO
    return INTERVALO_PARADO


@bpy.app.handlers.persistent
def ao_salvar(*_):
    """Ctrl+S na cena de um objeto do jogo já o atualiza no projeto."""
    global mensagem
    from .ops import jogo

    cena = bpy.context.scene
    if _calado or not atendente or not atendente.ligacao.aberta:
        return
    rel = cena.get(jogo.PROP) if cena else None
    try:
        if rel:
            mensagem = jogo.devolver(atendente.ligacao, cena)
        else:
            # .blend do próprio projeto: o arquivo salvo já é a origem do jogo
            import os

            p = registro.dentro_da_raiz(atendente.ligacao.raiz, bpy.data.filepath)
            r = os.path.relpath(p, os.path.realpath(atendente.ligacao.raiz)).replace("\\", "/")
            if not r.startswith(jogo.PASTA_FONTES):
                atendente.ligacao.evento("atualizado", {"arquivo": r})
                mensagem = f"{r} atualizado no jogo"
    except registro.ErroOperacao as e:
        if rel:
            mensagem = f"Não atualizou o jogo: {e}"
    except Exception as e:  # noqa: BLE001 - salvar não pode falhar por causa da exportação
        traceback.print_exc()
        mensagem = f"Não atualizou o jogo: {e}"
