# SPDX-License-Identifier: GPL-3.0-or-later
"""Peça torta volta a ficar de pé: só contas, sem o Blender."""

import random
import sys
import unittest
from math import cos, radians, sin
from pathlib import Path
from unittest.mock import MagicMock

for _m in ("bpy", "bmesh", "mathutils", "bpy_extras"):
    sys.modules.setdefault(_m, MagicMock())
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from evengia_blender import aprumar as a  # noqa: E402


def mesa():
    """Pontos de uma mesa: tampo e quatro pés."""
    p = [(x / 10, y / 10, z) for x in range(-7, 8) for y in range(-4, 5) for z in (0.70, 0.75)]
    return p + [(sx * 0.65 + dx, sy * 0.35 + dy, z / 10) for sx in (-1, 1) for sy in (-1, 1) for dx in (-0.03, 0.03) for dy in (-0.03, 0.03) for z in range(8)]


def torcer(pontos, gx, gy, gz=0):
    cx, sx, cy, sy, cz, sz = (f(radians(g)) for g in (gx, gy, gz) for f in (cos, sin))
    r = []
    for x, y, z in pontos:
        y, z = y * cx - z * sx, y * sx + z * cx
        x, z = x * cy + z * sy, -x * sy + z * cy
        r.append((x * cz - y * sz, x * sz + y * cz, z))
    return r


def centro(p):
    return tuple(sum(q[i] for q in p) / len(p) for i in range(3))


def aprumada(p):
    pl = a.chao(p, centro(p))
    m = a.rotacao(pl)
    return [a.aplicar(m, q) for q in p], a.tombo(pl)


class Aprumar(unittest.TestCase):
    def test_mesa_torta_fica_com_os_quatro_pes_no_chao(self):
        acaso = random.Random(3)
        for _ in range(40):
            gx, gy = acaso.uniform(-15, 15), acaso.uniform(-15, 15)
            p, tombo = aprumada(torcer(mesa(), gx, gy, acaso.uniform(-180, 180)))
            pes = a.apoios(p, 0.75, 0.2)
            self.assertEqual(len(pes), 4)
            self.assertLess(max(z for *_, z in pes), 1e-6, (gx, gy))
            self.assertLess(tombo, 22)

    def test_mesa_reta_nao_muda(self):
        p, tombo = aprumada(mesa())
        self.assertLess(tombo, 1e-6)
        self.assertLess(max(abs(x - y) for u, v in zip(p, mesa()) for x, y in zip(u, v)), 1e-9)

    def test_pe_curto_apoia_em_tres(self):
        p = [q if not (q[0] > 0.5 and q[1] > 0.3 and q[2] == 0) else (*q[:2], 0.02) for q in mesa()]
        p, _ = aprumada(p)
        z = sorted(z for *_, z in a.apoios(p, 0.75, 0.2))
        self.assertLess(z[2], 1e-6)
        self.assertLessEqual(z[3], 0.0401)

    def test_quem_nao_para_de_pe_fica_como_veio(self):
        # um só ponto embaixo e o peso todo de lado
        p = [(0, 0, 0), (0.01, 0, 0), (0, 0.01, 0), *((5 + x, y, 9) for x in range(3) for y in range(3))]
        pl = a.chao(p, centro(p))
        self.assertTrue(pl is None or a.tombo(pl) > a.TOMBO_MAX)

    def test_giro_alinha_com_os_eixos(self):
        for g in (0, 10, 30, 44, -20):
            self.assertAlmostEqual(a.girar_para_a_frente(torcer(mesa(), 0, 0, g)), -g, 5)


if __name__ == "__main__":
    unittest.main()
