# SPDX-License-Identifier: GPL-3.0-or-later
"""Aparência de madeira, metal, pedra e tecido em imagens que se repetem sem emenda. Só numpy: a mesma
semente dá sempre a mesma imagem. O desenho sai em metros, para a escala valer em qualquer peça."""

LADOS = {"madeira": 1024}


def lado(material):
    return LADOS.get(material, 512)


# metros que a imagem cobre: ao longo do veio e atravessado
COBRE = {"madeira": (1.2, 0.6), "metal": (0.8, 0.8), "pedra": (1.2, 1.2), "tecido": (0.16, 0.16)}


def linear(c):
    return [x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c]


def srgb(c):
    return [x * 12.92 if x <= 0.0031308 else 1.055 * x ** (1 / 2.4) - 0.055 for x in c]


def de_hex(h):
    t = h.lstrip("#")
    if len(t) != 6:
        raise ValueError(h)
    return [int(t[i : i + 2], 16) / 255 for i in (0, 2, 4)]


def para_hex(c):
    return "#" + "".join(f"{round(min(max(x, 0), 1) * 255):02X}" for x in c)


def _ruido(np, semente, material, lu, lv):
    """Manchas de `lu` por `lv` metros, média 0 e desvio 1. A conta em frequência fecha nas bordas."""
    cu, cv = COBRE[material]
    n = lado(material)
    r = np.random.default_rng(semente).standard_normal((n, n), dtype=np.float32)
    fu = np.fft.rfftfreq(n, cu / n)[None, :]
    fv = np.fft.fftfreq(n, cv / n)[:, None]
    e = np.fft.rfft2(r) * np.exp(-((fu * lu) ** 2 + (fv * lv) ** 2) * 2)
    e[0, 0] = 0
    x = np.fft.irfft2(e, s=(n, n))
    return x / max(x.std(), 1e-9)


# nós na imagem de cada estilo; o moderno é madeira escolhida, sem nó
NOS = {"simples": 3, "rustico": 8, "moderno": 0}


def _madeira(np, estilo):
    L, (cu, cv) = lado("madeira"), COBRE["madeira"]
    rustico = estilo == "rustico"
    v, u = np.mgrid[0:L, 0:L] / L
    n = lambda s, a, b: _ruido(np, s, "madeira", a, b)  # noqa: E731
    desvio, miolo, volta = np.zeros((L, L)), np.zeros((L, L)), np.zeros((L, L))
    sorte = np.random.default_rng(77)
    for _ in range(NOS[estilo]):
        a, b, raio = sorte.random(), sorte.random(), 0.007 + 0.007 * sorte.random()
        # distância que dá a volta na borda, para a imagem emendar
        du, dv = ((u - a + 0.5) % 1 - 0.5) * cu, ((v - b + 0.5) % 1 - 0.5) * cv
        r = np.sqrt((du / 1.7) ** 2 + dv**2) / raio
        # o veio abre para contornar o nó
        desvio += np.sign(dv) * raio / cv * np.exp(-((du / (raio * 9)) ** 2) - np.abs(dv) / (raio * 3.5))
        miolo = np.maximum(miolo, np.exp(-(r**4)))
        volta = np.maximum(volta, np.exp(-((r - 1.25) ** 2) * 9))
    fase = 12 * (v - desvio) + 0.5 * n(1, 0.7, 0.09) + 0.10 * n(2, 0.16, 0.012)
    veio = np.sin(2 * np.pi * fase)
    # o anel escuro é estreito e o claro, largo
    veio = -np.clip(veio, 0, 1) ** 2.2
    fino = -np.clip(np.sin(2 * np.pi * (4 * fase + 0.3 * n(7, 0.3, 0.01))), 0, 1) ** 3
    fibra, tom = n(3, 0.07, 0.0018), n(4, 0.6, 0.075)
    poro = -np.clip(n(5, 0.03, 0.0011) - 1.3, 0, 2)
    forca = {"simples": 1.0, "rustico": 1.3, "moderno": 0.7}[estilo]
    claro = 1.07 + forca * (0.19 * veio + 0.06 * fino + 0.05 * fibra + 0.085 * tom + 0.13 * poro)
    claro -= 0.52 * miolo + 0.24 * volta
    altura = 0.00022 * veio + 0.00006 * fino + 0.00006 * fibra + 0.0004 * poro - 0.0004 * volta
    if rustico:
        racha = np.clip(n(6, 0.22, 0.0035) - 2.0, 0, 1)
        sujo = np.clip(n(8, 0.25, 0.12) - 0.4, 0, 2)
        claro -= 0.55 * racha + 0.10 * sujo
        altura = altura * 2 - 0.0016 * racha + 0.0005 * n(9, 0.09, 0.05)
    return claro, altura


