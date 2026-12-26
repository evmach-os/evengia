# SPDX-License-Identifier: GPL-3.0-or-later
"""`blender --background --factory-startup --python gerar_kit.py -- <templates/kit>`: refaz os móveis do kit, em
estilo rústico, com uma textura por material dividida entre todas as peças. O tom de cada parte vira um fator de
cor, que o glTF multiplica pela imagem. O relevo vai só na madeira: nas outras ele não se vê."""

import json
import os
import struct
import sys

import bpy

AQUI = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, AQUI)

import evengia_blender.ops  # noqa: E402, F401 - registra as operações
from evengia_blender import receitas, textura  # noqa: E402
from evengia_blender.ops import peca  # noqa: E402
from evengia_blender.registro import OPERACOES  # noqa: E402

ESTILO = "rustico"
PASTA = "moveis"
LICENCA = "Licença da Evengia, com permissão de uso em qualquer jogo ou programa (LICENCA.md da Evengia, templates/)"
# a mais clara de cada material: o fator de cor só escurece
CORES = {"madeira": receitas.COR_PADRAO["madeira"], "metal": receitas.COR_PADRAO["metal"], "tecido": peca.LENCOL}
QUALIDADE = {"madeira": 80, "metal": 76, "tecido": 74}
DESCRICAO = {
    "mesa": "Mesa rústica de quatro pernas, com travessa embaixo",
    "cadeira": "Cadeira rústica, encosto de ripas",
    "banco": "Banco rústico comprido, de pranchas",
    "estante": "Estante rústica de cinco prateleiras",
    "porta": "Porta rústica de tábuas com faixas de ferro, no batente",
    "caixa": "Caixote rústico de tábuas, com escoras",
    "armario": "Armário rústico de duas portas",
    "cama": "Cama de casal rústica, com colcha vermelha",
    "cerca": "Cerca rústica de varas, 3 m",
    "janela": "Janela rústica de quatro vidros, com verga",
    "escada": "Escada rústica de oito pranchas sobre toras",
    "barril": "Barril rústico com quatro aros de ferro",
    "poste": "Poste de luz de ferro batido, com lanterna",
    "placa": "Placa rústica de madeira em dois postes, sem texto",
}


class Contexto:
    """O bastante para rodar as operações fora de uma sessão."""

    def __init__(self, raiz):
        self.raiz = raiz

    def passo(self, *_):
        pass

    def avisar(self, texto):
        print("aviso:", texto)

    def gravar(self, caminho, _extensoes=()):
        p = os.path.join(self.raiz, caminho)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        return p

    def relativo(self, caminho):
        return os.path.relpath(caminho, self.raiz).replace("\\", "/")


def texturas(pasta):
    import numpy as np

    os.makedirs(pasta, exist_ok=True)

    def gravar(nome, px, qualidade):
        img = bpy.data.images.new("Evengia kit", px.shape[1], px.shape[0], alpha=False)
        img.pixels.foreach_set(px.ravel())
        img.filepath_raw = os.path.join(pasta, nome)
        img.file_format = "JPEG"
        img.save(quality=qualidade)
        bpy.data.images.remove(img)

    for m, hexa in CORES.items():
        jeito = ESTILO if m != "tecido" else "simples"
        clara = textura.srgb([min(x / peca.TOM_MEDIO, 1.0) for x in textura.linear(textura.de_hex(hexa))])
        gravar(f"moveis_{m}.jpg", textura.cor(np, m, jeito, clara), QUALIDADE[m])
    gravar("moveis_madeira_relevo.jpg", textura.normal(np, "madeira", ESTILO), 78)


