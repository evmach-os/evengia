"""Mãos com arma para a câmera de 1ª pessoa, e a mesma arma sozinha, que cai no chão.

    python templates/ferramentas/gerar_maos.py [pasta do projeto ...]

Sai `assets/maos_<arma>.glb` (nós `arma`, `mao_d`, `mao_e`, peças móveis, `clarao` e `capsula`, com os clipes) e
`assets/arma_<arma>.glb`. A frente é +Z, a direita de quem segura é -X e a origem é a empunhadura. A luva e a manga
trocam de cor em `MAOS`. Os nomes dos clipes são os papéis de `visao_em_primeira_pessoa`.

Braços e luva dos modelos foram aprovados pelo usuário em 24/12/2026: não mude cor, forma nem textura deles.
"""

import math
import sys
from pathlib import Path

import kit_cenario as kit
from gerar_modelos import RAIZ, Glb, euler, material, procedencia

CORES = {
    "luva": ((0.070, 0.076, 0.082), 0.85, 0.0),
    "luva_b": ((0.030, 0.031, 0.034), 0.6, 0.0),
    "costura": ((0.50, 0.33, 0.12), 0.9, 0.0),
    "manga": ((0.16, 0.21, 0.13), 0.95, 0.0),
    "punho": ((0.075, 0.10, 0.065), 0.95, 0.0),
    "aco": ((0.135, 0.135, 0.14), 0.45, 0.55),
    "aco_claro": ((0.36, 0.38, 0.41), 0.32, 0.9),
    "polimero": ((0.062, 0.062, 0.058), 0.75, 0.0),
    "coronha": ((0.115, 0.135, 0.085), 0.8, 0.0),
    "madeira": ((0.30, 0.165, 0.075), 0.6, 0.0),
    "latao": ((0.72, 0.50, 0.18), 0.35, 0.8),
    "cartucho": ((0.45, 0.05, 0.035), 0.6, 0.0),
    "mira": ((0.75, 0.10, 0.05), 0.5, 0.0, (1.6, 0.18, 0.06)),
    "couro": ((0.17, 0.095, 0.05), 0.85, 0.0),
}

# projeto → (armas, trocas de cor)
MAOS = {
    "templates/jogos/acao-primeira-pessoa": (("pistola", "rifle", "escopeta", "granada"), {}),
}


# ---- mãos -----------------------------------------------------------------------------------


def mao(pega, cotovelo, lado, dedo_solto=False, giro=0.0):
    """Antebraço, punho e mão fechada em volta de um cabo que passa por `pega`.

    `lado` = -1 direita, 1 esquerda (X no arquivo); `giro` deita o cabo: 0 em pé, 90 ao longo de Z.
    """
    m = kit.Peca()
    px, py, pz = pega
    pulso = (px + 0.030 * lado, py - 0.030, pz - 0.062)
    d = [pulso[i] - cotovelo[i] for i in range(3)]
    ponto = lambda t: tuple(cotovelo[i] + d[i] * t for i in range(3))
    m.tubo("manga", cotovelo, ponto(0.80), 0.060, 0.044, 14)
    m.tubo("punho", ponto(0.77), ponto(0.86), 0.047, 0.045, 14)
    m.tubo("luva", ponto(0.84), pulso, 0.034, 0.033, 12)
    # tira do punho, com fivela, e a barra da luva
    m.tubo("luva_b", ponto(0.885), ponto(0.945), 0.0385, 0.0385, 14)
    m.tubo("costura", ponto(0.855), ponto(0.868), 0.0372, 0.0372, 14)
    # palma e dorso
    m.massa("luva", (px + 0.030 * lado, py - 0.006, pz - 0.022), (0.026, 0.047, 0.046), kit.random.Random(1), 0.03, 2)
    m.bloco("luva_b", (px + 0.050 * lado, py + 0.004, pz - 0.020), (0.006, 0.026, 0.026), (0, 0, -6 * lado), topo=0.8)
    a = math.radians(giro)

    def em(x, alto, z):
        """Do referencial do cabo (alto ao longo dele) para o da arma."""
        return (px + x * lado, py + alto * math.cos(a) - z * math.sin(a), pz + alto * math.sin(a) + z * math.cos(a))

    for i in range(4):
        h = 0.030 - 0.0195 * i
        r = 0.0108 - 0.0007 * i
        if dedo_solto and i == 0:
            j = [(0.030, h, 0.004), (0.024, h + 0.004, 0.040), (0.006, h + 0.004, 0.058)]
        else:
            j = [(0.034, h, 0.004), (0.022, h, 0.036), (-0.012, h, 0.040), (-0.028, h, 0.014)]
        for p, q in zip(j, j[1:]):
            m.tubo("luva", em(*p), em(*q), r, r * 0.95, 8)
        # protetor na junta e costura na ponta do dedo
        m.massa("luva_b", em(0.036, h, 0.010), (0.0085, 0.0085, 0.0115), kit.random.Random(i), 0.0, 1)
        a0, a1 = j[-2], j[-1]
        meio = tuple(a0[k] + (a1[k] - a0[k]) * 0.30 for k in range(3))
        fim = tuple(a0[k] + (a1[k] - a0[k]) * 0.42 for k in range(3))
        m.tubo("costura", em(*meio), em(*fim), r * 1.06, r * 1.06, 8)
    # polegar por trás, do lado de dentro
    t = [(0.018, 0.020, -0.034), (-0.012, 0.040, -0.024), (-0.026, 0.044, 0.010)]
    for p, q in zip(t, t[1:]):
        m.tubo("luva", em(*p), em(*q), 0.0135, 0.0115, 8)
    return m


