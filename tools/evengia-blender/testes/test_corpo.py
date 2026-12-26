# SPDX-License-Identifier: GPL-3.0-or-later
"""Ajuste da armadura e clipes, sem o Blender."""

import sys
import unittest
from math import isfinite
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from evengia_blender import ajuste, clipes, rosto  # noqa: E402


def bloco(lo, hi, n=6):
    """Pontos na superfície e dentro de uma caixa."""
    eixo = [[a + (b - a) * i / (n - 1) for i in range(n)] for a, b in zip(lo, hi, strict=True)]
    return [(x, y, z) for x in eixo[0] for y in eixo[1] for z in eixo[2]]


def boneco(h=1.8):
    """Boneco de caixas em T, de frente para -y como na cena."""
    p = bloco((-0.1, -0.1, 1.55), (0.1, 0.1, 1.8)) + bloco((-0.18, -0.1, 0.85), (0.18, 0.1, 1.52), 14)
    for s in (-1, 1):
        x = sorted((s * 0.18, s * 0.85))
        p += bloco((x[0], -0.05, 1.4), (x[1], 0.05, 1.5), 12)
        x = sorted((s * 0.05, s * 0.17))
        p += bloco((x[0], -0.07, 0.08), (x[1], 0.07, 0.85), 12)
        p += bloco((x[0], -0.08, 0.0), (x[1], 0.2, 0.08))
    return [ajuste.meia_volta(tuple(c * h / 1.8 for c in q)) for q in p]


def bicho():
    p = bloco((-0.15, -0.5, 0.5), (0.15, 0.5, 0.85), 10)
    p += bloco((-0.1, 0.5, 0.75), (0.1, 0.9, 1.0)) + bloco((-0.03, -0.8, 0.65), (0.03, -0.5, 0.75))
    for s in (-1, 1):
        for y in (-0.42, 0.42):
            x = sorted((s * 0.05, s * 0.15))
            p += bloco((x[0], y - 0.05, 0), (x[1], y + 0.05, 0.5), 8)
    return [ajuste.meia_volta(q) for q in p]


class Ajuste(unittest.TestCase):
    def conferir(self, tipo, m, pontos):
        nomes = set()
        for nome, pai, a, b in ajuste.ossos(tipo, m):
            self.assertNotIn(nome, nomes)
            self.assertTrue(pai is None or pai in nomes, f"{nome}: pai depois do filho")
            nomes.add(nome)
            self.assertNotEqual(a, b)
        lo = [min(p[i] for p in pontos) - 0.1 for i in range(3)]
        hi = [max(p[i] for p in pontos) + 0.1 for i in range(3)]
        for nome, p in m.items():
            self.assertTrue(all(lo[i] <= p[i] <= hi[i] for i in range(3)), f"{nome} fora do corpo: {p}")

    def test_humanoide(self):
        for h in (0.6, 1.8, 9.0):
            pontos = boneco(h)
            m = ajuste.marcos("humanoide", pontos)
            self.conferir("humanoide", m, pontos)
            e = h / 1.8
            # de frente para -y, a esquerda do corpo é +x
            self.assertAlmostEqual(m["mao.R"][0], -0.83 * e, delta=0.05 * e)
            self.assertAlmostEqual(m["mao.L"][0], 0.83 * e, delta=0.05 * e)
            self.assertLess(m["joelho.L"][2], m["coxa.L"][2])
            self.assertLess(m["tornozelo.L"][2], m["joelho.L"][2])
            # a ponta do pé fica à frente do tornozelo
            self.assertLess(m["dedo.L"][1], m["tornozelo.L"][1])

    def test_quadrupede(self):
        pontos = bicho()
        m = ajuste.marcos("quadrupede", pontos)
        self.conferir("quadrupede", m, pontos)
        self.assertLess(m["ombro.L"][1], m["coxa.L"][1])
        self.assertLess(m["topo"][1], m["peito"][1])
        self.assertGreater(m["cauda_fim"][1], m["quadril"][1])

    def test_marco_manual(self):
        m = ajuste.marcos("humanoide", boneco(), {"cotovelo.L": [-0.5, 0, 1.4]})
        self.assertEqual(m["cotovelo.L"], (-0.5, 0.0, 1.4))
        with self.assertRaises(ValueError):
            ajuste.marcos("humanoide", boneco(), {"asa": [0, 0, 0]})

    def test_malha_ruim(self):
        with self.assertRaises(ValueError):
            ajuste.marcos("humanoide", [(0, 0, 0)])
        with self.assertRaises(ValueError):
            ajuste.marcos("humanoide", [(x, 0, 0) for x in range(9)])

    def test_pesos_de_reserva(self):
        seg = [("a", (0, 0, 0), (0, 0, 1)), ("b", (0, 0, 1), (0, 0, 2)), ("c", (5, 0, 0), (6, 0, 0))]
        p = ajuste.pesos_por_distancia((0.1, 0, 0.2), seg)
        self.assertEqual(p[0][0], "a")
        self.assertAlmostEqual(sum(x for _, x in p), 1.0)