def dividir_texturas(caminho):
    """Troca as imagens embutidas do GLB pelas divididas e refaz o arquivo só com a geometria."""
    b = open(caminho, "rb").read()
    n = struct.unpack("<I", b[12:16])[0]
    j = json.loads(b[20 : 20 + n])
    dados = b[28 + n :]
    j["images"], j["textures"] = [], []
    onde = {}

    def tex(arquivo):
        if arquivo not in onde:
            onde[arquivo] = len(j["textures"])
            j["images"].append({"uri": f"texturas/{arquivo}", "mimeType": "image/jpeg", "name": arquivo.split(".")[0]})
            j["textures"].append({"source": len(j["images"]) - 1, "sampler": 0})
        return onde[arquivo]

    for m in j.get("materials", []):
        aparencia = m["name"].split("_")[0]
        m.pop("normalTexture", None)
        if aparencia not in CORES:
            continue
        pedida = textura.linear(textura.de_hex(m["name"].rsplit("_", 1)[1].split(".")[0]))
        minha = textura.linear(textura.de_hex(CORES[aparencia]))
        p = m["pbrMetallicRoughness"]
        p["baseColorTexture"] = {"index": tex(f"moveis_{aparencia}.jpg")}
        p["baseColorFactor"] = [round(min(a / c, 1.0), 4) for a, c in zip(pedida, minha)] + [1.0]
        if aparencia == "madeira":
            m["normalTexture"] = {"index": tex("moveis_madeira_relevo.jpg")}
    if j["textures"]:
        j["samplers"] = [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}]
    for k in ("images", "textures"):
        if not j[k]:
            del j[k]
    # sem relevo, a tangente não serve para nada
    for malha in j["meshes"]:
        for p in malha["primitives"]:
            i = p.get("material")
            if i is None or "normalTexture" not in j["materials"][i]:
                p["attributes"].pop("TANGENT", None)
    usados = sorted({a for m in j["meshes"] for p in m["primitives"] for a in [*p["attributes"].values(), p["indices"]]})
    novo, vistas, acess = bytearray(), [], []
    for a in usados:
        ac = dict(j["accessors"][a])
        v = j["bufferViews"][ac["bufferView"]]
        ini = v.get("byteOffset", 0)
        while len(novo) % 4:
            novo.append(0)
        vistas.append({**v, "byteOffset": len(novo)})
        novo += dados[ini : ini + v["byteLength"]]
        ac["bufferView"] = len(vistas) - 1
        acess.append(ac)
    troca = {a: i for i, a in enumerate(usados)}
    for m in j["meshes"]:
        for p in m["primitives"]:
            p["attributes"] = {k: troca[a] for k, a in p["attributes"].items()}
            p["indices"] = troca[p["indices"]]
    while len(novo) % 4:
        novo.append(0)
    j["accessors"], j["bufferViews"], j["buffers"] = acess, vistas, [{"byteLength": len(novo)}]
    t = json.dumps(j, ensure_ascii=False, separators=(",", ":")).encode()
    t += b" " * (-len(t) % 4)
    with open(caminho, "wb") as f:
        f.write(struct.pack("<4sII", b"glTF", 2, 28 + len(t) + len(novo)))
        f.write(struct.pack("<I4s", len(t), b"JSON") + t + struct.pack("<I4s", len(novo), b"BIN\0") + novo)


def main(kit):
    ctx = Contexto(kit)
    texturas(os.path.join(kit, PASTA, "texturas"))
    itens = []
    for r in receitas.RECEITAS:
        OPERACOES["cena.limpar"]["funcao"](ctx)
        x = OPERACOES["peca.montar"]["funcao"](ctx, r, None, ESTILO, None, None, None, {})
        arquivo = f"{PASTA}/{r}_{ESTILO}.glb"
        OPERACOES["peca.levar"]["funcao"](ctx, x["nome"], arquivo)
        dividir_texturas(os.path.join(kit, arquivo))
        m = x["medido"]
        itens.append(
            {
                "nome": f"{r}_{ESTILO}",
                "categoria": "moveis",
                "descricao": DESCRICAO[r],
                "arquivo": arquivo,
                "medidas": [m["largura"], m["altura"], m["profundidade"]],
                "receita": {"receita": r, "estilo": ESTILO},
            }
        )
        print("kit:", arquivo, os.path.getsize(os.path.join(kit, arquivo)), m["triangulos"], flush=True)
    with open(os.path.join(kit, f"{PASTA}.json"), "w", encoding="utf-8", newline="\n") as f:
        linhas = ",\n    ".join(json.dumps(i, ensure_ascii=False) for i in itens)
        f.write(f'{{\n  "versao": 1,\n  "itens": [\n    {linhas}\n  ]\n}}\n')
    # entradas para juntar em templates/kit/procedencia.ron
    imagens = sorted(os.listdir(os.path.join(kit, PASTA, "texturas")))
    with open(os.path.join(kit, f"procedencia_{PASTA}.ron"), "w", encoding="utf-8", newline="\n") as f:
        f.write("(\n    versao: 1,\n    arquivos: {\n")
        for a, de in [(i["arquivo"], f"receita {i['receita']['receita']}") for i in itens] + [(f"{PASTA}/texturas/{n}", "textura.py") for n in imagens]:
            f.write(f'        "{a}": (origem: "proprio", licenca: "{LICENCA}", pedido: "tools/evengia-blender/gerar_kit.py, {de}"),\n')
        f.write("    },\n)\n")


if __name__ == "__main__":
    main(os.path.abspath(sys.argv[sys.argv.index("--") + 1]))
