# SPDX-License-Identifier: GPL-3.0-or-later
"""Ligação com a engine: um objeto JSON por linha, em 127.0.0.1. Não usa o Blender.

A engine escuta e este lado liga com um convite de uso único; recebe a chave da sessão, que vai em
todo recado. Uma thread só lê e enfileira: quem executa é a thread principal do Blender.
"""

import hmac
import json
import queue
import socket
import threading

PROTOCOLO = 1
LINHA_MAX = 4 * 1024 * 1024


class ErroProtocolo(Exception):
    """A ligação não pôde ser feita ou foi quebrada."""


def ler_convite(texto):
    """`127.0.0.1:porta:codigo` → (porta, codigo). Só aceita a própria máquina."""
    partes = texto.strip().split(":")
    if len(partes) != 3 or partes[0] != "127.0.0.1":
        raise ErroProtocolo("convite inválido")
    try:
        porta = int(partes[1])
    except ValueError:
        raise ErroProtocolo("convite inválido") from None
    if not 0 < porta < 65536 or not partes[2]:
        raise ErroProtocolo("convite inválido")
    return porta, partes[2]


class Ligacao:
    """Ligação autenticada. `pedidos` recebe (id, op, args) na ordem de chegada."""

    def __init__(self, convite, versao="", prazo=10.0):
        porta, codigo = ler_convite(convite)
        self.pedidos = queue.Queue()
        self.raiz = ""
        self.python = False
        self.aberta = False
        self.motivo = ""
        self._cancelados = set()
        self._terminados = set()
        self._trava = threading.Lock()
        self._escrita = threading.Lock()
        try:
            self._s = socket.create_connection(("127.0.0.1", porta), timeout=prazo)
        except OSError as e:
            raise ErroProtocolo(f"a engine não respondeu: {e}") from e
        self._leitor = self._s.makefile("rb")
        self._chave = ""
        try:
            self._enviar({"tipo": "ola", "protocolo": PROTOCOLO, "convite": codigo, "versao": versao})
            m = self._ler()
            if m is None:
                raise ErroProtocolo("a engine fechou a ligação")
            if m.get("tipo") != "aceito":
                raise ErroProtocolo(f"ligação recusada: {m.get('motivo', 'sem motivo')}")
            if m.get("protocolo") != PROTOCOLO or not isinstance(m.get("chave"), str) or not m["chave"]:
                raise ErroProtocolo("resposta inválida da engine")
        except (OSError, ErroProtocolo) as e:
            self._fechar_soquete()
            if isinstance(e, ErroProtocolo):
                raise
            raise ErroProtocolo(str(e)) from e
        self._chave = m["chave"]
        self.raiz = m.get("raiz", "")
        self.python = m.get("python") is True
        self._s.settimeout(None)
        self.aberta = True
        threading.Thread(target=self._receber, name="evengia-leitura", daemon=True).start()

    # ---- fio ----

    def _enviar(self, m):
        linha = json.dumps(m, ensure_ascii=False, allow_nan=False).encode("utf-8") + b"\n"
        if len(linha) > LINHA_MAX:
            raise ValueError("recado grande demais: passe os dados por arquivo")
        with self._escrita:
            self._s.sendall(linha)

    def _ler(self):
        linha = self._leitor.readline(LINHA_MAX + 1)
        if not linha:
            return None
        if len(linha) > LINHA_MAX or not linha.endswith(b"\n"):
            raise ErroProtocolo("linha grande demais ou cortada")
        try:
            m = json.loads(linha)
        except ValueError as e:
            raise ErroProtocolo(f"JSON inválido: {e}") from e
        if not isinstance(m, dict):
            raise ErroProtocolo("recado que não é objeto")
        return m

    def _receber(self):
        motivo = "a engine fechou a ligação"
        try:
            while True:
                m = self._ler()
                if m is None:
                    break
                chave = m.get("chave")
                if not isinstance(chave, str) or not hmac.compare_digest(
                    chave.encode("utf-8"), self._chave.encode("utf-8")
                ):
                    raise ErroProtocolo("chave de sessão errada")
                tipo = m.get("tipo")
                if tipo == "pedido":
                    if not isinstance(m.get("id"), int) or not isinstance(m.get("op"), str):
                        raise ErroProtocolo("pedido sem id ou operação")
                    self.pedidos.put((m["id"], m["op"], m.get("args") or {}))
                elif tipo == "cancelar":
                    with self._trava:
                        if m.get("id") not in self._terminados:
                            self._cancelados.add(m.get("id"))
                elif tipo == "permissoes":
                    self.python = m.get("python") is True
                elif tipo == "sair":
                    motivo = "a engine pediu para sair"
                    break
        except (OSError, ErroProtocolo) as e:
            motivo = str(e)
        self.motivo = motivo
        self.aberta = False
        self.pedidos.put(None)
        self._fechar_soquete()

    def _fechar_soquete(self):
        try:
            self._s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        try:
            self._s.close()
        except OSError:
            pass

    # ---- uso ----

    def cancelado(self, id_):
        with self._trava:
            return id_ in self._cancelados

    def cancelar(self, id_):
        """Cancelamento vindo deste lado (botão Parar do painel)."""
        with self._trava:
            if id_ not in self._terminados:
                self._cancelados.add(id_)

    def progresso(self, id_, fracao, texto=""):
        self._tentar({"tipo": "progresso", "id": id_, "fracao": float(fracao), "texto": str(texto)})

    def responder(self, id_, resultado):
        self._concluir(id_)
        m = {"tipo": "resposta", "chave": self._chave, "id": id_, "ok": True, "resultado": resultado}
        try:
            self._enviar(m)
        except (TypeError, ValueError) as e:
            self.falhar(id_, "resultado", f"resultado não pode ser enviado: {e}")
        except OSError:
            self.aberta = False

    def falhar(self, id_, codigo, mensagem):
        self._concluir(id_)
        self._tentar(
            {
                "tipo": "resposta",
                "id": id_,
                "ok": False,
                "erro": {"codigo": codigo, "mensagem": str(mensagem)[:4000]},
            }
        )

    def evento(self, nome, dados=None):
        self._tentar({"tipo": "evento", "evento": nome, "dados": dados or {}})

    def fechar(self):
        self.aberta = False
        self._fechar_soquete()

    def _concluir(self, id_):
        with self._trava:
            self._cancelados.discard(id_)
            self._terminados.add(id_)

    def _tentar(self, m):
        try:
            self._enviar({**m, "chave": self._chave})
        except OSError:
            self.aberta = False