# ---- armas: nó → (posição, peça) ------------------------------------------------------------


def pistola():
    c = kit.Peca()
    c.bloco("polimero", (0, -0.030, 0.002), (0.0135, 0.058, 0.021), (-14, 0, 0), topo=0.95)
    c.bloco("aco", (0, 0.036, 0.062), (0.0125, 0.012, 0.088))
    c.bloco("polimero", (0, 0.018, 0.064), (0.0035, 0.0025, 0.028))
    c.bloco("polimero", (0, 0.010, 0.090), (0.0035, 0.012, 0.0025))
    c.bloco("aco_claro", (0, 0.016, 0.055), (0.003, 0.010, 0.0025), (18, 0, 0))
    f = kit.Peca()
    f.bloco("aco", (0, 0, 0), (0.0145, 0.0135, 0.098), topo=0.86)
    for i in range(5):
        f.bloco("polimero", (0, 0.0, -0.088 + 0.008 * i), (0.0152, 0.0095, 0.0018))
    f.bloco("aco_claro", (-0.0128, 0.004, 0.018), (0.0022, 0.0055, 0.017))
    for x in (-1, 1):
        f.bloco("polimero", (0.0068 * x, 0.0165, -0.084), (0.0032, 0.0042, 0.0045))
    f.bloco("mira", (0, 0.0165, 0.086), (0.0018, 0.0035, 0.0030))
    f.tubo("aco_claro", (0, -0.001, 0.090), (0, -0.001, 0.103), 0.0065, 0.0065, 10)
    p = kit.Peca()
    p.bloco("aco", (0, 0, 0), (0.0095, 0.048, 0.0145), (-14, 0, 0))
    p.bloco("polimero", (0, -0.050, 0.013), (0.0135, 0.005, 0.0215), (-14, 0, 0))
    return {
        "nos": {"arma": ((0, 0, 0), c), "ferrolho": ((0, 0.062, 0.058), f), "pente": ((0, -0.034, 0.002), p)},
        "boca": (0, 0.061, 0.17), "janela": (-0.018, 0.068, 0.075),
        "d": ((0, -0.018, 0.0), (-0.155, -0.21, -0.40), 0), "e": ((0.004, -0.036, 0.014), (0.205, -0.23, -0.33), 0),
        "recuo": 9, "ferrolho": -0.036,
    }


