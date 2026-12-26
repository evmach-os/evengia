"""Kit de cenário dos modelos de jogo: vegetação, rochas, construções e objetos, tudo por código.

Cada peça é uma função que devolve uma `Malha` olhando para +Z (padrão do glTF), com a origem no chão.
`vestir_cenas.py` escolhe as peças de cada jogo e as põe nas cenas.
"""

import math
import random

from gerar_modelos import Malha, espessar

# nome → (cor linear, rugosidade, metálico[, brilho])
CORES = {
    "folha": ((0.075, 0.19, 0.045), 0.9, 0.0),
    "folha_clara": ((0.15, 0.28, 0.06), 0.9, 0.0),
    "folha_escura": ((0.030, 0.095, 0.040), 0.9, 0.0),
    "folha_seca": ((0.36, 0.20, 0.05), 0.9, 0.0),
    "capim": ((0.17, 0.27, 0.06), 0.95, 0.0),
    "capim_seco": ((0.42, 0.34, 0.14), 0.95, 0.0),
    "flor_a": ((0.75, 0.55, 0.10), 0.8, 0.0),
    "flor_b": ((0.62, 0.16, 0.24), 0.8, 0.0),
    "casca": ((0.13, 0.080, 0.045), 0.95, 0.0),
    "casca_clara": ((0.30, 0.24, 0.17), 0.95, 0.0),
    "madeira": ((0.26, 0.155, 0.075), 0.85, 0.0),
    "madeira_escura": ((0.115, 0.066, 0.034), 0.85, 0.0),
    "tabua": ((0.40, 0.27, 0.14), 0.85, 0.0),
    "pedra": ((0.25, 0.24, 0.225), 0.95, 0.0),
    "pedra_clara": ((0.40, 0.38, 0.34), 0.95, 0.0),
    "pedra_escura": ((0.115, 0.112, 0.11), 0.95, 0.0),
    "musgo": ((0.115, 0.17, 0.055), 0.95, 0.0),
    "reboco": ((0.62, 0.54, 0.41), 0.95, 0.0),
    "telha": ((0.34, 0.105, 0.05), 0.85, 0.0),
    "telha_escura": ((0.21, 0.065, 0.035), 0.85, 0.0),
    "palha": ((0.46, 0.34, 0.14), 0.95, 0.0),
    "pano": ((0.40, 0.055, 0.04), 0.9, 0.0),
    "pano_cru": ((0.60, 0.53, 0.40), 0.9, 0.0),
    "pano_verde": ((0.13, 0.17, 0.085), 0.9, 0.0),
    "corda": ((0.42, 0.32, 0.18), 0.95, 0.0),
    "ferro": ((0.17, 0.175, 0.185), 0.5, 0.8),
    "ferrugem": ((0.27, 0.115, 0.05), 0.8, 0.4),
    "metal_claro": ((0.50, 0.52, 0.54), 0.4, 0.8),
    "concreto": ((0.33, 0.325, 0.31), 0.9, 0.0),
    "concreto_escuro": ((0.185, 0.185, 0.18), 0.9, 0.0),
    "tinta_verde": ((0.10, 0.145, 0.075), 0.65, 0.1),
    "tinta_azul": ((0.055, 0.135, 0.25), 0.55, 0.1),
    "tinta_amarela": ((0.62, 0.40, 0.03), 0.55, 0.1),
    "tinta_vermelha": ((0.50, 0.045, 0.03), 0.55, 0.1),
    "branco": ((0.75, 0.75, 0.73), 0.7, 0.0),
    "preto": ((0.022, 0.022, 0.025), 0.85, 0.0),
    "vidro": ((0.05, 0.09, 0.11), 0.12, 0.0),
    "janela_acesa": ((0.9, 0.62, 0.28), 0.6, 0.0, (1.5, 0.85, 0.32)),
    "lampada": ((1.0, 0.86, 0.62), 0.5, 0.0, (4.0, 2.9, 1.6)),
    "sinal_vermelho": ((0.9, 0.08, 0.04), 0.5, 0.0, (3.0, 0.15, 0.08)),
    "brasa": ((0.5, 0.12, 0.03), 0.9, 0.0, (2.2, 0.55, 0.08)),
    "agua_longe": ((0.055, 0.16, 0.20), 0.15, 0.0),
    "monte": ((0.13, 0.20, 0.13), 1.0, 0.0),
    "monte_longe": ((0.24, 0.32, 0.38), 1.0, 0.0),
    "neve": ((0.68, 0.73, 0.80), 0.9, 0.0),
}

FI = (1 + 5**0.5) / 2
ICO_V = [(-1, FI, 0), (1, FI, 0), (-1, -FI, 0), (1, -FI, 0), (0, -1, FI), (0, 1, FI), (0, -1, -FI), (0, 1, -FI), (FI, 0, -1), (FI, 0, 1), (-FI, 0, -1), (-FI, 0, 1)]
ICO_F = [(0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4), (11, 10, 2), (10, 7, 6), (7, 1, 8), (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8), (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10), (8, 6, 7), (9, 8, 1)]


def _norma(v):
    m = math.sqrt(sum(x * x for x in v)) or 1.0
    return tuple(x / m for x in v)


def _ico(nivel):
    v = [_norma(x) for x in ICO_V]
    f = list(ICO_F)
    for _ in range(nivel):
        meio, novas = {}, []

        def m(a, b):
            k = (min(a, b), max(a, b))
            if k not in meio:
                meio[k] = len(v)
                v.append(_norma([(v[a][i] + v[b][i]) / 2 for i in range(3)]))
            return meio[k]

        for a, b, c in f:
            x, y, z = m(a, b), m(b, c), m(c, a)
            novas += [(a, x, z), (b, y, x), (c, z, y), (x, y, z)]
        f = novas
    return v, f


def girar(p, g):
    """Gira `p` em graus: X, depois Z, depois Y."""
    x, y, z = p
    a = math.radians(g[0])
    y, z = y * math.cos(a) - z * math.sin(a), y * math.sin(a) + z * math.cos(a)
    a = math.radians(g[2])
    x, y = x * math.cos(a) - y * math.sin(a), x * math.sin(a) + y * math.cos(a)
    a = math.radians(g[1])
    return (x * math.cos(a) + z * math.sin(a), y, -x * math.sin(a) + z * math.cos(a))


class Peca(Malha):
    """`Malha` com faces planas, blocos girados, massas irregulares e cones."""

    def tri(self, mat, a, b, c, uv=((0, 0), (1, 0), (0.5, 1))):
        p = self.parte(mat)
        e1 = [b[i] - a[i] for i in range(3)]
        e2 = [c[i] - a[i] for i in range(3)]
        n = _norma((e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]))
        base = len(p["pos"])
        for q, t in zip((a, b, c), uv):
            p["pos"].append(list(q))
            p["nor"].append(list(n))
            p["uv"].append(list(t))
            p["osso"].append(None)
        p["ind"] += [base, base + 1, base + 2]

    def quad(self, mat, a, b, c, d):
        self.tri(mat, a, b, c, ((0, 0), (1, 0), (1, 1)))
        p = self.parte(mat)
        # plano: o segundo triângulo reaproveita dois vértices
        e1 = [c[i] - a[i] for i in range(3)]
        e2 = [d[i] - a[i] for i in range(3)]
        n, n0 = _norma((e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0])), p["nor"][-1]
        if sum(n[i] * n0[i] for i in range(3)) < 0.9999:
            self.tri(mat, a, c, d, ((0, 0), (1, 1), (0, 1)))
            return
        k = len(p["pos"]) - 3
        p["pos"].append(list(d))
        p["nor"].append(list(n0))
        p["uv"].append([0, 1])
        p["osso"].append(None)
        p["ind"] += [k, k + 2, k + 3]

    def placa(self, frente, verso, p, esp):
        """Polígono convexo com espessura: `p` em sentido anti-horário visto da frente."""
        e1, e2 = ([p[k][i] - p[0][i] for i in range(3)] for k in (1, 2))
        n = _norma((e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]))
        q = [tuple(a[i] - n[i] * esp for i in range(3)) for a in p]
        for i in range(1, len(p) - 1):
            self.tri(frente, p[0], p[i], p[i + 1])
            self.tri(verso, q[0], q[i + 1], q[i])
        for i in range(len(p)):
            j = (i + 1) % len(p)
            self.quad(verso, p[j], p[i], q[i], q[j])

    def juntar(self, outra):
        """Acrescenta as partes de outra peça."""
        for mat, o in outra.partes.items():
            p = self.parte(mat)
            n = len(p["pos"])
            for k in ("pos", "nor", "uv", "osso"):
                p[k] += o[k]
            p["ind"] += [n + i for i in o["ind"]]

    def bloco(self, mat, c, meia, giro=(0, 0, 0), topo=1.0):
        """Caixa girada em torno do centro; `topo` encolhe a face de cima."""
        v = []
        for sy in (-1, 1):
            k = topo if sy > 0 else 1.0
            for sx, sz in ((-1, -1), (1, -1), (1, 1), (-1, 1)):
                q = girar((sx * meia[0] * k, sy * meia[1], sz * meia[2] * k), giro)
                v.append(tuple(c[i] + q[i] for i in range(3)))
        faces = ((0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3), (3, 7, 4, 0))
        for f in faces:
            self.quad(mat, *(v[i] for i in f))

    def massa(self, mat, c, raio, rng, irregular=0.18, nivel=1, plano=False, base=None):
        """Esfera deformada: copa, arbusto (suave) ou rocha (`plano`). `base` achata o fundo nessa altura."""
        v, f = _ico(nivel)
        r = raio if isinstance(raio, tuple) else (raio,) * 3
        k = [1 + rng.uniform(-irregular, irregular) for _ in v]
        pos = []
        for p, e in zip(v, k):
            q = [c[i] + p[i] * r[i] * e for i in range(3)]
            if base is not None:
                q[1] = max(q[1], base)
            pos.append(q)
        if plano:
            for a, b, d in f:
                self.tri(mat, pos[a], pos[b], pos[d])
            return
        p = self.parte(mat)
        ini = len(p["pos"])
        for q, n in zip(pos, v):
            p["pos"].append(q)
            p["nor"].append(list(_norma([n[i] / r[i] for i in range(3)])))
            p["uv"].append([0.5 + n[0] / 2, 0.5 + n[1] / 2])
            p["osso"].append(None)
        p["ind"] += [ini + i for t in f for i in t]

    def cone(self, mat, c, r, h, rng, lados=9, irregular=0.12, torto=0.0):
        """Saia de folhas: cone irregular com o fundo fechado."""
        topo = (c[0] + rng.uniform(-torto, torto), c[1] + h, c[2] + rng.uniform(-torto, torto))
        g0 = rng.random() * 6.28
        b = []
        for i in range(lados):
            g = g0 + 6.2832 * i / lados
            k = r * (1 + rng.uniform(-irregular, irregular))
            b.append((c[0] + k * math.cos(g), c[1] + rng.uniform(-irregular, irregular) * h * 0.35, c[2] + k * math.sin(g)))
        meio = (c[0], c[1] + h * 0.12, c[2])
        for i in range(lados):
            j = (i + 1) % lados
            self.tri(mat, b[j], b[i], topo)
            self.tri(mat, b[i], b[j], meio)

    def tubo(self, mat, a, b, ra, rb=None, lados=8):
        self.capsula(mat, None, a, b, ra, rb, lados=lados, aneis=1)

    def cilindro(self, mat, c, r, h, lados=14, r2=None):
        """Cilindro em pé, com tampas planas."""
        r2 = r if r2 is None else r2
        p = [(math.cos(6.2832 * i / lados), math.sin(6.2832 * i / lados)) for i in range(lados)]
        for i in range(lados):
            (x0, z0), (x1, z1) = p[i], p[(i + 1) % lados]
            a, b = (c[0] + r * x0, c[1], c[2] + r * z0), (c[0] + r * x1, c[1], c[2] + r * z1)
            d, e = (c[0] + r2 * x0, c[1] + h, c[2] + r2 * z0), (c[0] + r2 * x1, c[1] + h, c[2] + r2 * z1)
            self.quad(mat, b, a, d, e)
            self.tri(mat, (c[0], c[1] + h, c[2]), e, d)
            self.tri(mat, (c[0], c[1], c[2]), a, b)


