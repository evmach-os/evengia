# SPDX-License-Identifier: GPL-3.0-or-later
"""Registro das operações, conferência dos argumentos e execução. Não usa o Blender."""

import inspect
import math
import os
import queue
import traceback
from contextlib import nullcontext


class ErroOperacao(Exception):
    """Falha explicada ao usuário. `codigo` é curto e estável."""

    def __init__(self, codigo, mensagem):
        super().__init__(mensagem)
        self.codigo = codigo


class Cancelada(Exception):
    """A engine pediu para parar."""


OPERACOES = {}
FALTA = object()


def arg(tipo, descricao, padrao=FALTA, opcoes=None):
    """Descreve um argumento. Sem `padrao`, é obrigatório; `None` = opcional sem valor."""
    return {"tipo": tipo, "descricao": descricao, "padrao": padrao, "opcoes": opcoes or []}


def operacao(nome, descricao, /, **argumentos):
    """Registra uma função `f(ctx, **args)` como operação."""

    def registrar(f):
        if nome in OPERACOES:
            raise RuntimeError(f"operação repetida: {nome}")
        OPERACOES[nome] = {"funcao": f, "descricao": descricao, "argumentos": argumentos}
        return f

    return registrar


def catalogo():
    """Lista para `operacoes.json`, que a engine lê sem abrir o Blender."""
    saida = []
    for nome, o in sorted(OPERACOES.items()):
        argumentos = {}
        for a, d in o["argumentos"].items():
            item = {"tipo": d["tipo"], "descricao": d["descricao"]}
            if d["padrao"] is FALTA:
                item["obrigatorio"] = True
            elif d["padrao"] is not None:
                item["padrao"] = d["padrao"]
            if d["opcoes"]:
                item["opcoes"] = list(d["opcoes"])
            argumentos[a] = item
        saida.append({"nome": nome, "descricao": o["descricao"], "argumentos": argumentos})
    return saida


