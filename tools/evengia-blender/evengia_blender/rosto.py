# SPDX-License-Identifier: GPL-3.0-or-later
"""Marcos do rosto, visemas e expressões básicas. Só contas, sem o Blender.

Convenção da cena: frente em -Y, Z para cima, lado esquerdo (.L) em +X. Medidas dos deslocamentos em
alturas de cabeça (do queixo ao topo).
"""

from math import cos, exp, sin, sqrt

VISEMAS = (
    "visema_a",
    "visema_e",
    "visema_i",
    "visema_o",
    "visema_u",
    "visema_m",
    "visema_f",
    "visema_l",
    "visema_s",
)
EXPRESSOES = ("piscar.L", "piscar.R", "sorrir", "triste", "bravo", "surpreso", "abrir_boca")
NOMES = (*VISEMAS, *EXPRESSOES)
PONTOS_MIN = 150


def _linha_da_boca(pontos, normais, nariz, h):
    """Altura em que os lábios se encontram: logo acima a pele olha para baixo, logo abaixo olha para cima.
    None se não houver sulco nem fenda."""
    perto = [
        (p[2], n[2])
        for p, n in zip(pontos, normais, strict=True)
        if abs(p[0] - nariz[0]) < 0.05 * h and p[1] < nariz[1] + 0.12 * h and abs(n[2]) > 0.25
    ]
    melhor, nota = None, 0.0
    for k in range(41):
        # o sulco sob o nariz e o do queixo têm o mesmo sinal: ficam fora da busca ou pesam pouco
        z = nariz[2] - (0.10 + 0.16 * k / 40) * h
        cima = sum(-n for q, n in perto if z <= q < z + 0.03 * h and n < 0)
        baixo = sum(n for q, n in perto if z - 0.03 * h < q <= z and n > 0)
        v = min(cima, baixo) * exp(-(((nariz[2] - z) / h - 0.165) / 0.06) ** 2)
        if v > nota:
            melhor, nota = z, v
    return melhor


def marcos(pontos, manuais=None, normais=None):
    """Boca, olhos e sobrancelhas a partir dos pontos da cabeça (e das normais, para achar os lábios).
    `ValueError` se não parece um rosto."""
    if len(pontos) < PONTOS_MIN:
        raise ValueError(f"a cabeça tem só {len(pontos)} vértices: o rosto precisa de ao menos {PONTOS_MIN}")
    lo = [min(p[i] for p in pontos) for i in range(3)]
    hi = [max(p[i] for p in pontos) for i in range(3)]
    h = hi[2] - lo[2]
    if h <= 1e-6:
        raise ValueError("cabeça sem altura")

    def faixa(a, b, largura):
        cx = (lo[0] + hi[0]) / 2
        return [p for p in pontos if lo[2] + a * h <= p[2] <= lo[2] + b * h and abs(p[0] - cx) < largura * h]

    # nariz: o ponto mais avançado do meio do rosto
    meio = faixa(0.25, 0.6, 0.12)
    if not meio:
        raise ValueError("não achei o nariz: informe os marcos")
    nariz = min(meio, key=lambda p: p[1])
    cx = nariz[0]

    def frente(x, z, raio):
        perto = [p for p in pontos if abs(p[0] - x) < raio * h and abs(p[2] - z) < raio * h]
        return min((p[1] for p in perto), default=nariz[1] + 0.08 * h)

    zb = (_linha_da_boca(pontos, normais, nariz, h) if normais else None) or nariz[2] - 0.165 * h
    # o nariz tem de sobressair do que está logo ao lado; numa bola ou capacete a
    # curva sozinha já dá uns 2% da altura
    ao_lado = [p[1] for p in pontos if 0.08 * h <= abs(p[0] - cx) <= 0.16 * h and abs(p[2] - nariz[2]) < 0.05 * h]
    if not ao_lado or min(ao_lado) - nariz[1] < 0.035 * h:
        raise ValueError("a cabeça não tem um rosto reconhecível de frente para -y: informe os marcos")
    zo = nariz[2] + 0.17 * h
    m = {
        "altura": h,
        "boca": (cx, frente(cx, zb, 0.05), zb),
        "canto.L": (cx + 0.12 * h, frente(cx + 0.12 * h, zb, 0.05), zb),
        "canto.R": (cx - 0.12 * h, frente(cx - 0.12 * h, zb, 0.05), zb),
        "queixo": (cx, frente(cx, lo[2] + 0.06 * h, 0.06), lo[2] + 0.06 * h),
    }
    for lado, s in (("L", 1), ("R", -1)):
        x = cx + s * 0.15 * h
        m[f"olho.{lado}"] = (x, frente(x, zo, 0.05), zo)
        m[f"sobrancelha.{lado}"] = (x, frente(x, zo + 0.09 * h, 0.05), zo + 0.09 * h)
    for nome, p in (manuais or {}).items():
        if nome not in m or nome == "altura":
            raise ValueError(f"marco desconhecido: {nome} (há: {', '.join(sorted(set(m) - {'altura'}))})")
        if not isinstance(p, (list, tuple)) or len(p) != 3:
            raise ValueError(f"marco {nome} precisa de três números")
        m[nome] = tuple(float(x) for x in p)
    return m


