"""Leva as pessoas prontas (saída do anima.py) aos projetos que as usam, com a procedência de cada arquivo.

python templates/ferramentas/gente/distribuir.py <pasta do anima.py> [projeto ...]

O Visitante aparece em vários projetos e cada um guarda a própria cópia, para abrir sozinho. A fonte é uma só
(templates/projeto) e o teste `pessoas` do exemplos-verif confere que as cópias são iguais. Pede o Pillow."""
import json, re, shutil, sys
from pathlib import Path
from PIL import Image

RAIZ = Path(__file__).resolve().parents[3]
FONTE = "templates/projeto"
USO = {
    FONTE: ["visitante"],
    "exemplos/vale-v1": ["visitante"],
    "exemplos/mundo-aberto": ["visitante", "aldeao", "alde", "idoso", "tecela"],
    "exemplos/fase-2d": ["lia", "tome", "nina"],
    "exemplos/humano": ["joao"],
}
DIA = "2026-12-25T00:00:00Z"
LICENCA = "Licença da Evengia, com permissão de uso em qualquer jogo ou programa (LICENCA.md da Evengia, templates/)"
CABELOS = ("short", "ponytail", "afro", "long", "bob", "braid")
# texturas escritas pelo humanos.py; as outras vêm das peças do MakeHuman
ESCRITAS = ("pano_liso", "crespo")


def textura(origem, destino):
    """Rosto e roupa ficam como estão; sapato, mochila e couro, que não aparecem de perto, caem para 512."""
    n = origem.name
    im = Image.open(origem)
    if n.startswith(("pano_liso_", "shoes")) and im.width > 512:
        im.resize((512, 512), Image.LANCZOS).save(destino, quality=88)
    elif n.startswith(CABELOS) and n.endswith(".png") and im.mode == "RGBA":
        im.quantize(256, method=Image.Quantize.FASTOCTREE, dither=0).save(destino, optimize=True)
    else:
        shutil.copyfile(origem, destino)


def pessoa(origem, nome, destino):
    """Grava `nome.gltf`, `nome.bin` e as texturas dela em `destino`."""
    g = json.loads((origem / f"{nome}-anim.gltf").read_text(encoding="utf8"))
    (destino / "tex").mkdir(parents=True, exist_ok=True)
    for i in g.get("images", []):
        textura(origem / i["uri"], destino / "tex" / Path(i["uri"]).name)
    [b] = g["buffers"]
    shutil.copyfile(origem / b["uri"], destino / f"{nome}.bin")
    b["uri"] = f"{nome}.bin"
    texto = json.dumps(g, ensure_ascii=False, separators=(",", ":"))
    (destino / f"{nome}.gltf").write_text(texto, encoding="utf8", newline="\n")


def procedencia(projeto):
    """Um registro por arquivo de `assets/pessoas`; o de outro arquivo que continua existindo fica como está."""
    arq = projeto / "assets/procedencia.ron"
    linhas = []
    for x in arq.read_text(encoding="utf8").splitlines() if arq.exists() else []:
        m = re.match(r'\s*"([^"]+)": \(', x)
        if m and not m[1].startswith("assets/pessoas/") and (projeto / m[1]).exists():
            linhas.append(x)
    antigas = any("gerar_modelos.py" in x for x in linhas)
    for f in sorted((projeto / "assets/pessoas").rglob("*")):
        if f.is_dir():
            continue
        c, n = f.relative_to(projeto).as_posix(), f.stem
        if f.suffix in (".gltf", ".bin"):
            o = ("proprio", LICENCA, f"templates/ferramentas/gente, pessoa {n}: corpo e peças do MakeHuman/MPFB (CC0), modeladas, reduzidas e animadas pelo roteiro")
        elif any(e in n for e in ESCRITAS):
            o = ("proprio", LICENCA, "templates/ferramentas/gente: textura escrita em código")
        else:
            o = ("importado", "CC0-1.0", f"MakeHuman system assets (via MPFB), peça {n}, recolorida por templates/ferramentas/gente")
        linhas.append(f'        "{c}": (origem: "{o[0]}", licenca: "{o[1]}", pedido: "{o[2]}", data: "{DIA}"),')
    topo = ["// Pessoas geradas por templates/ferramentas/gente (Blender com MPFB); peças do MakeHuman em CC0."]
    if antigas:
        topo.append("// Os outros modelos vêm de templates/ferramentas/gerar_modelos.py.")
    corpo = ["(", "    versao: 1,", "    arquivos: {", *sorted(linhas, key=str.strip), "    },", ")", ""]
    arq.write_text("\n".join(topo + corpo), encoding="utf8", newline="\n")


def main():
    origem = Path(sys.argv[1])
    for projeto in sys.argv[2:] or USO:
        p = RAIZ / projeto
        for nome in USO[projeto]:
            pessoa(origem, nome, p / "assets/pessoas")
        procedencia(p)
        total = sum(f.stat().st_size for f in (p / "assets/pessoas").rglob("*") if f.is_file())
        print(f"{projeto}: {', '.join(USO[projeto])} ({total / 1e6:.2f} MB)")


if __name__ == "__main__":
    main()
