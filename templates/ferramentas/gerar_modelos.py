"""Gera os modelos 3D dos jogos de exemplo (personagens com esqueleto e animação, carros e armas).

Tudo é construído por código, sem nada baixado: cápsulas e caixas presas a ossos, e clipes escritos
em ângulos. O resultado é GLB comum, que o importador da engine lê e o Blender abre.

Uso: python templates/ferramentas/gerar_modelos.py [pasta de saída]
Sem pasta, atualiza os modelos de `templates/jogos/*/assets` e `exemplos/*/assets`.
"""

import json
import math
import struct
import sys
from pathlib import Path

RAIZ = Path(__file__).resolve().parents[2]


# ---- contas ---------------------------------------------------------------------------------


def quat(eixo, graus):
    s = math.sin(math.radians(graus) / 2)
    return (eixo[0] * s, eixo[1] * s, eixo[2] * s, math.cos(math.radians(graus) / 2))


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )


def euler(x=0.0, y=0.0, z=0.0):
    """Rotação em graus: X (para a frente e para trás), depois Z (positivo leva o braço que aponta
    para baixo para a direita do corpo, -X), depois Y (guinada)."""
    return qmul(quat((0, 1, 0), y), qmul(quat((0, 0, 1), -z), quat((1, 0, 0), x)))


# As peças são descritas e gravadas olhando para +Z (esquerda = +X), o padrão do glTF. O importador da
# engine vira todo GLB para -Z: nas cenas, a frente da entidade é -Z e não se compensa nada.


# ---- malha ----------------------------------------------------------------------------------


class Malha:
    """Partes por material; cada vértice pertence a um osso só."""

    def __init__(self):
        self.partes = {}

    def parte(self, material):
        return self.partes.setdefault(
            material, {"pos": [], "nor": [], "uv": [], "osso": [], "ind": []}
        )

    def capsula(self, material, osso, a, b, ra, rb=None, lados=12, aneis=4, achata=1.0):
        """Cápsula de `a` até `b`, com raios `ra` e `rb`; `achata` escala a profundidade (Z)."""
        rb = ra if rb is None else rb
        p = self.parte(material)
        d = [b[i] - a[i] for i in range(3)]
        comp = math.sqrt(sum(x * x for x in d)) or 1e-6
        w = [x / comp for x in d]
        aux = (0, 0, 1) if abs(w[2]) < 0.9 else (1, 0, 0)
        u = [
            aux[1] * w[2] - aux[2] * w[1],
            aux[2] * w[0] - aux[0] * w[2],
            aux[0] * w[1] - aux[1] * w[0],
        ]
        n = math.sqrt(sum(x * x for x in u))
        u = [x / n for x in u]
        v = [
            w[1] * u[2] - w[2] * u[1],
            w[2] * u[0] - w[0] * u[2],
            w[0] * u[1] - w[1] * u[0],
        ]
        perfil = []
        for i in range(aneis + 1):
            t = math.pi / 2 * (i / aneis - 1)
            perfil.append((a, ra, t))
        for i in range(aneis + 1):
            perfil.append((b, rb, math.pi / 2 * i / aneis))
        base = len(p["pos"])
        for k, (c, r, t) in enumerate(perfil):
            for j in range(lados + 1):
                g = 2 * math.pi * j / lados
                nx = [
                    math.cos(t) * (math.cos(g) * u[i] + math.sin(g) * v[i])
                    + math.sin(t) * w[i]
                    for i in range(3)
                ]
                pos = [c[i] + r * nx[i] for i in range(3)]
                pos[2] = c[2] + (pos[2] - c[2]) * achata
                nor = [nx[0], nx[1], nx[2] / achata]
                m = math.sqrt(sum(x * x for x in nor)) or 1.0
                p["pos"].append(pos)
                p["nor"].append([x / m for x in nor])
                p["uv"].append([j / lados, k / (len(perfil) - 1)])
                p["osso"].append(osso)
        for k in range(len(perfil) - 1):
            for j in range(lados):
                q = base + k * (lados + 1) + j
                r = q + lados + 1
                # nos polos o anel é um ponto só: um dos dois triângulos não tem área
                if k > 0:
                    p["ind"] += [q, q + 1, r]
                if k < len(perfil) - 2:
                    p["ind"] += [q + 1, r + 1, r]

    def esfera(self, material, osso, c, r, achata=1.0):
        self.capsula(material, osso, c, (c[0], c[1] + 1e-4, c[2]), r, achata=achata, lados=16, aneis=6)

    def caixa(self, material, osso, c, meia, topo=1.0):
        """Caixa; `topo` encolhe a face de cima (cabines, bases de móveis)."""
        p = self.parte(material)
        x, y, z = meia
        v = [
            (sx * x * (topo if sy > 0 else 1), sy * y, sz * z * (topo if sy > 0 else 1))
            for sy in (-1, 1)
            for sx, sz in ((-1, -1), (1, -1), (1, 1), (-1, 1))
        ]
        for f in ((0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3), (3, 7, 4, 0)):
            q = [v[i] for i in f]
            e1 = [q[1][i] - q[0][i] for i in range(3)]
            e2 = [q[2][i] - q[0][i] for i in range(3)]
            n = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ]
            m = math.sqrt(sum(k * k for k in n))
            n = [k / m for k in n]
            base = len(p["pos"])
            for k, uv in zip(q, ((0, 0), (1, 0), (1, 1), (0, 1))):
                p["pos"].append([c[i] + k[i] for i in range(3)])
                p["nor"].append(n)
                p["uv"].append(list(uv))
                p["osso"].append(osso)
            p["ind"] += [base, base + 1, base + 2, base, base + 2, base + 3]


# ---- conferência ----------------------------------------------------------------------------

ESPESSURA_MINIMA = 0.002  # m


