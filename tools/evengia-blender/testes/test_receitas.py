# SPDX-License-Identifier: GPL-3.0-or-later
"""Receitas de peças: só contas, sem o Blender."""

import itertools
import random
import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock

for _m in ("bpy", "bmesh", "mathutils", "bpy_extras"):
    sys.modules.setdefault(_m, MagicMock())
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from evengia_blender import receitas as r  # noqa: E402
from evengia_blender.registro import ErroOperacao  # noqa: E402


def peca(nome, estilo="simples", material=None, **medidas):
    prontas, _ = r.completar(nome, medidas)
    return r.montar(nome, estilo, material or r.RECEITAS[nome][2], prontas)


def tamanho(p):
    lim = [r.limites(x) for x in p.partes]
    return [max(b[i] for _, b in lim) - min(a[i] for a, _ in lim) for i in range(3)]


class Receitas(unittest.TestCase):
    def test_toda_receita_firme_no_comum_nos_extremos_e_ao_acaso(self):
        acaso = random.Random(7)
        falhas = []
        for nome, estilo, material in itertools.product(r.RECEITAS, r.ESTILOS, r.MATERIAIS):
            lista = r.medidas_de(nome)
            casos = [{d["nome"]: d[k] for d in lista} for k in ("comum", "minimo", "maximo")]
            for d in lista:
                casos += [{d["nome"]: d["minimo"]}, {d["nome"]: d["maximo"]}]
            for _ in range(12):
                casos.append({
                    d["nome"]: acaso.randint(d["minimo"], d["maximo"]) if d["tipo"] == "quantas" else acaso.uniform(d["minimo"], d["maximo"])
                    for d in lista
                })
            for c in casos:
                try:
                    peca(nome, estilo, material, **c)
                except ErroOperacao as e:
                    falhas.append(f"{nome} {estilo} {material} {c}: {e}")
        self.assertEqual(len(falhas), 0, f"{len(falhas)} falhas\n" + "\n".join(falhas[:25]))

    def test_medida_pedida_e_a_que_sai(self):
        for estilo in r.ESTILOS:
            l, a, h = tamanho(peca("mesa", estilo, largura=2.0, profundidade=1.0, altura=0.9))
            self.assertAlmostEqual(l, 2.0, 3)
            self.assertAlmostEqual(a, 1.0, 3)
            self.assertAlmostEqual(h, 0.9, 3)
            self.assertAlmostEqual(tamanho(peca("cerca", estilo, comprimento=4))[0], 4, 3)
            self.assertAlmostEqual(tamanho(peca("estante", estilo, altura=2))[2], 2, 3)
            for n, eixo, medida, valor in (("estante", 0, "largura", 1.3), ("armario", 0, "largura", 1.5), ("janela", 0, "largura", 1.4), ("placa", 2, "altura", 1.8), ("barril", 2, "altura", 1.1), ("poste", 2, "altura", 4.0), ("cama", 0, "largura", 1.6)):
                self.assertAlmostEqual(tamanho(peca(n, estilo, **{medida: valor}))[eixo], valor, 2, f"{n} {estilo}")
            self.assertAlmostEqual(tamanho(peca("escada", estilo, "pedra", degraus=8))[2], 8 * 0.17, 3)

    def test_quantidade_pedida_e_a_que_sai(self):
        for estilo in r.ESTILOS:
            for n in range(1, 9):
                self.assertEqual(r.contar(peca("mesa", estilo, gavetas=n).partes, "gaveta"), n)
                self.assertEqual(r.contar(peca("armario", estilo, gavetas=n, portas=n).partes, "porta"), n)
                self.assertEqual(r.contar(peca("janela", estilo, vidros=n).partes, "vidro"), n)
                self.assertEqual(r.contar(peca("estante", estilo, "metal", prateleiras=n + 1).partes, "prateleira"), n + 1)
                self.assertEqual(r.contar(peca("escada", estilo, "pedra", degraus=n + 1).partes, "degrau"), n + 1)

    def test_pernas_mais_altas_so_mudam_a_altura(self):
        antes, _ = r.completar("mesa", {})
        depois, _ = r.mudar("mesa", antes, [{"medida": "altura", "fator": 1.25}])
        a, b = (r.montar("mesa", "simples", "madeira", v) for v in (antes, depois))
        ta, tb = tamanho(a), tamanho(b)
        self.assertGreater(tb[2], ta[2] * 1.2)
        self.assertAlmostEqual(ta[0], tb[0])
        tampo = lambda p: [x["tam"] for x in p.partes if x["nome"].startswith("tampo")]  # noqa: E731
        self.assertEqual(tampo(a), tampo(b))
        self.assertEqual(len(a.partes), len(b.partes))

    def test_mudar_quantidade_e_limite(self):
        v, _ = r.completar("mesa", {})
        v, _ = r.mudar("mesa", v, [{"medida": "gavetas", "fator": 1.25}])
        self.assertEqual(v["gavetas"], 1)
        v, _ = r.mudar("mesa", v, [{"medida": "gavetas", "soma": 2}])
        self.assertEqual(v["gavetas"], 3)
        cheio, _ = r.completar("mesa", {"gavetas": 12})
        with self.assertRaises(ErroOperacao):
            r.mudar("mesa", cheio, [{"medida": "gavetas", "fator": 1.25}])
        with self.assertRaises(ErroOperacao):
            r.mudar("mesa", cheio, [{"medida": "rodas", "valor": 2}])

    def test_medida_fora_do_limite_e_acertada_e_contada(self):
        v, avisos = r.completar("mesa", {"largura": 90})
        self.assertEqual(v["largura"], 5.0)
        self.assertEqual(len(avisos), 1)

    def test_conferencia_acha_os_defeitos(self):
        def bloco(nome, tam, pos, giro=(0, 0, 0)):
            return {"nome": nome, "forma": "bloco", "tam": tam, "pos": pos, "giro": giro, "papel": "corpo"}

        chao = bloco("base", (1, 1, 0.2), (0, 0, 0))
        self.assertEqual(r.conferir([chao]), [])
        self.assertIn("solta", r.conferir([chao, bloco("x", (0.1, 0.1, 0.1), (0, 0, 0.5))])[0])
        self.assertIn("chão", r.conferir([bloco("x", (1, 1, 1), (0, 0, -0.5))])[0])
        self.assertTrue(any("dentro" in x for x in r.conferir([chao, bloco("x", (0.1, 0.1, 0.1), (0, 0, 0.05))])))
        self.assertTrue(any("mesmo plano" in x for x in r.conferir([chao, bloco("x", (0.5, 0.5, 0.2), (0.4, 0, 0))])))
        self.assertTrue(r.encostam(chao, bloco("x", (1, 0.1, 0.1), (0.8, 0, 0.2), (0, -45, 0))))


if __name__ == "__main__":
    unittest.main()
