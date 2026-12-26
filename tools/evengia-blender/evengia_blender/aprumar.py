# SPDX-License-Identifier: GPL-3.0-or-later
"""Peça gerada de uma imagem sai torta: aqui se acha como ela para de pé sozinha no chão. Só contas, sem o
Blender. Z para cima."""

from math import acos, atan2, cos, degrees, hypot, pi, sin

# mais torta que isto não é defeito do gerador: é o jeito dela, ou ela não para de pé
TOMBO_MAX = 25.0


def _plano(a, b, c):
    """z = p + q·x + r·y pelos três pontos, ou None se estão em linha."""
    d = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])
    if abs(d) < 1e-12:
        return None
    q = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) / d
    r = ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])) / d
    return a[2] - q * a[0] - r * a[1], q, r


def _dentro(p, a, b, c):
    def lado(u, v):
        return (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])

    s = (lado(a, b), lado(b, c), lado(c, a))
    return min(s) >= -1e-12 or max(s) <= 1e-12


def chao(pontos, centro):
    """Plano em que a peça se apoia: três pontos por baixo de tudo, em volta do `centro`. None = tombaria."""
    lx = max(abs(p[0] - centro[0]) for p in pontos) + max(abs(p[1] - centro[1]) for p in pontos) + 1e-6
    alto = max(p[2] for p in pontos) + 1000 * lx
    # três pontos de mentira, longe e muito altos, que vão sendo trocados por pontos da peça
    tri = [(centro[0] + 10 * lx * cos(t), centro[1] + 10 * lx * sin(t), alto) for t in (0, 2 * pi / 3, 4 * pi / 3)]
    for _ in range(10000):
        pl = _plano(*tri)
        if pl is None:
            return None
        pior, onde = -1e-7 * lx, None
        for p in pontos:
            f = p[2] - pl[0] - pl[1] * p[0] - pl[2] * p[1]
            if f < pior:
                pior, onde = f, p
        if onde is None:
            return None if any(p[2] == alto for p in tri) else pl
        for i in range(3):
            novo = [*tri]
            novo[i] = onde
            if _plano(*novo) and _dentro(centro, *novo):
                tri = novo
                break
        else:
            return None
    return None


def tombo(plano):
    """Inclinação do plano, graus."""
    return degrees(acos(1 / (1 + plano[1] ** 2 + plano[2] ** 2) ** 0.5))


def rotacao(plano):
    """Matriz 3×3 que põe o plano na horizontal, sem girar a peça em volta de si."""
    k = (1 + plano[1] ** 2 + plano[2] ** 2) ** 0.5
    x, y, c = -plano[1] / k, -plano[2] / k, 1 / k
    # leva a normal (x, y, c) a (0, 0, 1)
    f = 1 / (1 + c)
    return ((1 - f * x * x, -f * x * y, -x), (-f * x * y, 1 - f * y * y, -y), (x, y, c))


def aplicar(m, p):
    return tuple(sum(m[i][j] * p[j] for j in range(3)) for i in range(3))


def apoios(pontos, altura, raio):
    """Onde a peça desce até perto do chão: (x, y, z do ponto mais baixo) de cada pé."""
    z0 = min(p[2] for p in pontos)
    pes = []
    for p in sorted((p for p in pontos if p[2] - z0 < altura * 0.3), key=lambda p: p[2]):
        if all(hypot(p[0] - q[0], p[1] - q[1]) > raio for q in pes):
            pes.append(p)
    return [(x, y, z - z0) for x, y, z in pes]


def girar_para_a_frente(pontos):
    """Giro em Z, em graus de -45 a 45, que deixa a peça alinhada: o menor retângulo que a contém."""
    casca = _casca([(p[0], p[1]) for p in pontos])
    melhor = None
    for a, b in zip(casca, casca[1:] + casca[:1]):
        t = -atan2(b[1] - a[1], b[0] - a[0])
        xs = [x * cos(t) - y * sin(t) for x, y in casca]
        ys = [x * sin(t) + y * cos(t) for x, y in casca]
        area = (max(xs) - min(xs)) * (max(ys) - min(ys))
        if melhor is None or area < melhor[0] - 1e-9:
            melhor = (area, t)
    if melhor is None:
        return 0.0
    g = degrees(melhor[1]) % 90
    return g - 90 if g > 45 else g


def _casca(pts):
    pts = sorted(set(pts))
    if len(pts) < 3:
        return pts

    def meia(l):
        r = []
        for p in l:
            while len(r) > 1 and (r[-1][0] - r[-2][0]) * (p[1] - r[-2][1]) - (r[-1][1] - r[-2][1]) * (p[0] - r[-2][0]) <= 0:
                r.pop()
            r.append(p)
        return r[:-1]

    return meia(pts) + meia(pts[::-1])