def _metal(np, estilo):
    rustico = estilo == "rustico"
    n = lambda s, a, b: _ruido(np, s, "metal", a, b)  # noqa: E731
    if rustico:
        # ferro batido: marcas do martelo e manchas
        bate, mancha = n(11, 0.035, 0.035), n(12, 0.16, 0.16)
        return 1 + 0.07 * bate + 0.10 * mancha + 0.03 * n(13, 0.006, 0.006), 0.0011 * bate
    risco = n(14, 0.18, 0.0018)
    return 1 + 0.05 * risco + 0.035 * n(15, 0.25, 0.25), 0.000018 * risco


def _pedra(np, estilo):
    rustico = estilo == "rustico"
    n = lambda s, a: _ruido(np, s, "pedra", a, a)  # noqa: E731
    grande, meia, fina = n(21, 0.28), n(22, 0.06), n(23, 0.008)
    furo = np.clip(n(24, 0.012) - 1.7, 0, 1.5)
    claro = 1 + 0.10 * grande + 0.075 * meia + 0.06 * fina - 0.22 * furo
    return claro, (0.0024 if rustico else 0.0014) * meia + 0.0004 * fina - 0.002 * furo


def _tecido(np, _):
    L = lado("tecido")
    v, u = np.mgrid[0:L, 0:L] / L
    fios = 32
    a, b = np.abs(np.sin(np.pi * fios * u)), np.abs(np.sin(np.pi * fios * v))
    xadrez = (np.floor(u * fios) + np.floor(v * fios)) % 2
    trama = np.where(xadrez > 0, a**0.6, b**0.6)
    return 0.80 + 0.26 * trama + 0.03 * _ruido(np, 31, "tecido", 0.05, 0.05), 0.0005 * trama


FAZ = {"madeira": _madeira, "metal": _metal, "pedra": _pedra, "tecido": _tecido}


_PRONTAS = {}


def desenho(np, material, estilo):
    """(claro, altura) de uma aparência. Guardado: trocar a cor não refaz o desenho."""
    if (material, estilo) not in _PRONTAS:
        _PRONTAS[material, estilo] = FAZ[material](np, estilo)
    return _PRONTAS[material, estilo]


def cor(np, material, estilo, base):
    """Imagem de cor, RGBA de 0 a 1 em sRGB, cuja média é a cor pedida."""
    claro, _ = desenho(np, material, estilo)
    claro = np.clip(claro / claro.mean(), 0.2, 1.8)[..., None]
    rgb = np.array(base, dtype=np.float64)[None, None, :] * claro
    if material == "madeira":
        # o veio escuro puxa para o vermelho
        rgb = rgb * (1 + (claro - 1) * np.array([-0.10, 0.06, 0.16]))
    rgb = np.clip(rgb, 0, 1)
    # cortar no branco e no preto muda a média: acerta de volta
    rgb = np.clip(rgb + (np.array(base) - rgb.mean((0, 1))), 0, 1)
    return np.dstack([rgb, np.ones((lado(material),) * 2)]).astype(np.float32)


def normal(np, material, estilo):
    """Relevo em mapa de normais (OpenGL, Y para cima)."""
    _, h = desenho(np, material, estilo)
    cu, cv = COBRE[material]
    dx = (np.roll(h, -1, 1) - np.roll(h, 1, 1)) / (2 * cu / lado(material))
    dy = (np.roll(h, -1, 0) - np.roll(h, 1, 0)) / (2 * cv / lado(material))
    n = np.dstack([-dx, -dy, np.ones_like(h)])
    n /= np.linalg.norm(n, axis=2, keepdims=True)
    return np.dstack([n * 0.5 + 0.5, np.ones((lado(material),) * 2)]).astype(np.float32)
