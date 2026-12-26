# SPDX-License-Identifier: GPL-3.0-or-later
"""Clipes prontos, descritos como movimento do corpo e não de uma armadura. Só contas, sem o Blender.

As receitas são escritas para um corpo virado para +Y; `quadros` as entrega na convenção da cena
(frente em -Y). Cada quadro dá, por osso, um giro em graus (x, y, z) nos eixos do corpo, relativo ao pai:

- x positivo leva para a frente o que pende (coxa, braço) e para trás o que sobe (tronco);
- y é a inclinação lateral e z o giro em pé (positivo = para a esquerda);
- `raiz` é o deslocamento do quadril, em alturas de quadril.

Os braços partem de pendentes, então a mesma receita serve para malha em T ou em A.
"""

from math import cos, degrees, pi, sin

from .ajuste import HUMANOIDE

NOMES = ("parado", "andar", "correr", "pular", "cair", "atacar", "ferido", "morrer", "agachar", "nadar")
DURACAO = {
    "parado": 3.0,
    "andar": 1.0,
    "correr": 0.64,
    "pular": 0.8,
    "cair": 1.0,
    "atacar": 0.7,
    "ferido": 0.5,
    "morrer": 1.6,
    "agachar": 3.0,
    "nadar": 1.6,
}
# clipes presos ao chão: o ponto mais baixo do corpo encosta nele em todos os quadros
NO_CHAO = {"parado", "andar", "atacar", "ferido", "morrer", "agachar"}
CICLICOS = {"parado", "andar", "correr", "cair", "agachar", "nadar"}


def _suave(t):
    t = min(max(t, 0.0), 1.0)
    return t * t * (3 - 2 * t)


def _somar(a, b):
    r = dict(a)
    for k, v in b.items():
        r[k] = tuple(x + y for x, y in zip(r.get(k, (0, 0, 0)), v, strict=True))
    return r


def _chaves(f, lista):
    """Mistura suave entre poses-chave [(fração, pose)]."""
    for (t0, a), (t1, b) in zip(lista, lista[1:], strict=False):
        if f <= t1:
            u = _suave((f - t0) / (t1 - t0))
            nomes = set(a) | set(b)
            zero = (0.0, 0.0, 0.0)
            return {
                n: tuple(x + (y - x) * u for x, y in zip(a.get(n, zero), b.get(n, zero), strict=True))
                for n in nomes
            }
    return dict(lista[-1][1])


def _dois(nome, x=0.0, y=0.0, z=0.0):
    """Os dois lados, com inclinação e giro espelhados."""
    return {f"{nome}.L": (x, y, z), f"{nome}.R": (x, -y, -z)}


# ---- humanoide ----

RELAXADO = {
    **_dois("braco", 4, 6),
    **_dois("antebraco", 12),
    **_dois("coxa", 1, 2),
    **_dois("canela", -2),
}
# a cápsula agachada da engine tem esta fração da altura (FRACAO_AGACHADO, em crates/rigid)
FRACAO_AGACHADO = 0.55
# coxa + canela + pé + quadril somam zero: a sola fica plana em qualquer profundidade
AGACHADO = {
    "raiz": (0, -0.04, -0.6),
    "quadril": (-28, 0, 0),
    "coluna": (-20, 0, 0),
    "peito": (-12, 0, 0),
    "pescoco": (42, 0, 0),
    **_dois("coxa", 128, 11),
    **_dois("canela", -142),
    **_dois("pe", 42),
    **_dois("braco", 58, 10),
    **_dois("antebraco", 62),
}


def _escalar(pose, k):
    return {n: tuple(x * k for x in v) for n, v in pose.items()}


