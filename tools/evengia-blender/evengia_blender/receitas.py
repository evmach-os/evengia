# SPDX-License-Identifier: GPL-3.0-or-later
"""Móveis e construções por medida. Aqui só há contas: que partes a peça tem, de que tamanho e onde.
Quem as desenha é `ops/peca.py`. Metros, Z para cima, frente em -Y, base em z = 0. Não usa o Blender."""

from math import ceil, cos, pi, radians, sin, sqrt

from .registro import ErroOperacao

ESTILOS = ("simples", "rustico", "moderno")
MATERIAIS = ("madeira", "metal", "pedra", "tecido")

# Cor de cada material quando a pessoa não diz nenhuma, sRGB.
COR_PADRAO = {"madeira": "#9C6B3F", "metal": "#8B9096", "pedra": "#8D8A84", "tecido": "#A33B32"}

# Partes que se tocam podem ter até isto entre elas, m.
FOLGA = 0.0015
MEDIDA_MAX_PARTES = 400


def m(nome, minimo, comum, maximo, sobre):
    return {"nome": nome, "tipo": "metros", "minimo": minimo, "comum": comum, "maximo": maximo, "sobre": sobre}


def q(nome, minimo, comum, maximo, sobre):
    return {"nome": nome, "tipo": "quantas", "minimo": minimo, "comum": comum, "maximo": maximo, "sobre": sobre}


class Peca:
    """Partes de uma peça. Cada uma: `forma` (bloco, cilindro, torno, prisma, almofada), `tam` (largura,
    profundidade, altura), `pos` (meio em X e Y, lado de baixo em Z), `giro` em graus em volta do meio."""

    def __init__(self, estilo):
        self.estilo = estilo
        self.partes = []
        self.colisores = []
        self.avisos = []

    @property
    def rustico(self):
        return self.estilo == "rustico"

    @property
    def moderno(self):
        return self.estilo == "moderno"

    def por(self, forma, nome, tam, pos, papel="corpo", giro=(0, 0, 0), **extra):
        if min(tam) <= 0:
            raise ErroOperacao("argumento", f"as medidas não deixam lugar para {nome}")
        self.partes.append(
            {"nome": nome, "forma": forma, "tam": tuple(tam), "pos": tuple(pos), "papel": papel, "giro": tuple(giro), **extra}
        )

    def bloco(self, nome, tam, pos, papel="corpo", giro=(0, 0, 0), **extra):
        self.por("bloco", nome, tam, pos, papel, giro, **extra)

    def cilindro(self, nome, raio, altura, pos, papel="corpo", giro=(0, 0, 0), topo=None, lados=16):
        self.por("cilindro", nome, (2 * raio, 2 * raio, altura), pos, papel, giro, topo=raio if topo is None else topo, lados=lados)

    def torno(self, nome, perfil, pos, papel="corpo", lados=24, **extra):
        """`perfil`: pontos (raio, altura) de baixo para cima."""
        r = max(p[0] for p in perfil)
        z0, z1 = min(p[1] for p in perfil), max(p[1] for p in perfil)
        x, y, z = pos
        self.por("torno", nome, (2 * r, 2 * r, z1 - z0), (x, y, z + z0), papel, perfil=[(a, b - z0) for a, b in perfil], lados=lados, **extra)

    def prisma(self, nome, contorno, largura, x, papel="corpo"):
        """Contorno fechado em (y, z), no sentido anti-horário visto de +X, com `largura` em X."""
        ys, zs = [p[0] for p in contorno], [p[1] for p in contorno]
        meio = (min(ys) + max(ys)) / 2
        self.por(
            "prisma", nome, (largura, max(ys) - min(ys), max(zs) - min(zs)), (x, meio, min(zs)), papel,
            contorno=[(a - meio, b - min(zs)) for a, b in contorno],
        )

    def tabuas(self, nome, tam, pos, papel="corpo", eixo="y", largura=0.15, fresta=0.0):
        """Uma placa feita de tábuas lado a lado ao longo de `eixo`. No moderno é uma só."""
        i = "xyz".index(eixo)
        n = 1 if self.moderno else max(1, round(tam[i] / (largura * (1.25 if self.rustico else 1))))
        passo = (tam[i] + fresta) / n
        for k in range(n):
            t, p = list(tam), list(pos)
            t[i] = passo - fresta
            p[i] = pos[i] + k * passo if i == 2 else pos[i] - tam[i] / 2 + k * passo + t[i] / 2
            self.bloco(f"{nome} {k + 1}" if n > 1 else nome, t, p, papel)

    def colisor(self, tam, pos):
        self.colisores.append((tuple(tam), tuple(pos)))


def _pernas(p, v, altura, l, a, g, recuo=0.0):
    """Quatro pernas nos cantos. Redondas e afinando no moderno."""
    for sx, nx in ((-1, "esquerda"), (1, "direita")):
        for sy, ny in ((-1, "da frente"), (1, "de trás")):
            pos = (sx * (l / 2 - recuo - g / 2), sy * (a / 2 - recuo - g / 2), 0)
            if p.moderno:
                p.cilindro(f"perna {ny} {nx}", g / 2, altura, pos, topo=g / 2, lados=16)
                p.partes[-1]["pe"] = 0.6
            else:
                p.bloco(f"perna {ny} {nx}", (g, g, altura), pos)
            p.colisor((g, g, altura), pos)


def _saia(p, l, a, g, topo, alta, recuo=0.0, frente=True):
    """Travessas entre as pernas, logo abaixo do tampo."""
    e = min(0.022, g * 0.6)
    vao_x, vao_y = l - 2 * recuo - 2 * g, a - 2 * recuo - 2 * g
    y, x = a / 2 - recuo - g / 2, l / 2 - recuo - g / 2
    for s, n in ((-1, "da frente"), (1, "de trás")):
        if s > 0 or frente:
            p.bloco(f"travessa {n}", (vao_x + (g / 2 if p.moderno else 0), e, alta), (0, s * y, topo - alta))
    for s, n in ((-1, "esquerda"), (1, "direita")):
        p.bloco(f"travessa {n}", (e, vao_y + (g / 2 if p.moderno else 0), alta), (s * x, 0, topo - alta))


def _puxador(p, nome, pos, deitado=True, tam=0.1):
    """`pos`: ponto da frente onde ele prende."""
    x, y, z = pos
    if p.moderno:
        t = (tam * 1.6, 0.012, 0.012) if deitado else (0.012, 0.012, tam * 1.6)
        p.bloco(nome, t, (x, y - 0.006, z - t[2] / 2), "metal")
    elif p.rustico:
        t = (tam, 0.02, 0.022) if deitado else (0.022, 0.02, tam)
        p.bloco(nome, t, (x, y - 0.01, z - t[2] / 2), "metal")
    else:
        p.cilindro(nome, 0.014, 0.024, (x, y - 0.012, z - 0.012), "metal", (90, 0, 0), lados=12)


def _gavetas(p, n, l, y, z0, z1, colunas):
    """Frentes de gaveta num vão da frente em `y`, de `z0` a `z1`. Cobrem a largura toda, sem buraco."""
    linhas = ceil(n / colunas)
    alto = (z1 - z0) / linhas
    k = 0
    for i in range(linhas):
        nesta = min(colunas, n - k) if i < linhas - 1 else n - k
        largo = l / nesta
        for j in range(nesta):
            k += 1
            x, z = -l / 2 + (j + 0.5) * largo, z1 - (i + 1) * alto
            p.bloco(f"gaveta {k}", (largo - 0.008, 0.02, alto - 0.008), (x, y - 0.01, z + 0.004), "detalhe", gaveta=True)
            _puxador(p, f"puxador {k}", (x, y - 0.02, z + alto / 2))