# ---- vegetação ------------------------------------------------------------------------------


def pinheiro(s, h=7.0, folha="folha_escura"):
    r, m = random.Random(s), Peca()
    m.tubo("casca", (0, -0.2, 0), (0, h * 0.8, 0), h * 0.03, h * 0.008, 7)
    n = 6
    for i in range(n):
        t = i / (n - 1)
        m.cone(folha if i % 2 else "folha", (0, h * (0.17 + 0.62 * t), 0), h * (0.25 - 0.17 * t), h * (0.30 - 0.09 * t), r, 9 if i < 4 else 7, 0.16, h * 0.012)
    return m


def arvore(s, h=6.0, copa="folha", clara="folha_clara", casca="casca"):
    r, m = random.Random(s), Peca()
    tronco = h * 0.42
    lado = (r.uniform(-0.3, 0.3), r.uniform(-0.3, 0.3))
    topo = (lado[0], tronco, lado[1])
    m.tubo(casca, (0, -0.2, 0), topo, h * 0.045, h * 0.03, 8)
    for i in range(5):
        g = 6.28 * (i + r.random() * 0.5) / 5
        d = h * r.uniform(0.17, 0.24)
        c = (topo[0] + d * math.cos(g), tronco + h * r.uniform(0.10, 0.24), topo[2] + d * math.sin(g))
        m.tubo(casca, topo, c, h * 0.02, h * 0.009, 6)
        k = h * r.uniform(0.15, 0.20)
        m.massa(clara if i % 3 == 0 else copa, c, (k, k * 0.82, k), r, 0.16, 2)
    k = h * 0.21
    m.massa(copa, (topo[0], tronco + h * 0.36, topo[2]), (k, k * 0.9, k), r, 0.14, 2)
    return m


def coqueiro(s, h=6.5):
    r, m = random.Random(s), Peca()
    p = (0.0, -0.2, 0.0)
    curva = r.uniform(0.5, 1.1)
    for i in range(6):
        t = (i + 1) / 6
        q = (curva * t * t, h * t, 0.0)
        m.tubo("casca_clara", p, q, 0.17 - 0.012 * i, 0.16 - 0.012 * i, 8)
        p = q
    for i in range(9):
        g = 6.28 * i / 9 + r.uniform(-0.2, 0.2)
        d = (math.cos(g), math.sin(g))
        l = r.uniform(2.0, 2.6)
        ant, palma = None, Peca()
        for k in range(6):
            t = k / 5
            c = (p[0] + d[0] * l * t, p[1] + 0.55 * math.sin(t * 2.2) - 1.1 * t * t, p[2] + d[1] * l * t)
            w = 0.34 * math.sin(math.pi * min(1.0, 0.15 + t * 0.9)) + 0.02
            e = (c[0] - d[1] * w, c[1] - w * 0.45, c[2] + d[0] * w)
            f = (c[0] + d[1] * w, c[1] - w * 0.45, c[2] - d[0] * w)
            if ant:
                mat = "folha_clara" if i % 3 == 0 else "folha"
                for a, b, x, y in ((ant[1], ant[0], c, e), (ant[0], ant[2], f, c)):
                    palma.quad(mat, a, b, x, y)
            ant = (c, e, f)
        m.juntar(espessar(palma, (0, 0.02, 0)))
    for i in range(4):
        g = 1.57 * i
        m.massa("madeira", (p[0] + 0.17 * math.cos(g), p[1] - 0.16, p[2] + 0.17 * math.sin(g)), 0.12, r, 0.05, 1)
    return m


def arvore_seca(s, h=4.5):
    r, m = random.Random(s), Peca()
    m.tubo("casca", (0, -0.2, 0), (0.1, h * 0.55, 0), h * 0.045, h * 0.025, 7)
    for i in range(6):
        g = 6.28 * i / 6 + r.uniform(-0.4, 0.4)
        a = (0.1, h * r.uniform(0.34, 0.55), 0)
        b = (a[0] + h * 0.22 * math.cos(g), a[1] + h * r.uniform(0.15, 0.34), h * 0.22 * math.sin(g))
        m.tubo("casca", a, b, h * 0.018, h * 0.007, 5)
        c = (b[0] + r.uniform(-0.5, 0.5), b[1] + h * 0.13, b[2] + r.uniform(-0.5, 0.5))
        m.tubo("casca", b, c, h * 0.008, h * 0.003, 4)
    return m


def arbusto(s, r0=0.7, mat="folha", outro="folha_clara"):
    r, m = random.Random(s), Peca()
    for i in range(4):
        g = 6.28 * i / 4 + r.random()
        k = r0 * r.uniform(0.5, 0.75)
        m.massa(outro if i == 1 else mat, (r0 * 0.45 * math.cos(g), k * 0.62, r0 * 0.45 * math.sin(g)), (k, k * 0.85, k), r, 0.2, 1, base=-0.05)
    return m


def _lamina(m, mat, x, z, h, larg, g, cai):
    d, n = (math.cos(g), math.sin(g)), (-math.sin(g), math.cos(g))
    a = (x - d[0] * larg, 0, z - d[1] * larg)
    b = (x + d[0] * larg, 0, z + d[1] * larg)
    c = (x + n[0] * cai, h, z + n[1] * cai)
    # quina de trás: a lâmina é um tetraedro fino, fechado
    q = (x + n[0] * 0.014, 0, z + n[1] * 0.014)
    for t in ((b, a, c), (a, q, c), (q, b, c), (a, b, q)):
        m.tri(mat, *t)


def capim(s, raio=1.6, n=42, h=0.42, mat="capim", flor=None):
    """Mancha de capim numa malha só (uma instância por mancha)."""
    r, m = random.Random(s), Peca()
    for i in range(n):
        g, d = r.random() * 6.28, raio * math.sqrt(r.random())
        x, z = d * math.cos(g), d * math.sin(g)
        for _ in range(3):
            _lamina(m, mat, x + r.uniform(-0.05, 0.05), z + r.uniform(-0.05, 0.05), h * r.uniform(0.6, 1.15), 0.022, r.random() * 6.28, r.uniform(-0.14, 0.14))
        if flor and i % 6 == 0:
            m.massa(flor, (x, h * 1.05, z), 0.05, r, 0.1, 0)
    return m


def juncos(s):
    return capim(s, 0.8, 26, 1.25, "capim_seco")


# ---- rochas e terreno -----------------------------------------------------------------------


def rocha(s, r0=1.0, mat="pedra", musgo=True, achata=0.7):
    r, m = random.Random(s), Peca()
    m.massa(mat, (0, r0 * 0.38, 0), (r0, r0 * achata, r0 * r.uniform(0.7, 0.95)), r, 0.2, 1, True, -0.12)
    m.massa("pedra_clara" if mat == "pedra" else mat, (r0 * 0.75, r0 * 0.14, r0 * 0.35), r0 * 0.38, r, 0.22, 1, True, -0.12)
    if musgo:
        m.massa("musgo", (-r0 * 0.1, r0 * (0.44 + achata * 0.36), 0), (r0 * 0.62, r0 * achata * 0.42, r0 * 0.5), r, 0.15, 1, True)
    return m