def _peso(p, c, rx, rz, h, fundo=0.16):
    """Influência suave em volta de um marco; a nuca fica de fora."""
    y = max(0.0, p[1] - c[1])
    d = ((p[0] - c[0]) / (rx * h)) ** 2 + ((p[2] - c[2]) / (rz * h)) ** 2 + (y / (fundo * h)) ** 2
    return exp(-1.5 * d) if d < 4 else 0.0


def _abertura(p, b, h):
    """1 no meio da boca, 0 nos cantos, onde os lábios continuam presos um ao outro."""
    return sqrt(max(0.0, 1 - ((p[0] - b[0]) / (0.13 * h)) ** 2))


# boca: (abertura, largura, avanço dos lábios, sobe os cantos, aperta os lábios)
BOCAS = {
    "visema_a": (0.09, 0.0, 0.0, 0.0, 0.0),
    "visema_e": (0.045, 0.02, 0.0, 0.004, 0.0),
    "visema_i": (0.025, 0.035, -0.004, 0.008, 0.0),
    "visema_o": (0.065, -0.035, 0.022, 0.0, 0.0),
    "visema_u": (0.03, -0.05, 0.034, 0.0, 0.0),
    "visema_m": (0.0, 0.0, -0.006, 0.0, 0.012),
    "visema_f": (0.018, 0.008, -0.004, 0.0, 0.004),
    "visema_l": (0.045, 0.0, 0.0, 0.0, 0.0),
    "visema_s": (0.014, 0.024, 0.0, 0.002, 0.0),
    "abrir_boca": (0.12, -0.012, 0.0, 0.0, 0.0),
    "sorrir": (0.012, 0.05, -0.006, 0.052, 0.0),
    "triste": (0.0, -0.012, 0.01, -0.058, 0.0),
    "bravo": (0.0, -0.03, 0.012, -0.04, 0.016),
    "surpreso": (0.085, -0.03, 0.012, 0.0, 0.0),
}
# sobrancelhas: (sobe, sobe a ponta de dentro, junta)
TESTAS = {
    "sorrir": (0.016, 0.0, 0.0),
    "triste": (-0.03, 0.12, 0.014),
    "bravo": (-0.022, -0.075, 0.035),
    "surpreso": (0.075, 0.01, 0.0),
}
# pálpebras: (quanto a de cima fecha, quanto a de baixo sobe); negativo abre mais
OLHOS = {"sorrir": (0.12, 0.45), "triste": (0.25, 0.0), "bravo": (0.12, 0.35), "surpreso": (-0.35, -0.15)}


def _palpebras(p, o, h, cima, baixo):
    """Deslocamento vertical das pálpebras de um olho."""
    w = _peso(p, o, 0.1, 0.075, h, 0.08)
    meio = o[2] - 0.015 * h
    if p[2] > meio:
        # a de cima desce até pouco abaixo do meio do olho
        return -w * cima * min(p[2] - meio, 0.06 * h)
    return w * baixo * min(meio - p[2], 0.04 * h)