def mesa(p, v):
    l, a, h, g, n = v["largura"], v["profundidade"], v["altura"], v["grossura_das_pernas"], v["gavetas"]
    t = {"simples": 0.035, "rustico": 0.055, "moderno": 0.028}[p.estilo]
    recuo = 0.03 if p.rustico else 0.02
    if p.rustico:
        g = min(g * 1.4, 0.3)
    g = min(g, (l - 2 * recuo) / 4, (a - 2 * recuo) / 4)
    base = h - t
    p.tabuas("tampo", (l, a, t), (0, 0, base))
    p.colisor((l, a, t), (0, 0, base))
    _pernas(p, v, base, l, a, g, recuo)
    vao = l - 2 * recuo - 2 * g
    alta = min(0.09, base * 0.3)
    if n:
        colunas = max(1, min(n, int(vao / 0.32)))
        linhas = ceil(n / colunas)
        alta = min(0.15 * linhas, base * 0.8)
        _saia(p, l, a, g, base, alta, recuo, frente=False)
        y = -(a / 2 - recuo - g / 2)
        p.bloco("frente das gavetas", (vao + (g / 2 if p.moderno else 0), 0.022, alta), (0, y, base - alta))
        _gavetas(p, n, vao, y - 0.011, base - alta, base, colunas)
        p.colisor((vao, a - 2 * recuo, alta), (0, 0, base - alta))
    else:
        _saia(p, l, a, g, base, alta, recuo)
    if p.rustico and base * 0.82 - g * 0.6 - alta > 0.1:
        # travessa em H perto do chão
        z, e = base * 0.18, g * 0.6
        x, y = l / 2 - recuo - g / 2, a - 2 * recuo - 2 * g
        for s, lado in ((-1, "esquerdo"), (1, "direito")):
            p.bloco(f"pé de ligação {lado}", (e, y, e), (s * x, 0, z))
        p.bloco("travessa de baixo", (2 * x - e, e, e), (0, 0, z))


def cadeira(p, v):
    l, a, s, enc, g = v["largura"], v["profundidade"], v["altura_do_assento"], v["altura_do_encosto"], v["grossura_das_pernas"]
    t = 0.045 if p.rustico else 0.028
    if p.rustico:
        g *= 1.25
    g = min(g, l / 5, a / 5)
    mole = 0.05 if v["_tecido"] else 0.0
    base = s - t - mole
    p.tabuas("assento", (l, a, t), (0, 0, base), eixo="x", largura=0.11)
    if mole:
        p.por("almofada", "almofada do assento", (l - 0.03, a - 0.03, mole), (0, 0, base + t), "tecido")
    p.colisor((l, a, s), (0, 0, 0))
    _pernas(p, v, base, l, a, g)
    _saia(p, l, a, g, base, min(0.06, base * 0.3))
    if p.rustico and base * 0.35 > g * 0.6 + 0.02:
        for sx, lado in ((-1, "esquerda"), (1, "direita")):
            p.bloco(f"trava {lado}", (g * 0.6, a - 2 * g, g * 0.6), (sx * (l / 2 - g / 2), 0, base * 0.35))
    # encosto: dois montantes por cima do assento e o miolo entre eles
    y, z = a / 2 - g / 2, base + t
    alto = enc + mole
    for sx, lado in ((-1, "esquerdo"), (1, "direito")):
        p.bloco(f"montante {lado}", (g, g, alto), (sx * (l / 2 - g / 2), y, z))
    vao = l - 2 * g
    p.colisor((l, g, alto), (0, y, z))
    if mole:
        p.partes[[x["nome"] for x in p.partes].index("almofada do assento")].update(
            tam=(l - 0.03, a - g - 0.015, mole), pos=(0, -(g + 0.015) / 2 + 0.0075, base + t)
        )
    if v["_tecido"]:
        p.por("almofada", "almofada do encosto", (vao, min(g, 0.05), alto * 0.62), (0, y, z + alto * 0.36), "tecido")
        p.bloco("travessa do encosto", (vao, g * 0.5, alto * 0.05), (0, y, z + alto * 0.31))
    elif p.rustico:
        faixa = min(0.08, alto * 0.2)
        n = max(2, round(vao / 0.1))
        largo = vao / n
        for k in range(n):
            p.bloco(f"ripa {k + 1}", (largo * 0.72, g * 0.35, alto - 2 * faixa), (-vao / 2 + (k + 0.5) * largo, y, z + faixa))
        p.bloco("travessa de baixo do encosto", (vao, g * 0.6, faixa), (0, y, z))
        p.bloco("travessa de cima do encosto", (vao, g * 0.6, faixa), (0, y, z + alto - faixa))
    elif p.moderno:
        p.bloco("encosto", (vao, 0.018, alto * 0.55), (0, y, z + alto * 0.45))
    else:
        n = max(2, min(8, round(alto / 0.17)))
        passo = alto / n
        for k in range(n):
            p.bloco(f"ripa {k + 1}", (vao, g * 0.45, passo * 0.55), (0, y, z + k * passo + passo * 0.45))


def banco(p, v):
    l, a, h, g = v["largura"], v["profundidade"], v["altura"], v["grossura_das_pernas"]
    t = 0.06 if p.rustico else 0.032
    mole = 0.05 if v["_tecido"] else 0.0
    base = h - t - mole
    p.tabuas("assento", (l, a, t), (0, 0, base), largura=0.12)
    if mole:
        p.por("almofada", "almofada", (l - 0.02, a - 0.02, mole), (0, 0, base + t), "tecido")
    p.colisor((l, a, t + mole), (0, 0, base))
    if p.rustico and l > 0.6:
        # duas pranchas de pé e uma travessa que as prende
        e = min(0.06, l / 8)
        x = l / 2 - max(0.12, l * 0.12)
        for s, lado in ((-1, "esquerdo"), (1, "direito")):
            p.bloco(f"pé {lado}", (e, a * 0.82, base), (s * x, 0, 0))
            p.colisor((e, a * 0.82, base), (s * x, 0, 0))
        p.bloco("travessa", (2 * x - e, 0.04, min(0.1, base * 0.35)), (0, 0, base * 0.45))
        return
    g = min(g, l / 5, a / 4)
    _pernas(p, v, base, l, a, g, 0.012)
    _saia(p, l, a, g, base, min(0.06, base * 0.3), 0.012)


def estante(p, v):
    l, a, h, n = v["largura"], v["profundidade"], v["altura"], v["prateleiras"]
    sobra = 0.02 if p.rustico else 0.008
    metal = v["_material"] == "metal"
    e = 0.035 if p.rustico else 0.022
    pe = min(0.08, h * 0.08)
    fina = 0.02 if metal else e
    passo = (h - pe - fina) / (n - 1)
    if metal or p.moderno:
        g = min(0.035, l / 8, a / 5)
        for sx, nx in ((-1, "esquerdo"), (1, "direito")):
            for sy, ny in ((-1, "da frente"), (1, "de trás")):
                p.bloco(f"montante {ny} {nx}", (g, g, h), (sx * (l / 2 - g / 2), sy * (a / 2 - g / 2), 0), "metal" if p.moderno else "corpo")
        for k in range(n):
            # a de cima fica um dedo abaixo da ponta dos montantes
            z = pe + k * passo - (0.012 if k == n - 1 else 0)
            p.bloco(f"prateleira {k + 1}", (l - 0.006, a - 0.006, fina), (0, 0, z), prateleira=True)
        # travas atrás
        for k in (0, n - 2) if n > 2 else (0,):
            z = pe + k * passo + fina
            alto = passo - fina - (0.012 if k == n - 2 else 0)
            _xis(p, f"trava {k + 1}", l - 2 * g, alto, a / 2 - g / 2, z)
    else:
        # a de cima passa um dedo do corpo, dentro da medida pedida
        topo_l, topo_a = l, a
        l, a = l - 2 * sobra, a - sobra
        for s, lado in ((-1, "esquerda"), (1, "direita")):
            p.bloco(f"lateral {lado}", (e, a, h - e), (s * (l / 2 - e / 2), 0, 0))
        fundo = 0.012
        p.tabuas("fundo", (l - 2 * e, fundo, h - e - pe), (0, a / 2 - fundo / 2, pe), eixo="x", largura=0.18)
        p.bloco("rodapé", (l - 2 * e, e * 0.8, pe), (0, -a / 2 + e * 0.4 + 0.015, 0))
        for k in range(n):
            z = pe + k * passo
            if k == n - 1:
                p.bloco(f"prateleira {n}", (topo_l, topo_a, e), (0, -sobra / 2, h - e), prateleira=True)
            else:
                p.bloco(f"prateleira {k + 1}", (l - 2 * e, a - fundo, e), (0, -fundo / 2, z), prateleira=True)
    p.colisor((v["largura"], v["profundidade"], h), (0, 0, 0))