class Frente(unittest.TestCase):
    def test_pelos_pes(self):
        giros = {
            "-y": lambda p: p,
            "+y": ajuste.meia_volta,
            "+x": lambda p: (-p[1], p[0], p[2]),
            "-x": lambda p: (p[1], -p[0], p[2]),
        }
        for eixo, girar in giros.items():
            with self.subTest(eixo=eixo):
                achado, certeza = ajuste.estimar_frente([girar(p) for p in boneco()])
                self.assertEqual(achado, eixo)
                self.assertGreater(certeza, 0.35)

    def test_sem_frente(self):
        _, certeza = ajuste.estimar_frente(bloco((-1, -1, 0), (1, 1, 2)))
        self.assertLess(certeza, 0.35)


def cabeca(nariz=0.12):
    """Elipsoide de 1 m com um nariz para -y."""
    from math import cos, exp, pi, sin

    p = []
    for i in range(1, 40):
        for j in range(60):
            a, b = pi * i / 40, 2 * pi * j / 60
            x, y, z = 0.36 * sin(a) * cos(b), 0.42 * sin(a) * sin(b), 0.5 * cos(a)
            if y < 0:
                y -= nariz * exp(-((x / 0.06) ** 2) - ((z + 0.05) / 0.08) ** 2)
            p.append((x, y, z + 2))
    return p


class Rosto(unittest.TestCase):
    def test_nomes_da_engine(self):
        fonte = (Path(__file__).resolve().parents[3] / "crates/visual/src/formas.rs").read_text(encoding="utf-8")
        for n in rosto.NOMES:
            self.assertIn(f'"{n}"', fonte)

    def test_marcos(self):
        m = rosto.marcos(cabeca())
        self.assertLess(m["boca"][2], m["olho.L"][2])
        self.assertLess(m["queixo"][2], m["boca"][2])
        self.assertGreater(m["olho.L"][0], m["olho.R"][0])

    def test_sem_rosto(self):
        with self.assertRaises(ValueError):
            rosto.marcos(cabeca(nariz=0))
        with self.assertRaises(ValueError):
            rosto.marcos(cabeca()[:50])

    def test_formas(self):
        ps = cabeca()
        m = rosto.marcos(ps)
        for nome in rosto.NOMES:
            with self.subTest(nome=nome):
                ds = [rosto.deslocamento(nome, p, m) for p in ps]
                maior = max(max(map(abs, d)) for d in ds)
                self.assertTrue(0.001 < maior < 0.25, maior)
                # a nuca não se mexe
                self.assertTrue(all(max(map(abs, d)) < 1e-3 for p, d in zip(ps, ds, strict=True) if p[1] > 0.25))
        # abrir a boca desce o queixo; piscar é de um lado só
        self.assertLess(rosto.deslocamento("abrir_boca", m["queixo"], m)[2], -0.03)
        alto = (m["olho.L"][0], m["olho.L"][1], m["olho.L"][2] + 0.04)
        self.assertLess(rosto.deslocamento("piscar.L", alto, m)[2], -0.01)
        self.assertEqual(rosto.deslocamento("piscar.R", alto, m)[2], 0)


    def test_linha_da_boca_pelas_normais(self):
        # sulco em z = 1,80: em cima a pele olha para baixo, embaixo para cima
        ps = cabeca()
        nz = [(-1 if 1.80 < p[2] < 1.83 else 1 if 1.77 < p[2] <= 1.80 else 0) * (p[1] < 0) for p in ps]
        m = rosto.marcos(ps, normais=[(0, -(1 - abs(z)), z) for z in nz])
        self.assertAlmostEqual(m["boca"][2], 1.80, delta=0.03)

    def test_labio_isolado_segue_os_vizinhos(self):
        m = {"altura": 1.0, "boca": (0, 0, 0)}
        ps = [(x * 0.01, 0, 0.005) for x in range(5)]
        normais = [(0, 0, -1.0)] * 5
        normais[2] = (0, 0, 1.0)
        viz = [[j for j in (i - 1, i + 1) if 0 <= j < 5] for i in range(5)]
        self.assertEqual(rosto.separar_labios(ps, normais, viz, m), [False] * 5)