def rifle():
    c = kit.Peca()
    c.bloco("polimero", (0, -0.026, 0.0), (0.0150, 0.055, 0.020), (-18, 0, 0), topo=0.95)
    c.bloco("aco", (0, 0.050, 0.075), (0.0190, 0.026, 0.130), topo=0.90)
    c.bloco("aco", (0, 0.016, 0.120), (0.0150, 0.022, 0.035))
    c.bloco("polimero", (0, 0.012, 0.045), (0.0035, 0.0025, 0.034))
    c.bloco("aco_claro", (0, 0.016, 0.034), (0.003, 0.012, 0.0025), (18, 0, 0))
    # guarda-mão com frestas, cano e quebra-chama
    c.bloco("coronha", (0, 0.050, 0.315), (0.0210, 0.0225, 0.112), topo=0.88)
    for i in range(5):
        for s in (-1, 1):
            c.bloco("polimero", (0.0205 * s, 0.052, 0.235 + 0.038 * i), (0.0022, 0.0070, 0.0110))
    c.tubo("aco", (0, 0.054, 0.42), (0, 0.054, 0.585), 0.0085, 0.0080, 10)
    c.tubo("polimero", (0, 0.054, 0.575), (0, 0.054, 0.635), 0.0125, 0.0125, 10)
    c.bloco("aco", (0, 0.076, 0.445), (0.0045, 0.022, 0.0065), topo=0.7)
    # coronha
    c.tubo("aco", (0, 0.050, -0.045), (0, 0.046, -0.13), 0.0135, 0.0135, 10)
    c.bloco("coronha", (0, 0.030, -0.180), (0.0165, 0.038, 0.070), (4, 0, 0), topo=0.8)
    c.bloco("polimero", (0, 0.024, -0.255), (0.0180, 0.050, 0.008))
    # trilho e mira de ponto
    c.bloco("polimero", (0, 0.079, 0.085), (0.0100, 0.0040, 0.105))
    c.bloco("polimero", (0, 0.087, 0.075), (0.0120, 0.0045, 0.022))
    for s in (-1, 1):
        c.bloco("polimero", (0.0135 * s, 0.103, 0.075), (0.0020, 0.012, 0.016))
    c.bloco("polimero", (0, 0.116, 0.075), (0.0155, 0.0020, 0.016))
    c.bloco("mira", (0, 0.094, 0.097), (0.0014, 0.0014, 0.0014))
    f = kit.Peca()
    f.bloco("aco_claro", (0, 0, 0), (0.0030, 0.0060, 0.026))
    f.bloco("aco", (-0.010, 0.004, -0.024), (0.0100, 0.0040, 0.0050))
    p = kit.Peca()
    for i in range(4):
        p.bloco("polimero", (0, -0.020 - 0.030 * i, 0.002 * i * i), (0.0125, 0.0170, 0.0260), (-4 - 5 * i, 0, 0))
    p.bloco("aco", (0, -0.128, 0.020), (0.0145, 0.0050, 0.0285), (-20, 0, 0))
    return {
        "nos": {"arma": ((0, 0, 0), c), "ferrolho": ((-0.0195, 0.056, 0.085), f), "pente": ((0, 0.004, 0.122), p)},
        "boca": (0, 0.054, 0.65), "janela": (-0.024, 0.058, 0.090),
        "d": ((0, -0.016, 0.0), (-0.150, -0.22, -0.40), 0), "e": ((0, 0.030, 0.300), (0.215, -0.22, -0.10), 90),
        "recuo": 3.2, "ferrolho": -0.050,
    }


def escopeta():
    c = kit.Peca()
    c.bloco("madeira", (0, -0.022, -0.028), (0.0150, 0.050, 0.020), (-34, 0, 0), topo=0.95)
    c.bloco("aco", (0, 0.037, 0.075), (0.0170, 0.024, 0.115), topo=0.80)
    c.bloco("aco", (0, 0.004, 0.035), (0.0035, 0.0025, 0.034))
    c.bloco("aco_claro", (0, 0.010, 0.028), (0.003, 0.012, 0.0025), (18, 0, 0))
    c.tubo("aco", (0, 0.054, 0.18), (0, 0.054, 0.66), 0.0125, 0.0122, 12)
    c.tubo("aco", (0, 0.026, 0.18), (0, 0.026, 0.56), 0.0115, 0.0115, 12)
    c.bloco("aco", (0, 0.040, 0.545), (0.0070, 0.022, 0.0070))
    c.massa("latao", (0, 0.074, 0.650), 0.0050, kit.random.Random(1), 0.0, 1)
    c.bloco("madeira", (0, 0.018, -0.130), (0.0170, 0.026, 0.085), (9, 0, 0), topo=0.85)
    c.bloco("madeira", (0, -0.004, -0.225), (0.0185, 0.048, 0.030), (9, 0, 0), topo=0.8)
    c.bloco("polimero", (0, -0.009, -0.262), (0.0190, 0.050, 0.008), (9, 0, 0))
    f = kit.Peca()
    f.tubo("madeira", (0, 0, -0.075), (0, 0, 0.075), 0.0235, 0.0225, 12)
    for i in range(6):
        f.tubo("couro", (0, 0, -0.056 + 0.022 * i), (0, 0, -0.050 + 0.022 * i), 0.0250, 0.0250, 12)
    p = kit.Peca()
    p.tubo("cartucho", (0, 0, -0.020), (0, 0, 0.026), 0.0098, 0.0098, 10)
    p.tubo("latao", (0, 0, -0.030), (0, 0, -0.018), 0.0104, 0.0104, 10)
    return {
        "nos": {"arma": ((0, 0, 0), c), "ferrolho": ((0, 0.026, 0.330), f), "pente": ((0, 0.018, 0.060), p)},
        "boca": (0, 0.054, 0.68), "janela": (-0.022, 0.048, 0.090),
        "d": ((0, -0.014, -0.022), (-0.150, -0.21, -0.42), 12), "e": ((0, 0.004, 0.330), (0.215, -0.24, -0.06), 90),
        "recuo": 7, "ferrolho": -0.085, "bomba": True,
    }