def conferir(m, minimo=ESPESSURA_MINIMA):
    """Recusa peça aberta, virada para dentro, com normal contrária ou fina como papel.

    Junta os vértices pela posição e olha cada pedaço ligado por si: a peça é uma colagem de sólidos.
    """
    pontos, tris = {}, []
    for mat, p in m.partes.items():
        ids = [pontos.setdefault(tuple(round(x, 4) for x in q), len(pontos)) for q in p["pos"]]
        for t in range(0, len(p["ind"]), 3):
            i = p["ind"][t : t + 3]
            tris.append((mat, [ids[k] for k in i], [p["pos"][k] for k in i], [p["nor"][k] for k in i]))
    pai = list(range(len(pontos)))

    def raiz(x):
        while pai[x] != x:
            pai[x] = pai[pai[x]]
            x = pai[x]
        return x

    for _, i, _, _ in tris:
        for k in i[1:]:
            pai[raiz(k)] = raiz(i[0])
    pedacos = {}
    for mat, i, q, n in tris:
        d = pedacos.setdefault(raiz(i[0]), {"mat": mat, "arestas": {}, "vol": 0.0, "area": 0.0, "contra": 0, "em": q[0]})
        e1, e2 = ([q[k][j] - q[0][j] for j in range(3)] for k in (1, 2))
        g = (e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0])
        area = math.sqrt(sum(x * x for x in g)) / 2
        o = d["em"]
        d["vol"] += sum((q[0][j] - o[j]) * g[j] for j in range(3)) / 6
        d["area"] += area
        if area > 1e-9 and sum(g[j] * sum(x[j] for x in n) for j in range(3)) < 0:
            d["contra"] += 1
        for a, b in ((0, 1), (1, 2), (2, 0)):
            if i[a] != i[b]:
                d["arestas"][i[a], i[b]] = d["arestas"].get((i[a], i[b]), 0) + 1
    for d in pedacos.values():
        onde = f"peça de '{d['mat']}' perto de {[round(x, 2) for x in d['em']]}"
        abertas = sum(1 for (a, b), k in d["arestas"].items() if d["arestas"].get((b, a), 0) != k)
        if abertas:
            raise ValueError(f"{onde}: aberta, {abertas} arestas sem par")
        if d["contra"]:
            raise ValueError(f"{onde}: {d['contra']} triângulos com a normal contrária")
        if d["vol"] <= 0:
            raise ValueError(f"{onde}: virada para dentro (volume {d['vol']:.6f})")
        if 2 * d["vol"] / d["area"] < minimo:
            raise ValueError(f"{onde}: fina demais ({2000 * d['vol'] / d['area']:.2f} mm)")


def espessar(m, desloca):
    """Dá espessura a uma folha: copia o avesso deslocado e fecha a borda."""
    borda = {}
    for mat, p in list(m.partes.items()):
        for t in range(0, len(p["ind"]), 3):
            i = p["ind"][t : t + 3]
            for a, b in ((0, 1), (1, 2), (2, 0)):
                borda[tuple(tuple(round(x, 4) for x in p["pos"][i[k]]) for k in (a, b))] = (mat, p["pos"][i[a]], p["pos"][i[b]])
    livre = [v for (a, b), v in borda.items() if (b, a) not in borda]
    longe = lambda q: [q[k] + desloca[k] for k in range(3)]
    for p in m.partes.values():
        n = len(p["pos"])
        p["pos"] += [longe(q) for q in p["pos"]]
        p["nor"] += [[-x for x in q] for q in p["nor"]]
        p["uv"] += [list(q) for q in p["uv"]]
        p["osso"] += p["osso"]
        p["ind"] += [n + p["ind"][t + k] for t in range(0, len(p["ind"]), 3) for k in (0, 2, 1)]
    for mat, a, b in livre:
        m.quad(mat, b, a, longe(a), longe(b))
    return m


# ---- GLB ------------------------------------------------------------------------------------