class Clipes(unittest.TestCase):
    def test_contato_com_o_chao(self):
        self.assertEqual(clipes.contato("andar", 0.5), 1.0)
        self.assertEqual(clipes.contato("nadar", 0.5), 0.0)
        self.assertIsNone(clipes.contato("correr", 0.5))
        self.assertEqual((clipes.contato("pular", 0.0), clipes.contato("pular", 0.9)), (1.0, 0.0))

    def test_todos(self):
        for tipo in ("humanoide", "quadrupede"):
            nomes = {o[0] for o in ajuste.ossos(tipo, ajuste.marcos(tipo, boneco() if tipo == "humanoide" else bicho()))}
            for nome in clipes.NOMES:
                with self.subTest(tipo=tipo, nome=nome):
                    qs = clipes.quadros(tipo, nome, 30)
                    self.assertAlmostEqual(qs[-1][0], clipes.DURACAO[nome], delta=0.02)
                    for _, pose in qs:
                        self.assertLessEqual(set(pose) - {"raiz"}, nomes)
                        self.assertTrue(all(isfinite(x) for v in pose.values() for x in v))
                    if nome in clipes.CICLICOS:
                        self.assertEqual(qs[0][1], qs[-1][1])
                    # nenhum salto entre quadros
                    for (_, a), (_, b) in zip(qs, qs[1:], strict=False):
                        for o in set(a) & set(b) - {"raiz"}:
                            d = max(abs(x - y) for x, y in zip(a[o], b[o], strict=True))
                            self.assertLess(min(d, abs(d - 360)), 60, o)

    def test_agachar_acompanha_a_capsula_da_engine(self):
        fonte = (Path(__file__).resolve().parents[3] / "crates/rigid/src/personagem.rs").read_text(encoding="utf-8")
        self.assertIn(f"FRACAO_AGACHADO: f32 = {clipes.FRACAO_AGACHADO};", fonte)
        # sola plana em qualquer profundidade
        for k in (0.5, 1.0):
            p = clipes.quadros("humanoide", "agachar", 10, k)[0][1]
            self.assertAlmostEqual(sum(p[o][0] for o in ("quadril", "coxa.L", "canela.L", "pe.L")), 0)

    def test_perna_e_braco_opostos(self):
        pose = clipes.quadros("humanoide", "andar", 40)[10][1]
        # na cena (frente em -y), x negativo leva a perna para a frente
        self.assertLess(pose["coxa.L"][0], 0)
        self.assertGreater(pose["coxa.R"][0], 0)
        self.assertGreater(pose["braco.L"][0], pose["braco.R"][0])

    def test_desconhecido(self):
        with self.assertRaises(ValueError):
            clipes.quadros("humanoide", "voar")


if __name__ == "__main__":
    unittest.main()
