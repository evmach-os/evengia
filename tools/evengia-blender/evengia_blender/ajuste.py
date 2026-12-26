# SPDX-License-Identifier: GPL-3.0-or-later
"""Marcos do corpo e ossos a partir dos pontos da malha. Só contas, sem o Blender.

Convenção da cena: metros, Z para cima, frente em -Y, o costume do Blender (vira +Z no glTF). O lado
esquerdo (.L) fica em +X. As contas de `marcos_humanoide` e `marcos_quadrupede` são feitas com o corpo
virado para +Y; `marcos` faz a troca na entrada e na saída.
"""

from bisect import bisect_left, bisect_right

HUMANOIDE = "humanoide"
QUADRUPEDE = "quadrupede"
LADOS = (("L", -1.0), ("R", 1.0))


def _media(pontos):
    n = len(pontos)
    return tuple(sum(p[i] for p in pontos) / n for i in range(3))


def _entre(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def _mais(p, x=0.0, y=0.0, z=0.0):
    return (p[0] + x, p[1] + y, p[2] + z)


class Nuvem:
    """Pontos ordenados por altura, para fatiar rápido."""

    def __init__(self, pontos):
        if len(pontos) < 4:
            raise ValueError("malha com pontos de menos para ajustar a armadura")
        self.p = sorted(pontos, key=lambda q: q[2])
        self.z = [q[2] for q in self.p]
        self.min = tuple(min(q[i] for q in self.p) for i in range(3))
        self.max = tuple(max(q[i] for q in self.p) for i in range(3))
        self.altura = self.max[2] - self.min[2]
        if self.altura <= 1e-6:
            raise ValueError("malha sem altura")
        self.cx = (self.min[0] + self.max[0]) / 2

    def fatia(self, z0, z1):
        return self.p[bisect_left(self.z, z0) : bisect_right(self.z, z1)]

    def fundo(self, z, x, raio, padrao):
        """Y do meio do corpo na altura `z`, perto de `x`."""
        perto = [q[1] for q in self.fatia(z - raio, z + raio) if abs(q[0] - x) < raio * 2]
        return (min(perto) + max(perto)) / 2 if perto else padrao


def _no_membro(pontos, a, b, t, raio, padrao):
    """Meio do braço ou da perna na fração `t` de `a` até `b`: segue o membro dobrado, que a reta corta."""
    ab = [b[i] - a[i] for i in range(3)]
    c2 = sum(x * x for x in ab)
    if c2 <= 1e-12:
        return padrao
    alvo = _entre(a, b, t)
    perto = []
    for q in pontos:
        k = sum((q[i] - a[i]) * ab[i] for i in range(3)) / c2
        if abs(k - t) < 0.045 and sum((q[i] - alvo[i]) ** 2 for i in range(3)) < raio * raio:
            perto.append(q)
    if len(perto) < 6:
        return padrao
    return tuple((min(q[i] for q in perto) + max(q[i] for q in perto)) / 2 for i in range(3))


def marcos_humanoide(pontos):
    """Marcos de um corpo em pé, em T, em A ou de braços caídos."""
    n = Nuvem(pontos)
    h, z0, cx = n.altura, n.min[2], n.cx
    cy = (n.min[1] + n.max[1]) / 2
    # virilha: a fatia mais baixa que tem corpo no meio
    virilha = z0 + 0.47 * h
    passo = 0.01 * h
    for i in range(40, 56):
        z = z0 + i * passo
        if any(abs(q[0] - cx) < 0.02 * h for q in n.fatia(z, z + passo)):
            virilha = z
            break
    m = {}

    def meio(z):
        return (cx, n.fundo(z, cx, 0.03 * h, cy), z)

    m["quadril"] = meio(virilha + 0.05 * h)
    m["pescoco"] = meio(z0 + 0.84 * h)
    m["cabeca"] = meio(z0 + 0.88 * h)
    m["topo"] = _mais(m["cabeca"], z=n.max[2] - m["cabeca"][2])
    m["coluna"] = _entre(m["quadril"], m["pescoco"], 0.25)
    m["peito"] = _entre(m["quadril"], m["pescoco"], 0.58)
    for lado, s in LADOS:
        # ponta da mão: o extremo lateral acima dos joelhos
        braco = [q for q in n.fatia(z0 + 0.3 * h, z0 + 0.95 * h) if (q[0] - cx) * s > 0]
        ponta = None
        if braco:
            alcance = max((q[0] - cx) * s for q in braco)
            if alcance > 0.22 * h:
                ponta = _media([q for q in braco if (q[0] - cx) * s > alcance - 0.03 * h])
        if ponta is None:
            ponta = (cx + s * 0.17 * h, cy, z0 + 0.43 * h)
        zo = z0 + 0.81 * h
        if ponta[2] > z0 + 0.72 * h:
            zo = min(max(ponta[2], z0 + 0.76 * h), z0 + 0.86 * h)
        ombro = (cx + s * 0.105 * h, n.fundo(zo, cx + s * 0.105 * h, 0.03 * h, cy), zo)
        m[f"clavicula.{lado}"] = (cx + s * 0.025 * h, ombro[1], zo)
        m[f"ombro.{lado}"] = ombro
        cotovelo = _mais(_entre(ombro, ponta, 0.42), y=-0.008 * h)
        pulso = _entre(ombro, ponta, 0.78)
        if braco and alcance > 0.22 * h:
            cotovelo = _no_membro(braco, ombro, ponta, 0.42, 0.09 * h, cotovelo)
            pulso = _no_membro(braco, ombro, ponta, 0.78, 0.07 * h, pulso)
        m[f"cotovelo.{lado}"], m[f"pulso.{lado}"] = cotovelo, pulso
        m[f"mao.{lado}"] = ponta
        # pé: o que toca o chão deste lado
        pes = [q for q in n.fatia(z0, z0 + 0.05 * h) if (q[0] - cx) * s > 0]
        if pes:
            px = sum(q[0] for q in pes) / len(pes)
            tras, frente = min(q[1] for q in pes), max(q[1] for q in pes)
        else:
            px, tras, frente = cx + s * 0.055 * h, cy - 0.04 * h, cy + 0.1 * h
        compr = max(frente - tras, 0.04 * h)
        tornozelo = (px, tras + 0.3 * compr, z0 + 0.045 * h)
        coxa = (cx + s * min(max(abs(px - cx), 0.04 * h), 0.075 * h), m["quadril"][1], virilha + 0.03 * h)
        m[f"coxa.{lado}"] = coxa
        joelho = _mais(_entre(coxa, tornozelo, 0.5), y=0.01 * h)
        perna = [q for q in n.fatia(z0 + 0.15 * h, z0 + 0.4 * h) if (q[0] - cx) * s > 0]
        m[f"joelho.{lado}"] = _mais(_no_membro(perna, coxa, tornozelo, 0.5, 0.08 * h, joelho), y=0.006 * h)
        m[f"tornozelo.{lado}"] = tornozelo
        m[f"bola.{lado}"] = (px, tras + 0.72 * compr, z0 + 0.012 * h)
        m[f"dedo.{lado}"] = (px, tras + compr, z0 + 0.012 * h)
    return m


def marcos_quadrupede(pontos):
    """Marcos de um animal de quatro patas, de frente para +Y."""
    n = Nuvem(pontos)
    h, z0, cx = n.altura, n.min[2], n.cx
    y0, c = n.min[1], n.max[1] - n.min[1]
    if c <= 1e-6:
        raise ValueError("malha sem comprimento")
    chao = n.fatia(z0, z0 + 0.08 * h)
    ys = [q[1] for q in chao]
    meio_y = (min(ys) + max(ys)) / 2
    m = {}

    def pata(s, frente):
        g = [q for q in chao if (q[0] - cx) * s > 0 and (q[1] > meio_y) == frente]
        return _media(g) if g else (cx + s * 0.08 * c, y0 + c * (0.72 if frente else 0.18), z0)

    patas = {(lado, f): pata(s, f) for lado, s in LADOS for f in (False, True)}
    yt = (patas["L", False][1] + patas["R", False][1]) / 2
    yf = (patas["L", True][1] + patas["R", True][1]) / 2
    if yf - yt < 0.1 * c:
        yt, yf = y0 + 0.2 * c, y0 + 0.72 * c
    # tronco: entre as patas, perto do meio
    tronco = [q[2] for q in n.p if yt + 0.2 * (yf - yt) < q[1] < yf - 0.2 * (yf - yt)]
    dorso, ventre = (max(tronco), min(tronco)) if tronco else (z0 + 0.75 * h, z0 + 0.45 * h)
    if dorso - ventre < 0.05 * h:
        ventre = dorso - 0.25 * h
    zc = dorso - 0.3 * (dorso - ventre)
    m["quadril"] = (cx, yt, zc)
    m["coluna"] = (cx, yt + 0.4 * (yf - yt), zc)
    m["peito"] = (cx, yt + 0.75 * (yf - yt), zc)
    m["pescoco"] = (cx, yf + 0.05 * c, zc + 0.05 * h)
    frente = [q for q in n.p if q[1] > yf + 0.05 * c and q[2] > ventre]
    if frente:
        lim = max(q[1] for q in frente)
        focinho = _media([q for q in frente if q[1] > lim - 0.04 * c])
        alto = max(q[2] for q in frente)
    else:
        focinho, alto = (cx, n.max[1], n.max[2]), n.max[2]
    focinho = (cx, focinho[1], focinho[2])
    m["cabeca"] = (cx, focinho[1] - 0.45 * (focinho[1] - m["pescoco"][1]), (alto + focinho[2]) / 2)
    m["topo"] = focinho
    cauda = [q for q in n.p if q[1] < yt - 0.05 * c and q[2] > z0 + 0.1 * h]
    fim = min(cauda, key=lambda q: q[1]) if cauda else (cx, yt - 0.12 * c, zc - 0.1 * h)
    m["cauda"] = (cx, yt - 0.03 * c, zc + 0.02 * h)
    m["cauda_fim"] = (cx, min(fim[1], m["cauda"][1] - 0.02 * c), fim[2])
    m["cauda_meio"] = _entre(m["cauda"], m["cauda_fim"], 0.5)
    for lado, _ in LADOS:
        for f, nomes in (
            (False, ("coxa", "joelho", "tornozelo", "bola", "dedo")),
            (True, ("ombro", "cotovelo", "pulso", "bola_mao", "mao")),
        ):
            p = patas[lado, f]
            alto_p = (p[0], (yf if f else yt), zc - 0.15 * (dorso - ventre))
            chao_p = (p[0], p[1], z0 + 0.02 * h)
            dy = -0.02 * c if f else 0.03 * c
            m[f"{nomes[0]}.{lado}"] = alto_p
            m[f"{nomes[1]}.{lado}"] = _mais(_entre(alto_p, chao_p, 0.42), y=dy)
            m[f"{nomes[2]}.{lado}"] = _mais(_entre(alto_p, chao_p, 0.78), y=-0.4 * abs(dy))
            m[f"{nomes[3]}.{lado}"] = chao_p
            m[f"{nomes[4]}.{lado}"] = _mais(chao_p, y=0.04 * c)
    return m


def ossos(tipo, m):
    """Lista de (nome, pai, começo, fim) na ordem de criação; o pai vem antes."""
    o = [
        ("quadril", None, m["quadril"], m["coluna"]),
        ("coluna", "quadril", m["coluna"], m["peito"]),
        ("peito", "coluna", m["peito"], m["pescoco"]),
        ("pescoco", "peito", m["pescoco"], m["cabeca"]),
        ("cabeca", "pescoco", m["cabeca"], m["topo"]),
    ]
    if tipo == QUADRUPEDE:
        o += [
            ("cauda1", "quadril", m["cauda"], m["cauda_meio"]),
            ("cauda2", "cauda1", m["cauda_meio"], m["cauda_fim"]),
        ]
    for lado, _ in LADOS:

        def p(nome, lado=lado):
            return m[f"{nome}.{lado}"]

        o += [
            (f"coxa.{lado}", "quadril", p("coxa"), p("joelho")),
            (f"canela.{lado}", f"coxa.{lado}", p("joelho"), p("tornozelo")),
            (f"pe.{lado}", f"canela.{lado}", p("tornozelo"), p("bola")),
            (f"dedos.{lado}", f"pe.{lado}", p("bola"), p("dedo")),
        ]
        if tipo == HUMANOIDE:
            o += [
                (f"clavicula.{lado}", "peito", p("clavicula"), p("ombro")),
                (f"braco.{lado}", f"clavicula.{lado}", p("ombro"), p("cotovelo")),
                (f"antebraco.{lado}", f"braco.{lado}", p("cotovelo"), p("pulso")),
                (f"mao.{lado}", f"antebraco.{lado}", p("pulso"), p("mao")),
            ]
        else:
            o += [
                (f"braco.{lado}", "peito", p("ombro"), p("cotovelo")),
                (f"antebraco.{lado}", f"braco.{lado}", p("cotovelo"), p("pulso")),
                (f"mao.{lado}", f"antebraco.{lado}", p("pulso"), p("bola_mao")),
                (f"dedos_mao.{lado}", f"mao.{lado}", p("bola_mao"), p("mao")),
            ]
    # osso sem comprimento some no Blender
    prontos = []
    for nome, pai, a, b in o:
        if sum((b[i] - a[i]) ** 2 for i in range(3)) < 1e-8:
            b = _mais(b, z=0.01)
        prontos.append((nome, pai, a, b))
    return prontos


def meia_volta(p):
    """Troca +Y por -Y sem mudar a mão do corpo. Aplicar duas vezes devolve o ponto."""
    return (-p[0], -p[1], p[2])


def marcos(tipo, pontos, manuais=None):
    """Marcos automáticos, na convenção da cena, com os informados por cima."""
    virados = [meia_volta(p) for p in pontos]
    m = marcos_humanoide(virados) if tipo == HUMANOIDE else marcos_quadrupede(virados)
    m = {k: meia_volta(p) for k, p in m.items()}
    for nome, p in (manuais or {}).items():
        if nome not in m:
            raise ValueError(f"marco desconhecido: {nome} (há: {', '.join(sorted(m))})")
        if not isinstance(p, (list, tuple)) or len(p) != 3:
            raise ValueError(f"marco {nome} precisa de três números")
        m[nome] = tuple(float(x) for x in p)
    return m


def pesos_por_distancia(ponto, segmentos, quantos=4):
    """Pesos de reserva: inverso da quarta potência da distância a cada osso. `segmentos` = [(nome, a, b)]."""
    ds = []
    for nome, a, b in segmentos:
        ab = [b[i] - a[i] for i in range(3)]
        ap = [ponto[i] - a[i] for i in range(3)]
        c = sum(x * x for x in ab)
        t = min(max(sum(x * y for x, y in zip(ab, ap, strict=True)) / c, 0.0), 1.0) if c > 0 else 0.0
        d2 = sum((ap[i] - ab[i] * t) ** 2 for i in range(3))
        ds.append((d2, nome))
    ds.sort()
    pesos = [(nome, 1.0 / (d2 + 1e-8) ** 2) for d2, nome in ds[:quantos]]
    soma = sum(p for _, p in pesos)
    return [(nome, p / soma) for nome, p in pesos]


def estimar_frente(pontos):
    """Para onde olha um corpo em pé: ("-y", confiança de 0 a 1). Usa os pés, que avançam além do
    tornozelo, e o nariz e o queixo, que avançam além do meio da cabeça. Confiança baixa = não dá para
    saber só pela forma."""
    n = Nuvem(pontos)
    h, z0 = n.altura, n.min[2]

    def meio(ps):
        return tuple((min(p[i] for p in ps) + max(p[i] for p in ps)) / 2 for i in (0, 1))

    votos = []
    pes, canelas = n.fatia(z0, z0 + 0.035 * h), n.fatia(z0 + 0.09 * h, z0 + 0.16 * h)
    if pes and canelas:
        a, b = meio(pes), meio(canelas)
        votos.append(((a[0] - b[0]) / h, (a[1] - b[1]) / h, 1.0))
    # rosto: a parte de baixo da cabeça avança mais do que a do alto
    rosto, alto = n.fatia(z0 + 0.89 * h, z0 + 0.95 * h), n.fatia(z0 + 0.96 * h, z0 + 1.0 * h)
    if rosto and alto:
        a, b = meio(rosto), meio(alto)
        votos.append(((a[0] - b[0]) / h, (a[1] - b[1]) / h, 0.6))
    x = sum(v[0] * v[2] for v in votos)
    y = sum(v[1] * v[2] for v in votos)
    forca = max(abs(x), abs(y))
    if forca < 1e-6:
        return "-y", 0.0
    eixo = ("+x" if x > 0 else "-x") if abs(x) > abs(y) else ("+y" if y > 0 else "-y")
    # 3% da altura já é um pé bem visível; direções parecidas nos dois eixos tiram a certeza
    nitidez = 1 - min(abs(x), abs(y)) / forca
    return eixo, min(1.0, forca / 0.03) * nitidez