def penhasco(s, larg=8.0, alto=5.0, mat="pedra", topo="musgo"):
    """Trecho de encosta: rochas altas em fila (X), com vegetação no alto. Fecha a borda do mapa."""
    r, m = random.Random(s), Peca()
    n = max(3, round(larg / 1.9))
    for i in range(n):
        x = larg * ((i + 0.5) / n - 0.5)
        h = alto * r.uniform(0.62, 1.05)
        k = larg / n * 0.95
        z = r.uniform(-0.4, 0.4)
        m.massa(mat if i % 3 else "pedra_clara", (x, h * 0.32, z), (k, h * 0.68, k * r.uniform(0.9, 1.2)), r, 0.16, 1, True, -0.4)
        if topo and i % 2 == 0:
            m.massa(topo, (x, h * 0.86, z), (k * 0.72, h * 0.13, k * 0.72), r, 0.12, 1, True)
        m.massa("pedra_escura", (x + r.uniform(-1, 1), 0.2, k * 1.1), r.uniform(0.35, 0.75), r, 0.25, 1, True, -0.3)
    return m


def serra(s, raio=170.0, alto=34.0, mat="monte", passo=48, falhas=0.0, neve=False):
    """Anel de montanhas ao longe, para o horizonte não acabar em linha reta."""
    r, m = random.Random(s), Peca()
    f1, f2, f3 = (r.random() * 6.28 for _ in range(3))

    def cume(g):
        k = 0.45 + 0.28 * math.sin(3 * g + f1) + 0.18 * math.sin(7 * g + f2) + 0.13 * math.sin(13 * g + f3)
        return max(alto * 0.10, alto * k)

    p = [(6.2832 * i / passo, raio * (1 + r.uniform(-0.05, 0.05)), cume(6.2832 * i / passo) * r.uniform(0.85, 1.15)) for i in range(passo)]
    for i in range(passo):
        (g0, r0, h0), (g1, r1, h1) = p[i], p[(i + 1) % passo]
        if falhas and math.sin(2 * g0 + f2) < -1 + falhas * 2:
            continue

        def q(g, d, y):
            return (d * math.cos(g), y, d * math.sin(g))

        gm = g0 + 6.2832 / passo / 2
        meio = q(gm, (r0 + r1) / 2 * 0.93, (h0 + h1) / 2 * r.uniform(0.40, 0.6))
        a0, a1 = q(g0, r0 * 0.78, -2.0), q(g1, r1 * 0.78, -2.0)
        t0, t1 = q(g0, r0, h0), q(g1, r1, h1)
        alto_ = "neve" if neve and (h0 + h1) / 2 > alto * 0.62 else mat
        m.tri(mat, a0, a1, meio)
        m.tri(mat, a1, t1, meio)
        m.tri(alto_, t1, t0, meio)
        m.tri(mat, t0, a0, meio)
    return espessar(m, (0, -3.0, 0))


# ---- madeira e vila -------------------------------------------------------------------------


def toco(s):
    r, m = random.Random(s), Peca()
    m.cilindro("casca", (0, -0.1, 0), 0.34, 0.55, 9, 0.27)
    m.cilindro("tabua", (0, 0.45, 0), 0.25, 0.02, 9)
    for i in range(4):
        g = 1.57 * i + r.random()
        m.tubo("casca", (0.2 * math.cos(g), 0.12, 0.2 * math.sin(g)), (0.55 * math.cos(g), -0.03, 0.55 * math.sin(g)), 0.09, 0.03, 5)
    return m


def tora(s, comp=2.6):
    r, m = random.Random(s), Peca()
    m.tubo("casca", (-comp / 2, 0.24, 0), (comp / 2, 0.24, 0), 0.25, 0.21, 9)
    m.tubo("casca", (0.3, 0.35, 0), (0.55, 0.8, 0.2), 0.06, 0.03, 5)
    m.massa("musgo", (-0.4, 0.43, 0), (0.7, 0.09, 0.17), r, 0.2, 1, True)
    return m


def cerca(comp=3.0, mat="madeira"):
    """Cerca de travessas ao longo de X."""
    m = Peca()
    n = max(1, round(comp / 1.5))
    for i in range(n + 1):
        x = comp * (i / n - 0.5)
        m.bloco(mat, (x, 0.55, 0), (0.06, 0.65, 0.06), (0, 4 * (-1) ** i, 1.5 * (-1) ** i))
    for y in (0.42, 0.85):
        m.bloco("tabua", (0, y, 0.07), (comp / 2 + 0.08, 0.055, 0.022), (0, 0, 0.8 if y < 0.5 else -0.6))
    return m


def casa(s, larg=7.0, fundo=6.0, alto=3.2, parede="reboco", telhado="telha", base="pedra", acesa=True):
    """Casa de telhado de duas águas: porta e janelas em +Z, janelas nos lados, chaminé."""
    r, m = random.Random(s), Peca()
    x, z = larg / 2, fundo / 2
    m.bloco(base, (0, 0.2, 0), (x + 0.08, 0.35, z + 0.08))
    m.bloco(parede, (0, alto / 2, 0), (x, alto / 2, z))
    # enxaimel nos cantos, no alto e no meio da fachada
    for sx in (-1, 1):
        for sz in (-1, 1):
            m.bloco("madeira_escura", (sx * x, alto / 2, sz * z), (0.10, alto / 2, 0.10))
        m.bloco("madeira_escura", (sx * x, alto - 0.08, 0), (0.09, 0.09, z))
    for sz in (-1, 1):
        m.bloco("madeira_escura", (0, alto - 0.08, sz * z), (x, 0.09, 0.09))
    # empenas e telhado com beiral
    alt, bei = fundo * 0.42, 0.45
    cume = alto + alt
    for sx in (-1, 1):
        # parede da empena, com 20 cm
        f, d = [[(k, alto, z), (k, alto, -z), (k, cume, 0)] for k in (sx * x, sx * (x - 0.2))]
        if sx < 0:
            f, d = d, f
        m.tri(parede, *f)
        m.tri(parede, d[1], d[0], d[2])
        for i in range(3):
            j = (i + 1) % 3
            m.quad(parede, f[j], f[i], d[i], d[j])
    inc = math.degrees(math.atan2(alt, z))
    agua = math.hypot(alt, z) + bei
    for sz in (-1, 1):
        cy, cz = cume - math.sin(math.radians(inc)) * agua / 2, sz * math.cos(math.radians(inc)) * agua / 2
        m.bloco(telhado, (0, cy + 0.07, cz), (x + bei, 0.07, agua / 2), (sz * inc, 0, 0))
        for k in range(5):
            t = (k + 0.5) / 5
            yy, zz = cume - math.sin(math.radians(inc)) * agua * t, sz * math.cos(math.radians(inc)) * agua * t
            m.bloco("telha_escura" if telhado == "telha" else telhado, (0, yy + 0.16, zz), (x + bei + 0.02, 0.035, 0.05), (sz * inc, 0, 0))
    m.bloco("madeira_escura", (0, cume + 0.13, 0), (x + bei + 0.05, 0.07, 0.10))
    # porta e janelas
    m.bloco("madeira_escura", (0, 1.08, z + 0.03), (0.60, 1.10, 0.05))
    m.bloco("madeira", (0, 1.05, z + 0.07), (0.48, 1.02, 0.04))
    m.massa("ferro", (0.34, 1.05, z + 0.13), 0.045, r, 0, 1)
    m.bloco(base, (0, 0.10, z + 0.45), (0.8, 0.12, 0.38))
    vidro = "janela_acesa" if acesa else "vidro"

    def janela(cx, cz, lado):
        g = (0, 90 * lado, 0)
        f = lambda dx, y, dz: tuple(a + b for a, b in zip((cx, y, cz), girar((dx, 0, dz), g)))
        m.bloco("madeira_escura", f(0, 1.75, 0.02), (0.55, 0.52, 0.05), g)
        m.bloco(vidro, f(0, 1.75, 0.05), (0.45, 0.42, 0.04), g)
        m.bloco("madeira_escura", f(0, 1.75, 0.08), (0.03, 0.42, 0.03), g)
        m.bloco("madeira_escura", f(0, 1.75, 0.08), (0.45, 0.03, 0.03), g)
        for sx in (-1, 1):
            m.bloco("tinta_verde", f(sx * 0.78, 1.75, 0.05), (0.21, 0.50, 0.03), g)
        m.bloco("madeira", f(0, 1.17, 0.14), (0.6, 0.05, 0.12), g)

    for sx in (-1, 1):
        if larg > 4.5:
            janela(sx * larg * 0.31, z, 0)
        janela(sx * x, 0, sx)
    m.bloco("pedra", (larg * 0.28, cume - 0.1, -fundo * 0.18), (0.33, 0.85, 0.33))
    m.bloco("pedra_escura", (larg * 0.28, cume + 0.78, -fundo * 0.18), (0.40, 0.09, 0.40))
    return m


def poco(s=1):
    r, m = random.Random(s), Peca()
    for a in range(2):
        for i in range(10):
            g = 6.2832 * (i + a / 2) / 10
            m.bloco("pedra" if (i + a) % 3 else "pedra_clara", (0.82 * math.cos(g), 0.2 + 0.38 * a, 0.82 * math.sin(g)), (0.25, 0.19, 0.15), (0, 90 - math.degrees(g) + r.uniform(-4, 4), 0))
    m.cilindro("agua_longe", (0, 0.35, 0), 0.72, 0.03, 14)
    for sx in (-1, 1):
        m.bloco("madeira", (sx * 0.95, 1.1, 0), (0.07, 1.1, 0.07))
        m.bloco("telha", (0, 2.42, sx * 0.38), (1.25, 0.05, 0.50), (sx * 38, 0, 0))
    m.tubo("madeira", (-0.95, 1.65, 0), (0.95, 1.65, 0), 0.07, 0.07, 8)
    m.tubo("corda", (0, 1.65, 0.06), (0, 1.0, 0.06), 0.02, 0.02, 5)
    m.cilindro("madeira_escura", (0, 0.75, 0.06), 0.14, 0.26, 10, 0.17)
    return m


