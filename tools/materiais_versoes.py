"""Refaz `crates/materials/dados/versoes.ron`: todas as versões que cada material da biblioteca já teve.

É com ela que a Evengia reconhece de qual versão saiu a cópia que está num projeto. Rode depois de mudar
qualquer `assets/materials/*.material.ron` (um teste do crate `materials` cobra).

Uso: python tools/materiais_versoes.py [--conferir]
"""
import glob
import os
import re
import subprocess
import sys

RAIZ = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SAIDA = os.path.join(RAIZ, "crates/materials/dados/versoes.ron")


def git(*a):
    r = subprocess.run(["git", "-C", RAIZ, *a], capture_output=True, check=True)
    return r.stdout.decode("utf-8").replace("\r\n", "\n")


def main():
    partes = [
        "// Gerado por tools/materiais_versoes.py; não edite à mão.\n",
        "// Versões de cada material, da mais antiga para a atual.\n{\n",
    ]
    for f in sorted(glob.glob(os.path.join(RAIZ, "assets/materials/*.material.ron"))):
        rel = "assets/materials/" + os.path.basename(f)
        textos = []
        for c in git("log", "--reverse", "--topo-order", "--format=%H", "--", rel).split():
            if git("ls-tree", c, "--", rel).strip():
                textos.append(git("show", f"{c}:{rel}"))
        with open(f, encoding="utf-8", newline="") as a:
            textos.append(a.read().replace("\r\n", "\n"))
        vistos = []
        for t in textos:
            # o formato antigo (v0) usa outras unidades: não dá para comparar campo a campo
            if re.search(r"^\s*version:\s*1\b", t, re.M):
                if t in vistos:
                    vistos.remove(t)
                vistos.append(t)
        partes.append(f'    "{os.path.basename(f).removesuffix(".material.ron")}": [\n')
        for t in vistos:
            assert '"##' not in t, rel
            partes.append(f'r##"{t}"##,\n')
        partes.append("    ],\n")
    novo = "".join(partes) + "}\n"
    if "--conferir" in sys.argv:
        with open(SAIDA, encoding="utf-8", newline="") as a:
            igual = a.read().replace("\r\n", "\n") == novo
        print("versoes.ron em dia" if igual else "versoes.ron desatualizado: rode python tools/materiais_versoes.py")
        return 0 if igual else 1
    with open(SAIDA, "w", encoding="utf-8", newline="\n") as a:
        a.write(novo)
    print(f"{SAIDA}: {len(novo) // 1024} KB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