def granada():
    c = kit.Peca()
    c.massa("coronha", (0, 0.010, 0.006), (0.031, 0.040, 0.031), kit.random.Random(2), 0.0, 2)
    for i in range(3):
        c.tubo("polimero", (0, -0.010 + 0.018 * i, 0.006), (0, -0.007 + 0.018 * i, 0.006), 0.0315, 0.0315, 14)
    c.cilindro("aco", (0, 0.046, 0.006), 0.012, 0.020, 12)
    c.bloco("aco_claro", (0.010, 0.040, 0.028), (0.0060, 0.030, 0.0025), (12, 0, 0))
    f = kit.Peca()
    for i in range(10):
        g, h = 6.2832 * i / 10, 6.2832 * (i + 1) / 10
        f.tubo("aco_claro", (0, 0.013 * math.cos(g), 0.013 * math.sin(g)), (0, 0.013 * math.cos(h), 0.013 * math.sin(h)), 0.0018, 0.0018, 6)
    return {
        "nos": {"arma": ((0, 0, 0), c), "ferrolho": ((-0.016, 0.058, 0.006), f)},
        "boca": (0, 0.05, 0.05), "janela": (0, 0.05, 0),
        "d": ((0, 0.0, 0.0), (-0.150, -0.22, -0.36), 0), "e": ((0.17, -0.42, -0.10), (0.29, -0.62, -0.45), 0),
        "recuo": 0, "ferrolho": 0.0, "lanca": True,
    }


ARMAS = {"pistola": pistola, "rifle": rifle, "escopeta": escopeta, "granada": granada}


# ---- as mesmas armas vistas de fora: na mão de alguém ou no chão -------------------------------
# A primeira pessoa (`maos_*.glb`) fica com as peças de cima. Aqui o dedo precisa caber no guarda-mato.


def guarda_mato(m, cor, alto, baixo, tras, frente, gatilho, cor_gatilho="aco_claro"):
    """Guarda-mato com vão entre `baixo` e `alto` (altura) e entre `tras` e `frente` (ao longo do cano), com o gatilho dentro."""
    e = 0.0017
    m.bloco(cor, (0, baixo - e, (tras + frente) / 2), (0.0042, e, (frente - tras) / 2 + 2 * e))
    m.bloco(cor, (0, (alto + baixo) / 2, frente + e), (0.0042, (alto - baixo) / 2 + e, e))
    # curvo de leve: duas peças, a de baixo um pouco mais à frente
    v = alto - baixo
    m.bloco(cor_gatilho, (0, alto - v * 0.22, gatilho), (0.0030, v * 0.24, 0.0024), (12, 0, 0))
    m.bloco(cor_gatilho, (0, alto - v * 0.60, gatilho + 0.0004), (0.0030, v * 0.20, 0.0022), (-10, 0, 0))


def sem_blocos(peca, fora):
    """`peca` sem os blocos cujo centro está em `fora`: as funções de cima são refeitas com `bloco` filtrado."""
    original = kit.Peca.bloco

    def bloco(self, cor, centro, *a, **k):
        if not any(all(abs(x - y) < 1e-9 for x, y in zip(centro, c)) for c in fora):
            original(self, cor, centro, *a, **k)

    kit.Peca.bloco = bloco
    try:
        return peca()
    finally:
        kit.Peca.bloco = original


def pistola_de_fora():
    """Punho caindo 18 graus para trás, da altura de três dedos: na de cima ele cai para a frente e sobra embaixo da mão."""
    a = sem_blocos(pistola, [(0, -0.030, 0.002), (0, 0.018, 0.064), (0, 0.010, 0.090), (0, 0.016, 0.055)])
    c = a["nos"]["arma"][1]
    c.bloco("polimero", (0, -0.0134, -0.0250), (0.0135, 0.0417, 0.0205), (18, 0, 0), topo=0.95)
    guarda_mato(c, "polimero", 0.0245, 0.0010, 0.002, 0.0450, 0.0300)
    p = kit.Peca()
    p.bloco("aco", (0, 0, 0), (0.0095, 0.036, 0.0145), (18, 0, 0))
    p.bloco("polimero", (0, -0.0385, -0.0125), (0.0135, 0.0035, 0.0215), (18, 0, 0))
    a["nos"]["pente"] = ((0, -0.0170, -0.0262), p)
    return a


def rifle_de_fora():
    """Punho virado para trás, com o alto no mesmo lugar e o mesmo tamanho; o gatilho acompanha."""
    a = sem_blocos(rifle, [(0, -0.026, 0.0), (0, 0.012, 0.045), (0, 0.016, 0.034)])
    c = a["nos"]["arma"][1]
    c.bloco("polimero", (0, -0.026, -0.0340), (0.0150, 0.055, 0.020), (18, 0, 0), topo=0.95)
    guarda_mato(c, "polimero", 0.0245, 0.0010, -0.003, 0.0520, 0.0270)
    return a


