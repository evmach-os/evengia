# SPDX-License-Identifier: GPL-3.0-or-later
"""Contas de imagem da `render.imagem` que não dependem do Blender."""

import sys
import unittest
from pathlib import Path
from unittest.mock import MagicMock

try:
    import numpy as np
except ImportError:  # o Python do Blender tem
    np = None

for _m in ("bpy", "bmesh", "mathutils", "bpy_extras"):
    sys.modules.setdefault(_m, MagicMock())
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from evengia_blender.ops import render  # noqa: E402


@unittest.skipUnless(np, "sem numpy")
class Sangrar(unittest.TestCase):
    def test_cor_passa_da_borda_e_o_alfa_fica(self):
        px = np.zeros((9, 9, 4), dtype=np.float32)
        px[4, 4] = (1, 0.5, 0.25, 1)
        render._sangrar(px, 2)
        self.assertEqual(int((px[..., 3] > 0).sum()), 1)
        np.testing.assert_allclose(px[4, 6, :3], (1, 0.5, 0.25))
        np.testing.assert_allclose(px[4, 7, :3], 0)

    def test_imagem_vazia(self):
        px = np.zeros((4, 4, 4), dtype=np.float32)
        render._sangrar(px)
        self.assertFalse(px.any())


if __name__ == "__main__":
    unittest.main()