def _passada(f, coxa, joelho, braco, cotovelo, tronco, sobe, giro):
    p = {
        "raiz": (0.012 * sin(2 * pi * f), 0, -sobe + sobe * cos(4 * pi * f)),
        "quadril": (-tronco * 0.5, 0, -giro * sin(2 * pi * f)),
        "coluna": (-tronco * 0.3, 0, giro * sin(2 * pi * f)),
        "peito": (-tronco * 0.2, 0, giro * sin(2 * pi * f)),
        "pescoco": (tronco * 0.6, 0, -giro * sin(2 * pi * f)),
    }
    for lado, fase in (("L", 0.0), ("R", 0.5)):
        a = 2 * pi * (f + fase)
        balanco = sin(a)
        # a perna que volta para a frente dobra o joelho
        dobra = 6 + joelho * max(0.0, cos(a + 0.35)) ** 1.5
        frente = coxa * balanco + 0.18 * dobra
        p[f"coxa.{lado}"] = (frente, 0, 0)
        p[f"canela.{lado}"] = (-dobra, 0, 0)
        # o pé fica paralelo ao chão no apoio e aponta para baixo na saída
        p[f"pe.{lado}"] = (0.55 * (dobra - frente) - 14 * max(0.0, -balanco) ** 3, 0, 0)
        p[f"dedos.{lado}"] = (22 * max(0.0, -balanco) ** 4, 0, 0)
        p[f"braco.{lado}"] = (-braco * balanco, 6 if lado == "L" else -6, 0)
        p[f"antebraco.{lado}"] = (cotovelo - braco * 0.35 * balanco, 0, 0)
    return p