def _xis(p, nome, l, alto, y, z):
    """Duas barras em X num vão de `l` por `alto`, uma na frente da outra."""
    giro = atan_graus(alto, l)
    comprida = sqrt(l * l + alto * alto) - 0.012
    for s, fundo in ((-1, 0), (1, 0.006)):
        p.bloco(
            f"{nome} {'direita' if s < 0 else 'esquerda'}", (comprida, 0.006, 0.02), (0, y + fundo, z + alto / 2 - 0.01),
            "metal", (0, s * giro, 0),
        )


def atan_graus(y, x):
    from math import atan2, degrees

    return degrees(atan2(y, x))


def porta(p, v):
    l, h, e = v["largura"], v["altura"], v["grossura"]
    b = 0.12 if p.rustico else 0.08
    fundo = e + 0.05
    for s, lado in ((-1, "esquerdo"), (1, "direito")):
        p.bloco(f"batente {lado}", (b, fundo, h + 0.004), (s * (l / 2 + b / 2), 0, 0), "detalhe")
    p.bloco("batente de cima", (l + 2 * b, fundo, b), (0, 0, h + 0.004), "detalhe")
    folhas = v["folhas"]
    lf = l / folhas
    for f in range(folhas):
        x = -l / 2 + (f + 0.5) * lf
        nome = f" {f + 1}" if folhas > 1 else ""
        # a maçaneta fica do lado que abre
        abre = 1 if f == 0 else -1
        if p.rustico:
            p.tabuas(f"folha{nome}", (lf, e, h), (x, 0, 0), eixo="x", largura=0.14)
            for k, z in enumerate((h * 0.14, h * 0.5, h * 0.82)):
                p.bloco(f"faixa{nome} {k + 1}", (lf * 0.86, 0.008, 0.055), (x - abre * lf * 0.07, -e / 2 - 0.004, z), "metal")
                for c in range(3):
                    p.cilindro(f"cravo{nome} {k + 1}.{c + 1}", 0.013, 0.012, (x - abre * lf * 0.07 + (c - 1) * lf * 0.32, -e / 2 - 0.014, z + 0.0215), "metal", (90, 0, 0), lados=8)
            p.bloco(f"puxador{nome}", (0.03, 0.035, 0.2), (x + abre * (lf / 2 - 0.09), -e / 2 - 0.0175, h * 0.5 - 0.22), "metal")
        elif p.moderno:
            p.bloco(f"folha{nome}", (lf - 0.006, e, h), (x, 0, 0))
            p.bloco(f"barra{nome}", (0.022, 0.03, h * 0.4), (x + abre * (lf / 2 - 0.1), -e / 2 - 0.015, h * 0.32), "metal")
        else:
            q_, meio = min(0.11, lf * 0.16), h * 0.46
            for s, lado in ((-1, "esquerdo"), (1, "direito")):
                p.bloco(f"montante{nome} {lado}", (q_ - 0.002, e, h), (x + s * (lf / 2 - q_ / 2), 0, 0))
            vao = lf - 2 * q_
            for k, (z, alto) in enumerate(((0, q_ * 1.5), (meio, q_), (h - q_, q_))):
                p.bloco(f"travessa{nome} {k + 1}", (vao, e, alto), (x, 0, z))
            p.bloco(f"almofada{nome} de baixo", (vao, e * 0.45, meio - q_ * 1.5), (x, 0, q_ * 1.5))
            p.bloco(f"almofada{nome} de cima", (vao, e * 0.45, h - 2 * q_ - meio), (x, 0, meio + q_))
            mx, mz = x + abre * (lf / 2 - q_ / 2), min(1.05, h * 0.5)
            p.bloco(f"espelho{nome}", (0.045, 0.006, 0.18), (mx, -e / 2 - 0.003, mz - 0.09), "metal")
            p.cilindro(f"maçaneta{nome}", 0.025, 0.05, (mx, -e / 2 - 0.031, mz - 0.025), "metal", (90, 0, 0))
    p.colisor((l + 2 * b, fundo, h + b), (0, 0, 0))


def caixa(p, v):
    l, a, h = v["largura"], v["profundidade"], v["altura"]
    g = min(0.09, min(l, a, h) * 0.14)
    d = g * 0.28
    p.colisor((l, a, h), (0, 0, 0))
    if p.moderno:
        tampa = min(0.05, h * 0.15)
        p.bloco("corpo", (l - 0.01, a - 0.01, h - tampa), (0, 0, 0))
        p.bloco("tampa", (l, a, tampa), (0, 0, h - tampa), "detalhe")
        return
    # miolo de tábuas, recuado, e a moldura por fora
    li, ai, hi = l - 2 * d, a - 2 * d, h - 2 * d
    largura = max(0.08, hi / 6)
    p.tabuas("tábua", (li, ai, hi), (0, 0, d), eixo="z", largura=largura)
    for sx, nx in ((-1, "esquerda"), (1, "direita")):
        for sy, ny in ((-1, "da frente"), (1, "de trás")):
            p.bloco(f"quina {ny} {nx}", (g, g, h), (sx * (l / 2 - g / 2), sy * (a / 2 - g / 2), 0), "detalhe")
    for z, nz in ((0, "de baixo"), (h - g, "de cima")):
        for s, n in ((-1, "da frente"), (1, "de trás")):
            p.bloco(f"moldura {nz} {n}", (l - 2 * g, g, g), (0, s * (a / 2 - g / 2), z), "detalhe")
        for s, n in ((-1, "esquerda"), (1, "direita")):
            p.bloco(f"moldura {nz} {n}", (g, a - 2 * g, g), (s * (l / 2 - g / 2), 0, z), "detalhe")
    # travessa inclinada nas quatro faces
    alto = h - 2 * g
    for s, n in ((-1, "da frente"), (1, "de trás")):
        vao = l - 2 * g
        p.bloco(f"escora {n}", (_escora(vao, alto, g * 0.8), d * 0.8, g * 0.8), (0, s * (ai / 2 + d * 0.4), h / 2 - g * 0.4), "detalhe", (0, s * atan_graus(alto, vao), 0))
    for s, n in ((-1, "esquerda"), (1, "direita")):
        vao = a - 2 * g
        p.bloco(f"escora {n}", (d * 0.8, _escora(vao, alto, g * 0.8), g * 0.8), (s * (li / 2 + d * 0.4), 0, h / 2 - g * 0.4), "detalhe", (s * atan_graus(alto, vao), 0, 0))


def _escora(vao, alto, g):
    """Comprimento da barra inclinada cujas quinas ficam dentro do vão."""
    c = sqrt(vao * vao + alto * alto)
    return max(c - g * max(alto / vao, vao / alto) * 1.25, c * 0.5)