def _numero(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def _converter(tipo, v):
    if tipo == "texto" and isinstance(v, str):
        return v
    if tipo == "logico" and isinstance(v, bool):
        return v
    if tipo == "numero" and _numero(v):
        return float(v)
    if tipo == "inteiro" and _numero(v) and float(v).is_integer():
        return int(v)
    if tipo == "vetor3" and isinstance(v, list) and len(v) == 3 and all(map(_numero, v)):
        return tuple(float(x) for x in v)
    if tipo == "cor" and isinstance(v, list) and len(v) in (3, 4) and all(map(_numero, v)):
        c = [float(x) for x in v]
        return tuple(c if len(c) == 4 else [*c, 1.0])
    if tipo == "lista" and isinstance(v, list):
        return v
    if tipo == "objeto" and isinstance(v, dict):
        return v
    raise ValueError


def conferir(nome, args):
    """Argumentos conferidos e completados com os padrões."""
    o = OPERACOES.get(nome)
    if o is None:
        raise ErroOperacao("operacao", f"operação desconhecida: {nome}")
    if not isinstance(args, dict):
        raise ErroOperacao("argumento", "os argumentos precisam ser um objeto")
    descritos = o["argumentos"]
    sobra = sorted(set(args) - set(descritos))
    if sobra:
        raise ErroOperacao(
            "argumento",
            f"{nome} não tem o argumento {', '.join(sobra)} (aceita: {', '.join(descritos) or 'nenhum'})",
        )
    prontos = {}
    for a, d in descritos.items():
        v = args.get(a)
        if v is None:
            if d["padrao"] is FALTA:
                raise ErroOperacao("argumento", f"{nome}: falta o argumento {a} ({d['descricao']})")
            prontos[a] = d["padrao"]
            continue
        try:
            v = _converter(d["tipo"], v)
        except ValueError:
            raise ErroOperacao("argumento", f"{nome}: {a} precisa ser {d['tipo']}") from None
        if d["opcoes"] and v not in d["opcoes"]:
            raise ErroOperacao("argumento", f"{nome}: {a} aceita {', '.join(d['opcoes'])}")
        prontos[a] = v
    return prontos


def dentro_da_raiz(raiz, caminho):
    """Caminho absoluto dentro do projeto; links e `..` que saem dele são recusados."""
    if not raiz:
        raise ErroOperacao("arquivo", "a sessão não tem projeto")
    base = os.path.realpath(raiz)
    p = os.path.realpath(os.path.join(base, caminho))
    try:
        dentro = os.path.commonpath([os.path.normcase(base), os.path.normcase(p)]) == os.path.normcase(base)
    except ValueError:
        dentro = False
    if not dentro or os.path.normcase(p) == os.path.normcase(base):
        raise ErroOperacao("arquivo", f"o caminho precisa ficar dentro do projeto: {caminho}")
    return p


class Contexto:
    """O que uma operação recebe além dos argumentos."""

    def __init__(self, ligacao, id_):
        self.ligacao = ligacao
        self.id = id_
        self.avisos = []

    @property
    def raiz(self):
        return self.ligacao.raiz

    @property
    def python(self):
        return self.ligacao.python

    def passo(self, fracao, texto=""):
        """Informa o andamento e é o ponto seguro de cancelamento."""
        if self.ligacao.cancelado(self.id):
            raise Cancelada
        self.ligacao.progresso(self.id, fracao, texto)

    def avisar(self, texto):
        if texto not in self.avisos:
            self.avisos.append(texto)

    def ler(self, caminho):
        """Arquivo do projeto que precisa existir."""
        p = dentro_da_raiz(self.raiz, caminho)
        if not os.path.isfile(p):
            raise ErroOperacao("arquivo", f"arquivo não existe: {caminho}")
        return p

    def gravar(self, caminho, extensoes=()):
        """Arquivo do projeto a gravar; cria a pasta."""
        p = dentro_da_raiz(self.raiz, caminho)
        if extensoes and os.path.splitext(p)[1].lower() not in extensoes:
            raise ErroOperacao("arquivo", f"{caminho}: a extensão precisa ser {' ou '.join(extensoes)}")
        os.makedirs(os.path.dirname(p), exist_ok=True)
        return p

    def relativo(self, caminho):
        """Caminho como a engine conhece."""
        return os.path.relpath(caminho, os.path.realpath(self.raiz)).replace("\\", "/")


class Execucao:
    """Um pedido em andamento. Operação que é gerador anda uma etapa por vez: entre elas o Blender
    redesenha a tela e o usuário pode pausar ou parar."""

    def __init__(self, ligacao, id_, nome, args):
        self.ligacao, self.id, self.nome = ligacao, id_, nome
        self._args = args
        self._ctx = Contexto(ligacao, id_)
        self._etapas = None

    def avancar(self):
        """`True` = terminou e já respondeu. Nunca deixa exceção passar."""
        try:
            if self.ligacao.cancelado(self.id):
                if self._etapas is not None:
                    self._etapas.close()
                raise Cancelada
            if self._etapas is None:
                prontos = conferir(self.nome, self._args)
                r = OPERACOES[self.nome]["funcao"](self._ctx, **prontos)
                if not inspect.isgenerator(r):
                    return self._responder(r)
                self._etapas = r
            next(self._etapas)
            return False
        except StopIteration as fim:
            return self._responder(fim.value)
        except Cancelada:
            self.ligacao.falhar(self.id, "cancelada", "operação cancelada")
        except ErroOperacao as e:
            self.ligacao.falhar(self.id, e.codigo, str(e))
        except Exception as e:  # noqa: BLE001 - o erro volta para a engine, com o rastro no log
            traceback.print_exc()
            self.ligacao.falhar(self.id, "interno", f"{type(e).__name__}: {e}")
        return True

    def _responder(self, r):
        r = dict(r or {})
        if self._ctx.avisos:
            r["avisos"] = self._ctx.avisos
        self.ligacao.responder(self.id, r)
        return True


def servir(ligacao):
    """Laço do modo oculto: executa até a ligação acabar."""
    while True:
        pedido = ligacao.pedidos.get()
        if pedido is None:
            return
        e = Execucao(ligacao, *pedido)
        while not e.avancar():
            pass


class Atendente:
    """Modo com janela: uma etapa por chamada, sem esperar. As etapas curtas num timer e o
    ponto de desfazer por operação seguem o executor do mb-blender (ModBridge, GPL-3.0-or-later)."""

    def __init__(self, ligacao, contexto=nullcontext, ao_terminar=lambda nome: None):
        self.ligacao = ligacao
        self.pausado = False
        self._contexto, self._ao_terminar = contexto, ao_terminar
        self._atual = None

    @property
    def ocupado(self):
        return self._atual is not None

    def parar(self):
        """Pedido do usuário no painel: cancela o que está em curso e o que espera."""
        self.pausado = False
        if self._atual:
            self.ligacao.cancelar(self._atual.id)
        while True:
            try:
                p = self.ligacao.pedidos.get_nowait()
            except queue.Empty:
                return
            if p is None:
                self.ligacao.pedidos.put(None)
                return
            self.ligacao.falhar(p[0], "cancelada", "parado pelo usuário no Blender")

    def passo(self):
        """`False` = a ligação acabou."""
        if self._atual is None:
            if self.pausado:
                return self.ligacao.aberta
            try:
                pedido = self.ligacao.pedidos.get_nowait()
            except queue.Empty:
                return True
            if pedido is None:
                return False
            self._atual = Execucao(self.ligacao, *pedido)
        elif self.pausado and not self.ligacao.cancelado(self._atual.id):
            return True
        with self._contexto():
            if self._atual.avancar():
                nome, self._atual = self._atual.nome, None
                self._ao_terminar(nome)
        return True