def banca(s=1, pano="pano"):
    """Banca de feira, balcão em +Z."""
    r, m = random.Random(s), Peca()
    m.bloco("madeira", (0, 0.48, 0.35), (1.30, 0.45, 0.35))
    m.bloco("tabua", (0, 0.96, 0.38), (1.42, 0.04, 0.45))
    for sx in (-1, 1):
        for z, h in ((0.75, 1.15), (-0.85, 1.35)):
            m.bloco("madeira_escura", (sx * 1.35, h, z), (0.05, h, 0.05))
    for i in range(6):
        m.bloco(pano if i % 2 else "pano_cru", (-1.25 + 0.5 * i, 2.52, 0), (0.25, 0.03, 1.15), (13, 0, 0))
        m.bloco(pano if i % 2 else "pano_cru", (-1.25 + 0.5 * i, 2.13, 1.12), (0.25, 0.14, 0.02))
    for i, mat in enumerate(("flor_a", "flor_b", "folha_clara")):
        x = -0.85 + 0.85 * i
        m.bloco("madeira_escura", (x, 1.06, 0.4), (0.34, 0.07, 0.26))
        for _ in range(9):
            m.massa(mat, (x + r.uniform(-0.25, 0.25), 1.17 + r.uniform(0, 0.05), 0.4 + r.uniform(-0.17, 0.17)), 0.075, r, 0.08, 0)
    return m


def barraca(s=1, pano="pano", larg=3.0, fundo=2.4, alto=2.1):
    """Tenda de duas águas, aberta em +Z."""
    m = Peca()
    x, z = larg / 2, fundo / 2
    cume0, cume1 = (0, alto, z), (0, alto * 0.95, -z)
    for sx in (-1, 1):
        a, b = (sx * x, 0, z), (sx * x, 0, -z)
        f = (a, b, cume1, cume0) if sx > 0 else (b, a, cume0, cume1)
        m.placa(pano, "pano_cru", f, 0.02)
        m.tubo("madeira", (sx * x * 0.98, 0, z), (-sx * x * 0.08, alto * 1.08, z), 0.045, 0.035, 6)
        m.tubo("corda", (sx * x * 0.5, alto * 0.5, z), (sx * x * 1.35, 0, z + 0.7), 0.012, 0.012, 4)
    for t in ((-x, 0, -z), (x, 0, -z)):
        pass
    m.placa(pano, "pano_cru", ((x, 0, -z), (-x, 0, -z), cume1), 0.02)
    m.tubo("madeira", (0, alto * 1.02, z + 0.1), (0, alto * 0.97, -z - 0.1), 0.04, 0.04, 6)
    m.bloco("pano_cru", (-0.35 * x, 0.09, -0.1), (0.38, 0.09, 0.95))
    return m


def fogueira(s=1):
    r, m = random.Random(s), Peca()
    for i in range(9):
        g = 6.2832 * i / 9
        m.massa("pedra", (0.55 * math.cos(g), 0.08, 0.55 * math.sin(g)), 0.15, r, 0.2, 0, True, -0.05)
    for i in range(5):
        g = 6.2832 * i / 5
        m.tubo("casca", (0.36 * math.cos(g), 0.06, 0.36 * math.sin(g)), (0.05 * math.cos(g), 0.42, 0.05 * math.sin(g)), 0.055, 0.045, 6)
    m.massa("brasa", (0, 0.05, 0), (0.30, 0.08, 0.30), r, 0.25, 1, True)
    return m


def barril(mat="madeira", aro="ferro"):
    m = Peca()
    m.cilindro(mat, (0, 0, 0), 0.26, 0.45, 12, 0.32)
    m.cilindro(mat, (0, 0.45, 0), 0.32, 0.45, 12, 0.26)
    for y in (0.14, 0.44, 0.72):
        m.cilindro(aro, (0, y, 0), 0.315 if y != 0.44 else 0.335, 0.05, 12)
    return m


def caixote(m_=0.45, mat="tabua", canto="madeira_escura"):
    m = Peca()
    m.bloco(mat, (0, m_, 0), (m_ * 0.95,) * 3)
    for a in (-1, 1):
        for b in (-1, 1):
            m.bloco(canto, (a * m_ * 0.93, m_, b * m_ * 0.93), (m_ * 0.10, m_, m_ * 0.10))
            m.bloco(canto, (0, m_ + a * m_ * 0.92, b * m_ * 0.95), (m_, m_ * 0.09, m_ * 0.07))
            m.bloco(canto, (b * m_ * 0.95, m_ + a * m_ * 0.92, 0), (m_ * 0.07, m_ * 0.09, m_))
    for sz in (-1, 1):
        m.bloco(canto, (0, m_, sz * m_ * 0.97), (m_ * 0.08, m_ * 1.15, m_ * 0.03), (0, 0, 45))
    return m


def lampiao(alto=2.8):
    """Poste de madeira com lampião aceso."""
    m = Peca()
    m.bloco("madeira_escura", (0, alto / 2, 0), (0.07, alto / 2, 0.07))
    m.bloco("madeira_escura", (0.25, alto - 0.15, 0), (0.33, 0.045, 0.045))
    m.bloco("madeira_escura", (0.14, alto - 0.36, 0), (0.24, 0.035, 0.03), (0, 0, 45))
    m.bloco("ferro", (0.5, alto - 0.30, 0), (0.13, 0.02, 0.13))
    m.bloco("lampada", (0.5, alto - 0.46, 0), (0.085, 0.14, 0.085))
    m.bloco("ferro", (0.5, alto - 0.62, 0), (0.12, 0.02, 0.12))
    return m


def placa(s=1):
    m = Peca()
    m.bloco("madeira_escura", (0, 0.75, 0), (0.06, 0.85, 0.06))
    m.bloco("tabua", (0.22, 1.35, 0.06), (0.52, 0.14, 0.03), (0, 6, 2))
    m.bloco("tabua", (-0.18, 1.02, 0.06), (0.45, 0.13, 0.03), (0, -8, -3))
    return m


# ---- ruínas ---------------------------------------------------------------------------------


def coluna(s, alto=3.6, quebrada=False, mat="pedra_clara"):
    r, m = random.Random(s), Peca()
    h = alto * (r.uniform(0.35, 0.65) if quebrada else 1.0)
    m.bloco(mat, (0, 0.15, 0), (0.52, 0.18, 0.52))
    n = max(1, round(h / 0.7))
    for i in range(n):
        m.cilindro(mat, (r.uniform(-0.02, 0.02), 0.32 + h * i / n, 0), 0.36, h / n * 0.96, 12, 0.35)
    if quebrada:
        m.massa(mat, (0, 0.32 + h, 0), (0.34, 0.16, 0.34), r, 0.35, 1, True)
        m.massa(mat, (0.8, 0.15, 0.4), 0.3, r, 0.3, 1, True, -0.1)
    else:
        m.bloco(mat, (0, 0.44 + h, 0), (0.50, 0.13, 0.50))
    m.massa("musgo", (0.2, 0.33, 0.2), (0.38, 0.07, 0.34), r, 0.2, 1, True)
    return m


def arco(s=1, vao=3.4, alto=3.4, mat="pedra_clara"):
    """Arco de pedra: passa-se por baixo, ao longo de Z."""
    r, m = random.Random(s), Peca()
    for sx in (-1, 1):
        for i in range(5):
            m.bloco(mat if i % 2 else "pedra", (sx * (vao / 2 + 0.45) + r.uniform(-0.03, 0.03), alto * (i + 0.5) / 5, 0), (0.46, alto / 10 * 0.97, 0.5), (0, r.uniform(-2, 2), 0))
    n = 9
    for i in range(n):
        g = math.pi * (i + 0.5) / n
        d = vao / 2 + 0.42
        m.bloco(mat if i % 2 else "pedra", (d * math.cos(g), alto + d * 0.8 * math.sin(g), 0), (0.42, d * 1.42 / n, 0.48), (0, 0, math.degrees(g)))
    m.massa("musgo", (0, alto + vao * 0.4 + 0.75, 0), (0.9, 0.12, 0.42), r, 0.2, 1, True)
    return m


def muro_ruina(s, comp=6.0, alto=2.6, mat="pedra"):
    """Muro de blocos com o alto desmoronado, ao longo de X."""
    r, m = random.Random(s), Peca()
    n = max(2, round(comp / 0.9))
    f = r.random() * 6
    for i in range(n):
        x = comp * ((i + 0.5) / n - 0.5)
        k = round((0.62 + 0.38 * math.sin(i * 0.9 + f)) * alto / 0.45)
        for j in range(max(2, k)):
            d = 0.22 * comp / n if j % 2 else -0.22 * comp / n
            m.bloco(("pedra_clara", mat, mat, "pedra_escura")[(i * 7 + j * 3) % 4], (x + d, 0.22 + 0.45 * j, 0), (comp / n * 0.5, 0.215, 0.30), (0, r.uniform(-2, 2), 0))
    m.massa("musgo", (comp * 0.2, 0.05, 0.4), (1.2, 0.2, 0.35), r, 0.25, 1, True)
    return m