def armario(p, v):
    l, a, h, np, ng = v["largura"], v["profundidade"], v["altura"], v["portas"], v["gavetas"]
    pe = min(0.1, h * 0.08)
    sobra = 0 if p.moderno else 0.025
    l, a = l - 2 * sobra, a - sobra
    topo = 0.05 if p.rustico else 0.03
    miolo = h - pe - topo
    frente = -a / 2 + 0.022
    ac = a - 0.022
    p.bloco("corpo", (l, ac, miolo), (0, 0.011, pe))
    p.bloco("topo", (l + 2 * sobra, a + sobra, topo), (0, -sobra / 2, h - topo), "corpo" if p.moderno else "detalhe")
    if p.moderno:
        p.bloco("rodapé", (l - 0.06, a - 0.08, pe), (0, 0.02, 0), "detalhe")
    else:
        for sx, nx in ((-1, "esquerdo"), (1, "direito")):
            for sy, ny in ((-1, "da frente"), (1, "de trás")):
                t = 0.08
                p.bloco(f"pé {ny} {nx}", (t, t, pe), (sx * (l / 2 - t / 2 - 0.01), sy * (a / 2 - t / 2 - 0.03), 0), "detalhe")
    alto_g = min(0.2 * ceil(ng / 2), miolo * (0.45 if np else 1)) if ng else 0
    if ng:
        _gavetas(p, ng, l, frente, pe, pe + alto_g if np else pe + miolo, 2 if l >= 0.7 else 1)
    if np:
        z0, alto, lp = pe + alto_g, miolo - alto_g, l / np
        for k in range(np):
            x = -l / 2 + (k + 0.5) * lp
            t = (lp - 0.006, 0.02, alto - 0.008)
            p.bloco(f"porta {k + 1}", t, (x, frente - 0.01, z0 + 0.004), porta=True)
            b = min(0.07, lp * 0.18)
            if not p.moderno:
                # moldura em volta da porta
                for s, n in ((-1, "esquerda"), (1, "direita")):
                    p.bloco(f"moldura {k + 1} {n}", (b, 0.012, t[2]), (x + s * (t[0] / 2 - b / 2), frente - 0.026, z0 + 0.004), "detalhe")
                for z, n in ((z0 + 0.004, "de baixo"), (z0 + 0.004 + t[2] - b, "de cima")):
                    p.bloco(f"moldura {k + 1} {n}", (t[0] - 2 * b, 0.012, b), (x, frente - 0.026, z), "detalhe")
            # portas em pares abrem para lados opostos
            abre = 1 if k % 2 == 0 and k < np - 1 or np == 1 else -1
            _puxador(p, f"puxador da porta {k + 1}", (x + abre * (lp / 2 - 0.003 - b / 2), frente - (0.02 if p.moderno else 0.032), z0 + alto * 0.5), False)
    p.colisor((l, a, h), (0, 0, 0))


def cama(p, v):
    l, c, h, cab = v["largura"], v["comprimento"], v["altura"], v["altura_da_cabeceira"]
    g = 0.09 if p.rustico else 0.06
    e = 0.05 if p.rustico else 0.035
    colchao = min(0.2, h * 0.45)
    estrado = h - colchao
    lado = min(0.18, estrado * 0.6)
    # cabeceira em +Y
    y1, y0 = c / 2 - g / 2, -c / 2 + g / 2
    pes = estrado + 0.1
    if cab < estrado + 0.12:
        cab = estrado + 0.12
        p.avisos.append(f"a cabeceira precisa passar do colchão: ficou com {numero(cab)} m")
    for s, n in ((-1, "esquerdo"), (1, "direito")):
        x = s * (l / 2 - g / 2)
        p.bloco(f"pé da cabeceira {n}", (g, g, cab), (x, y1, 0))
        p.bloco(f"pé da frente {n}", (g, g, estrado if p.moderno else pes), (x, y0, 0))
        p.bloco(f"lateral {n}", (e, c - 2 * g, lado), (s * (l / 2 - g / 2), 0, estrado - lado))
    vao = l - 2 * g
    p.tabuas("cabeceira", (vao, e, cab - estrado + lado - 0.03), (0, y1, estrado - lado), eixo="x" if p.rustico else "z", largura=0.16)
    p.bloco("frente", (vao, e, lado if p.moderno else lado + 0.07), (0, y0, estrado - lado))
    p.bloco("estrado", (l - g - e, c - 2 * g, 0.02), (0, 0, estrado - 0.02), "detalhe")
    lc, cc = l - g - e - 0.012, c - 2 * g - 0.01
    p.por("almofada", "colchão", (lc, cc, colchao), (0, 0, estrado), "lencol")
    comp = cc * 0.68
    p.por("almofada", "colcha", (lc + 0.012, comp, colchao * 0.72), (0, -cc / 2 + comp / 2 - 0.002, h - colchao * 0.72 + 0.018), "tecido")
    n = 2 if l >= 1.2 else 1
    for k in range(n):
        lt = min(0.6, lc / n - 0.06)
        p.por("almofada", f"travesseiro {k + 1}", (lt, min(0.38, cc * 0.22), 0.11), ((k - (n - 1) / 2) * lc / n, cc / 2 - min(0.38, cc * 0.22) / 2 - 0.03, h - 0.012), "lencol")
    p.colisor((l, c, h), (0, 0, 0))
    p.colisor((l, g, cab), (0, y1, 0))


def cerca(p, v):
    c, h = v["comprimento"], v["altura"]
    g = 0.11 if p.rustico else 0.08
    metal = v["_material"] == "metal"
    if metal:
        g = 0.05
    vaos = max(1, round(c / 2.0))
    passo = (c - g) / vaos
    for k in range(vaos + 1):
        x = -c / 2 + g / 2 + k * passo
        if p.rustico and not metal:
            p.cilindro(f"mourão {k + 1}", g / 2, h, (x, 0, 0), lados=10)
        else:
            p.bloco(f"mourão {k + 1}", (g, g, h), (x, 0, 0))
    p.colisor((c, g, h), (0, 0, 0))
    for k in range(vaos):
        x = -c / 2 + g / 2 + (k + 0.5) * passo
        # no mourão redondo as varas entram um pouco, para não sobrar fresta
        vao = passo - g + (g * 0.3 if p.rustico and not metal else 0)
        if p.rustico and not metal:
            for i, f in enumerate((0.22, 0.52, 0.82)):
                p.cilindro(f"vara {k + 1}.{i + 1}", g * 0.34, vao, (x, 0, h * f - vao / 2), giro=(0, 90, 0), lados=8)
            continue
        if p.moderno and not metal:
            n = max(2, round(h / 0.16))
            alto = (h - 0.06) / n
            for i in range(n):
                p.bloco(f"régua {k + 1}.{i + 1}", (vao, 0.025, alto * 0.82), (x, 0, 0.05 + i * alto))
            continue
        e, r = (0.02, 0.03) if metal else (0.03, 0.07)
        for i, f in enumerate((0.2, 0.75)):
            p.bloco(f"travessa {k + 1}.{i + 1}", (vao, e, r), (x, 0, h * f), "corpo" if metal else "detalhe")
        larga = 0.018 if metal else 0.085
        n = max(1, round(vao / (0.12 if metal else 0.15)))
        for i in range(n):
            ex = x - vao / 2 + (i + 0.5) * vao / n
            alto = h * 0.96 - 0.05
            if metal:
                p.bloco(f"barra {k + 1}.{i + 1}", (larga, larga, alto), (ex, -e / 2 - larga / 2, 0.05))
            else:
                p.bloco(f"estaca {k + 1}.{i + 1}", (larga, 0.02, alto), (ex, -e / 2 - 0.01, 0.05), ponta=0.05)