def escopeta_de_fora():
    """Como no rifle: o punho vira para trás em volta do alto dele."""
    a = sem_blocos(escopeta, [(0, -0.022, -0.028), (0, 0.004, 0.035), (0, 0.010, 0.028)])
    c = a["nos"]["arma"][1]
    c.bloco("madeira", (0, -0.022, -0.0840), (0.0150, 0.050, 0.020), (34, 0, 0), topo=0.95)
    guarda_mato(c, "aco", 0.0135, -0.0100, -0.045, 0.0080, -0.0180)
    return a


DE_FORA = {"pistola": pistola_de_fora, "rifle": rifle_de_fora, "escopeta": escopeta_de_fora, "granada": granada}


# ---- armas só como objeto (3ª pessoa) ---------------------------------------------------------


def _lamina(m, comp, larg, y0=0.0, ponta=0.10):
    """Lâmina de dois gumes ao longo de Y, em losango, com ponta."""
    e = larg * 0.22
    b = [(larg, 0), (0, e), (-larg, 0), (0, -e)]
    base, topo, fim = [[(x, y, z) for x, z in b] for y in (y0, y0 + comp - ponta)] + [(0, y0 + comp, 0)]
    for i in range(4):
        j = (i + 1) % 4
        m.quad("aco_claro", base[j], base[i], topo[i], topo[j])
        m.tri("aco_claro", topo[j], topo[i], fim)
    m.quad("aco_claro", *base)


def espada():
    m = kit.Peca()
    m.tubo("couro", (0, -0.09, 0), (0, 0.07, 0), 0.015, 0.015, 8)
    m.massa("latao", (0, -0.115, 0), 0.026, kit.random.Random(1), 0.0, 1)
    m.bloco("latao", (0, 0.085, 0), (0.095, 0.013, 0.016))
    _lamina(m, 0.82, 0.026, 0.095)
    return m


def facao_liso():
    m = kit.Peca()
    m.bloco("madeira", (0, 0.0, 0), (0.017, 0.070, 0.012))
    m.bloco("aco_claro", (0.004, 0.25, 0), (0.030, 0.185, 0.003), topo=1.25)
    return m


def facao():
    m = kit.Peca()
    # cabo com pomo embaixo e anel de aço onde a lâmina começa: de longe se vê onde fica a mão
    m.bloco("madeira", (0, 0, 0), (0.0145, 0.062, 0.0105))
    m.bloco("madeira", (0.003, -0.062, 0), (0.0210, 0.008, 0.0125))
    m.bloco("aco", (0, 0.061, 0), (0.0190, 0.006, 0.0135))
    m.bloco("aco_claro", (0.004, 0.25, 0), (0.030, 0.185, 0.003), topo=1.25)
    return m


def machado():
    m = kit.Peca()
    m.tubo("madeira", (0, -0.30, 0), (0, 0.55, 0), 0.021, 0.018, 8)
    m.bloco("aco", (0, 0.47, 0), (0.045, 0.045, 0.026))
    for s in (-1, 1):
        m.bloco("aco_claro", (0.115 * s, 0.47, 0), (0.082, 0.075, 0.014), (0, 0, 90 * -s), topo=1.6)
    return m


def mosquete():
    m = kit.Peca()
    m.bloco("madeira", (0, 0.0, -0.28), (0.022, 0.050, 0.13), (6, 0, 0), topo=0.8)
    m.bloco("madeira", (0, 0.030, 0.16), (0.020, 0.022, 0.34), topo=0.85)
    m.tubo("aco", (0, 0.062, -0.10), (0, 0.062, 0.80), 0.014, 0.012, 10)
    m.bloco("aco_claro", (-0.024, 0.055, -0.04), (0.006, 0.022, 0.045))
    m.bloco("latao", (0, 0.050, 0.42), (0.023, 0.018, 0.010))
    guarda_mato(m, "latao", 0.0085, -0.0150, -0.062, -0.006, -0.034, "aco_claro")
    return m


def arco():
    m = kit.Peca()
    q = [(0, 0.62 * math.sin(a), 0.62 - 0.62 * math.cos(a) * 1.0 - 0.10) for a in [math.radians(-62 + 124 * i / 10) for i in range(11)]]
    for i, (a, b) in enumerate(zip(q, q[1:])):
        r = 0.016 - 0.0018 * abs(i - 4.5)
        m.tubo("madeira", a, b, r, r, 7)
    m.tubo("couro", (0, -0.06, q[5][2]), (0, 0.06, q[5][2]), 0.020, 0.020, 9)
    return m