def _humanoide(nome, f, fundo=1.0):
    s = sin(2 * pi * f)
    if nome == "parado":
        # o peso passa de um pé para o outro sem os pés saírem do lugar: a perna inclina o que o quadril anda
        lado = 0.022 * s
        inclina = degrees(lado)
        ar = 0.5 - 0.5 * cos(2 * pi * f)
        return _somar(
            RELAXADO,
            {
                "raiz": (lado, 0, 0),
                "coxa.L": (0, inclina, 0),
                "coxa.R": (0, inclina, 0),
                "pe.L": (0, -inclina, 0),
                "pe.R": (0, -inclina, 0),
                "coluna": (1.2 * ar, -1.6 * s, 0),
                "peito": (4.5 * ar, -0.8 * s, 1.5 * s),
                "pescoco": (-4.0 * ar, 1.6 * s, 2.5 * s),
                **_dois("clavicula", 0, 5.0 * ar),
                **_dois("braco", -3.0 * ar, 2.5 * ar),
                **_dois("antebraco", 5.0 * ar),
            },
        )
    if nome == "andar":
        return _passada(f, 26, 52, 24, 16, 4, 0.012, 5)
    if nome == "correr":
        return _passada(f, 46, 95, 48, 82, 16, 0.035, 9)
    if nome == "agachar":
        ar = 0.5 - 0.5 * cos(2 * pi * f)
        return _somar(
            _escalar(AGACHADO, fundo),
            {"peito": (4.0 * ar, 0, 2 * s), "pescoco": (-3.5 * ar, 0, 3 * s), **_dois("braco", -4 * ar, 2 * ar)},
        )
    if nome == "pular":
        impulso = _escalar(AGACHADO, 0.42)
        impulso.update(_dois("braco", -35, 8))
        esticado = {
            "coluna": (5, 0, 0),
            **_dois("braco", 130, 10),
            **_dois("antebraco", 15),
            **_dois("coxa", -8, 2),
            **_dois("canela", -8),
            **_dois("pe", -38),
        }
        recolhido = {
            "coluna": (-8, 0, 0),
            **_dois("braco", 75, 28),
            **_dois("antebraco", 35),
            **_dois("coxa", 48, 4),
            **_dois("canela", -70),
            **_dois("pe", -12),
        }
        return _chaves(f, [(0, RELAXADO), (0.25, impulso), (0.48, esticado), (0.8, recolhido), (1, _queda(0.0))])
    if nome == "cair":
        return _queda(f)
    if nome == "atacar":
        armado = {
            "raiz": (0, -0.03, -0.03),
            "quadril": (0, 0, -12),
            "coluna": (3, 0, -14),
            "peito": (3, 0, -18),
            "pescoco": (0, 0, 30),
            "braco.R": (110, -35, 0),
            "antebraco.R": (105, 0, 0),
            "braco.L": (38, 10, 0),
            "antebraco.L": (60, 0, 0),
            "coxa.L": (22, 4, 0),
            "canela.L": (-22, 0, 0),
            "coxa.R": (-12, -6, 0),
            "canela.R": (-14, 0, 0),
        }
        golpe = {
            "raiz": (0, 0.12, -0.07),
            "quadril": (-6, 0, 16),
            "coluna": (-10, 0, 16),
            "peito": (-8, 0, 18),
            "pescoco": (10, 0, -36),
            "braco.R": (112, 4, 0),
            "antebraco.R": (6, 0, 0),
            "braco.L": (-28, 12, 0),
            "antebraco.L": (70, 0, 0),
            "coxa.L": (42, 4, 0),
            "canela.L": (-44, 0, 0),
            "coxa.R": (-28, -6, 0),
            "canela.R": (-12, 0, 0),
            "pe.R": (-22, 0, 0),
        }
        return _chaves(f, [(0, RELAXADO), (0.35, armado), (0.5, golpe), (0.65, golpe), (1, RELAXADO)])
    if nome == "ferido":
        dor = {
            "raiz": (0, -0.05, -0.04),
            "quadril": (6, 0, 6),
            "coluna": (12, 0, 10),
            "peito": (8, 0, 8),
            "pescoco": (-26, 0, 0),
            **_dois("braco", 32, 24),
            **_dois("antebraco", 62),
            **_dois("coxa", 14, 4),
            **_dois("canela", -30),
        }
        return _chaves(f, [(0, RELAXADO), (0.3, dor), (1, RELAXADO)])
    if nome == "morrer":
        cede = {
            "quadril": (-8, 0, 0),
            "coluna": (-12, 0, 6),
            "pescoco": (-22, 0, 0),
            **_dois("coxa", 48, 5),
            **_dois("canela", -88),
            **_dois("pe", 30),
            **_dois("braco", 10, 8),
            **_dois("antebraco", 22),
        }
        # de joelhos, coxa quase em pé e canela no chão para trás
        joelhos = {
            "raiz": (0, 0.06, 0),
            "quadril": (-10, 0, 0),
            "coluna": (-14, 0, 6),
            "pescoco": (-26, 0, 0),
            **_dois("coxa", 16, 6),
            **_dois("canela", -98),
            **_dois("pe", -42),
            **_dois("braco", 22, 14),
            **_dois("antebraco", 26),
        }
        deitado = {
            "raiz": (0, 0.55, 0),
            "quadril": (-90, 0, 0),
            "coluna": (2, 0, 0),
            "peito": (3, 0, 0),
            "pescoco": (8, 0, 38),
            "coxa.L": (2, 8, 0),
            "coxa.R": (10, -16, 0),
            "canela.L": (-6, 0, 0),
            "canela.R": (-24, 0, 0),
            **_dois("pe", -48),
            # de bruços, para a frente do peito é para dentro do chão: os braços abrem de lado
            "braco.L": (-4, 112, 0),
            "braco.R": (-4, -32, 0),
            "antebraco.L": (0, 42, 0),
            "antebraco.R": (0, -8, 0),
        }
        return _chaves(f, [(0, RELAXADO), (0.22, cede), (0.42, joelhos), (0.8, deitado), (1, deitado)])
    if nome == "nadar":
        p = {
            "raiz": (0, 0, 0.02 * s),
            "quadril": (-82, 0, 0),
            "coluna": (4, 0, 9 * s),
            "peito": (4, 0, 9 * s),
            "pescoco": (42, 0, 0),
        }
        for lado, fase, sinal in (("L", 0.0, 1), ("R", 0.5, -1)):
            g = (f + fase) % 1.0
            # braçada completa: por baixo, para trás e de volta por cima
            p[f"braco.{lado}"] = (175 - 360 * g, 12 * sinal, 0)
            p[f"antebraco.{lado}"] = (14 + 46 * max(0.0, sin(2 * pi * g - pi)), 0, 0)
            b = sin(2 * pi * (3 * f + fase))
            p[f"coxa.{lado}"] = (16 * b, 0, 0)
            p[f"canela.{lado}"] = (-14 - 10 * b, 0, 0)
            p[f"pe.{lado}"] = (-42, 0, 0)
        return p
    raise ValueError(f"clipe desconhecido: {nome} (há: {', '.join(NOMES)})")


