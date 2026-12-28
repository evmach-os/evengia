"""Leva as pessoas prontas (saída do anima.py) aos projetos que as usam, com a procedência de cada arquivo.

python templates/ferramentas/gente/distribuir.py <pasta do anima.py> [projeto ...]

O Visitante aparece em vários projetos e cada um guarda a própria cópia, para abrir sozinho. A fonte é uma só
(templates/projeto) e o teste `pessoas` do exemplos-verif confere que as cópias são iguais. Pede o Pillow e o numpy.

Nos jogos de templates/jogos (`JOGOS`) cada pessoa é um `assets/<papel>.glb` compacto, com as texturas em `assets/tex`,
que as pessoas do mesmo jogo repartem."""
import io, json, re, shutil, struct, sys
from pathlib import Path
import numpy as np
from PIL import Image

RAIZ = Path(__file__).resolve().parents[3]
FONTE = "templates/projeto"
USO = {
    FONTE: ["visitante"],
    "exemplos/vale-v1": ["visitante"],
    "exemplos/mundo-aberto": ["visitante", "aldeao", "alde", "idoso", "tecela"],
    "exemplos/fase-2d": ["lia", "tome", "nina"],
    "exemplos/humano": ["joao"],
    "exemplos/eras": ["visitante", "aldeao", "alde", "davi"],
}
# projeto: {arquivo do jogo: pessoa}
JOGOS = {
    "templates/jogos/acao-primeira-pessoa": {"heroi_rifle": "sargento", "bandido_rifle": "guarda", "bandido_espada": "batedor", "chefe": "comandante"},
    "templates/jogos/acao-terceira-pessoa": {"heroi_espada": "caio", "bandido_espada": "saqueador", "bandido_rifle": "mosqueteiro", "chefe": "senhor", "morador": "mercador", "ancia": "jacira", "neto": "davi"},
    "templates/jogos/aventura-sobrevivencia": {"sobrevivente": "naufraga", "bandido_espada": "saqueador", "morador": "ilheu", "moradora": "ilhoa"},
    "templates/jogos/corrida": {"morador": "zelador", "torcedor": "torcedor", "torcedora": "torcedora"},
    "templates/jogos/quebra-cabeca-particulas": {"explorador": "exploradora", "morador": "zelador"},
}
DIA_JOGOS = "2026-12-26T00:00:00Z"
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


SO_DIREITA = {"bracos_vazia", "bracos_espada", "bracos_facao", "bracos_machado", "bracos_lanca"}  # a esquerda segue o clipe
PROTAGONISTAS = {"sargento", "caio", "naufraga", "exploradora"}


def reduzida(origem, perto):
    """Bytes da textura no tamanho em que ela é vista; `perto`: algum protagonista do jogo a usa."""
    n, im = origem.name, Image.open(origem)
    if "_pele" in n:
        lado = 1536 if perto else 1024
    elif n.startswith(("pano_male", "pano_female")):
        lado = 1024
    elif n.startswith(CABELOS) and "_n." not in n or "_crespo" in n:
        lado = 1024 if perto else 512
    else:
        lado = 256 if n.startswith(("eyebrow", "eyelashes", "shoes")) or n.endswith("_olhos.png") else 512
    if im.width > lado:
        im = im.resize((lado, lado), Image.LANCZOS)
    b = io.BytesIO()
    if im.mode == "RGBA" and im.getextrema()[3][0] < 250:
        im.quantize(256, method=Image.Quantize.FASTOCTREE, dither=0).save(b, "PNG", optimize=True)
        return n, b.getvalue()
    im.convert("RGB").save(b, "JPEG", quality=84 if perto and "_pele" in n else 76, optimize=True)
    return str(Path(n).with_suffix(".jpg")), b.getvalue()