def cordas():
    """A corda do arco em duas metades, cada uma com a origem na ponta do arco: a engine as leva até os dedos de quem puxa."""
    y, z = 0.62 * math.sin(math.radians(62)), 0.52 - 0.62 * math.cos(math.radians(62))
    nos = {}
    for nome, s in (("corda_cima", 1), ("corda_baixo", -1)):
        m = kit.Peca()
        m.tubo("latao", (0, 0, 0), (0, -y * s, 0), 0.0025, 0.0025, 5)
        nos[nome] = ((0, y * s, z), m)
    return nos


def lanca():
    m = kit.Peca()
    m.tubo("madeira", (0, -0.75, 0), (0, 0.72, 0), 0.017, 0.014, 8)
    for i in range(3):
        m.tubo("couro", (0, 0.66 + 0.022 * i, 0), (0, 0.674 + 0.022 * i, 0), 0.021, 0.021, 8)
    _lamina(m, 0.22, 0.034, 0.70, 0.17)
    return m


OBJETOS = {"espada": espada, "facao": facao, "machado": machado, "mosquete": mosquete, "arco": arco, "lanca": lanca}
# nome → (metade da caixa, centro, massa em kg), no espaço da engine
CAIXAS = {
    "espada": ((0.095, 0.50, 0.02), (0.0, 0.38, 0.0), 1.3), "facao": ((0.04, 0.25, 0.015), (0.0, 0.18, 0.0), 0.7),
    "machado": ((0.20, 0.43, 0.03), (0.0, 0.12, 0.0), 2.6), "mosquete": ((0.03, 0.06, 0.60), (0.0, 0.03, -0.20), 4.0),
    "arco": ((0.02, 0.55, 0.12), (0.0, 0.0, -0.10), 0.8), "lanca": ((0.03, 0.83, 0.03), (0.0, 0.08, 0.0), 1.6),
    "pistola": ((0.016, 0.055, 0.095), (0.0, 0.01, -0.06), 0.9), "rifle": ((0.022, 0.075, 0.44), (0.0, 0.02, -0.19), 3.4),
    "escopeta": ((0.022, 0.05, 0.46), (0.0, 0.02, -0.21), 3.2),
}
SOLTAS = {
    "templates/jogos/acao-primeira-pessoa": ("facao",),
    "templates/jogos/acao-terceira-pessoa": ("espada", "facao", "machado", "mosquete", "arco"),
    "templates/jogos/aventura-sobrevivencia": ("lanca", "facao", "machado"),
}


def prefab(projeto, nome):
    meia, centro, massa = CAIXAS[nome]
    arq = projeto / "prefabs" / f"arma_{nome}.prefab.ron"
    arq.parent.mkdir(exist_ok=True)
    arq.write_text(f"""// {nome.capitalize()} como objeto: é o que cai da mão de quem morre. Gerado por templates/ferramentas/gerar_maos.py.
(
    version: 2,
    nome: "{nome.capitalize()} no chão",
    entidades: [
        (id: "arma", kind: Modelo((caminho: "assets/arma_{nome}.glb", material: "ferro", fisica: Some((tipo: Dinamico, massa: Some({massa}), forma: Caixa({kit_vetor(meia)}), centro: {kit_vetor(centro)}))))),
    ],
)
""", encoding="utf-8", newline="\n")


def kit_vetor(v):
    return "(" + ", ".join(f"{x:g}" if "." in f"{x:g}" else f"{x:g}.0" for x in v) + ")"


# ---- clipes ---------------------------------------------------------------------------------


