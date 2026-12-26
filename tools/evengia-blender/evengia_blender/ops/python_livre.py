# SPDX-License-Identifier: GPL-3.0-or-later
"""Python livre, só com a permissão da sessão."""

import contextlib
import io
import traceback

import bpy

from ..registro import ErroOperacao, arg, operacao


@operacao(
    "python.executar",
    "Roda Python no Blender. Só com o modo autônomo ou a confirmação do usuário. O que ficar em "
    "`resultado` volta para a engine.",
    codigo=arg("texto", "código; bpy já está importado"),
)
def executar(ctx, codigo):
    if not ctx.python:
        raise ErroOperacao("permissao", "Python livre não está permitido nesta sessão")
    espaco = {"__name__": "__evengia__", "bpy": bpy, "ctx": ctx, "resultado": None}
    saida = io.StringIO()
    try:
        with contextlib.redirect_stdout(saida):
            exec(compile(codigo, "<evengia>", "exec"), espaco)  # noqa: S102 - é o que a operação faz
    except Exception as e:
        if type(e).__name__ == "Cancelada":
            raise
        rastro = traceback.format_exc(limit=-3)
        raise ErroOperacao("python", f"{rastro}\n{saida.getvalue()[-2000:]}") from e
    return {"resultado": espaco.get("resultado"), "saida": saida.getvalue()[-20000:]}