def separar_labios(pontos, normais, vizinhos, m):
    """Para cada ponto, se ele vai com o queixo. Na fenda quem decide é a normal; depois, a maioria dos
    vizinhos corrige os isolados, que virariam pontas no meio da boca aberta."""
    h, zb = m["altura"], m["boca"][2]

    def inicial(p, n):
        if abs(p[2] - zb) < 0.022 * h and abs(n[2]) > 0.5:
            return n[2] > 0
        return p[2] <= zb

    embaixo = [inicial(p, n) for p, n in zip(pontos, normais, strict=True)]
    faixa = [i for i, p in enumerate(pontos) if abs(p[2] - zb) < 0.08 * h and vizinhos[i]]
    for _ in range(6):
        novo = list(embaixo)
        for i in faixa:
            votos = sum(1 if embaixo[j] else -1 for j in vizinhos[i])
            if votos:
                novo[i] = votos > 0
        if novo == embaixo:
            break
        embaixo = novo
    return embaixo


def deslocamento(nome, p, m, embaixo=None):
    """Quanto o ponto `p` se move na forma `nome` com peso 1. `embaixo` = vai com o queixo
    (`separar_labios`); sem ele, decide a altura."""
    h = m["altura"]
    x = y = z = 0.0
    if nome.startswith("piscar."):
        return (x, y, _palpebras(p, m[f"olho.{nome[-1]}"], h, 1.0, 0.0))
    abre, largura, avanco, canto, aperta = BOCAS[nome]
    b = m["boca"]
    lado = 1 if p[0] >= b[0] else -1
    if embaixo is None:
        embaixo = p[2] <= b[2]
    w = _peso(p, b, 0.17, 0.12, h)
    if w:
        x += w * lado * largura * h * min(1.0, abs(p[0] - b[0]) / (0.1 * h))
        y -= w * avanco * h
        z += w * (1 if embaixo else -1) * aperta * h
        # o lábio de cima sobe pouco; o de baixo vai com o queixo
        if not embaixo:
            z += w * 0.16 * abre * h * _abertura(p, b, h)
    if embaixo and abre:
        q = m["queixo"]
        # do lábio ao queixo a mandíbula vai inteira; dos lados e no pescoço vai parando
        centro = (b[0], min(b[1], q[1]), min(max(p[2], q[2]), b[2]))
        junto = _abertura(p, b, h)
        longe = min(1.0, max(0.0, b[2] - p[2]) / (0.14 * h))
        w = _peso(p, centro, 0.24, 0.14, h, 0.34) * (junto + (1 - junto) * longe)
        # ela gira na articulação, perto da orelha: o queixo desce e recua, em vez de esticar o rosto
        ey, ez = b[1] + 0.42 * h, b[2] + 0.12 * h
        a = abre / 0.42
        dy, dz = p[1] - ey, p[2] - ez
        y += w * (dy * cos(a) - dz * sin(a) - dy)
        z += w * (dy * sin(a) + dz * cos(a) - dz)
    if canto:
        c = m["canto.L" if lado > 0 else "canto.R"]
        z += _peso(p, c, 0.11, 0.11, h) * canto * h
    if nome in TESTAS:
        sobe, dentro, junta = TESTAS[nome]
        s = m["sobrancelha.L" if lado > 0 else "sobrancelha.R"]
        # a testa acompanha aos poucos; para baixo para logo, senão a sobrancelha fecharia o olho
        w = _peso(p, s, 0.16, 0.17 if p[2] > s[2] else 0.05, h, 0.14)
        t = max(0.0, 1 - abs(p[0] - b[0]) / (0.2 * h))
        z += w * (sobe + dentro * t) * h
        x -= w * lado * junta * h
        cima, baixo = OLHOS[nome]
        z += _palpebras(p, m["olho.L" if lado > 0 else "olho.R"], h, cima, baixo)
    return (x, y, z)