def braseiro():
    m = Peca()
    for i in range(3):
        g = 2.0944 * i
        m.tubo("ferro", (0.34 * math.cos(g), 0, 0.34 * math.sin(g)), (0.16 * math.cos(g), 1.0, 0.16 * math.sin(g)), 0.03, 0.03, 6)
    m.cilindro("ferro", (0, 0.95, 0), 0.20, 0.25, 12, 0.36)
    m.cilindro("brasa", (0, 1.17, 0), 0.31, 0.06, 12, 0.22)
    return m


def estandarte(pano="pano"):
    m = Peca()
    m.tubo("madeira_escura", (0, 0, 0), (0, 3.6, 0), 0.05, 0.04, 7)
    m.tubo("madeira_escura", (-0.55, 3.35, 0), (0.55, 3.35, 0), 0.035, 0.035, 6)
    m.bloco(pano, (0, 2.4, 0.04), (0.48, 0.92, 0.015), (3, 0, 0))
    m.bloco("flor_a", (0, 2.55, 0.07), (0.16, 0.16, 0.012), (3, 0, 45))
    return m


# ---- posto militar --------------------------------------------------------------------------


def container(mat="tinta_verde", comp=6.0):
    """Contêiner ao longo de X, com nervuras; 2,4 m de fundo e 2,6 m de altura."""
    m = Peca()
    x = comp / 2
    m.bloco(mat, (0, 1.3, 0), (x - 0.04, 1.24, 1.14))
    n = round(comp / 0.42)
    for i in range(n):
        c = comp * ((i + 0.5) / n - 0.5)
        for sz in (-1, 1):
            m.bloco(mat, (c, 1.3, sz * 1.16), (comp / n * 0.27, 1.16, 0.035))
    for sx in (-1, 1):
        for sz in (-1, 1):
            m.bloco("ferro", (sx * (x - 0.07), 1.3, sz * 1.13), (0.08, 1.3, 0.08))
        for y in (0.07, 2.53):
            m.bloco("ferro", (0, y, sx * 1.15), (x, 0.07, 0.06))
            m.bloco("ferro", (sx * (x - 0.05), y, 0), (0.06, 0.07, 1.15))
    for sz in (-0.75, -0.3, 0.3, 0.75):
        m.tubo("metal_claro", (x + 0.02, 0.2, sz), (x + 0.02, 2.4, sz), 0.025, 0.025, 5)
    m.bloco("branco", (-x * 0.45, 1.7, 1.21), (0.55, 0.16, 0.01))
    return m


def sacos(s, comp=2.4, fiadas=4):
    """Barricada de sacos de areia ao longo de X."""
    r, m = random.Random(s), Peca()
    n = max(2, round(comp / 0.55))
    for j in range(fiadas):
        for i in range(n - (j % 2)):
            x = comp * ((i + 0.5 + 0.5 * (j % 2)) / n - 0.5)
            m.massa("palha" if (i + j) % 4 else "pano_cru", (x, 0.12 + 0.21 * j, r.uniform(-0.04, 0.04)), (comp / n * 0.56, 0.135, 0.24), r, 0.07, 1)
    return m


def torre_vigia(alto=5.0):
    m = Peca()
    for sx in (-1, 1):
        for sz in (-1, 1):
            m.tubo("madeira_escura", (sx * 1.35, 0, sz * 1.35), (sx * 1.0, alto + 2.1, sz * 1.0), 0.09, 0.08, 7)
        for y in (0.6, 2.4):
            m.tubo("madeira", (sx * 1.28, y, -1.28), (sx * 1.15, y + 1.7, 1.15), 0.045, 0.045, 5)
            m.tubo("madeira", (-1.28, y, sx * 1.28), (1.15, y + 1.7, sx * 1.15), 0.045, 0.045, 5)
    m.bloco("tabua", (0, alto, 0), (1.45, 0.07, 1.45))
    for g in range(4):
        c = girar((0, 0, 1.38), (0, 90 * g, 0))
        m.bloco("tabua", (c[0], alto + 0.5, c[2]), (1.42, 0.42, 0.035), (0, 90 * g, 0))
    for sz in (-1, 1):
        m.bloco("tinta_verde", (0, alto + 2.35, sz * 0.75), (1.75, 0.04, 0.92), (sz * 18, 0, 0))
    m.massa("lampada", (0, alto + 1.75, 1.3), 0.13, random.Random(1), 0, 1)
    for i in range(9):
        m.bloco("madeira", (0, 0.4 + alto * i / 9, 1.52 - 0.03 * i), (0.32, 0.03, 0.03))
    for sx in (-1, 1):
        m.tubo("madeira", (sx * 0.34, 0, 1.55), (sx * 0.34, alto, 1.30), 0.04, 0.04, 5)
    return m


def alambrado(comp=4.0, alto=2.4):
    """Cerca de tela com arame no alto, ao longo de X (a tela é de fios esparsos)."""
    m = Peca()
    for sx in (-1, 1):
        m.tubo("metal_claro", (sx * comp / 2, 0, 0), (sx * comp / 2, alto, 0), 0.04, 0.04, 6)
        m.tubo("metal_claro", (sx * comp / 2, alto, 0), (sx * comp / 2, alto + 0.35, 0.3), 0.03, 0.02, 5)
    for y in (0.08, alto):
        m.tubo("metal_claro", (-comp / 2, y, 0), (comp / 2, y, 0), 0.025, 0.025, 5)
    n = round(comp / 0.32)
    for i in range(-round(alto / 0.32), n):
        x = -comp / 2 + 0.32 * i
        for sg in (-1, 1):
            a = max(x, -comp / 2)
            b = min(x + alto, comp / 2)
            if b <= a:
                continue
            ya, yb = a - x, b - x
            if sg < 0:
                ya, yb = alto - ya, alto - yb
            d = (b - a, yb - ya)
            k = math.hypot(*d)
            nrm = (-d[1] / k * 0.009, d[0] / k * 0.009)
            p = [(a - nrm[0], ya - nrm[1], 0), (b - nrm[0], yb - nrm[1], 0), (b + nrm[0], yb + nrm[1], 0), (a + nrm[0], ya + nrm[1], 0)]
            m.placa("metal_claro", "metal_claro", p, 0.008)
    for y in (0.12, 0.3):
        m.tubo("ferro", (-comp / 2, alto + y, y * 0.85), (comp / 2, alto + y, y * 0.85), 0.012, 0.012, 4)
    return m


def barreira():
    """Barreira de concreto (perfil New Jersey) de 2,4 m ao longo de X."""
    m = Peca()
    m.bloco("concreto", (0, 0.13, 0), (1.2, 0.14, 0.32))
    m.bloco("concreto", (0, 0.40, 0), (1.2, 0.15, 0.29), topo=0.99)
    m.bloco("concreto", (0, 0.72, 0), (1.18, 0.2, 0.13))
    for i in range(4):
        m.bloco("tinta_amarela" if i % 2 else "preto", (-0.9 + 0.6 * i, 0.78, 0.136), (0.3, 0.06, 0.006))
    return m


def refletor(alto=5.5):
    m = Peca()
    m.cilindro("concreto", (0, 0, 0), 0.32, 0.3, 10)
    m.tubo("ferro", (0, 0.2, 0), (0, alto, 0), 0.08, 0.06, 8)
    m.bloco("ferro", (0, alto, 0.1), (0.8, 0.05, 0.05))
    for x in (-0.55, 0.55):
        m.bloco("ferro", (x, alto + 0.12, 0.2), (0.30, 0.22, 0.13), (28, 0, 0))
        m.bloco("lampada", (x, alto + 0.05, 0.33), (0.25, 0.17, 0.02), (28, 0, 0))
    return m


def antena(alto=11.0):
    m = Peca()
    base = 0.8
    for i in range(3):
        g = 2.0944 * i
        m.tubo("metal_claro", (base * math.cos(g), 0, base * math.sin(g)), (0.12 * math.cos(g), alto, 0.12 * math.sin(g)), 0.05, 0.035, 6)
    n = 9
    for k in range(n):
        for i in range(3):
            g, h = 2.0944 * i, 2.0944 * (i + 1)
            r0, r1 = base + (0.12 - base) * k / n, base + (0.12 - base) * (k + 1) / n
            m.tubo("metal_claro", (r0 * math.cos(g), alto * k / n, r0 * math.sin(g)), (r1 * math.cos(h), alto * (k + 1) / n, r1 * math.sin(h)), 0.022, 0.022, 4)
    m.tubo("metal_claro", (0, alto, 0), (0, alto + 1.6, 0), 0.03, 0.015, 5)
    m.massa("sinal_vermelho", (0, alto + 0.2, 0), 0.14, random.Random(1), 0, 1)
    return m


def tambor(mat="tinta_vermelha"):
    m = Peca()
    m.cilindro(mat, (0, 0, 0), 0.29, 0.88, 16)
    for y in (0.0, 0.29, 0.58, 0.85):
        m.cilindro("ferro" if y in (0.0, 0.85) else mat, (0, y, 0), 0.31, 0.04, 16)
    m.cilindro("ferro", (0.13, 0.88, 0.08), 0.045, 0.03, 8)
    m.bloco("tinta_amarela", (0, 0.46, 0.285), (0.12, 0.10, 0.012), (0, 0, 45))
    return m


