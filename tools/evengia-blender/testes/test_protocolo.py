# SPDX-License-Identifier: GPL-3.0-or-later
"""Protocolo e execução contra uma engine de mentira. `python -m unittest discover -s testes`."""

import json
import os
import socket
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from evengia_blender import protocolo, registro  # noqa: E402
from evengia_blender.registro import arg, operacao  # noqa: E402

CODIGO = "a" * 32
CHAVE = "b" * 32


class Engine:
    """Lado da engine: aceita uma ligação e conversa por linhas."""

    def __init__(self, raiz="", python=False, resposta=None):
        self._s = socket.create_server(("127.0.0.1", 0))
        self.convite = f"127.0.0.1:{self._s.getsockname()[1]}:{CODIGO}"
        self.resposta = resposta or {"tipo": "aceito", "protocolo": 1, "chave": CHAVE, "raiz": raiz, "python": python}
        self.pronta = threading.Event()
        threading.Thread(target=self._aceitar, daemon=True).start()

    def _aceitar(self):
        self.c, _ = self._s.accept()
        self.c.settimeout(10)
        self.leitor = self.c.makefile("rb")
        self.ola = json.loads(self.leitor.readline())
        self.enviar(self.resposta)
        self.pronta.set()

    def enviar(self, m):
        self.c.sendall(json.dumps(m).encode() + b"\n")

    def pedir(self, id_, op, **args):
        self.enviar({"tipo": "pedido", "chave": CHAVE, "id": id_, "op": op, "args": args})

    def ler(self):
        return json.loads(self.leitor.readline())

    def resposta_de(self, id_):
        while True:
            m = self.ler()
            if m["tipo"] == "resposta" and m["id"] == id_:
                return m

    def fechar(self):
        for s in (getattr(self, "c", None), self._s):
            if s:
                s.close()


@operacao("teste.somar", "Soma.", a=arg("numero", "a"), b=arg("numero", "b", 1), modo=arg("texto", "m", "x", ["x", "y"]))
def _somar(ctx, a, b, modo):
    ctx.avisar("ok")
    return {"soma": a + b, "modo": modo}


@operacao("teste.etapas", "Três etapas.", n=arg("inteiro", "n", 3))
def _etapas(ctx, n):
    for i in range(n):
        yield ctx.passo(i / n, f"etapa {i}")
    return {"feitas": n}


@operacao("teste.quebrar", "Falha.")
def _quebrar(ctx):
    raise RuntimeError("de propósito")


@operacao("teste.infinito", "Não envia.")
def _infinito(ctx):
    return {"x": float("inf")}


def esperar(f):
    fim = time.monotonic() + 10
    while not f():
        if time.monotonic() > fim:
            raise AssertionError("demorou demais")
        time.sleep(0.005)