def janela(p, v):
    l, h, n = v["largura"], v["altura"], v["vidros"]
    b = 0.11 if p.rustico else 0.035 if p.moderno else 0.065
    e = 0.13 if p.rustico else 0.07 if p.moderno else 0.1
    t = 0.05 if p.rustico else 0.016 if p.moderno else 0.032
    peitoril = 0.09 if p.rustico else 0.02 if p.moderno else 0.04
    peitoril = min(peitoril, h * 0.1)
    cols, lins = _grade(n, l / h)
    alto = h - peitoril
    inteira = l
    p.bloco("peitoril", (l, e + (0.01 if p.moderno else 0.08), peitoril), (0, -0.005 if p.moderno else -0.03, 0), "detalhe")
    l -= min(0.02 if p.moderno else 0.1, l * 0.15)
    b = min(b, l * 0.15, h * 0.12)
    for s, lado in ((-1, "esquerdo"), (1, "direito")):
        p.bloco(f"moldura {lado}", (b, e, alto - (b if p.rustico else 0)), (s * (l / 2 - b / 2), 0, peitoril))
    li, hi = l - 2 * b, alto - 2 * b
    for z, nome in ((peitoril, "de baixo"), (h - b, "de cima")):
        if p.rustico and z > peitoril:
            continue
        p.bloco(f"moldura {nome}", (li, e, b), (0, 0, z))
    if p.rustico:
        # verga: uma viga que passa dos lados, e chapas de ferro nos cantos
        p.bloco("verga", (inteira, e + 0.05, b), (0, -0.015, h - b), "detalhe")
        chapa = min(0.05, b * 0.45)
        for s, lado in ((-1, "esquerda"), (1, "direita")):
            for z, nome in ((peitoril + 0.012, "de baixo"), (h - b - chapa * 2.6 - 0.012, "de cima")):
                p.bloco(f"chapa {lado} {nome}", (chapa, 0.006, chapa * 2.6), (s * (l / 2 - b / 2), -e / 2 - 0.003, z), "metal")
    # em janela pequena com muitos vidros, travessas mais finas
    t = min(t, li / cols * 0.3, hi / lins * 0.3)
    lv, hv = (li - (cols - 1) * t) / cols, (hi - (lins - 1) * t) / lins
    z0 = peitoril + b
    for i in range(1, cols):
        p.bloco(f"travessa em pé {i}", (t, 0.04, hi), (-li / 2 + i * lv + (i - 0.5) * t, 0, z0))
    for j in range(lins):
        for i in range(cols):
            x, z = -li / 2 + i * (lv + t) + lv / 2, z0 + j * (hv + t)
            p.bloco(f"vidro {j * cols + i + 1}", (lv, 0.006, hv), (x, 0, z), "vidro", liso=True)
            if j:
                p.bloco(f"travessa deitada {j}.{i + 1}", (lv, 0.034, t), (x, 0, z - t))
    p.colisor((l, e, h), (0, 0, 0))