def clipes(a):
    """Clipe → {nó: [(t, deslocamento, giro em graus)]}. `tudo` é o nó que leva arma e mãos.

    X positivo no giro abaixa a frente; o deslocamento está em metros, no referencial da arma.
    """
    z = (0, 0, 0)
    k, bomba = a["recuo"], a.get("bomba")
    r = {
        "parado": {"tudo": [(0, z, z), (1.6, (0, -0.0035, 0), (0.5, 0.2, 0)), (3.2, z, z)]},
        "andar": {"tudo": [(0.8 * i / 8, (0.006 * math.sin(math.pi * i / 4), -0.005 * abs(math.sin(math.pi * i / 4)), 0), (0.6 * abs(math.sin(math.pi * i / 4)), 0, 0.8 * math.sin(math.pi * i / 4))) for i in range(9)]},
        "correr": {"tudo": [(0.56 * i / 8, (0.05 + 0.020 * math.sin(math.pi * i / 4), -0.005 - 0.014 * abs(math.sin(math.pi * i / 4)), -0.04), (16, 32, 10 + 4 * math.sin(math.pi * i / 4))) for i in range(9)]},
        "trocar": {"tudo": [(0, (0, -0.26, -0.05), (48, 0, -10)), (0.28, (0, 0.008, 0), (-4, 0, 1)), (0.40, z, z)]},
        "mirar": {"tudo": [(0, z, z), (2.0, (0, -0.0008, 0), (0.12, 0.05, 0)), (4.0, z, z)]},
        "golpe": {"tudo": [(0, z, z), (0.10, (0.06, 0.02, -0.10), (-6, -30, 18)), (0.20, (-0.10, 0.0, 0.16), (4, 38, -22)), (0.42, z, z)]},
    }
    if a.get("lanca"):
        pino = (-0.142, 0.455, 0.105)
        r["atirar"] = {
            "tudo": [(0, z, z), (0.10, (0, 0.015, -0.02), (-6, 0, 0)), (0.20, (0, 0.10, -0.20), (-46, 0, 0)), (0.30, (0, 0.12, 0.18), (34, 0, 0)), (0.58, (0, -0.24, 0), (30, 0, 0)), (0.9, z, z)],
            "arma": [(0, z, z), (0.28, z, z), (0.30, (0, -3, 0), z), (0.70, (0, -3, 0), z), (0.71, z, z), (0.9, z, z)],
            "ferrolho": [(0, z, z), (0.10, z, z), (0.17, (0.09, -0.03, 0.0), (0, 0, 60)), (0.24, (0.16, -0.35, -0.1), z), (0.25, (0, -3, 0), z), (0.71, (0, -3, 0), z), (0.72, z, z), (0.9, z, z)],
            "mao_e": [(0, z, z), (0.09, pino, z), (0.11, pino, z), (0.17, (pino[0] + 0.09, pino[1] - 0.03, pino[2]), z), (0.30, z, z), (0.9, z, z)],
        }
        r["recarregar"] = {"tudo": [(0, z, z), (0.3, (0, -0.24, 0), (30, 0, 0)), (0.6, z, z)]}
        return r
    fim = 0.62 if bomba else 0.20
    r["atirar"] = {
        "tudo": [(0, z, z), (0.035, (0, 0.003 * k / 4, -0.006 * k / 3), (-k, 0, 0.3 * k)), (0.13, (0, 0, -0.002), (-k * 0.25, 0, 0)), (fim, z, z)],
        "ferrolho": [(0, z, z), (0.03, (0, 0, a["ferrolho"]), z), (0.08, z, z), (fim, z, z)],
    }
    if bomba:
        puxa = (0, 0, a["ferrolho"])
        r["atirar"]["ferrolho"] = r["atirar"]["mao_e"] = [(0, z, z), (0.22, z, z), (0.34, puxa, z), (0.48, z, z), (fim, z, z)]
        # um cartucho por vez, pela janela de baixo
        s = {"tudo": [(0, z, z), (0.25, (0, 0.02, -0.02), (-14, 0, 24)), (1.95, (0, 0.02, -0.02), (-14, 0, 24)), (2.2, z, z)], "mao_e": [(0, z, z)], "pente": [(0, z, z), (0.24, (0, -3, 0), z)]}
        for i in range(3):
            t = 0.35 + 0.52 * i
            s["mao_e"] += [(t, (0.05, -0.16, -0.30), z), (t + 0.24, (0.0, -0.030, -0.265), z), (t + 0.36, (0.0, -0.012, -0.200), z)]
            s["pente"] += [(t + 0.01, (0.05, -0.17, -0.02), z), (t + 0.24, (0, -0.028, -0.01), z), (t + 0.36, z, z), (t + 0.37, (0, -3, 0), z)]
        s["mao_e"] += [(1.95, z, z), (2.2, z, z)]
        s["pente"] += [(1.99, (0, -3, 0), z), (2.0, z, z), (2.2, z, z)]
        r["recarregar"] = s
        return r
    # pente sai, mão desce, volta com outro e puxa o ferrolho
    t = 1.1 if a["nos"]["pente"][0][2] < 0.05 else 1.7
    ate = [a["nos"]["pente"][0][i] - a["e"][0][i] + (0, -0.11, 0)[i] for i in range(3)]
    fora = (ate[0] + 0.05, ate[1] - 0.22, ate[2] - 0.10)
    q = lambda f, d, g=z: (round(t * f, 3), d, g)
    r["recarregar"] = {
        "tudo": [q(0, z), q(0.16, (0, 0.025, -0.02), (-12, 10, 16)), q(0.70, (0, 0.022, -0.02), (-10, 8, 14)), q(0.78, (0, 0.030, -0.02), (-14, 8, 12)), q(1, z)],
        "mao_e": [q(0, z), q(0.16, ate), q(0.30, fora), q(0.44, fora), q(0.60, ate), q(0.68, (ate[0], ate[1] + 0.012, ate[2])), q(0.86, (-0.02, 0.05, a["nos"]["ferrolho"][0][2] - a["e"][0][2])), q(1, z)],
        "pente": [q(0, z), q(0.16, z), q(0.30, (0.05, -0.22, -0.10), (0, 0, 10)), q(0.31, (0, -3, 0)), q(0.43, (0, -3, 0)), q(0.44, (0.05, -0.22, -0.10), (0, 0, 10)), q(0.60, (0, -0.012, 0)), q(0.68, z), q(1, z)],
        "ferrolho": [q(0, z), q(0.82, z), q(0.88, (0, 0, a["ferrolho"])), q(0.93, z), q(1, z)],
    }
    return r