def bunker(larg=8.0, fundo=5.0, alto=3.0):
    """Casamata de concreto com fresta e porta em +Z."""
    m = Peca()
    x, z = larg / 2, fundo / 2
    m.bloco("concreto", (0, alto / 2, 0), (x, alto / 2, z), topo=0.94)
    m.bloco("concreto_escuro", (0, alto + 0.16, 0), (x * 1.02, 0.18, z * 1.02))
    m.bloco("preto", (-x * 0.4, alto * 0.58, z * 0.965), (x * 0.34, 0.16, 0.06))
    m.bloco("concreto_escuro", (-x * 0.4, alto * 0.70, z * 0.98), (x * 0.40, 0.09, 0.16))
    m.bloco("ferro", (x * 0.48, 1.05, z * 0.985), (0.55, 1.05, 0.05))
    m.bloco("ferrugem", (x * 0.48, 1.05, z * 1.0), (0.45, 0.95, 0.05))
    m.bloco("tinta_amarela", (x * 0.48, 2.25, z * 0.975), (0.55, 0.05, 0.05))
    m.tubo("metal_claro", (-x * 0.6, alto + 0.3, 0), (-x * 0.6, alto + 1.1, 0), 0.12, 0.12, 8)
    return m


def tenda_militar():
    return barraca(3, "pano_verde", 4.4, 5.0, 2.6)


# ---- represa e máquinas ---------------------------------------------------------------------


def tubulacao(comp=6.0, r0=0.28, mat="tinta_azul"):
    """Cano grosso ao longo de X, com flanges e apoios."""
    m = Peca()
    m.tubo(mat, (-comp / 2, 0.9, 0), (comp / 2, 0.9, 0), r0, r0, 14)
    n = max(1, round(comp / 2))
    for i in range(n + 1):
        x = comp * (i / n - 0.5)
        m.tubo("metal_claro", (x - 0.05, 0.9, 0), (x + 0.05, 0.9, 0), r0 * 1.3, r0 * 1.3, 14)
        m.bloco("concreto_escuro", (x, 0.32, 0), (0.18, 0.34, r0 * 1.1), topo=0.7)
    return m


def valvula(mat="tinta_vermelha"):
    m = Peca()
    m.tubo("metal_claro", (0, 0, 0), (0, 0.95, 0), 0.10, 0.07, 9)
    m.bloco("concreto_escuro", (0, 0.06, 0), (0.28, 0.08, 0.28))
    n = 14
    for i in range(n):
        g, h = 6.2832 * i / n, 6.2832 * (i + 1) / n
        m.tubo(mat, (0.36 * math.cos(g), 1.0, 0.36 * math.sin(g)), (0.36 * math.cos(h), 1.0, 0.36 * math.sin(h)), 0.035, 0.035, 6)
    for i in range(4):
        g = 1.5708 * i
        m.tubo(mat, (0, 1.0, 0), (0.36 * math.cos(g), 1.0, 0.36 * math.sin(g)), 0.025, 0.025, 5)
    return m


def maquina(s=1):
    """Conjunto gerador: base, corpo, painel aceso e escapamento."""
    m = Peca()
    m.bloco("concreto_escuro", (0, 0.12, 0), (1.5, 0.14, 0.9))
    m.bloco("tinta_azul", (-0.2, 0.95, 0), (1.05, 0.70, 0.62), topo=0.95)
    m.tubo("metal_claro", (0.85, 0.95, 0), (1.45, 0.95, 0), 0.48, 0.42, 14)
    for i in range(6):
        m.bloco("preto", (-0.95 + 0.17 * i, 1.0, 0.64), (0.05, 0.42, 0.015))
    m.bloco("ferro", (0.42, 1.2, 0.66), (0.26, 0.24, 0.04))
    for i, c in enumerate(("lampada", "sinal_vermelho", "tinta_verde")):
        m.bloco(c, (0.28 + 0.14 * i, 1.26, 0.71), (0.04, 0.04, 0.012))
    m.tubo("ferrugem", (-0.7, 1.6, -0.2), (-0.7, 2.6, -0.2), 0.10, 0.10, 9)
    return m


def luminaria():
    """Luminária industrial de parede; a luz sai para +Z."""
    m = Peca()
    m.bloco("ferro", (0, 0, 0.03), (0.20, 0.10, 0.04))
    m.bloco("lampada", (0, -0.02, 0.10), (0.16, 0.06, 0.04))
    m.bloco("ferro", (0, 0.10, 0.14), (0.22, 0.02, 0.13), (12, 0, 0))
    return m


def guarda_corpo(comp=3.0, mat="tinta_amarela"):
    m = Peca()
    n = max(1, round(comp / 1.5))
    for i in range(n + 1):
        m.tubo(mat, (comp * (i / n - 0.5), 0, 0), (comp * (i / n - 0.5), 1.05, 0), 0.03, 0.03, 6)
    for y in (0.55, 1.05):
        m.tubo(mat, (-comp / 2, y, 0), (comp / 2, y, 0), 0.03, 0.03, 6)
    return m


def pilar(alto=5.0, mat="concreto"):
    m = Peca()
    m.bloco("concreto_escuro", (0, 0.25, 0), (0.62, 0.25, 0.62), topo=0.9)
    m.bloco(mat, (0, alto / 2, 0), (0.45, alto / 2, 0.45))
    m.bloco("concreto_escuro", (0, alto - 0.25, 0), (0.62, 0.25, 0.62))
    for g in range(4):
        c = girar((0, 1.2, 0.455), (0, 90 * g, 0))
        m.bloco("tinta_amarela", c, (0.40, 0.07, 0.008), (0, 90 * g, 0))
    return m


def barragem(comp=60.0, alto=16.0):
    """Paredão da represa ao longo de X, com contrafortes e três vertedouros."""
    m = Peca()
    m.bloco("concreto", (0, alto / 2, 0), (comp / 2, alto / 2, 2.4), topo=0.985)
    m.bloco("concreto_escuro", (0, alto + 0.3, 0.3), (comp / 2, 0.35, 2.9))
    n = round(comp / 7.5)
    for i in range(n + 1):
        x = comp * (i / n - 0.5)
        m.bloco("concreto", (x, alto * 0.46, 3.0), (0.7, alto * 0.46, 1.6), topo=0.8)
        m.bloco("lampada", (x, alto + 1.7, 2.6), (0.12, 0.12, 0.12))
        m.tubo("ferro", (x, alto + 0.6, 2.6), (x, alto + 1.6, 2.6), 0.05, 0.05, 5)
    for i in (-1, 0, 1):
        m.bloco("agua_longe", (i * 7.5 + 3.75, alto * 0.40, 2.75), (1.9, alto * 0.40, 0.12))
        m.bloco("branco", (i * 7.5 + 3.75, 0.5, 3.2), (2.3, 0.5, 0.7), topo=0.6)
    return m


# ---- praia ----------------------------------------------------------------------------------


def destroco(s=1):
    """Casco de barco encalhado, meio enterrado na areia."""
    r, m = random.Random(s), Peca()
    n = 8
    for i in range(n):
        t = i / (n - 1)
        x = -4.5 + 9 * t
        w = 1.9 * math.sin(math.pi * (0.12 + 0.80 * t)) ** 0.6
        for sz in (-1, 1):
            alto = (2.1 if sz < 0 else 1.3) * r.uniform(0.75, 1.1)
            m.tubo("madeira_escura", (x, -0.4, 0), (x, 0.5, sz * w * 0.8), 0.10, 0.09, 6)
            m.tubo("madeira_escura", (x, 0.5, sz * w * 0.8), (x + 0.1, alto, sz * w), 0.09, 0.05, 6)
    for k in range(4):
        for i in range(n - 1):
            if r.random() < 0.18:
                continue
            f = lambda j: 1.9 * math.sin(math.pi * (0.12 + 0.80 * j / (n - 1))) ** 0.6
            x0, x1 = -4.5 + 9 * i / (n - 1), -4.5 + 9 * (i + 1) / (n - 1)
            z0, z1 = -f(i) * (0.80 + 0.06 * k) - 0.1, -f(i + 1) * (0.80 + 0.06 * k) - 0.1
            y = 0.35 + 0.40 * k
            m.bloco("tabua" if (i + k) % 3 else "madeira", ((x0 + x1) / 2, y, (z0 + z1) / 2), (math.hypot(x1 - x0, z1 - z0) / 2 + 0.03, 0.18, 0.035), (0, math.degrees(math.atan2(-(z1 - z0), x1 - x0)), 0))
    m.tubo("madeira", (-1.0, 0.0, 0), (0.6, 4.6, 0.5), 0.13, 0.08, 8)
    m.tubo("madeira", (-0.9, 3.0, -0.8), (0.9, 3.3, 1.6), 0.06, 0.05, 6)
    m.quad("pano_cru", (-0.7, 2.9, -0.5), (0.0, 1.5, 0.2), (0.8, 1.9, 1.3), (0.85, 3.2, 1.5))
    m.quad("pano_cru", (0.85, 3.2, 1.5), (0.8, 1.9, 1.3), (0.0, 1.5, 0.2), (-0.7, 2.9, -0.5))
    return m


def cais(comp=9.0):
    """Cais de madeira ao longo de Z."""
    r, m = random.Random(4), Peca()
    n = round(comp / 0.32)
    for i in range(n):
        m.bloco("tabua" if i % 4 else "madeira", (r.uniform(-0.05, 0.05), 0.55, comp * ((i + 0.5) / n - 0.5)), (1.0, 0.035, 0.145), (0, r.uniform(-1.2, 1.2), 0))
    for i in range(4):
        for sx in (-1, 1):
            m.tubo("madeira_escura", (sx * 0.95, -1.5, comp * (i / 3 - 0.5) * 0.96), (sx * 0.95, 0.95, comp * (i / 3 - 0.5) * 0.96), 0.10, 0.10, 7)
    return m


# ---- pista ----------------------------------------------------------------------------------