def _queda(f):
    s, c = sin(2 * pi * f), cos(2 * pi * f)
    return {
        "coluna": (-6 + 2 * s, 0, 0),
        "pescoco": (-8, 0, 0),
        "braco.L": (30 + 10 * s, 78 + 8 * c, 0),
        "braco.R": (30 - 10 * s, -78 - 8 * c, 0),
        **_dois("antebraco", 28),
        "coxa.L": (28 + 8 * s, 5, 0),
        "coxa.R": (12 - 8 * s, -5, 0),
        "canela.L": (-42 - 6 * s, 0, 0),
        "canela.R": (-26 + 6 * s, 0, 0),
        **_dois("pe", -18),
    }


# ---- quadrúpede ----


def _patas(f, fases, coxa, dobra, base=6):
    p = {}
    for (alto, meio, ponta, lado), fase in fases.items():
        a = 2 * pi * (f + fase)
        volta = max(0.0, cos(a + 0.3)) ** 1.5
        # atrás o jarrete dobra para a frente; na frente é o punho que dobra para trás
        p[f"{alto}.{lado}"] = (coxa * sin(a), 0, 0)
        p[f"{meio}.{lado}"] = (-(base + dobra * volta), 0, 0)
        p[f"{ponta}.{lado}"] = ((base + dobra * volta) * (0.8 if alto == "coxa" else -0.5), 0, 0)
    return p


TRAS = ("coxa", "canela", "pe")
FRENTE = ("braco", "antebraco", "mao")


def _fases(te, td, fe, fd):
    return {(*TRAS, "L"): te, (*TRAS, "R"): td, (*FRENTE, "L"): fe, (*FRENTE, "R"): fd}