# ---- arquivo --------------------------------------------------------------------------------


def gravar(caminho, a, cores, com_maos):
    nos = dict(a["nos"])
    if com_maos:
        for nome, lado, chave in (("mao_d", -1, "d"), ("mao_e", 1, "e")):
            pega, cot, giro = a[chave]
            m = mao((0, 0, 0), tuple(cot[i] - pega[i] for i in range(3)), lado, chave == "d" and not a.get("lanca"), giro)
            nos[nome] = (pega, m)
    usadas = [c for c in cores if any(c in m.partes for _, m in nos.values())]
    g = Glb()
    malhas, lista, ind = [], [], {}
    for nome, (pos, m) in nos.items():
        # cada malha só tem os próprios materiais; `primitivas` numera pela ordem dada
        malhas.append({"name": nome, "primitives": g.primitivas(m, usadas, minimo=0.0008)})
        ind[nome] = len(lista)
        lista.append({"name": nome, "mesh": len(malhas) - 1, "translation": list(pos)})
    for nome, chave in (("clarao", "boca"), ("capsula", "janela")):
        ind[nome] = len(lista)
        lista.append({"name": nome, "translation": list(a[chave])})
    ind["tudo"] = len(lista)
    lista.append({"name": "tudo", "children": list(range(len(lista)))})
    lista.append({"name": "raiz", "children": [ind["tudo"]]})
    doc = {
        "scene": 0, "scenes": [{"nodes": [len(lista) - 1]}], "nodes": lista, "meshes": malhas,
        "materials": [material(k, *cores[k]) for k in usadas],
    }
    if com_maos:
        doc["animations"] = []
        for nome, trilhas in clipes(a).items():
            canais, amostras = [], []
            for no, q in trilhas.items():
                base = lista[ind[no]].get("translation", [0, 0, 0])
                t = g.dados([x[0] for x in q], "SCALAR", 5126, limites=True)
                for alvo, saida in (
                    ("translation", g.dados([[base[i] + x[1][i] for i in range(3)] for x in q], "VEC3", 5126)),
                    ("rotation", g.dados([euler(*x[2]) for x in q], "VEC4", 5126)),
                ):
                    amostras.append({"input": t, "output": saida, "interpolation": "LINEAR"})
                    canais.append({"sampler": len(amostras) - 1, "target": {"node": ind[no], "path": alvo}})
            doc["animations"].append({"name": nome, "channels": canais, "samplers": amostras})
    g.gravar(Path(caminho), doc)


def main():
    so = [a.replace("\\", "/").rstrip("/") for a in sys.argv[1:]]
    for projeto, (armas, trocas) in MAOS.items():
        if so and projeto not in so:
            continue
        cores = dict(CORES)
        cores.update({k: (v, *CORES[k][1:]) for k, v in trocas.items()})
        for nome in armas:
            a = ARMAS[nome]()
            gravar(RAIZ / projeto / "assets" / f"maos_{nome}.glb", a, cores, True)
            gravar(RAIZ / projeto / "assets" / f"arma_{nome}.glb", DE_FORA[nome](), cores, False)
            print(projeto, nome)
            if nome in CAIXAS:
                prefab(RAIZ / projeto, nome)
    for projeto, nomes in SOLTAS.items():
        if so and projeto not in so:
            continue
        for nome in nomes:
            # o modelo de primeira pessoa fica com o facão de cabo liso, que é o visual aprovado dele
            molde = facao_liso if nome == "facao" and "primeira-pessoa" in projeto else OBJETOS[nome]
            peca = {"nos": {"arma": ((0, 0, 0), molde()), **(cordas() if nome == "arco" else {})}, "boca": (0, 0, 0), "janela": (0, 0, 0)}
            gravar(RAIZ / projeto / "assets" / f"arma_{nome}.glb", peca, CORES, False)
            prefab(RAIZ / projeto, nome)
            print(projeto, nome)


if __name__ == "__main__":
    main()