TIPO = {5120: "i1", 5121: "u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
PARTES = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


def sem_canal_parado(g, dados):
    """Tira posição e escala que nenhum clipe muda (o descanso já diz o valor) e os acessores que sobram."""
    descanso = {"translation": [0, 0, 0], "scale": [1, 1, 1]}

    def parado(a, c):
        nome = c["target"]["path"]
        if nome not in descanso:
            return False
        x = g["accessors"][a["samplers"][c["sampler"]]["output"]]
        v = g["bufferViews"][x["bufferView"]]
        q = np.frombuffer(dados, "<f4", x["count"] * 3, v.get("byteOffset", 0) + x.get("byteOffset", 0)).reshape(-1, 3)
        return np.abs(q - g["nodes"][c["target"]["node"]].get(nome, descanso[nome])).max() < 1e-4

    nome = lambda c: g["nodes"][c["target"]["node"]]["name"]
    dedo = lambda n: re.match(r"(thumb|index|middle|ring|pinky)_0\d_[lr]$", n)
    braco = lambda n: re.match(r"(upperarm|lowerarm|hand)_[lr]$", n)
    for a in g["animations"]:  # as poses de pegada só dizem o que mudam
        so = dedo if a["name"].startswith("pega_") else braco if a["name"].startswith("bracos_") else None
        if so:
            lados = "r" if a["name"].removesuffix("_longe") in SO_DIREITA else "lr"
            a["channels"] = [c for c in a["channels"] if c["target"]["path"] == "rotation" and so(nome(c)) and nome(c)[-1] in lados]

    def giros(a, c):
        x = g["accessors"][a["samplers"][c["sampler"]]["output"]]
        v = g["bufferViews"][x["bufferView"]]
        return np.frombuffer(dados, "<f4", x["count"] * 4, v.get("byteOffset", 0) + x.get("byteOffset", 0)).reshape(-1, 4)

    # os dedos ficam na pegada de `parado`: vira o descanso do nó, e só os clipes que abrem a mão guardam o canal
    base = next((a for a in g["animations"] if a["name"] == "parado"), {"channels": []})
    for c in base["channels"]:
        if c["target"]["path"] == "rotation" and dedo(nome(c)):
            g["nodes"][c["target"]["node"]]["rotation"] = giros(base, c)[0].tolist()
    igual = lambda a, c: np.abs(np.abs(giros(a, c) @ np.array(g["nodes"][c["target"]["node"]]["rotation"])) - 1).max() < 1e-6
    for a in g["animations"]:
        if not a["name"].startswith(("pega_", "bracos_")):
            a["channels"] = [c for c in a["channels"] if not (c["target"]["path"] == "rotation" and (dedo(nome(c)) or nome(c).startswith("arma_mao_") or nome(c) in ("segura", "corda", "afasta")) and igual(a, c))]
    chave = lambda c: (c["target"]["node"], c["target"]["path"])
    mexe = {chave(c) for a in g["animations"] for c in a["channels"] if not parado(a, c)}
    for a in g["animations"]:
        a["channels"] = [c for c in a["channels"] if chave(c) in mexe]
        usa = sorted({c["sampler"] for c in a["channels"]})
        a["samplers"] = [a["samplers"][i] for i in usa]
        for c in a["channels"]:
            c["sampler"] = usa.index(c["sampler"])
    listas = [(p["attributes"], k) for m in g["meshes"] for p in m["primitives"] for k in p["attributes"]]
    listas += [(p, "indices") for m in g["meshes"] for p in m["primitives"]]
    listas += [(s, k) for a in g["animations"] for s in a["samplers"] for k in ("input", "output")]
    listas += [(s, "inverseBindMatrices") for s in g["skins"]]
    novo = {}
    for onde, k in listas:
        onde[k] = novo.setdefault(onde[k], len(novo))
    g["accessors"] = [g["accessors"][i] for i in novo]


def compacta(g, dados):
    """Mesma malha e mesmos clipes em menos bytes: pesos e normais em 8 bits, UV e giros em 16, tempos repetidos uma vez."""
    sem_canal_parado(g, dados)
    usos = {}
    for m in g["meshes"]:
        for p in m["primitives"]:
            usos.update({a: k for k, a in p["attributes"].items()})
            usos[p["indices"]] = "ind"
    for a in g["animations"]:
        for c in a["channels"]:
            s = a["samplers"][c["sampler"]]
            usos[s["input"]] = "tempo"
            usos[s["output"]] = c["target"]["path"]
    fora, vistas, vistos = bytearray(), [], {}
    for i, x in enumerate(g["accessors"]):
        v = g["bufferViews"][x["bufferView"]]
        n = PARTES[x["type"]]
        assert "byteStride" not in v and "sparse" not in x
        a = np.frombuffer(dados, TIPO[x["componentType"]], x["count"] * n, v.get("byteOffset", 0) + x.get("byteOffset", 0)).reshape(-1, n)
        uso, passo = usos.get(i), None
        if uso == "WEIGHTS_0":
            q = np.floor(a / a.sum(1, keepdims=True) * 255 + 0.5).astype(int)
            q[np.arange(len(q)), q.argmax(1)] += 255 - q.sum(1)  # a soma continua 1
            a, x["componentType"], x["normalized"] = q.astype("u1"), 5121, True
        elif uso == "NORMAL":
            q = np.zeros((len(a), 4), "i1")
            q[:, :3] = np.round(a * 127)
            a, x["componentType"], x["normalized"], passo = q, 5120, True, 4
        elif uso == "TEXCOORD_0" and a.min() >= 0 and a.max() <= 1:
            a, x["componentType"], x["normalized"], passo = np.round(a * 65535).astype("<u2"), 5123, True, 4
        elif uso == "rotation":
            a, x["componentType"], x["normalized"] = np.round(a * 32767).astype("<i2"), 5122, True
        x.pop("byteOffset", None)
        b = a.tobytes()
        chave = (b, passo, v.get("target"))
        if chave not in vistos:
            fora += bytes(-len(fora) % 4)
            vistos[chave] = len(vistas)
            vistas.append({"buffer": 0, "byteOffset": len(fora), "byteLength": len(b)} | ({"byteStride": passo} if passo else {}) | ({"target": v["target"]} if "target" in v else {}))
            fora += b
        x["bufferView"] = vistos[chave]
    g["bufferViews"] = vistas
    for k in ("extensionsUsed", "extensionsRequired"):
        g[k] = sorted({*g.get(k, []), "KHR_mesh_quantization"})
    return bytes(fora) + bytes(-len(fora) % 4)


def pessoa_do_jogo(origem, nome, papel, assets, texturas):
    """Grava `assets/<papel>.glb`; `texturas` junta as do jogo inteiro (nome: bytes)."""
    g = json.loads((origem / f"{nome}-anim.gltf").read_text(encoding="utf8"))
    for i in g["images"]:
        n = re.sub(r"-\d+(\.\w+)$", r"\1", Path(i["uri"]).name)  # o Blender numera a cópia da mesma imagem
        if n not in texturas:
            texturas[n] = reduzida((origem / i["uri"]).with_name(n), nome in PROTAGONISTAS)
        n, _ = texturas[n]
        i |= {"uri": f"tex/{n}", "mimeType": "image/png" if n.endswith("png") else "image/jpeg"}
        i.pop("name", None)
    [b] = g["buffers"]
    dados = compacta(g, (origem / b["uri"]).read_bytes())
    g["buffers"] = [{"byteLength": len(dados)}]
    js = json.dumps(g, ensure_ascii=False, separators=(",", ":")).encode("utf8")
    js += b" " * (-len(js) % 4)
    partes = struct.pack("<I4s", len(js), b"JSON") + js + struct.pack("<I4s", len(dados), b"BIN\0") + dados
    (assets / f"{papel}.glb").write_bytes(struct.pack("<4sII", b"glTF", 2, 12 + len(partes)) + partes)


def procedencia_do_jogo(projeto, papeis, texturas):
    """Troca só os registros das pessoas; os outros, e o cabeçalho, ficam na ordem em que estão."""
    arq = projeto / "assets/procedencia.ron"
    linhas = arq.read_text(encoding="utf8").splitlines()
    meus = {}
    for papel, nome in papeis.items():
        meus[f"assets/{papel}.glb"] = ("proprio", LICENCA, f"templates/ferramentas/gente, pessoa {nome}: corpo e peças do MakeHuman/MPFB (CC0), modeladas, reduzidas e animadas pelo roteiro")
    for n in texturas:
        nome = Path(n).stem
        if any(e in n for e in ESCRITAS):
            meus[f"assets/tex/{n}"] = ("proprio", LICENCA, "templates/ferramentas/gente: textura escrita em código")
        else:
            meus[f"assets/tex/{n}"] = ("importado", "CC0-1.0", f"MakeHuman system assets (via MPFB), peça {nome}, recolorida por templates/ferramentas/gente")
    chave = lambda x: (m := re.match(r'\s*"([^"]+)": \(', x)) and m[1]
    linhas = [x for x in linhas if chave(x) not in meus and not (chave(x) or "").startswith("assets/tex/")]
    novas = [f'        "{c}": (origem: "{o[0]}", licenca: "{o[1]}", pedido: "{o[2]}", data: "{DIA_JOGOS}"),' for c, o in sorted(meus.items())]
    k = next(i for i, x in enumerate(linhas) if "arquivos: {" in x) + 1
    aviso = "// Pessoas (e assets/tex) de templates/ferramentas/gente: Blender com MPFB e peças do MakeHuman em CC0."
    linhas = ["// Carros, objetos, armas e animais: malha e animação escritas em código; nada foi feito por modelo de IA de 3D." if x.startswith("// Malha, esqueleto e animação") else x for x in linhas]
    if aviso not in linhas:
        linhas.insert(next(i for i, x in enumerate(linhas) if not x.startswith("//")), aviso)
        k += 1
    arq.write_text("\n".join(linhas[:k] + novas + linhas[k:]) + "\n", encoding="utf8", newline="\n")


def main():
    origem = Path(sys.argv[1])
    for projeto in sys.argv[2:] or [*USO, *JOGOS]:
        p = RAIZ / projeto
        if projeto in JOGOS:
            papeis, texturas = JOGOS[projeto], {}
            for papel, nome in sorted(papeis.items(), key=lambda x: x[1] not in PROTAGONISTAS):  # eles dizem o tamanho
                pessoa_do_jogo(origem, nome, papel, p / "assets", texturas)
            texturas = dict(texturas.values())
            shutil.rmtree(p / "assets/tex", ignore_errors=True)
            (p / "assets/tex").mkdir()
            for n, b in texturas.items():
                (p / "assets/tex" / n).write_bytes(b)
            procedencia_do_jogo(p, papeis, texturas)
            total = sum(map(len, texturas.values())) + sum((p / f"assets/{x}.glb").stat().st_size for x in papeis)
            print(f"{projeto}: {', '.join(papeis.values())} ({total / 1e6:.2f} MB)")
            continue
        for nome in USO[projeto]:
            pessoa(origem, nome, p / "assets/pessoas")
        procedencia(p)
        total = sum(f.stat().st_size for f in (p / "assets/pessoas").rglob("*") if f.is_file())
        print(f"{projeto}: {', '.join(USO[projeto])} ({total / 1e6:.2f} MB)")


if __name__ == "__main__":
    main()