def _quadrupede(nome, f, fundo=1.0):
    s = sin(2 * pi * f)
    if nome == "parado":
        return {
            "peito": (1.6 * s, 0, 0),
            "pescoco": (5.0 * s, 0, 4 * s),
            "cabeca": (-3.0 * s, 0, 5 * s),
            "cauda1": (0, 0, 14 * s),
            "cauda2": (0, 0, 18 * s),
        }
    if nome == "andar":
        # quatro tempos: trás esquerda, frente esquerda, trás direita, frente direita
        p = _patas(f, _fases(0.0, 0.5, 0.75, 0.25), 20, 34)
        p.update(
            {
                "raiz": (0, 0, -0.012 + 0.008 * cos(4 * pi * f)),
                "coluna": (0, 0, 3 * s),
                "pescoco": (4 * cos(4 * pi * f), 0, -3 * s),
                "cauda1": (0, 0, 8 * s),
            }
        )
        return p
    if nome == "correr":
        p = _patas(f, _fases(0.0, 0.08, 0.5, 0.58), 44, 62)
        p.update(
            {
                "raiz": (0, 0, 0.05 * sin(4 * pi * f) - 0.02),
                "quadril": (7 * s, 0, 0),
                "coluna": (-12 * s, 0, 0),
                "pescoco": (-10 + 8 * s, 0, 0),
                "cauda1": (18 + 8 * s, 0, 0),
            }
        )
        return p
    agachado = {
        "raiz": (0, 0, -0.5),
        **_dois("coxa", 66),
        **_dois("canela", -124),
        **_dois("pe", 58),
        **_dois("braco", 62),
        **_dois("antebraco", -122),
        **_dois("mao", 60),
        "pescoco": (-22, 0, 0),
        "cabeca": (14, 0, 0),
    }
    if nome == "agachar":
        return _somar(agachado, {"pescoco": (2 * s, 0, 0), "cauda1": (0, 0, 10 * s)})
    if nome == "cair":
        p = _patas(f, _fases(0.0, 0.5, 0.25, 0.75), 14, 16, 24)
        p.update({"pescoco": (10, 0, 0), "cauda1": (25 + 8 * s, 0, 0)})
        return p
    if nome == "pular":
        esticado = {
            "quadril": (14, 0, 0),
            **_dois("coxa", -42),
            **_dois("canela", -8),
            **_dois("braco", 46),
            **_dois("antebraco", -20),
            "pescoco": (-10, 0, 0),
        }
        impulso = _escalar(agachado, 0.4)
        return _chaves(f, [(0, {}), (0.28, impulso), (0.5, esticado), (1, _quadrupede("cair", 0.0))])
    if nome == "atacar":
        arma = {"raiz": (0, -0.08, -0.08), "pescoco": (22, 0, 0), "cabeca": (12, 0, 0), **_dois("coxa", 14), **_dois("canela", -26)}
        bote = {
            "raiz": (0, 0.2, 0.02),
            "quadril": (8, 0, 0),
            "pescoco": (-26, 0, 0),
            "cabeca": (-10, 0, 0),
            "braco.R": (56, 0, 0),
            "antebraco.R": (-22, 0, 0),
            "braco.L": (18, 0, 0),
            **_dois("coxa", -24),
        }
        return _chaves(f, [(0, {}), (0.35, arma), (0.52, bote), (0.68, bote), (1, {})])
    if nome == "ferido":
        dor = {"raiz": (0, -0.08, -0.08), "coluna": (0, 0, 12), "pescoco": (18, 0, 24), **_dois("canela", -22), **_dois("antebraco", -18)}
        return _chaves(f, [(0, {}), (0.3, dor), (1, {})])
    if nome == "morrer":
        cede = _somar(_escalar(agachado, 0.7), {"pescoco": (-12, 0, 0)})
        deitado = {
            "raiz": (0.25, 0, -0.78),
            "quadril": (0, 88, 0),
            "pescoco": (-8, 0, 0),
            **_dois("coxa", 12),
            **_dois("canela", -22),
            **_dois("braco", 14),
            **_dois("antebraco", -18),
        }
        return _chaves(f, [(0, {}), (0.4, cede), (0.8, deitado), (1, deitado)])
    if nome == "nadar":
        p = _patas(f, _fases(0.0, 0.5, 0.5, 0.0), 34, 48, 14)
        p.update({"raiz": (0, 0, 0.015 * s), "quadril": (6, 0, 0), "pescoco": (16, 0, 0), "cauda1": (0, 0, 14 * s)})
        return p
    raise ValueError(f"clipe desconhecido: {nome} (há: {', '.join(NOMES)})")


def contato(nome, f):
    """Quanto o clipe se prende ao chão na fração `f`: 1 = encosta, 0 = livre; None = só não atravessa."""
    if nome in NO_CHAO:
        return 1.0
    if nome == "pular":
        return 1.0 - _suave((f - 0.3) / 0.2)
    return None if nome == "correr" else 0.0


def quadros(tipo, nome, fps=30, fundo=1.0):
    """Quadros do clipe na convenção da cena: [(tempo, pose)]. Nos ciclos, o último é igual ao primeiro.
    `fundo` regula a profundidade de `agachar` ao tamanho do corpo."""
    if nome not in DURACAO:
        raise ValueError(f"clipe desconhecido: {nome} (há: {', '.join(NOMES)})")
    fazer = _humanoide if tipo == HUMANOIDE else _quadrupede
    n = max(2, round(DURACAO[nome] * fps))
    saida = []
    for i in range(n + 1):
        f = i / n
        if nome in CICLICOS and i == n:
            f = 0.0
        # meia volta em Z: giros e deslocamentos trocam de sinal em X e Y
        saida.append((i / fps, {k: (-x, -y, z) for k, (x, y, z) in fazer(nome, f, fundo).items()}))
    return saida
