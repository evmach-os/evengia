# SPDX-License-Identifier: GPL-3.0-or-later
"""Refaz `operacoes.json` e `receitas.json` a partir das operações e das receitas registradas. Roda no Python comum: o Blender é
trocado por um dublê, porque só as descrições importam. `--conferir` só diz se está em dia."""

import json
import sys
from pathlib import Path
from unittest.mock import MagicMock

AQUI = Path(__file__).resolve().parent


def textos():
    for m in ("bpy", "bmesh", "mathutils", "bpy_extras"):
        sys.modules.setdefault(m, MagicMock())
    # o decorador do Blender precisa devolver a própria função
    sys.modules["bpy"].app.handlers.persistent = lambda f: f
    sys.path.insert(0, str(AQUI))
    import evengia_blender.ops  # noqa: F401 - registra as operações
    from evengia_blender import receitas
    from evengia_blender.registro import catalogo

    return {
        AQUI / nome: json.dumps(dado, ensure_ascii=False, indent=2) + "\n"
        for nome, dado in (("operacoes.json", catalogo()), ("receitas.json", receitas.catalogo()))
    }


if __name__ == "__main__":
    novos = textos()
    if "--conferir" in sys.argv:
        velhos = [p.name for p, t in novos.items() if not p.is_file() or p.read_text(encoding="utf-8") != t]
        sys.exit(f"desatualizado: {', '.join(velhos)}" if velhos else 0)
    for p, t in novos.items():
        p.write_text(t, encoding="utf-8", newline="\n")