def _grade(n, razao):
    """(colunas, linhas) com exatamente `n` vidros, o mais perto de quadrados."""
    pares = [(c, n // c) for c in range(1, n + 1) if n % c == 0]
    return min(pares, key=lambda cl: (abs((razao / cl[0] * cl[1]) - 1) if razao / cl[0] * cl[1] >= 1 else abs(cl[0] / cl[1] / razao - 1), cl[0]))


def escada(p, v):
    n, l, dh, dp = v["degraus"], v["largura"], v["altura_do_degrau"], v["profundidade_do_degrau"]
    fundo = n * dp
    y0 = -fundo / 2
    macica = v["_material"] == "pedra"
    e = min(0.08, dh * 0.6) if p.rustico else 0.035
    for k in range(n):
        y, topo = y0 + (k + 0.5) * dp, (k + 1) * dh
        if macica:
            # cada degrau é uma laje sobre a base, com a borda um pouco para fora
            laje = min(0.11 if p.rustico else 0.035 if p.moderno else 0.06, dh * (0.6 if p.rustico else 0.4))
            # no rústico as lajes têm larguras diferentes; a primeira dá a medida pedida
            menos = (0.0, 0.05, 0.02, 0.07, 0.03)[k % 5] * min(1, l) if p.rustico else 0
            lado = (0, 1, -1)[k % 3] * menos / 2
            p.bloco(f"base {k + 1}", (l - 0.1 if p.rustico else l - 0.04, dp, topo - laje), (0, y, 0))
            p.bloco(f"degrau {k + 1}", (l - menos, dp + 0.025, laje), (lado, y - 0.0125, topo - laje), "detalhe", degrau=True)
        else:
            p.bloco(f"degrau {k + 1}", (l, dp + 0.02, e), (0, y - 0.01, topo - e), degrau=True)
            if p.estilo == "simples":
                p.bloco(f"espelho {k + 1}", (l - 0.1, 0.018, dh - e), (0, y0 + k * dp + 0.012, k * dh), "detalhe")
        p.colisor((l, dp, topo), (0, y, 0))
    if not macica and p.rustico:
        _toras(p, n, l, dh, dp, e, y0)
    elif not macica:
        # duas vigas inclinadas por baixo, com o dente de cada degrau
        s = 0.05
        for lado, nome in ((-1, "esquerda"), (1, "direita")):
            dentes = []
            for k in range(n):
                dentes += [(y0 + k * dp + 0.022, (k + 1) * dh - e), (y0 + (k + 1) * dp + (0.022 if k < n - 1 else 0), (k + 1) * dh - e)]
            y1, z1 = dentes[-1]
            grossa = min(0.24, z1 * 0.6)
            baixo = [(y1, max(z1 - grossa - dh * 0.3, 0.0)), (min(y0 + 0.022 + dp * 1.1, y1 - 0.01), 0.0), (y0 + 0.022, 0.0)]
            # sentido anti-horário em (y, z): por baixo, da frente para trás, e volta pelos dentes
            contorno = list(reversed(baixo)) + list(reversed(dentes))
            p.prisma(f"viga {nome}", _sem_repetidos(contorno), s, lado * (l / 2 - s / 2 - 0.02), "detalhe")
    if v["corrimao"]:
        giro = atan_graus(dh, dp)
        g, alto = 0.045, 0.9
        lados = ((1, "direito"),) if v["corrimao"] == 1 else ((-1, "esquerdo"), (1, "direito"))
        for s, nome in lados:
            x = s * (l / 2 - g / 2 - 0.004)
            for k in sorted({0, n - 1, *range(0, n, 3)}):
                p.bloco(f"balaústre {nome} {k + 1}", (g * 0.8, g * 0.8, alto), (x, y0 + (k + 0.5) * dp, (k + 1) * dh))
            comp = sqrt(((n - 1) * dp) ** 2 + ((n - 1) * dh) ** 2) + 0.2
            zc = dh * (n + 1) / 2 + alto
            p.bloco(f"corrimão {nome}", (g, comp, g), (x, 0, zc - g / 2), "detalhe", (giro, 0, 0))


def _toras(p, n, l, dh, dp, e, y0):
    """Escada rústica: pranchas grossas sobre duas toras inclinadas, com esteios nas pontas."""
    r = min(0.07, dh * 0.4, l * 0.1)
    inclina = radians(atan_graus(dh, dp))
    for s, lado in ((-1, "esquerda"), (1, "direita")):
        x = s * (l / 2 - r - 0.06 * min(1, l))
        # o eixo passa um pouco abaixo do meio de cada prancha: ela assenta na tora
        eixo = lambda y: (y - y0) / dp * dh + dh / 2 - e - r * 0.6 / cos(inclina)  # noqa: E731
        y1 = y0 + (n - 0.5) * dp
        # começa onde a ponta da tora ainda não entra no chão
        baixo = r * cos(inclina) + 0.001
        ya = y0 + dp * 0.5
        while eixo(ya) < baixo and ya < y1:
            ya += dp * 0.02
        comp = (y1 - ya) / cos(inclina)
        if comp > 0.05:
            meio = (ya + y1) / 2
            p.cilindro(f"tora {lado}", r, comp, (x, meio, eixo(meio) - comp / 2), "detalhe", (-(90 - atan_graus(dh, dp)), 0, 0), lados=10)
        # as pranchas que a tora não alcança, e a última, têm esteio até o chão
        for k in range(n):
            y = y0 + (k + 0.5) * dp
            if y < ya + dp * 0.3 or k == n - 1:
                p.cilindro(f"esteio {lado} {k + 1}", r * 0.8, (k + 1) * dh - e, (x, y + (dp * 0.2 if k == n - 1 else 0), 0), lados=10)


def _sem_repetidos(pts):
    r = []
    for a in pts:
        if not r or abs(a[0] - r[-1][0]) + abs(a[1] - r[-1][1]) > 1e-5:
            r.append(a)
    return r


def barril(p, v):
    d, h, n = v["diametro"], v["altura"], v["aros"]
    r1 = d / 2
    # rústico: mais bojudo, tábuas largas e desiguais; moderno: quase reto, tábuas finas
    r0 = r1 * {"simples": 0.84, "rustico": 0.74, "moderno": 0.95}[p.estilo]

    def raio(z):
        t = 2 * z / h - 1
        return r0 + (r1 - r0) * (1 - t * t)

    passos = 6
    perfil = [(raio(h * k / passos), h * k / passos) for k in range(passos + 1)]
    aduelas = max(10, round(2 * pi * r1 / {"simples": 0.11, "rustico": 0.155, "moderno": 0.075}[p.estilo]))
    # a parede sobe um pouco além da tampa
    funda = min(0.035, h * 0.06)
    p.torno("aduelas", perfil, (0, 0, 0), lados=aduelas, aduelas=True, tampa=funda, irregular=0.006 if p.rustico else 0.0)
    for z, nome in ((funda, "fundo"), (h - funda - 0.012, "tampa")):
        p.cilindro(nome, raio(z) - 0.012, 0.012, (0, 0, z), "detalhe", lados=aduelas)
    larga = min({"simples": 0.045, "rustico": 0.065, "moderno": 0.026}[p.estilo], h * 0.07)
    fora = 0.008 if p.rustico else 0.006
    if n:
        lugares = [0.1 + 0.8 * k / (n - 1) for k in range(n)] if n > 1 else [0.5]
        for k, f in enumerate(lugares):
            z = h * f - larga / 2
            p.torno(
                f"aro {k + 1}", [(raio(z) + fora, 0), (raio(z + larga) + fora, larga)], (0, 0, z), "metal",
                lados=aduelas * 2, faixa=0.01,
            )
            if p.rustico:
                # rebite onde a fita do aro se fecha
                p.cilindro(f"rebite {k + 1}", 0.011, 0.014, (0, -(raio(h * f) + fora + 0.003), h * f - 0.007), "metal", (90, 0, 0), lados=8)
    # caixa inscrita e outra virada: oito lados, sem quina para fora
    for a in (0, 1):
        t = (d * 0.92, d * 0.4, h) if a else (d * 0.4, d * 0.92, h)
        p.colisor(t, (0, 0, 0))
    p.colisor((d * 0.72, d * 0.72, h), (0, 0, 0))


def poste(p, v):
    h, g, n = v["altura"], v["grossura"], v["lampadas"]
    p.colisor((g * 2, g * 2, h), (0, 0, 0))
    lam = min(0.34, h * 0.12)
    madeira = v["_material"] == "madeira"
    if n == 0:
        if madeira:
            p.bloco("poste", (g, g, h), (0, 0, 0))
        else:
            p.torno("poste", [(g, 0), (g, 0.12), (g / 2, 0.22), (g / 2, h)], (0, 0, 0))
        return
    braco = 0.0 if n == 1 and not (madeira or p.moderno) else max(0.35, g * 2 + 0.2)
    topo = h - lam if braco == 0 else h
    if madeira:
        p.bloco("base", (g * 2, g * 2, 0.1), (0, 0, 0), "detalhe")
        p.bloco("poste", (g, g, topo - 0.1), (0, 0, 0.1))
    elif p.moderno:
        p.cilindro("base", g, 0.03, (0, 0, 0), "detalhe")
        p.cilindro("poste", g / 2, topo - 0.03, (0, 0, 0.03), topo=g * 0.4)
    else:
        p.torno(
            "poste",
            [(g * 1.3, 0), (g * 1.3, 0.08), (g * 0.95, 0.12), (g * 0.8, 0.45), (g * 0.95, 0.5), (g * 0.5, 0.58), (g * 0.42, topo - 0.12), (g * 0.7, topo - 0.09), (g * 0.7, topo - 0.05), (g * 0.42, topo)],
            (0, 0, 0),
        )
    if braco == 0:
        _lanterna(p, "lanterna", (0, 0, topo), lam, p.moderno)
        return
    for k in range(n):
        s = 1 if k == 0 else -1
        z, e = h - 0.12, g * 0.5
        p.bloco(f"braço {k + 1}", (braco - g * 0.4, e, e), (s * (g * 0.4 + (braco - g * 0.4) / 2), 0, z), "corpo" if madeira else "detalhe")
        if madeira and not p.moderno:
            # mão-francesa entre o poste e o braço
            c = braco * 0.62
            p.bloco(f"escora {k + 1}", (c, e * 0.7, e * 0.7), (s * (g / 2 + c * 0.33), 0, z - c * 0.35 - e * 0.35), "detalhe", (0, -s * 45, 0))
        x = s * (braco - 0.06)
        p.cilindro(f"gancho {k + 1}", 0.01, 0.05, (x, 0, z - 0.05), "metal", lados=8)
        _lanterna(p, f"lanterna {k + 1}", (x, 0, z - 0.05 - lam), lam, p.moderno)


def _lanterna(p, nome, pos, h, reta):
    """Base, vidro aceso e chapéu, da altura `h`. `pos` é o meio de baixo."""
    x, y, z = pos
    r = h * 0.32
    p.cilindro(f"{nome}: base", r * 0.75, h * 0.1, (x, y, z), "metal", lados=8)
    p.cilindro(f"{nome}: vidro", r * 0.7, h * 0.6, (x, y, z + h * 0.1), "luz", topo=r * (0.7 if reta else 0.92), lados=8)
    p.cilindro(f"{nome}: chapéu", r * 1.12, h * 0.3, (x, y, z + h * 0.7), "metal", topo=r * (1.05 if reta else 0.22), lados=8)


def placa(p, v):
    l, hp, h, n = v["largura"], v["altura_do_painel"], v["altura"], v["postes"]
    g = 0.1 if p.rustico else 0.07
    if hp > h - 0.3:
        hp = h - 0.3
        p.avisos.append(f"o painel não cabia na altura: ficou com {numero(hp)} m")
    e = 0.04 if p.rustico else 0.028
    if n == 2 and l < 0.5:
        n = 1
        p.avisos.append("a placa é estreita: ficou com um poste só")
    xs = [0] if n == 1 else [-(l / 2 - g * 1.2), l / 2 - g * 1.2]
    for k, x in enumerate(xs):
        if p.moderno:
            p.cilindro(f"poste {k + 1}", g / 2, h, (x, 0, 0), "metal")
        else:
            p.bloco(f"poste {k + 1}", (g, g, h), (x, 0, 0), "detalhe", ponta=0.03)
        p.colisor((g, g, h), (x, 0, 0))
    y, z = -g / 2 - e / 2, h - hp - (0.08 if p.rustico else 0.04)
    p.tabuas("painel", (l, e, hp), (0, y, z), eixo="z", largura=0.16)
    p.colisor((l, e, hp), (0, y, z))
    if not p.moderno:
        b = min(0.05, hp * 0.12, l * 0.1)
        if not p.rustico:
            for zz, nome in ((z, "de baixo"), (z + hp - b, "de cima")):
                p.bloco(f"moldura {nome}", (l, 0.014, b), (0, y - e / 2 - 0.007, zz), "detalhe")
            for s, nome in ((-1, "esquerda"), (1, "direita")):
                p.bloco(f"moldura {nome}", (b, 0.014, hp - 2 * b), (s * (l / 2 - b / 2), y - e / 2 - 0.007, z + b), "detalhe")
        for k, x in enumerate(xs):
            for j, f in enumerate((0.25, 0.75)):
                p.cilindro(f"cravo {k + 1}.{j + 1}", 0.012, 0.01, (x, y - e / 2 - 0.005, z + hp * f - 0.005), "metal", (90, 0, 0), lados=8)


# nome: (quem monta, palavras que a pessoa usa, material comum, medidas)
RECEITAS = {
    "mesa": (mesa, ["mesa", "mesinha", "escrivaninha", "bancada"], "madeira", [
        m("largura", 0.4, 1.4, 5.0, "de um lado a outro do tampo"),
        m("profundidade", 0.3, 0.8, 3.0, "da frente ao fundo do tampo"),
        m("altura", 0.25, 0.75, 1.8, "do chão ao tampo; pernas mais altas = altura maior"),
        m("grossura_das_pernas", 0.03, 0.07, 0.25, "de cada perna"),
        q("gavetas", 0, 0, 12, "gavetas na frente"),
    ]),
    "cadeira": (cadeira, ["cadeira", "cadeirinha", "trono"], "madeira", [
        m("largura", 0.3, 0.45, 1.2, "do assento"),
        m("profundidade", 0.3, 0.45, 1.0, "do assento"),
        m("altura_do_assento", 0.2, 0.46, 1.1, "do chão ao assento; pernas mais altas = altura_do_assento maior"),
        m("altura_do_encosto", 0.15, 0.48, 1.5, "do assento à ponta do encosto"),
        m("grossura_das_pernas", 0.025, 0.045, 0.12, "de cada perna"),
    ]),
    "banco": (banco, ["banco", "banquinho", "banqueta", "tamborete"], "madeira", [
        m("largura", 0.25, 1.2, 4.0, "do assento"),
        m("profundidade", 0.2, 0.35, 1.0, "do assento"),
        m("altura", 0.15, 0.45, 1.2, "do chão ao assento; pernas mais altas = altura maior"),
        m("grossura_das_pernas", 0.03, 0.06, 0.2, "de cada perna"),
    ]),
    "estante": (estante, ["estante", "prateleira", "prateleiras", "livreiro"], "madeira", [
        m("largura", 0.3, 1.0, 4.0, "de um lado a outro"),
        m("profundidade", 0.15, 0.32, 1.0, "da frente ao fundo"),
        m("altura", 0.4, 1.8, 4.0, "do chão ao alto"),
        q("prateleiras", 2, 5, 12, "prateleiras, contando a de baixo e a de cima"),
    ]),
    "porta": (porta, ["porta", "portao"], "madeira", [
        m("largura", 0.5, 0.9, 4.0, "do vão"),
        m("altura", 1.2, 2.1, 6.0, "do vão"),
        m("grossura", 0.03, 0.05, 0.3, "da folha"),
        q("folhas", 1, 1, 2, "folhas que abrem"),
    ]),
    "caixa": (caixa, ["caixa", "caixote", "engradado", "bau"], "madeira", [
        m("largura", 0.15, 0.8, 4.0, "de um lado a outro"),
        m("profundidade", 0.15, 0.8, 4.0, "da frente ao fundo"),
        m("altura", 0.15, 0.8, 4.0, "do chão ao alto"),
    ]),
    "armario": (armario, ["armario", "guarda-roupa", "guarda roupa", "roupeiro", "comoda", "gaveteiro", "closet"], "madeira", [
        m("largura", 0.4, 1.2, 4.0, "de um lado a outro"),
        m("profundidade", 0.25, 0.55, 1.2, "da frente ao fundo"),
        m("altura", 0.5, 2.0, 3.5, "do chão ao alto"),
        q("portas", 0, 2, 8, "portas"),
        q("gavetas", 0, 0, 8, "gavetas, embaixo das portas"),
    ]),
    "cama": (cama, ["cama", "beliche", "bercinho"], "madeira", [
        m("largura", 0.7, 1.4, 2.4, "solteiro 0,9; casal 1,4 a 1,9"),
        m("comprimento", 1.2, 2.0, 2.6, "da cabeceira aos pés"),
        m("altura", 0.3, 0.5, 1.0, "do chão ao alto do colchão"),
        m("altura_da_cabeceira", 0.45, 1.0, 2.0, "do chão ao alto da cabeceira"),
    ]),
    "cerca": (cerca, ["cerca", "cercado", "grade", "paliçada", "palicada"], "madeira", [
        m("comprimento", 0.6, 3.0, 30.0, "de ponta a ponta"),
        m("altura", 0.3, 1.1, 3.0, "do chão ao alto"),
    ]),
    "janela": (janela, ["janela", "vitro", "vidraca"], "madeira", [
        m("largura", 0.3, 1.1, 4.0, "de um lado a outro"),
        m("altura", 0.3, 1.2, 3.5, "de baixo ao alto"),
        q("vidros", 1, 4, 16, "vidros"),
    ]),
    "escada": (escada, ["escada", "escadaria"], "madeira", [
        q("degraus", 2, 8, 30, "degraus"),
        m("largura", 0.4, 1.0, 6.0, "de um lado a outro"),
        m("altura_do_degrau", 0.08, 0.17, 0.35, "de cada degrau"),
        m("profundidade_do_degrau", 0.18, 0.28, 0.8, "onde se pisa"),
        q("corrimao", 0, 0, 2, "lados com corrimão"),
    ]),
    "barril": (barril, ["barril", "tonel", "pipa"], "madeira", [
        m("diametro", 0.2, 0.62, 2.0, "na parte mais larga"),
        m("altura", 0.25, 0.9, 2.5, "do chão ao alto"),
        q("aros", 0, 4, 8, "aros de metal"),
    ]),
    "poste": (poste, ["poste", "lampiao", "luminaria de rua"], "metal", [
        m("altura", 1.5, 3.2, 10.0, "do chão ao alto"),
        m("grossura", 0.05, 0.12, 0.4, "do poste"),
        q("lampadas", 0, 1, 2, "lâmpadas"),
    ]),
    "placa": (placa, ["placa", "letreiro", "tabuleta"], "madeira", [
        m("largura", 0.3, 1.0, 4.0, "do painel"),
        m("altura_do_painel", 0.2, 0.5, 2.0, "do painel"),
        m("altura", 0.6, 1.6, 4.0, "do chão ao alto"),
        q("postes", 1, 2, 2, "postes"),
    ]),
}

# Receitas em que um tecido tem cor própria.
# Como a peça se chama em inglês, para quando o modelo descreve a coisa.
EM_INGLES = {
    "mesa": ["table", "desk", "workbench"],
    "cadeira": ["chair", "throne"],
    "banco": ["bench", "stool"],
    "estante": ["bookshelf", "bookcase", "shelf", "shelves"],
    "porta": ["door"],
    "caixa": ["box", "crate", "chest"],
    "armario": ["wardrobe", "closet", "cabinet", "cupboard", "dresser"],
    "cama": ["bed"],
    "cerca": ["fence"],
    "janela": ["window"],
    "escada": ["stairs", "staircase", "stairway"],
    "barril": ["barrel", "keg"],
    "poste": ["lamppost", "streetlight", "streetlamp"],
    "placa": ["signpost", "signboard", "sign"],
}

COM_TECIDO = ("cama", "cadeira", "banco")


def catalogo():
    """Para `receitas.json`, que a engine lê sem abrir o Blender."""
    return {
        "estilos": list(ESTILOS),
        "materiais": list(MATERIAIS),
        "receitas": [
            {"nome": n, "palavras": p, "em_ingles": EM_INGLES[n], "material": mat, "tecido": n in COM_TECIDO, "medidas": medidas}
            for n, (_, p, mat, medidas) in RECEITAS.items()
        ],
    }


def medidas_de(receita):
    if receita not in RECEITAS:
        raise ErroOperacao("argumento", f"receita desconhecida: {receita} (há: {', '.join(RECEITAS)})")
    return RECEITAS[receita][3]


def completar(receita, ditas):
    """Medidas prontas e o que precisou ser acertado, em frases."""
    lista = medidas_de(receita)
    sobra = sorted(set(ditas) - {d["nome"] for d in lista})
    if sobra:
        raise ErroOperacao("argumento", f"{receita} não tem {', '.join(sobra)} (tem: {', '.join(d['nome'] for d in lista)})")
    prontas, avisos = {}, []
    for d in lista:
        v = ditas.get(d["nome"])
        if v is None:
            v = d["comum"]
        if isinstance(v, bool) or not isinstance(v, (int, float)) or v != v:
            raise ErroOperacao("argumento", f"{d['nome']} precisa ser um número")
        certo = min(max(v, d["minimo"]), d["maximo"])
        if certo != v:
            avisos.append(f"{d['nome'].replace('_', ' ')}: {numero(v)} não dá, ficou {numero(certo)}")
        prontas[d["nome"]] = int(round(certo)) if d["tipo"] == "quantas" else round(float(certo), 4)
    return prontas, avisos


def numero(v):
    return f"{v:.3f}".rstrip("0").rstrip(".").replace(".", ",")


def mudar(receita, atuais, trocas):
    """`trocas`: [{"medida", "valor"}] ou [{"medida", "fator"}] ou [{"medida", "soma"}]. Uma mudança pedida
    que não muda nada (já está no limite) é erro: a pessoa precisa saber."""
    lista = {d["nome"]: d for d in medidas_de(receita)}
    novas = dict(atuais)
    for t in trocas:
        d = lista.get(t.get("medida"))
        if d is None:
            raise ErroOperacao("argumento", f"{receita} não tem a medida {t.get('medida')} (tem: {', '.join(lista)})")
        antes = novas[d["nome"]]
        if t.get("valor") is not None:
            v = t["valor"]
        elif t.get("soma") is not None:
            v = antes + t["soma"]
        else:
            fator = t.get("fator", 1.0)
            v = antes * fator
            if d["tipo"] == "quantas" and fator != 1:
                # "mais gavetas" sai do zero e anda ao menos uma
                v = max(round(v), antes + 1) if fator > 1 else min(round(v), antes - 1)
            elif v >= 0.2:
                v = round(v, 2)
        novas[d["nome"]] = v
    prontas, avisos = completar(receita, novas)
    for t in trocas:
        n = t["medida"]
        if prontas[n] == atuais[n] and t.get("valor") != atuais[n]:
            d = lista[n]
            limite = "maximo" if atuais[n] >= d["maximo"] else "minimo"
            raise ErroOperacao("limite", f"{n.replace('_', ' ')} já está no {limite.replace('maximo', 'máximo').replace('minimo', 'mínimo')} ({numero(atuais[n])})")
    return prontas, avisos


def montar(receita, estilo, material, medidas):
    """Peça pronta e conferida. `medidas` já completas."""
    if estilo not in ESTILOS:
        raise ErroOperacao("argumento", f"estilo desconhecido: {estilo}")
    p = Peca(estilo)
    v = {**medidas, "_material": material, "_tecido": material == "tecido" and receita in ("cadeira", "banco")}
    RECEITAS[receita][0](p, v)
    if len(p.partes) > MEDIDA_MAX_PARTES:
        raise ErroOperacao("malha", "a peça ficou com partes demais: diminua o tamanho")
    problemas = conferir(p.partes)
    if problemas:
        raise ErroOperacao("malha", f"a peça não ficou firme: {'; '.join(problemas[:4])}")
    return p


# --- conferência -------------------------------------------------------------------------------


def _eixos(giro):
    """Eixos da caixa girada, na ordem XYZ do Blender (R = Rz·Ry·Rx)."""
    a, b, c = (radians(g) for g in giro)
    ca, sa, cb, sb, cc, sc = cos(a), sin(a), cos(b), sin(b), cos(c), sin(c)
    r = (
        (cb * cc, sa * sb * cc - ca * sc, ca * sb * cc + sa * sc),
        (cb * sc, sa * sb * sc + ca * cc, ca * sb * sc - sa * cc),
        (-sb, sa * cb, ca * cb),
    )
    return tuple(tuple(r[i][j] for i in range(3)) for j in range(3))


def caixa_de(parte):
    """(centro, eixos, meias medidas)."""
    (l, a, h), (x, y, z) = parte["tam"], parte["pos"]
    return (x, y, z + h / 2), _eixos(parte["giro"]), (l / 2, a / 2, h / 2)


def limites(parte):
    c, ex, me = caixa_de(parte)
    r = [sum(abs(ex[j][i]) * me[j] for j in range(3)) for i in range(3)]
    return [c[i] - r[i] for i in range(3)], [c[i] + r[i] for i in range(3)]


def encostam(a, b, folga=FOLGA):
    """Duas caixas giradas se tocam (eixos separadores)."""
    (ca, ea, ma), (cb, eb, mb) = caixa_de(a), caixa_de(b)
    d = [cb[i] - ca[i] for i in range(3)]
    ponto = lambda u, v: sum(x * y for x, y in zip(u, v))  # noqa: E731
    cruz = lambda u, v: (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])  # noqa: E731
    for e in [*ea, *eb, *(cruz(u, v) for u in ea for v in eb)]:
        t = sqrt(ponto(e, e))
        if t < 1e-6:
            continue
        alcance = sum(m_ * abs(ponto(e, x)) for m_, x in zip(ma, ea)) + sum(m_ * abs(ponto(e, x)) for m_, x in zip(mb, eb))
        if abs(ponto(d, e)) / t > alcance / t + folga:
            return False
    return True


def conferir(partes):
    """Defeitos em frases: parte solta, enterrada no chão, engolida por outra, ou duas faces no mesmo
    plano, que piscam no jogo."""
    r = []
    lim = [limites(p) for p in partes]
    for p, (a, _) in zip(partes, lim):
        if a[2] < -0.002:
            r.append(f"{p['nome']} passa do chão")
    presas = {i for i, (a, _) in enumerate(lim) if a[2] <= 0.002}
    fila = list(presas)
    while fila:
        i = fila.pop()
        for j in range(len(partes)):
            if j in presas or any(lim[i][0][k] > lim[j][1][k] + FOLGA or lim[j][0][k] > lim[i][1][k] + FOLGA for k in range(3)):
                continue
            if encostam(partes[i], partes[j]):
                presas.add(j)
                fila.append(j)
    r += [f"{p['nome']} está solta" for i, p in enumerate(partes) if i not in presas]
    retas = [i for i, p in enumerate(partes) if p["forma"] in ("bloco", "almofada") and not any(p["giro"])]
    for i in retas:
        for j in retas:
            if i == j:
                continue
            (a0, a1), (b0, b1) = lim[i], lim[j]
            comum = [min(a1[k], b1[k]) - max(a0[k], b0[k]) for k in range(3)]
            if min(comum) <= 0:
                continue
            fora = max(max(b0[k] - a0[k], a1[k] - b1[k]) for k in range(3))
            if fora <= 0.0005:
                r.append(f"{partes[i]['nome']} fica dentro de {partes[j]['nome']}")
            if j > i:
                for k in range(3):
                    outros = [comum[x] for x in range(3) if x != k]
                    if outros[0] * outros[1] > 1e-4 and min(abs(a0[k] - b0[k]), abs(a1[k] - b1[k])) < 0.0004:
                        r.append(f"{partes[i]['nome']} e {partes[j]['nome']} têm faces no mesmo plano")
                        break
    return r


def contar(partes, sinal):
    """Quantas partes têm a marca (`gaveta`, `porta`, `prateleira`, `degrau`) ou o papel dado."""
    return sum(1 for p in partes if p.get(sinal) or p["papel"] == sinal)