class Glb:
    def __init__(self):
        self.bin = bytearray()
        self.vistas = []
        self.acessos = []

    def dados(self, valores, tipo, comp, alvo=None, limites=False):
        """Guarda uma lista de tuplas e devolve o acessor. `comp`: 5126 f32, 5125 u32, 5123 u16."""
        while len(self.bin) % 4:
            self.bin.append(0)
        ini = len(self.bin)
        fmt = {5126: "f", 5125: "I", 5123: "H"}[comp]
        n = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[tipo]
        plano = [x for v in valores for x in (v if n > 1 else (v,))]
        self.bin += struct.pack(f"<{len(plano)}{fmt}", *plano)
        vista = {"buffer": 0, "byteOffset": ini, "byteLength": len(self.bin) - ini}
        if alvo:
            vista["target"] = alvo
        self.vistas.append(vista)
        a = {
            "bufferView": len(self.vistas) - 1,
            "componentType": comp,
            "count": len(valores),
            "type": tipo,
        }
        if limites:
            # os limites têm de ser os do f32 gravado
            f32 = struct.unpack(f"<{len(plano)}f", struct.pack(f"<{len(plano)}f", *plano))
            a["min"] = [min(f32[i::n]) for i in range(n)]
            a["max"] = [max(f32[i::n]) for i in range(n)]
        self.acessos.append(a)
        return len(self.acessos) - 1

    def primitivas(self, malha, ordem, ossos=None, minimo=ESPESSURA_MINIMA):
        conferir(malha, minimo)
        saida = []
        for mat, p in malha.partes.items():
            at = {
                "POSITION": self.dados(p["pos"], "VEC3", 5126, 34962, True),
                "NORMAL": self.dados(p["nor"], "VEC3", 5126, 34962),
                "TEXCOORD_0": self.dados(p["uv"], "VEC2", 5126, 34962),
            }
            if ossos:
                at["JOINTS_0"] = self.dados(
                    [(ossos[o], 0, 0, 0) for o in p["osso"]], "VEC4", 5123, 34962
                )
                at["WEIGHTS_0"] = self.dados([(1.0, 0.0, 0.0, 0.0)] * len(p["osso"]), "VEC4", 5126, 34962)
            saida.append(
                {
                    "attributes": at,
                    "indices": self.dados(p["ind"], "SCALAR", 5125, 34963),
                    "material": ordem.index(mat),
                }
            )
        return saida

    def gravar(self, caminho, doc):
        doc["asset"] = {"version": "2.0", "generator": "Evengia gerar_modelos.py"}
        doc["accessors"] = self.acessos
        doc["bufferViews"] = self.vistas
        doc["buffers"] = [{"byteLength": len(self.bin)}]
        js = json.dumps(doc, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
        js += b" " * (-len(js) % 4)
        b = bytes(self.bin) + b"\0" * (-len(self.bin) % 4)
        caminho.parent.mkdir(parents=True, exist_ok=True)
        total = 12 + 8 + len(js) + 8 + len(b)
        caminho.write_bytes(
            struct.pack("<4sII", b"glTF", 2, total)
            + struct.pack("<I4s", len(js), b"JSON")
            + js
            + struct.pack("<I4s", len(b), b"BIN\0")
            + b
        )


def material(nome, cor, rug=0.8, metal=0.0, brilho=None):
    m = {
        "name": nome,
        "pbrMetallicRoughness": {
            "baseColorFactor": [*cor, 1.0],
            "roughnessFactor": rug,
            "metallicFactor": metal,
        },
    }
    if brilho:
        m["emissiveFactor"] = list(brilho)
    return m


# ---- personagens ----------------------------------------------------------------------------

# osso: (pai, posição na pose de descanso, em pé, para um corpo de 1,75 m olhando para +Z)
OSSOS = {
    "quadril": (None, (0, 0.95, 0)),
    "coluna": ("quadril", (0, 1.08, 0)),
    "peito": ("coluna", (0, 1.28, 0)),
    "cabeca": ("peito", (0, 1.50, 0)),
    "braco_e": ("peito", (0.20, 1.42, 0)),
    "antebraco_e": ("braco_e", (0.24, 1.14, 0)),
    "mao_e": ("antebraco_e", (0.25, 0.89, 0.02)),
    "braco_d": ("peito", (-0.20, 1.42, 0)),
    "antebraco_d": ("braco_d", (-0.24, 1.14, 0)),
    "mao_d": ("antebraco_d", (-0.25, 0.89, 0.02)),
    "coxa_e": ("quadril", (0.10, 0.90, 0)),
    "canela_e": ("coxa_e", (0.10, 0.50, 0)),
    "pe_e": ("canela_e", (0.10, 0.09, 0)),
    "coxa_d": ("quadril", (-0.10, 0.90, 0)),
    "canela_d": ("coxa_d", (-0.10, 0.50, 0)),
    "pe_d": ("canela_d", (-0.10, 0.09, 0)),
}


def corpo(malha, tipo):
    """Roupa e corpo. Materiais: pele, roupa, calca, bota, cabelo, detalhe."""
    m = malha
    m.capsula("calca", "quadril", (0, 0.93, 0), (0, 1.00, 0), 0.15, 0.145, achata=0.75)
    m.capsula("roupa", "coluna", (0, 1.06, 0), (0, 1.20, 0), 0.145, 0.16, achata=0.72)
    m.capsula("roupa", "peito", (0, 1.24, 0), (0, 1.36, 0), 0.165, 0.175, achata=0.72)
    m.capsula("detalhe", "quadril", (0, 1.015, 0), (0, 1.035, 0), 0.15, achata=0.80, aneis=2)
    m.capsula("pele", "cabeca", (0, 1.44, 0), (0, 1.52, 0), 0.055)
    m.capsula("pele", "cabeca", (0, 1.60, 0.01), (0, 1.66, 0.01), 0.088, 0.098)
    m.capsula("cabelo", "cabeca", (0, 1.665, -0.015), (0, 1.69, -0.015), 0.104)
    for l, s in (("e", 1), ("d", -1)):
        m.esfera("detalhe", "cabeca", (0.035 * s, 1.635, 0.098), 0.013)
        m.capsula("roupa", f"braco_{l}", (0.20 * s, 1.41, 0), (0.24 * s, 1.16, 0), 0.062, 0.05)
        m.capsula("pele", f"antebraco_{l}", (0.24 * s, 1.14, 0), (0.25 * s, 0.93, 0.015), 0.045, 0.036)
        m.capsula("pele", f"mao_{l}", (0.25 * s, 0.88, 0.02), (0.25 * s, 0.82, 0.03), 0.038, 0.03)
        m.capsula("calca", f"coxa_{l}", (0.10 * s, 0.88, 0), (0.10 * s, 0.53, 0), 0.088, 0.065)
        m.capsula("calca", f"canela_{l}", (0.10 * s, 0.50, 0), (0.10 * s, 0.16, 0), 0.062, 0.05)
        m.capsula("bota", f"pe_{l}", (0.10 * s, 0.055, -0.03), (0.10 * s, 0.05, 0.13), 0.055, 0.048)
    # a mão direita segura a arma: no descanso ela aponta para baixo, então o cano é -Y. Ela tem osso
    # próprio para sair da mão de quem morre: a do chão é outro objeto
    if tipo.get("arma") == "espada":
        m.capsula("cabo", "arma_mao", (-0.25, 0.845, 0.0), (-0.25, 0.845, 0.10), 0.016)
        m.caixa("cabo", "arma_mao", (-0.25, 0.845, 0.115), (0.07, 0.014, 0.014))
        m.caixa("metal", "arma_mao", (-0.25, 0.845, 0.50), (0.006, 0.026, 0.38))
    elif tipo.get("arma") == "rifle":
        m.caixa("metal", "arma_mao", (-0.25, 0.70, 0.05), (0.022, 0.22, 0.035))
        m.capsula("metal", "arma_mao", (-0.25, 0.50, 0.06), (-0.25, 0.30, 0.06), 0.012, aneis=2)
        m.caixa("cabo", "arma_mao", (-0.25, 0.93, 0.03), (0.02, 0.09, 0.05))
        m.caixa("cabo", "arma_mao", (-0.25, 0.72, 0.12), (0.014, 0.03, 0.06))
    elif tipo.get("arma") == "machado":
        m.capsula("cabo", "arma_mao", (-0.25, 0.845, -0.22), (-0.25, 0.845, 0.42), 0.017)
        m.caixa("metal", "arma_mao", (-0.25, 0.80, 0.38), (0.012, 0.10, 0.07), topo=0.7)
    if tipo.get("capuz"):
        m.capsula("roupa", "cabeca", (0, 1.62, -0.03), (0, 1.69, -0.03), 0.118, 0.112)
    if tipo.get("elmo"):
        m.capsula("metal", "cabeca", (0, 1.64, 0), (0, 1.70, 0), 0.112, 0.108)
        m.capsula("detalhe", "cabeca", (0, 1.80, -0.12), (0, 1.84, 0.06), 0.022)
    if tipo.get("ombreiras"):
        for l, s in (("e", 1), ("d", -1)):
            m.esfera("metal", f"braco_{l}", (0.225 * s, 1.44, 0), 0.10)
    if tipo.get("mochila"):
        m.caixa("cabo", "peito", (0, 1.28, -0.19), (0.13, 0.17, 0.07), topo=0.85)


# Finais de queda, sem boneco articulado: o jogo escolhe pela direção do golpe e pelo espaço livre. A altura do quadril
# (`None`) sai de `assentar`, que põe o ponto mais baixo do corpo no chão.
_JOELHOS = {"coluna": (16, 0, 0), "cabeca": (22, 0, 0), "coxa_e": (-58, 0, 0), "canela_e": (112, 0, 0), "coxa_d": (-44, 0, 0), "canela_d": (104, 0, 0), "braco_e": (-16, 0, -14), "antebraco_e": (-30, 0, 0), "braco_d": (-10, 0, 16), "antebraco_d": (-34, 0, 0)}


def _lado(s):
    """De lado, encolhido, por cima do braço esquerdo (s = 1) ou do direito (-1)."""
    b, c = ("e", "d") if s > 0 else ("d", "e")  # membros de baixo e de cima
    fim = {"quadril": (4, 10 * s, 84 * s), "coluna": (17, -3 * s, -6 * s), "cabeca": (14, 0, 50 * s)}
    fim |= {f"braco_{b}": (-86, -11 * s, s), f"antebraco_{b}": (-46, 0, -9 * s), f"braco_{c}": (-35, 16 * s, -30 * s), f"antebraco_{c}": (-58, 42 * s, 0)}
    fim |= {f"coxa_{b}": (-18, 0, 9 * s), f"canela_{b}": (34, 0, 0), f"pe_{b}": (20, -22 * s, 0), f"coxa_{c}": (-54, 22 * s, 0), f"canela_{c}": (72, 0, 0), f"pe_{c}": (20, 0, 0)}
    meio = {n: tuple(x * 0.7 for x in a) for n, a in fim.items()} | {"cabeca": (10, 0, 20 * s), "quadril": (6, 8 * s, 62 * s)}
    return [(0.0, 0.0, {}), (0.30, None, {**_JOELHOS, "quadril": (0, 4 * s, 18 * s)}), (0.62, None, meio), (0.88, None, fim)]


QUEDAS = {
    # de costas: um joelho dobrado, uma mão sobre a barriga, a cabeça virada
    "morrer": (
        False,
        [
            (0.0, 0.0, {}),
            (0.30, None, _JOELHOS),
            (0.62, None, {"quadril": (-66, 6, 0), "coluna": (10, 0, 0), "cabeca": (26, 0, 0), "braco_e": (-34, 0, -40), "antebraco_e": (-24, 0, 0), "braco_d": (-26, 0, 22), "antebraco_d": (-60, 0, 0), "coxa_e": (-34, 0, 0), "canela_e": (50, 0, 0), "coxa_d": (-24, 0, 0), "canela_d": (30, 0, 0)}),
            (0.88, None, {"quadril": (-87, 8, 0), "coluna": (1, -4, 0), "cabeca": (-5, 39, 0), "braco_e": (19, 0, -36), "antebraco_e": (-22, 0, 0), "braco_d": (26, 48, 1), "antebraco_d": (-99, 6, 0), "mao_d": (-21, 0, -9), "coxa_e": (-44, 0, -10), "canela_e": (78, 0, 0), "coxa_d": (-2, 6, 12), "canela_d": (4, 0, 0), "pe_e": (4, 0, 0), "pe_d": (14, -20, 0)}),
        ],
    ),
    # de bruços: um braço para a frente, o outro junto do corpo, o rosto de lado
    "morrer_frente": (
        False,
        [
            (0.0, 0.0, {}),
            (0.30, None, _JOELHOS),
            (0.62, None, {"quadril": (62, -6, 0), "coluna": (4, 0, 0), "cabeca": (-26, 0, 0), "braco_e": (-96, 0, -24), "antebraco_e": (-40, 0, 0), "braco_d": (-60, 0, 26), "antebraco_d": (-46, 0, 0), "coxa_e": (4, 0, 0), "canela_e": (28, 0, 0), "coxa_d": (0, 0, 0), "canela_d": (20, 0, 0)}),
            (0.88, None, {"quadril": (88, -8, 0), "coluna": (-3, 0, 0), "cabeca": (21, -52, 0), "braco_e": (-150, -4, -34), "antebraco_e": (-30, 27, 0), "braco_d": (8, 1, 26), "antebraco_d": (-23, 0, 0), "coxa_e": (-4, 0, -14), "canela_e": (8, 0, 0), "coxa_d": (0, 10, 8), "canela_d": (4, 0, 0), "pe_e": (55, 0, 0), "pe_d": (55, 0, 0)}),
        ],
    ),
    "morrer_esquerda": (False, _lado(1)),
    "morrer_direita": (False, _lado(-1)),
}


def _girar(q, v):
    x, y, z, w = q
    t = (2 * (y * v[2] - z * v[1]), 2 * (z * v[0] - x * v[2]), 2 * (x * v[1] - y * v[0]))
    return (
        v[0] + w * t[0] + y * t[2] - z * t[1],
        v[1] + w * t[1] + z * t[0] - x * t[2],
        v[2] + w * t[2] + x * t[1] - y * t[0],
    )


def assentar(malha, giros, ossos):
    """Quanto o quadril desce para a pose encostar no chão. Deitado, quem apoia é o tronco; ajoelhado, os pés."""
    x, _, z = giros.get("quadril", (0, 0, 0))
    apoio = ("quadril", "coluna", "peito") if max(abs(x), abs(z)) > 75 else tuple(ossos)
    onde = {}
    for n, (pai, p) in ossos.items():
        q = euler(*giros.get(n, (0, 0, 0)))
        if pai is None:
            onde[n] = (q, p)
        else:
            qp, o = onde[pai]
            d = _girar(qp, tuple(p[i] - ossos[pai][1][i] for i in range(3)))
            onde[n] = (qmul(qp, q), tuple(o[i] + d[i] for i in range(3)))
    baixo = min(
        onde[o][1][1] + _girar(onde[o][0], tuple(v[i] - ossos[o][1][i] for i in range(3)))[1]
        for p in malha.partes.values()
        for v, o in zip(p["pos"], p["osso"])
        if o in apoio and o != "arma_mao"
    )
    return 0.005 - baixo


def clipes(empunha):
    """Papel → (repete, quadros). Quadro = (tempo, altura do quadril, {osso: (x, y, z) em graus})."""
    # x positivo leva o membro para trás (o descanso aponta para baixo e a frente é +Z)
    guarda = {
        None: {"braco_d": (0, 0, 6), "antebraco_d": (-14, 0, 0)},
        "espada": {"braco_d": (-18, 0, 10), "antebraco_d": (-42, 0, 0)},
        "machado": {"braco_d": (-18, 0, 10), "antebraco_d": (-42, 0, 0)},
        "rifle": {
            "braco_d": (-32, 0, 8),
            "antebraco_d": (-62, 0, 0),
            "braco_e": (-52, 0, 22),
            "antebraco_e": (-48, 0, 0),
        },
    }[empunha]
    livre = empunha != "rifle"

    def pose(**o):
        base = {"braco_e": (0, 0, -6), "antebraco_e": (-14, 0, 0)}
        base.update(guarda)
        base.update(o)
        return base

    def passada(t, amp, joelho, braco, inclina, cotovelo, quica):
        """Ciclo de andar em 8 quadros; a perna que volta dobra o joelho."""
        q = []
        for i in range(9):
            f = 2 * math.pi * i / 8
            s, c = math.sin(f), math.cos(f)
            p = {
                "coluna": (inclina, 4 * s, 0),
                "quadril": (0, -4 * s, 0),
                "coxa_e": (-amp * s, 0, 0),
                "coxa_d": (amp * s, 0, 0),
                "canela_e": (6 + joelho * max(0.0, c), 0, 0),
                "canela_d": (6 + joelho * max(0.0, -c), 0, 0),
                "pe_e": (-4 + 14 * max(0.0, -s), 0, 0),
                "pe_d": (-4 + 14 * max(0.0, s), 0, 0),
            }
            if livre:
                p["braco_e"] = (braco * s, 0, -6)
                p["antebraco_e"] = (-cotovelo, 0, 0)
            if empunha is None:
                p["braco_d"] = (-braco * s, 0, 6)
                p["antebraco_d"] = (-cotovelo, 0, 0)
            q.append((t * i / 8, -0.015 - quica * abs(s), pose(**p)))
        return True, q

    r = {
        "parado": (
            True,
            [
                (0.0, 0.0, pose()),
                (1.2, -0.006, pose(peito=(1.5, 0, 0), cabeca=(-1, 0, 0))),
                (2.4, 0.0, pose()),
            ],
        ),
        "andar": passada(1.0, 26, 42, 20, 3, 18, 0.02),
        "correr": passada(0.62, 46, 82, 42, 13, 72, 0.04),
        "agachar": (
            True,
            [
                (t, -0.33 + d, pose(
                    coluna=(26, 0, 0), cabeca=(-20, 0, 0),
                    coxa_e=(-82, 0, 0), canela_e=(98, 0, 0), pe_e=(-16, 0, 0),
                    coxa_d=(-52, 0, 0), canela_d=(98, 0, 0), pe_d=(-46, 0, 0)))
                for t, d in ((0.0, 0.0), (1.0, -0.01), (2.0, 0.0))
            ],
        ),
        "pular": (
            False,
            [
                (0.0, -0.10, pose(coluna=(12, 0, 0), coxa_e=(-34, 0, 0), canela_e=(58, 0, 0), coxa_d=(-34, 0, 0), canela_d=(58, 0, 0))),
                (0.14, 0.02, pose(coluna=(-4, 0, 0), pe_e=(28, 0, 0), pe_d=(28, 0, 0))),
                (0.45, 0.0, pose(coxa_e=(-42, 0, 0), canela_e=(56, 0, 0), coxa_d=(-12, 0, 0), canela_d=(34, 0, 0))),
            ],
        ),
        "cair": (
            True,
            [
                (t, 0.0, pose(coluna=(6, 0, 0), coxa_e=(-24 + d, 0, 0), canela_e=(36, 0, 0), coxa_d=(-8 - d, 0, 0), canela_d=(28, 0, 0)))
                for t, d in ((0.0, 0), (0.4, 8), (0.8, 0))
            ],
        ),
        "nadar": (
            True,
            [
                (t, -0.1, {
                    "coluna": (58, 0, 0), "cabeca": (-48, 0, 0),
                    "braco_e": (-150 + 90 * a, 0, -12), "braco_d": (-60 - 90 * a, 0, 12),
                    "antebraco_e": (-20, 0, 0), "antebraco_d": (-20, 0, 0),
                    "coxa_e": (38 + 14 * b, 0, 0), "coxa_d": (38 - 14 * b, 0, 0),
                    "canela_e": (12, 0, 0), "canela_d": (12, 0, 0)})
                for t, a, b in ((0.0, 0, 1), (0.3, 0.5, -1), (0.6, 1, 1), (0.9, 0.5, -1), (1.2, 0, 1))
            ],
        ),
        "ferido": (
            False,
            [
                (0.0, 0.0, pose()),
                (0.09, -0.03, pose(coluna=(-16, 12, 0), cabeca=(18, 0, 0), coxa_d=(12, 0, 0))),
                (0.38, 0.0, pose()),
            ],
        ),
        **QUEDAS,
        "recarregar": (
            False,
            [
                (0.0, 0.0, pose()),
                (0.35, 0.0, pose(cabeca=(18, 0, 0), braco_e=(-30, 0, 20), antebraco_e=(-86, 0, 0))),
                (0.8, 0.0, pose(cabeca=(18, 0, 0), braco_e=(-8, 0, 0), antebraco_e=(-40, 0, 0))),
                (1.1, 0.0, pose(cabeca=(12, 0, 0), braco_e=(-46, 0, 22), antebraco_e=(-66, 0, 0))),
                (1.4, 0.0, pose()),
            ],
        ),
        "apontar": (
            False,
            [(0.0, 0.0, pose())]
            + [(t, 0.0, pose(braco_e=(-86, 0, -12), antebraco_e=(-6, 0, 0), cabeca=(0, 8, 0))) for t in (0.25, 1.2)]
            + [(1.5, 0.0, pose())],
        ),
        "comemorar": (
            False,
            [(0.0, 0.0, pose())]
            + [
                (t, d, pose(braco_e=(0, 0, -160), braco_d=(0, 0, 160), antebraco_e=(-20, 0, 0), antebraco_d=(-20, 0, 0), coxa_e=(-j, 0, 0), canela_e=(2 * j, 0, 0), coxa_d=(-j, 0, 0), canela_d=(2 * j, 0, 0)))
                for t, d, j in ((0.2, -0.06, 28), (0.4, 0.10, 6), (0.6, -0.06, 28), (0.8, 0.10, 6), (1.0, -0.06, 28))
            ]
            + [(1.25, 0.0, pose())],
        ),
        "acenar": (
            False,
            [
                (t, 0.0, pose(braco_e=(0, 0, -148 + d), antebraco_e=(-24, 0, 0)))
                for t, d in ((0.0, 120), (0.25, 0), (0.45, 22), (0.65, 0), (0.85, 22), (1.1, 120))
            ],
        ),
    }
    if empunha == "rifle":
        mira = dict(braco_d=(-74, 0, 4), antebraco_d=(-18, 0, 0), braco_e=(-78, 0, 24), antebraco_e=(-22, 0, 0))
        recuo = dict(mira, braco_d=(-82, 0, 4), coluna=(-5, 0, 0))
        r["mirar"] = (True, [(0.0, 0.0, pose(**mira)), (1.0, -0.004, pose(**mira)), (2.0, 0.0, pose(**mira))])
        r["atacar"] = (False, [(0.0, 0.0, pose(**mira)), (0.04, 0.0, pose(**recuo)), (0.2, 0.0, pose(**mira)), (0.45, 0.0, pose())])
    else:
        r["atacar"] = (
            False,
            [
                (0.0, 0.0, pose()),
                (0.12, -0.02, pose(coluna=(0, -34, 0), braco_d=(-120, 0, 0), antebraco_d=(-66, 0, 0), coxa_d=(12, 0, 0))),
                (0.26, -0.05, pose(coluna=(14, 40, 0), braco_d=(-46, 0, -26), antebraco_d=(-10, 0, 0), coxa_e=(-26, 0, 0), canela_e=(22, 0, 0), coxa_d=(18, 0, 0))),
                (0.55, 0.0, pose()),
            ],
        )
    return r


def personagem(caminho, tipo):
    ossos = dict(OSSOS)
    if tipo.get("arma"):
        ossos["arma_mao"] = ("mao_d", OSSOS["mao_d"][1])
    nomes = list(ossos)
    ind = {n: i for i, n in enumerate(nomes)}
    malha = Malha()
    corpo(malha, tipo)
    cores = {
        "pele": ((0.78, 0.56, 0.44), 0.7, 0),
        "roupa": ((0.20, 0.35, 0.55), 0.9, 0),
        "calca": ((0.22, 0.20, 0.20), 0.9, 0),
        "bota": ((0.12, 0.09, 0.07), 0.6, 0),
        "cabelo": ((0.12, 0.08, 0.05), 0.8, 0),
        "detalhe": ((0.08, 0.07, 0.07), 0.5, 0),
        "metal": ((0.62, 0.64, 0.68), 0.3, 0.9),
        "cabo": ((0.28, 0.18, 0.10), 0.8, 0),
    }
    cores.update({k: (v, cores[k][1], cores[k][2]) for k, v in tipo.get("cores", {}).items()})
    ordem = [k for k in cores if k in malha.partes]
    g = Glb()
    prim = g.primitivas(malha, ordem, ind)
    nos = []
    for n in nomes:
        pai, p = ossos[n]
        o = ossos[pai][1] if pai else (0, 0, 0)
        no = {"name": n, "translation": [p[i] - o[i] for i in range(3)]}
        filhos = [ind[x] for x in nomes if ossos[x][0] == n]
        if filhos:
            no["children"] = filhos
        nos.append(no)
    inversas = [
        (1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, *(-x for x in ossos[n][1]), 1) for n in nomes
    ]
    ibm = g.dados(inversas, "MAT4", 5126)
    animacoes = []
    for nome, (_, quadros) in clipes(tipo.get("arma")).items():
        # a queda parte da pose de guarda e cada quadro encosta no chão
        guarda = clipes(tipo.get("arma"))["parado"][1][0][2]
        quadros = [(q[0], assentar(malha, q[2], ossos) if q[1] is None else q[1], q[2] or guarda) for q in quadros]
        tempos = g.dados([q[0] for q in quadros], "SCALAR", 5126, limites=True)
        canais, amostras = [], []

        def canal(osso, alvo, saida):
            amostras.append({"input": tempos, "output": saida, "interpolation": "LINEAR"})
            canais.append({"sampler": len(amostras) - 1, "target": {"node": ind[osso], "path": alvo}})

        q0 = OSSOS["quadril"][1]
        canal("quadril", "translation", g.dados([(0, q0[1] + q[1], 0) for q in quadros], "VEC3", 5126))
        # todos os ossos em todos os clipes: a transição não deixa resto do clipe anterior
        for n in nomes:
            canal(n, "rotation", g.dados([euler(*q[2].get(n, (0, 0, 0))) for q in quadros], "VEC4", 5126))
        if nome in QUEDAS and "arma_mao" in ind:
            canal("arma_mao", "scale", g.dados([(e, e, e) for e in (1.0, *[0.001] * (len(quadros) - 1))], "VEC3", 5126))
        animacoes.append({"name": nome, "channels": canais, "samplers": amostras})
    corpo_no = len(nos)
    nos.append({"name": "corpo", "mesh": 0, "skin": 0})
    e = tipo.get("escala", 1.0)
    nos.append({"name": "raiz", "children": [ind["quadril"], corpo_no], "scale": [e, e, e]})
    g.gravar(
        caminho,
        {
            "scene": 0,
            "scenes": [{"nodes": [len(nos) - 1]}],
            "nodes": nos,
            "meshes": [{"name": "corpo", "primitives": prim}],
            "materials": [material(k, *cores[k]) for k in ordem],
            "skins": [{"joints": list(range(len(nomes))), "inverseBindMatrices": ibm, "skeleton": 0}],
            "animations": animacoes,
        },
    )


# ---- objetos sem esqueleto ------------------------------------------------------------------


def objeto(caminho, nos, cores):
    """`nos`: nome → (posição, malha no espaço do nó)."""
    ordem = list(cores)
    g = Glb()
    malhas, lista = [], []
    for nome, (pos, m) in nos.items():
        malhas.append({"name": nome, "primitives": g.primitivas(m, ordem)})
        lista.append({"name": nome, "mesh": len(malhas) - 1, "translation": list(pos)})
    raiz = {"name": "raiz", "children": list(range(len(lista)))}
    g.gravar(
        caminho,
        {
            "scene": 0,
            "scenes": [{"nodes": [len(lista)]}],
            "nodes": lista + [raiz],
            "meshes": malhas,
            "materials": [material(k, *v) for k, v in cores.items()],
        },
    )


# posições no GLB (frente +Z); numa `RodaDef`, no espaço da entidade (frente -Z), x e z trocam de sinal
RODAS = {
    "roda_fe": (0.78, 0.34, 1.25),
    "roda_fd": (-0.78, 0.34, 1.25),
    "roda_te": (0.78, 0.34, -1.20),
    "roda_td": (-0.78, 0.34, -1.20),
}


def carro(caminho, cor):
    c = Malha()
    c.caixa("lataria", None, (0, 0.52, 0), (0.80, 0.20, 2.00), topo=0.94)
    c.caixa("lataria", None, (0, 0.74, 1.15), (0.70, 0.06, 0.75), topo=0.9)
    c.caixa("vidro", None, (0, 0.93, -0.20), (0.66, 0.24, 0.95), topo=0.72)
    c.caixa("lataria", None, (0, 1.18, -0.20), (0.48, 0.02, 0.68))
    c.caixa("escuro", None, (0, 0.36, 2.00), (0.78, 0.08, 0.10))
    c.caixa("escuro", None, (0, 0.36, -2.00), (0.78, 0.08, 0.10))
    c.caixa("lataria", None, (0, 1.02, -1.86), (0.74, 0.02, 0.18))
    for s in (1, -1):
        c.caixa("escuro", None, (0.55 * s, 0.86, -1.86), (0.03, 0.14, 0.08))
        c.caixa("farol", None, (0.56 * s, 0.60, 1.96), (0.14, 0.06, 0.03))
        c.caixa("lanterna", None, (0.58 * s, 0.62, -1.93), (0.14, 0.05, 0.03))
    nos = {"carroceria": ((0, 0, 0), c)}
    for nome, pos in RODAS.items():
        r = Malha()
        r.capsula("pneu", None, (-0.05, 0, 0), (0.05, 0, 0), 0.30, lados=20, aneis=3)
        r.capsula("aro", None, (-0.12, 0, 0), (0.12, 0, 0), 0.16, lados=10, aneis=2)
        nos[nome] = (pos, r)
    objeto(
        caminho,
        nos,
        {
            "lataria": (cor, 0.25, 0.4),
            "vidro": ((0.05, 0.08, 0.11), 0.08, 0.0),
            "escuro": ((0.05, 0.05, 0.05), 0.7, 0.0),
            "farol": ((0.95, 0.95, 0.85), 0.2, 0.0, (0.9, 0.9, 0.75)),
            "lanterna": ((0.7, 0.05, 0.04), 0.3, 0.0, (0.6, 0.02, 0.02)),
            "pneu": ((0.03, 0.03, 0.03), 0.95, 0.0),
            "aro": ((0.7, 0.7, 0.72), 0.3, 0.9),
        },
    )


def bau(caminho):
    m = Malha()
    m.caixa("madeira", None, (0, 0.22, 0), (0.42, 0.22, 0.28))
    m.capsula("madeira", None, (-0.40, 0.44, 0), (0.40, 0.44, 0), 0.26, lados=16, aneis=2, achata=1.0)
    for x in (-0.28, 0.28):
        m.caixa("metal", None, (x, 0.24, 0), (0.035, 0.25, 0.295))
    m.caixa("metal", None, (0, 0.42, 0.29), (0.06, 0.07, 0.03))
    objeto(caminho, {"bau": ((0, 0, 0), m)}, {
        "madeira": ((0.36, 0.21, 0.10), 0.8, 0.0),
        "metal": ((0.70, 0.55, 0.22), 0.35, 0.9),
    })


def bancada(caminho):
    m = Malha()
    m.caixa("madeira", None, (0, 0.86, 0), (0.80, 0.05, 0.40))
    for x in (-0.68, 0.68):
        for z in (-0.30, 0.30):
            m.caixa("madeira", None, (x, 0.41, z), (0.06, 0.41, 0.06))
    m.caixa("metal", None, (0.45, 0.98, 0), (0.12, 0.07, 0.10))
    m.capsula("cabo", None, (-0.30, 0.94, -0.10), (0.05, 0.94, 0.12), 0.018)
    m.caixa("metal", None, (0.07, 0.95, 0.13), (0.05, 0.035, 0.05))
    objeto(caminho, {"bancada": ((0, 0, 0), m)}, {
        "madeira": ((0.45, 0.29, 0.15), 0.85, 0.0),
        "metal": ((0.45, 0.46, 0.50), 0.4, 0.8),
        "cabo": ((0.25, 0.15, 0.08), 0.8, 0.0),
    })


HUMANOS = {
    "heroi_espada": {"arma": "espada", "cores": {"roupa": (0.16, 0.36, 0.60)}},
    "heroi_rifle": {"arma": "rifle", "mochila": True, "cores": {"roupa": (0.24, 0.34, 0.22)}},
    "sobrevivente": {"arma": "machado", "mochila": True, "cores": {"roupa": (0.62, 0.30, 0.14)}},
    "explorador": {"mochila": True, "cores": {"roupa": (0.74, 0.58, 0.22), "calca": (0.30, 0.26, 0.20)}},
    "bandido_espada": {"arma": "espada", "capuz": True, "cores": {"roupa": (0.40, 0.12, 0.11), "pele": (0.62, 0.44, 0.34)}},
    "bandido_rifle": {"arma": "rifle", "capuz": True, "cores": {"roupa": (0.34, 0.14, 0.12), "pele": (0.62, 0.44, 0.34)}},
    "chefe": {"arma": "machado", "elmo": True, "ombreiras": True, "escala": 1.35, "cores": {"roupa": (0.16, 0.13, 0.18), "detalhe": (0.75, 0.10, 0.08)}},
    "morador": {"cores": {"roupa": (0.42, 0.50, 0.40), "cabelo": (0.55, 0.54, 0.52)}},
    "moradora": {"cores": {"roupa": (0.55, 0.28, 0.42), "cabelo": (0.30, 0.14, 0.07)}},
}
CARROS = {
    "carro_azul": (0.06, 0.20, 0.62),
    "carro_vermelho": (0.66, 0.05, 0.05),
    "carro_verde": (0.06, 0.45, 0.16),
    "carro_amarelo": (0.85, 0.60, 0.05),
}
USO = {
    "templates/jogos/acao-primeira-pessoa": ["heroi_rifle", "bandido_rifle", "bandido_espada", "chefe", "bau"],
    "templates/jogos/acao-terceira-pessoa": ["heroi_espada", "bandido_espada", "bandido_rifle", "chefe", "morador", "bau"],
    "templates/jogos/aventura-sobrevivencia": ["sobrevivente", "bandido_espada", "moradora", "morador", "bancada", "bau"],
    "templates/jogos/corrida": list(CARROS) + ["morador"],
    "templates/jogos/quebra-cabeca-particulas": ["explorador", "morador"],
    "exemplos/eras": ["explorador"],
}


def gerar(nome, pasta):
    destino = pasta / f"{nome}.glb"
    if nome in HUMANOS:
        personagem(destino, HUMANOS[nome])
    elif nome in CARROS:
        carro(destino, CARROS[nome])
    else:
        {"bau": bau, "bancada": bancada}[nome](destino)
    return destino


LICENCA = "Licença da Evengia, com permissão de uso em qualquer jogo ou programa (LICENCA.md da Evengia, templates/)"
MARCA = "// Gerado por templates/ferramentas/gerar_modelos.py."


def procedencia(projeto, nomes):
    """Registra a origem dos GLB em `assets/procedencia.ron`, sem tocar num arquivo escrito por outros."""
    arq = projeto / "assets" / "procedencia.ron"
    if arq.exists() and not arq.read_text(encoding="utf-8").startswith(MARCA):
        print(f"{arq}: tem registros de outra origem; confira as entradas dos GLB à mão")
        return
    # o que outro gerador registrou (mãos, armas, bichos) continua
    meus = tuple(f'"assets/{n}.glb"' for n in nomes)
    antes = arq.read_text(encoding="utf-8").splitlines() if arq.exists() else []
    outros = [x for x in antes if x.strip().startswith('"assets/') and not x.strip().startswith(meus)]
    linhas = [
        MARCA,
        "// Malha, esqueleto e animação escritos em código; nada foi baixado nem feito por modelo de IA de 3D.",
        "// Para refazer: python templates/ferramentas/gerar_modelos.py (no repositório da engine).",
        "(",
        "    versao: 1,",
        "    arquivos: {",
    ]
    linhas += [
        f'        "assets/{n}.glb": (origem: "proprio", licenca: "{LICENCA}", '
        f'pedido: "templates/ferramentas/gerar_modelos.py, modelo {n}", data: "2026-12-23T00:00:00Z"),'
        for n in sorted(nomes)
    ]
    linhas += outros
    linhas += ["    },", ")", ""]
    arq.write_text("\n".join(linhas), encoding="utf-8", newline="\n")


def main():
    if len(sys.argv) > 1:
        pasta = Path(sys.argv[1])
        for n in [*HUMANOS, *CARROS, "bau", "bancada"]:
            print(gerar(n, pasta))
        return
    for projeto, nomes in USO.items():
        for n in nomes:
            print(gerar(n, RAIZ / projeto / "assets").relative_to(RAIZ))
        procedencia(RAIZ / projeto, nomes)


if __name__ == "__main__":
    main()