class Protocolo(unittest.TestCase):
    def ligar(self, **k):
        self.engine = Engine(**k)
        self.addCleanup(self.engine.fechar)
        lig = protocolo.Ligacao(self.engine.convite, "5.3.0")
        self.addCleanup(lig.fechar)
        self.engine.pronta.wait(10)
        return lig

    def test_aperto_de_mao(self):
        lig = self.ligar(raiz="C:/jogo", python=True)
        self.assertEqual(self.engine.ola["convite"], CODIGO)
        self.assertEqual((lig.raiz, lig.python, lig.aberta), ("C:/jogo", True, True))

    def test_convite_invalido(self):
        for c in ("", "abc", "10.0.0.1:80:x", "127.0.0.1:zero:x", "127.0.0.1:99999:x", "127.0.0.1:80:"):
            with self.assertRaises(protocolo.ErroProtocolo):
                protocolo.ler_convite(c)

    def test_recusado(self):
        e = Engine(resposta={"tipo": "recusado", "motivo": "convite vencido"})
        self.addCleanup(e.fechar)
        with self.assertRaisesRegex(protocolo.ErroProtocolo, "convite vencido"):
            protocolo.Ligacao(e.convite)

    def test_chave_errada_derruba(self):
        lig = self.ligar()
        self.engine.enviar({"tipo": "pedido", "chave": "outra", "id": 1, "op": "teste.somar"})
        esperar(lambda: not lig.aberta)
        self.assertIn("chave", lig.motivo)
        self.assertIsNone(lig.pedidos.get(timeout=5))

    def servir(self, lig):
        t = threading.Thread(target=registro.servir, args=(lig,), daemon=True)
        t.start()
        return t

    def test_execucao_e_erros(self):
        self.servir(self.ligar())
        e = self.engine
        e.pedir(1, "teste.somar", a=2)
        r = e.resposta_de(1)
        self.assertEqual(r["chave"], CHAVE)
        self.assertEqual(r["resultado"], {"soma": 3.0, "modo": "x", "avisos": ["ok"]})
        casos = [
            ("teste.nada", {}, "operacao"),
            ("teste.somar", {}, "argumento"),
            ("teste.somar", {"a": "2"}, "argumento"),
            ("teste.somar", {"a": True}, "argumento"),
            ("teste.somar", {"a": 1, "c": 2}, "argumento"),
            ("teste.somar", {"a": 1, "modo": "z"}, "argumento"),
            ("teste.quebrar", {}, "interno"),
            ("teste.infinito", {}, "resultado"),
        ]
        for i, (op, args, codigo) in enumerate(casos, 10):
            with self.subTest(op=op, args=args):
                e.pedir(i, op, **args)
                r = e.resposta_de(i)
                self.assertFalse(r["ok"])
                self.assertEqual(r["erro"]["codigo"], codigo)

    def test_etapas_e_progresso(self):
        self.servir(self.ligar())
        self.engine.pedir(1, "teste.etapas", n=2)
        self.assertEqual([self.engine.ler()["texto"] for _ in range(2)], ["etapa 0", "etapa 1"])
        self.assertEqual(self.engine.ler()["resultado"], {"feitas": 2})

    def test_cancelar_no_meio(self):
        lig = self.ligar()
        a = registro.Atendente(lig)
        self.engine.pedir(1, "teste.etapas", n=1000)
        esperar(lambda: not lig.pedidos.empty())
        a.passo()
        self.assertTrue(a.ocupado)
        self.engine.enviar({"tipo": "cancelar", "chave": CHAVE, "id": 1})
        esperar(lambda: lig.cancelado(1))
        a.passo()
        self.assertFalse(a.ocupado)
        self.assertEqual(self.engine.resposta_de(1)["erro"]["codigo"], "cancelada")

    def test_pausar_parar_e_desfazer(self):
        lig = self.ligar()
        terminadas = []
        a = registro.Atendente(lig, ao_terminar=terminadas.append)
        self.engine.pedir(1, "teste.etapas", n=5)
        self.engine.pedir(2, "teste.somar", a=1)
        esperar(lambda: lig.pedidos.qsize() == 2)
        a.passo()
        a.pausado = True
        for _ in range(20):
            self.assertTrue(a.passo())
        self.assertTrue(a.ocupado)
        a.parar()
        a.passo()
        self.assertEqual(terminadas, ["teste.etapas"])
        codigos = {(m["id"], m["erro"]["codigo"]) for m in (self.engine.resposta_de(2), self.engine.resposta_de(1))}
        self.assertEqual(codigos, {(1, "cancelada"), (2, "cancelada")})

    def test_engine_fecha(self):
        lig = self.ligar()
        t = self.servir(lig)
        self.engine.enviar({"tipo": "sair", "chave": CHAVE})
        t.join(10)
        self.assertFalse(t.is_alive())

    def test_permissao_muda(self):
        lig = self.ligar()
        self.assertFalse(lig.python)
        self.engine.enviar({"tipo": "permissoes", "chave": CHAVE, "python": True})
        esperar(lambda: lig.python)

    def test_caminhos(self):
        with tempfile.TemporaryDirectory() as raiz:
            dentro = registro.dentro_da_raiz(raiz, "a/b.glb")
            self.assertEqual(dentro, os.path.join(os.path.realpath(raiz), "a", "b.glb"))
            for ruim in ("../x", "a/../../x", "/x", "C:/Windows/x", "", "."):
                with self.subTest(ruim=ruim), self.assertRaises(registro.ErroOperacao):
                    registro.dentro_da_raiz(raiz, ruim)
        with self.assertRaises(registro.ErroOperacao):
            registro.dentro_da_raiz("", "a")


class Catalogo(unittest.TestCase):
    def test_em_dia(self):
        import subprocess

        r = subprocess.run(
            [sys.executable, str(Path(__file__).resolve().parents[1] / "gerar_catalogo.py"), "--conferir"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(r.returncode, 0, r.stderr)


if __name__ == "__main__":
    unittest.main()