def arquibancada(comp=12.0, degraus=4):
    """Arquibancada coberta, assentos virados para +Z."""
    r, m = random.Random(9), Peca()
    for i in range(degraus):
        m.bloco("concreto", (0, 0.35 * (i + 1) / 2, -1.0 * i), (comp / 2, 0.35 * (i + 1) / 2, 0.5))
        for k in range(round(comp / 0.7)):
            x = comp * ((k + 0.5) / round(comp / 0.7) - 0.5)
            m.bloco(("tinta_azul", "tinta_vermelha", "branco")[k // 4 % 3], (x, 0.35 * (i + 1) + 0.12, -1.0 * i - 0.15), (0.24, 0.12, 0.16))
            if r.random() < 0.55:
                cor = r.choice(("tinta_azul", "tinta_vermelha", "tinta_amarela", "pano_cru", "tinta_verde"))
                y = 0.35 * (i + 1) + 0.25
                m.tubo(cor, (x, y, -1.0 * i - 0.1), (x, y + 0.38, -1.0 * i - 0.12), 0.15, 0.13, 6)
                m.massa("casca_clara", (x, y + 0.66, -1.0 * i - 0.1), 0.11, r, 0.03, 1)
    f = -1.0 * (degraus - 1) - 0.8
    for k in range(4):
        m.tubo("ferro", (comp * (k / 3 - 0.5) * 0.98, 0, f), (comp * (k / 3 - 0.5) * 0.98, 4.4, f), 0.09, 0.08, 7)
    m.bloco("branco", (0, 4.35, f + 2.0), (comp / 2 + 0.3, 0.05, 2.4), (-6, 0, 0))
    m.bloco("tinta_vermelha", (0, 4.52, f + 4.35), (comp / 2 + 0.3, 0.16, 0.04))
    return m


def pneus(comp=3.0):
    """Barreira de pneus ao longo de X."""
    m = Peca()
    n = round(comp / 0.62)
    for i in range(n):
        x = comp * ((i + 0.5) / n - 0.5)
        for j in range(3):
            m.cilindro(("tinta_vermelha" if i % 2 else "branco") if j == 2 else "preto", (x, 0.27 * j, 0), 0.31, 0.25, 12)
    return m


def outdoor(cor="tinta_azul", outra="branco", larg=6.0):
    m = Peca()
    for sx in (-1, 1):
        m.tubo("ferro", (sx * larg * 0.36, 0, 0), (sx * larg * 0.36, 2.0, 0), 0.10, 0.10, 7)
    m.bloco("ferro", (0, 3.1, -0.03), (larg / 2 + 0.08, 1.18, 0.06))
    m.bloco(cor, (0, 3.1, 0.05), (larg / 2, 1.1, 0.03))
    m.bloco(outra, (-larg * 0.12, 3.1, 0.09), (larg * 0.26, 0.18, 0.012), (0, 0, 14))
    m.bloco(outra, (larg * 0.16, 3.2, 0.09), (larg * 0.10, 0.55, 0.012), (0, 0, 14))
    return m


def seta_curva():
    """Placa de curva: divisas para a direita de quem a lê (+X)."""
    m = Peca()
    for sx in (-1, 1):
        m.tubo("ferro", (sx * 0.8, 0, 0), (sx * 0.8, 0.7, 0), 0.05, 0.05, 6)
    m.bloco("tinta_vermelha", (0, 1.05, 0), (1.1, 0.42, 0.04))
    for i in range(3):
        for sg in (-1, 1):
            m.bloco("branco", (-0.6 + 0.62 * i, 1.05 + sg * 0.14, 0.05), (0.21, 0.055, 0.01), (0, 0, -45 * sg))
    return m


def torre_controle():
    m = Peca()
    m.bloco("branco", (0, 3.0, 0), (1.6, 3.0, 1.6), topo=0.9)
    m.bloco("concreto_escuro", (0, 6.1, 0), (2.3, 0.12, 2.3))
    m.bloco("vidro", (0, 6.95, 0), (2.0, 0.75, 2.0), topo=1.08)
    m.bloco("tinta_vermelha", (0, 7.85, 0), (2.4, 0.16, 2.4))
    for sx in (-1, 1):
        for sz in (-1, 1):
            m.bloco("branco", (sx * 2.05, 6.95, sz * 2.05), (0.09, 0.75, 0.09))
    m.tubo("ferro", (0, 8.0, 0), (0, 10.0, 0), 0.05, 0.03, 6)
    m.massa("sinal_vermelho", (0, 10.0, 0), 0.10, random.Random(1), 0, 1)
    m.bloco("vidro", (0, 1.05, 1.6), (0.5, 1.0, 0.04))
    return m


# ---- caixas da cena, revestidas -------------------------------------------------------------
#
# Mesma medida da caixa de colisão, com a origem no centro dela: trocar `forma:caixa` por uma destas não
# muda nada no jogo. O relevo passa da caixa em no máximo 6 cm.


def _faces_longas(w, d):
    """(comprimento, meia espessura, giro em Y) de cada lado da caixa."""
    return ((w, d / 2, 0), (w, d / 2, 180), (d, w / 2, 90), (d, w / 2, -90))


def _no_lado(g, x, y, z):
    q = girar((x, 0, z), (0, g, 0))
    return (q[0], y, q[2])


def caixa_concreto(w, h, d, liso="concreto", base="concreto_escuro", faixa=None):
    """Muro de painéis: rodapé, juntas e capa."""
    m = Peca()
    m.bloco(liso, (0, 0, 0), (w / 2, h / 2, d / 2))
    for c, e, g in _faces_longas(w, d):
        if c < 0.5 or h < 0.7:
            continue
        n = max(1, round(c / 2.6))
        rod = min(0.35, h * 0.14)
        m.bloco(base, _no_lado(g, 0, -h / 2 + rod / 2, e), (c / 2 + 0.03, rod / 2, 0.035), (0, g, 0))
        for i in range(n + 1):
            x = c * (i / n - 0.5)
            m.bloco(base, _no_lado(g, x * 0.996, 0.02, e), (0.045 if 0 < i < n else 0.09, h / 2 - 0.04, 0.03), (0, g, 0))
        if faixa:
            m.bloco(faixa, _no_lado(g, 0, -h / 2 + rod + 0.16, e), (c / 2, 0.05, 0.012), (0, g, 0))
        if h > 2:
            for i in range(n):
                x = c * ((i + 0.5) / n - 0.5)
                for sx in (-1, 1):
                    for y in (0.28, -0.12):
                        m.bloco("preto", _no_lado(g, x + sx * c / n * 0.3, h * y, e), (0.022, 0.022, 0.004), (0, g, 0))
    m.bloco(base, (0, h / 2 - 0.05, 0), (w / 2 + 0.05, 0.055, d / 2 + 0.05))
    return m


def caixa_blocos(w, h, d, semente=1, musgo=True, mats=("pedra", "pedra_clara", "pedra", "pedra_escura")):
    """Alvenaria: fiadas de blocos com largura e avanço irregulares."""
    r, m = random.Random(semente), Peca()
    m.bloco("pedra_escura", (0, 0, 0), (w / 2 - 0.02, h / 2 - 0.01, d / 2 - 0.02))
    # muro comprido se vê de longe: blocos maiores e só a face de fora
    grande = max(w, d) > 12
    fi = max(1, round(h / (0.62 if grande else 0.42)))
    for c, e, g in _faces_longas(w, d):
        if c < 0.12:
            continue
        for j in range(fi):
            y = h * ((j + 0.5) / fi - 0.5)
            x = -c / 2
            while x < c / 2 - 0.02:
                l = r.uniform(1.0, 2.0) if grande else r.uniform(0.55, 1.15)
                l = min(l, c / 2 - x)
                if c / 2 - x - l < 0.25:
                    l = c / 2 - x
                m.bloco(r.choice(mats), _no_lado(g, x + l / 2, y, e), (l / 2 - 0.012, h / fi / 2 - 0.012, r.uniform(0.01, 0.05)), (0, g, 0))
                x += l
    m.bloco("pedra_clara", (0, h / 2 - 0.03, 0), (w / 2 + 0.045, 0.035, d / 2 + 0.045))
    if musgo and w * d > 0.5:
        for _ in range(max(1, round(max(w, d) / 5))):
            # a mancha cabe inteira no tampo
            a, b = min(1.0, w * 0.22), min(0.45, d * 0.36)
            m.massa("musgo", (r.uniform(-1, 1) * (w / 2 - a * 1.25), h / 2, r.uniform(-1, 1) * (d / 2 - b * 1.25)), (a, 0.05, b), r, 0.2, 1, True)
    return m


def caixa_madeira(w, h, d):
    """Caixote: tábuas, cantoneiras e travessa."""
    m = Peca()
    m.bloco("madeira", (0, 0, 0), (w / 2 - 0.03, h / 2 - 0.02, d / 2 - 0.03))
    b = min(0.10, min(w, h, d) * 0.09)
    for c, e, g in _faces_longas(w, d):
        n = max(2, round(h / 0.28))
        for j in range(n):
            y = h * ((j + 0.5) / n - 0.5)
            m.bloco("tabua" if j % 2 else "madeira", _no_lado(g, 0, y, e - 0.02), (c / 2 - 0.02, h / n / 2 - 0.008, 0.012), (0, g, 0))
        for sx in (-1, 1):
            m.bloco("madeira_escura", _no_lado(g, sx * (c / 2 - b), 0, e), (b, h / 2, 0.022), (0, g, 0))
        if c > 0.7 and h > 0.7:
            m.bloco("madeira_escura", _no_lado(g, 0, 0, e + 0.004), (math.hypot(c, h) / 2 - b * 1.6, b * 0.7, 0.012), girar_z(g, math.degrees(math.atan2(h - 2 * b, c - 2 * b))))
    for sy in (-1, 1):
        m.bloco("madeira_escura", (0, sy * (h / 2 - b * 0.6), 0), (w / 2 + 0.01, b * 0.6, d / 2 + 0.01))
    return m


def girar_z(g, z):
    """Giro de uma peça inclinada `z` graus no plano da face virada para `g`."""
    return (0, g, z)


def caixa_metal(w, h, d, cor="tinta_verde", listra=None):
    """Caixa de aço: moldura, almofada e rebites."""
    m = Peca()
    m.bloco(cor, (0, 0, 0), (w / 2 - 0.02, h / 2 - 0.02, d / 2 - 0.02))
    b = min(0.09, min(max(w, d), h) * 0.12)
    for c, e, g in _faces_longas(w, d):
        if c < 0.35:
            continue
        for sx in (-1, 1):
            m.bloco("ferro", _no_lado(g, sx * (c / 2 - b / 2), 0, e), (b / 2, h / 2, 0.02), (0, g, 0))
        for sy in (-1, 1):
            m.bloco("ferro", _no_lado(g, 0, sy * (h / 2 - b / 2), e), (c / 2, b / 2, 0.02), (0, g, 0))
        n = round(c / 0.9)
        for i in range(1, n):
            m.bloco("ferro", _no_lado(g, c * (i / n - 0.5), 0, e), (0.02, h / 2, 0.016), (0, g, 0))
        if listra and c > 0.8:
            k = max(2, round(c / 0.35))
            for i in range(k):
                m.bloco(listra if i % 2 else "preto", _no_lado(g, c * ((i + 0.5) / k - 0.5), -h * 0.08, e + 0.008), (c / k / 2, min(0.11, h * 0.1), 0.012), (0, g, 0))
    return m


def caixa_porta(w, h, d):
    """Portão de madeira com ferragens."""
    m = Peca()
    m.bloco("madeira_escura", (0, 0, 0), (w / 2, h / 2, d / 2 - 0.03))
    n = round(w / 0.42)
    for g, e in ((0, d / 2), (180, d / 2)):
        for i in range(n):
            m.bloco("madeira" if i % 3 else "tabua", _no_lado(g, w * ((i + 0.5) / n - 0.5), 0, e - 0.02), (w / n / 2 - 0.012, h / 2 - 0.02, 0.02), (0, g, 0))
        for y in (-0.32, 0.0, 0.32):
            m.bloco("ferro", _no_lado(g, 0, h * y, e + 0.01), (w / 2, 0.08, 0.015), (0, g, 0))
            for i in range(n):
                m.bloco("metal_claro", _no_lado(g, w * ((i + 0.5) / n - 0.5), h * y, e + 0.03), (0.025, 0.025, 0.015), (0, g, 45))
    return m


def caixa_grade(w, h, d):
    """Grade de barras (jaula)."""
    m = Peca()
    c, g = (w, 0) if w >= d else (d, 90)
    n = round(c / 0.24)
    for i in range(n + 1):
        x = c * (i / n - 0.5)
        m.tubo("ferro", _no_lado(g, x, -h / 2, 0), _no_lado(g, x, h / 2, 0), 0.025, 0.025, 6)
    for y in (-0.48, 0.0, 0.48):
        m.bloco("ferrugem", _no_lado(g, 0, h * y, 0), (c / 2, 0.045, 0.05), (0, g, 0))
    return m


def caixa_altar(w, h, d):
    """Pedestal de pedra com runa acesa."""
    m = Peca()
    m.bloco("pedra", (0, -h * 0.42, 0), (w / 2, h * 0.08, d / 2))
    m.bloco("pedra_clara", (0, 0, 0), (w * 0.38, h * 0.42, d * 0.38))
    m.bloco("pedra", (0, h * 0.44, 0), (w / 2, h * 0.06, d / 2))
    for g in range(4):
        m.bloco("agua_longe", _no_lado(90 * g, 0, 0, w * 0.385), (w * 0.13, w * 0.13, 0.008), (0, 90 * g, 45))
        m.bloco("lampada", _no_lado(90 * g, 0, 0, w * 0.395), (w * 0.06, w * 0.06, 0.008), (0, 90 * g, 45))
    return m


def mesa(w, h, d):
    m = Peca()
    m.bloco("tabua", (0, h / 2 - 0.04, 0), (w / 2, 0.04, d / 2))
    for sx in (-1, 1):
        for sz in (-1, 1):
            m.bloco("madeira_escura", (sx * (w / 2 - 0.09), -0.04, sz * (d / 2 - 0.09)), (0.05, h / 2 - 0.04, 0.05))
    m.bloco("madeira", (0, -h * 0.18, 0), (w / 2 - 0.1, 0.025, d / 2 - 0.1))
    return m


def trono(w, h, d):
    """Estrado com cadeira alta; a caixa de colisão é o estrado."""
    m = Peca()
    m.bloco("pedra_escura", (0, -h * 0.25, 0), (w / 2, h * 0.25, d / 2))
    m.bloco("pedra", (0, h * 0.22, -d * 0.08), (w * 0.42, h * 0.28, d * 0.40))
    m.bloco("madeira_escura", (0, h * 0.5 + 0.25, -d * 0.1), (0.55, 0.25, 0.40))
    m.bloco("madeira_escura", (0, h * 0.5 + 1.15, -d * 0.1 - 0.38), (0.62, 1.15, 0.10))
    m.bloco("pano", (0, h * 0.5 + 1.1, -d * 0.1 - 0.27), (0.42, 0.85, 0.03))
    for sx in (-1, 1):
        m.bloco("madeira_escura", (sx * 0.58, h * 0.5 + 0.55, -d * 0.1), (0.09, 0.32, 0.40))
        m.massa("flor_a", (sx * 0.62, h * 0.5 + 2.36, -d * 0.1 - 0.38), 0.11, random.Random(1), 0, 1)
    return m


def alavanca(h=1.0):
    m = Peca()
    m.bloco("ferro", (0, -h / 2 + 0.08, 0), (0.17, 0.08, 0.17))
    m.tubo("metal_claro", (0, -h / 2, 0), (0, h * 0.42, 0), 0.03, 0.03, 8)
    m.massa("tinta_vermelha", (0, h * 0.44, 0), 0.085, random.Random(1), 0, 2)
    return m


# nome do arquivo → função
PECAS = {
    "pinheiro_a": lambda: pinheiro(1), "pinheiro_b": lambda: pinheiro(2, 9.0), "pinheiro_c": lambda: pinheiro(3, 5.2, "folha"),
    "arvore_a": lambda: arvore(1), "arvore_b": lambda: arvore(2, 7.2), "arvore_c": lambda: arvore(3, 5.0, "folha_clara", "folha"),
    "outono_a": lambda: arvore(4, 6.0, "folha_seca", "flor_a", "casca_clara"),
    "coqueiro_a": lambda: coqueiro(1), "coqueiro_b": lambda: coqueiro(2, 5.2), "arvore_seca": lambda: arvore_seca(1),
    "arbusto_a": lambda: arbusto(1), "arbusto_b": lambda: arbusto(2, 1.0, "folha_escura", "folha"),
    "capim_a": lambda: capim(1), "capim_b": lambda: capim(2, 1.6, 34, 0.34, "capim", "flor_a"), "capim_c": lambda: capim(3, 1.6, 34, 0.38, "capim", "flor_b"),
    "capim_seco": lambda: capim(4, 1.6, 40, 0.45, "capim_seco"), "juncos": lambda: juncos(5),
    "rocha_a": lambda: rocha(1), "rocha_b": lambda: rocha(2, 1.5), "rocha_c": lambda: rocha(3, 0.6), "rocha_nua": lambda: rocha(4, 1.1, "pedra_escura", False),
    "penhasco_a": lambda: penhasco(1), "penhasco_b": lambda: penhasco(2, 8.0, 6.5), "penhasco_nu": lambda: penhasco(3, 8.0, 5.5, "pedra_escura", None),
    "serra_perto": lambda: serra(1, 150.0, 26.0, "monte"), "serra_longe": lambda: serra(2, 330.0, 95.0, "monte_longe", 56, neve=True),
    "toco": lambda: toco(1), "tora": lambda: tora(1), "cerca": cerca, "casa_a": lambda: casa(1), "casa_b": lambda: casa(2, 6.0, 5.0, 3.0, "tabua", "palha"),
    "poco": poco, "banca": banca, "barraca": barraca, "fogueira": fogueira, "barril": barril, "caixote": caixote, "lampiao": lampiao, "placa": placa,
    "coluna": lambda: coluna(1), "coluna_quebrada": lambda: coluna(2, quebrada=True), "arco": arco, "muro_ruina_a": lambda: muro_ruina(1), "muro_ruina_b": lambda: muro_ruina(2, 6.0, 3.4),
    "braseiro": braseiro, "estandarte": estandarte,
    "container_verde": container, "container_azul": lambda: container("tinta_azul"), "container_ferrugem": lambda: container("ferrugem"), "sacos": lambda: sacos(1),
    "torre_vigia": torre_vigia, "alambrado": alambrado, "barreira": barreira, "refletor": refletor, "antena": antena, "tambor": tambor, "tambor_verde": lambda: tambor("tinta_verde"),
    "bunker": bunker, "tenda_militar": tenda_militar,
    "tubulacao": tubulacao, "valvula": valvula, "maquina": maquina, "luminaria": luminaria, "guarda_corpo": guarda_corpo, "pilar": pilar, "barragem": barragem,
    "destroco": destroco, "cais": cais,
    "arquibancada": arquibancada, "pneus": pneus, "outdoor_a": outdoor, "outdoor_b": lambda: outdoor("tinta_amarela", "preto"), "seta_curva": seta_curva, "torre_controle": torre_controle,
}
