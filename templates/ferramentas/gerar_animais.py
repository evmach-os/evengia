"""Animais de quatro patas com clipes: `veado` (foge) e `javali` (ataca).

    python templates/ferramentas/gerar_animais.py [pasta do projeto ...]

Cada parte é um nó articulado, sem pele deformada: tronco, pescoço, cabeça, rabo e quatro patas de duas peças. Os clipes têm
os nomes dos papéis de personagem (`parado`, `andar`, `correr`, `atacar`, `ferido`, `morrer`, `comer`). Para outro animal, copie
uma entrada de `BICHOS` e mude as medidas. Frente em +Z, origem no chão.
"""

import math
import sys
from pathlib import Path

import kit_cenario as kit
from gerar_modelos import RAIZ, Glb, euler, material

BICHOS = {
    "veado": {
        "cores": {"pelo": (0.34, 0.185, 0.085), "barriga": (0.62, 0.50, 0.36), "escuro": (0.045, 0.032, 0.025), "chifre": (0.20, 0.125, 0.065), "olho": (0.01, 0.01, 0.01)},
        # altura do lombo, metade do tronco (x, y, z), comprimento do pescoço e da cabeça, grossura da pata
        "lombo": 0.86, "tronco": (0.150, 0.185, 0.40), "pescoco": (0.25, 47), "cabeca": (0.078, 0.082, 0.118), "pata": 0.030, "chifres": True,
        # velocidade de andar e de correr do personagem (m/s) e quanto o casco anda no chão em cada apoio (m)
        "andar": (1.6, 0.50), "correr": (7.2, 0.62),
    },
    "javali": {
        "cores": {"pelo": (0.075, 0.055, 0.042), "barriga": (0.12, 0.085, 0.062), "escuro": (0.025, 0.02, 0.018), "chifre": (0.72, 0.66, 0.52), "olho": (0.16, 0.05, 0.02)},
        "lombo": 0.60, "tronco": (0.200, 0.235, 0.44), "pescoco": (0.13, 8), "cabeca": (0.115, 0.125, 0.22), "pata": 0.040, "presas": True,
        "andar": (1.4, 0.26), "correr": (5.6, 0.34),
    },
}
RUG = {"olho": 0.15, "chifre": 0.5}


def quadril(b):
    return b["lombo"] - b["tronco"][1] * 1.28


def patas(b):
    """pata → (lado, z do encaixe, comprimento dos três ossos, giros de repouso a partir da vertical, em graus)."""
    alto, tz = quadril(b), b["tronco"][2]
    r = {}
    for nome, lado, z in (("fe", 1, tz * 0.60), ("fd", -1, tz * 0.60), ("te", 1, -tz * 0.66), ("td", -1, -tz * 0.66)):
        tras = nome[0] == "t"
        ossos = (alto * 0.44, alto * 0.42, alto * 0.36) if tras else (alto * 0.40, alto * 0.38, alto * 0.27)
        r[nome] = (lado, z, ossos, dobrar(ossos, (0.0, -alto), 6.0 if tras else 0.0))
    return r


def dobrar(ossos, casco, tomba):
    """Giros (graus a partir da vertical, + para trás) que levam o casco a `casco` = (z, y) do encaixe.

    O último osso fica tombado `tomba` graus; joelho e soldra dobram para a frente.
    """
    l1, l2, l3 = ossos
    t = math.radians(tomba)
    # do casco sobe o último osso até o jarrete; os outros dois fecham o triângulo
    z, y = casco[0] + l3 * math.sin(t), casco[1] + l3 * math.cos(t)
    d = min(math.hypot(z, y), (l1 + l2) * 0.9995)
    para = math.atan2(-z, -y)
    a = math.acos(max(-1.0, min(1.0, (l1 * l1 + d * d - l2 * l2) / (2 * l1 * d))))
    um = para - a
    jz, jy = -l1 * math.sin(um), -l1 * math.cos(um)
    k = math.hypot(z, y)
    z, y = z * d / k, y * d / k
    dois = math.atan2(-(z - jz), -(y - jy))
    return tuple(math.degrees(x) for x in (um, dois, t))


def giros(nome, g):
    """Giros absolutos → giro de cada nó no pai."""
    return {f"coxa_{nome}": g[0], f"canela_{nome}": g[1] - g[0], f"pe_{nome}": g[2] - g[1]}


def partes(b):
    """nó → (pai, posição no pai, peça)."""
    r = kit.random.Random(3)
    tx, ty, tz = b["tronco"]
    lombo, g = b["lombo"], b["pata"]
    javali = "presas" in b
    t = kit.Peca()
    t.massa("pelo", (0, 0, 0), (tx, ty, tz), r, 0.02, 2)
    t.massa("pelo", (0, 0.03 if javali else 0.0, tz * 0.52), (tx * 1.02, ty * (1.10 if javali else 0.98), tz * 0.46), r, 0.02, 2)
    t.massa("pelo", (0, -0.01, -tz * 0.60), (tx * 0.98, ty * 0.95, tz * 0.42), r, 0.02, 2)
    t.massa("barriga", (0, -ty * 0.40, 0), (tx * 0.80, ty * 0.68, tz * 0.80), r, 0.02, 2)
    if javali:
        for i in range(9):
            z = tz * (0.75 - 0.17 * i)
            t.cone("escuro", (0, ty * 0.92 - 0.006 * abs(i - 3), z), 0.028, 0.10 - 0.006 * abs(i - 3), r, 6, 0.05)
    n = {"tronco": ("raiz", (0, lombo - ty, 0), t)}
    comp, sobe = b["pescoco"]
    a = math.radians(sobe)
    ponta = (0, comp * math.sin(a), comp * math.cos(a))
    p = kit.Peca()
    p.tubo("pelo", (0, -0.02, -0.06), ponta, ty * (0.62 if not javali else 0.80), 0.070 if not javali else 0.125, 12)
    n["pescoco"] = ("tronco", (0, ty * 0.42, tz * 0.80), p)
    cx, cy, cz = b["cabeca"]
    c = kit.Peca()
    c.massa("pelo", (0, 0.01, 0.02), (cx, cy, cz * 0.62), r, 0.02, 2)
    c.tubo("pelo", (0, -0.008, 0.03), (0, -cy * 0.32, cz * 1.15), cx * 0.74, cx * (0.40 if not javali else 0.50), 10)
    c.tubo("escuro", (0, -cy * 0.31, cz * 1.13), (0, -cy * 0.32, cz * 1.13 + 0.022), cx * (0.40 if not javali else 0.52), cx * 0.36, 10)
    for s in (-1, 1):
        c.massa("olho", (cx * 0.86 * s, cy * 0.30, cz * 0.38), 0.0125, r, 0.0, 1)
        e = (0.105, 0.120) if not javali else (0.045, 0.075)
        c.placa("pelo", "barriga", ((cx * 0.40 * s, cy * 0.80, -0.02), (cx * (0.40 + e[0] / cx) * s, cy * 0.80 + e[1] * 0.45, -0.045), (cx * 0.62 * s, cy * 0.80 + e[1], -0.035))[:: s], 0.012)
        if javali:
            q = [(cx * 0.42 * s, -cy * 0.42, cz * 0.98), (cx * 0.74 * s, -cy * 0.22, cz * 1.10), (cx * 0.70 * s, cy * 0.12, cz * 1.12)]
            c.tubo("chifre", q[0], q[1], 0.013, 0.010, 7)
            c.tubo("chifre", q[1], q[2], 0.010, 0.004, 7)
        if b.get("chifres"):
            q = [(0.03 * s, cy * 0.85, -0.02), (0.10 * s, cy + 0.12, -0.09), (0.20 * s, cy + 0.24, -0.06), (0.17 * s, cy + 0.38, 0.03)]
            for i, (u, v) in enumerate(zip(q, q[1:])):
                c.tubo("chifre", u, v, 0.021 - 0.004 * i, 0.017 - 0.004 * i, 8)
            c.tubo("chifre", q[1], (0.10 * s, cy + 0.17, 0.05), 0.015, 0.007, 7)
            c.tubo("chifre", q[2], (0.26 * s, cy + 0.33, -0.02), 0.012, 0.006, 7)
    n["cabeca"] = ("pescoco", (ponta[0], ponta[1] + 0.02, ponta[2] + 0.03), c)
    k = kit.Peca()
    k.tubo("pelo" if javali else "barriga", (0, 0, 0), (0, -0.09, -0.07), 0.020 if not javali else 0.013, 0.012, 7)
    k.massa("escuro" if javali else "pelo", (0, -0.10, -0.075), (0.020, 0.032, 0.020), r, 0.05, 1)
    n["rabo"] = ("tronco", (0, ty * 0.35, -tz * 0.98), k)
    for nome, (lado, z, ossos, repouso) in patas(b).items():
        tras = nome[0] == "t"
        l1, l2, l3 = ossos
        u, l, c = kit.Peca(), kit.Peca(), kit.Peca()
        # anca e espádua são massas largas e chatas, enterradas no tronco: a pata nasce do corpo
        u.massa("pelo", (-0.018 * lado, -l1 * (0.10 if tras else 0.02), 0), (tx * 0.50, l1 * (0.72 if tras else 0.62), tz * (0.36 if tras else 0.27)), r, 0.0, 2)
        u.tubo("pelo", (0, -l1 * 0.35, 0), (0, -l1, 0), g * (2.3 if tras else 1.75), g * 1.12, 10)
        l.tubo("pelo", (0, 0, 0), (0, -l2, 0), g * (1.22 if tras else 1.08), g * (0.74 if tras else 0.70), 9)
        if tras:
            # jarrete: a ponta do osso aparece atrás
            l.massa("pelo", (0, -l2 + 0.004, -g * 0.45), (g * 0.66, g * 0.95, g * 0.95), r, 0.0, 1)
        c.tubo("pelo", (0, 0, 0), (0, -l3 + 0.045, 0), g * 0.72, g * 0.56, 9)
        c.massa("pelo", (0, -l3 + 0.052, -0.002), (g * 0.66, g * 0.72, g * 0.74), r, 0.0, 1)
        for m in (-1, 1):
            c.bloco("escuro", (g * 0.34 * m, -l3 + 0.019, g * 0.30), (g * 0.30, 0.019, g * 0.62), topo=0.72)
        n[f"coxa_{nome}"] = ("tronco", (tx * 0.60 * lado, quadril(b) - (lombo - ty), z), u)
        n[f"canela_{nome}"] = (f"coxa_{nome}", (0, -l1, 0), l)
        n[f"pe_{nome}"] = (f"canela_{nome}", (0, -l2, 0), c)
    return n


def clipes(b, n):
    """Clipe → {nó: [(t, desloca, giro)]}. Giro X positivo leva a pata para trás e abaixa a cabeça."""
    z = (0, 0, 0)
    alto = n["tronco"][1][1]
    javali = "presas" in b

    pp = patas(b)
    repouso = {}
    for p, (_, _, _, gr) in pp.items():
        repouso.update(giros(p, gr))
    alto_q = quadril(b)

    def ciclo(vel, apoio, parte, fases, levanta, quica, arfa, cabeca):
        """Marcha com o casco preso ao chão: no apoio ele recua na velocidade do bicho; no ar, volta por cima."""
        t = apoio / vel / parte
        r = {k: [] for k in ("tronco", "pescoco", "rabo")}
        passos = 24
        for i in range(passos + 1):
            f = i / passos
            w = 2 * math.pi * f
            corre = parte < 0.5
            dy = quica * (math.cos(w) if corre else math.cos(2 * w))
            pitch = arfa * math.sin(w)
            r["tronco"].append((t * f, (0, dy, 0), (pitch, 0, 0)))
            r["pescoco"].append((t * f, z, (cabeca * math.sin(w if corre else 2 * w) - pitch * 0.6, 0, 0)))
            r["rabo"].append((t * f, z, (-30 if corre else 0, 8 * math.sin(w), 0)))
            for p, fase in fases.items():
                q = (f + fase) % 1.0
                lado, zq, ossos, _ = pp[p]
                centro = -0.02 if p[0] == "f" else 0.03
                if q < parte:
                    cz, cy, tomba = apoio * (0.5 - q / parte), 0.0, 0.0
                else:
                    e = (q - parte) / (1 - parte)
                    s = (1 - math.cos(math.pi * e)) / 2
                    cz, cy, tomba = apoio * (s - 0.5), levanta * math.sin(math.pi * e), 62 * math.sin(math.pi * e) ** 1.0 * (1 - 0.35 * e)
                # do mundo para o tronco, que sobe, desce e arfa em torno do próprio centro
                a = math.radians(pitch)
                hy, hz = alto_q - alto, zq
                Y, Z = cy - (alto + dy), cz + centro + zq
                ty_, tz_ = Y * math.cos(a) + Z * math.sin(a), -Y * math.sin(a) + Z * math.cos(a)
                g = dobrar(ossos, (tz_ - hz, ty_ - hy), (6.0 if p[0] == "t" else 0.0) + tomba - pitch)
                for no, x in giros(p, g).items():
                    r.setdefault(no, []).append((t * f, z, (x, 0, 0)))
        return r

    va, aa = b["andar"]
    vc, ac = b["correr"]
    r = {
        "parado": {"tronco": [(0, z, z), (1.5, (0, -0.004, 0), z), (3.0, z, z)], "pescoco": [(0, z, z), (0.9, z, (-4, 0, 0)), (1.6, z, (-4, 0, 0)), (3.0, z, z)], "cabeca": [(0, z, z), (0.8, z, (0, 22, 0)), (1.7, z, (0, 22, 0)), (2.1, z, (0, -14, 0)), (3.0, z, z)], "rabo": [(0, z, z), (0.15, z, (0, 20, 0)), (0.3, z, (0, -20, 0)), (0.45, z, z), (3.0, z, z)]},
        "andar": ciclo(va, aa, 0.62, {"te": 0.0, "fe": 0.25, "td": 0.5, "fd": 0.75}, alto_q * 0.13, 0.006, 0.0, 3),
        "correr": ciclo(vc, ac, 0.34, {"te": 0.0, "td": 0.09, "fe": 0.50, "fd": 0.59}, alto_q * 0.30, 0.022, 3.5, 5),
        "comer": {"tronco": [(0, z, z), (4.0, z, z)], "pescoco": [(0, z, z), (0.7, z, (66 if not javali else 30, 0, 0)), (3.2, z, (66 if not javali else 30, 0, 0)), (4.0, z, z)], "cabeca": [(0, z, z), (0.7, z, (12, 0, 0)), *[(0.9 + 0.2 * i, z, (12 + 7 * (i % 2), 0, 0)) for i in range(11)], (4.0, z, z)]},
        "atacar": {"tronco": [(0, z, z), (0.22, (0, -0.03, -0.09), (5, 0, 0)), (0.36, (0, 0.03, 0.20), (-9, 0, 0)), (0.70, z, z)], "pescoco": [(0, z, z), (0.22, z, (30, 0, 0)), (0.36, z, (-34, 0, 0)), (0.70, z, z)], **{f"coxa_{p}": [(0, z, z), (0.22, z, (-14, 0, 0)), (0.36, z, (26, 0, 0)), (0.70, z, z)] for p in ("fe", "fd", "te", "td")}},
        "ferido": {"tronco": [(0, z, z), (0.08, (0, -0.02, -0.05), (0, 0, 9)), (0.35, z, z)], "pescoco": [(0, z, z), (0.08, z, (-22, 14, 0)), (0.35, z, z)]},
        # tomba de lado: o tronco desce até a largura dele e as patas esticam
        "morrer": {
            "tronco": [(0, z, z), (0.16, (0, -0.06, 0), (4, 0, 8)), (0.48, (0.10, b["tronco"][0] - alto + 0.03, 0), (0, 0, 84)), (0.58, (0.10, b["tronco"][0] - alto, 0), (0, 0, 88)), (1.0, (0.10, b["tronco"][0] - alto, 0), (0, 0, 88))],
            "pescoco": [(0, z, z), (0.48, z, (-10, 0, 0)), (0.75, z, (22, 0, 0)), (1.0, z, (22, 0, 0))],
            **{f"coxa_{p}": [(0, z, z), (0.2, z, (-12 if p[0] == "f" else 14, 0, 0)), (0.6, z, (-24 if p[0] == "f" else 20, 0, 0)), (1.0, z, (-18 if p[0] == "f" else 16, 0, 0))] for p in ("fe", "fd", "te", "td")},
            **{f"canela_{p}": [(0, z, z), (0.3, z, (46, 0, 0)), (0.7, z, (18, 0, 0)), (1.0, z, (22, 0, 0))] for p in ("fe", "fd", "te", "td")},
        },
    }
    for nome, c in r.items():
        if nome not in ("andar", "correr"):
            for no in repouso:
                c[no] = [(t, dx, (g[0] + repouso[no], g[1], g[2])) for t, dx, g in c.get(no, [(0, z, z), (max(q[-1][0] for q in c.values()), z, z)])]
    # todo clipe mexe em todos os nós: a troca não deixa resto do anterior
    for c in r.values():
        fim = max(q[-1][0] for q in c.values())
        for no in n:
            c.setdefault(no, [(0, z, z), (fim, z, z)])
    return r


def gravar(caminho, b):
    n = partes(b)
    cores = [c for c in b["cores"] if any(c in m.partes for _, _, m in n.values())]
    g = Glb()
    nomes = list(n)
    nos, malhas = [], []
    repouso = {}
    for p, (_, _, _, gr) in patas(b).items():
        repouso.update(giros(p, gr))
    for nome in nomes:
        pai, pos, m = n[nome]
        malhas.append({"name": nome, "primitives": g.primitivas(m, cores)})
        no = {"name": nome, "mesh": len(malhas) - 1, "translation": list(pos)}
        if nome in repouso:
            no["rotation"] = list(euler(repouso[nome], 0, 0))
        filhos = [nomes.index(x) for x in nomes if n[x][0] == nome]
        if filhos:
            no["children"] = filhos
        nos.append(no)
    nos.append({"name": "raiz", "children": [nomes.index(x) for x in nomes if n[x][0] == "raiz"]})
    anim = []
    for nome, trilhas in clipes(b, n).items():
        canais, amostras = [], []
        for no, q in trilhas.items():
            base = n[no][1]
            t = g.dados([x[0] for x in q], "SCALAR", 5126, limites=True)
            for alvo, saida in (
                ("translation", g.dados([[base[i] + x[1][i] for i in range(3)] for x in q], "VEC3", 5126)),
                ("rotation", g.dados([euler(*x[2]) for x in q], "VEC4", 5126)),
            ):
                amostras.append({"input": t, "output": saida, "interpolation": "LINEAR"})
                canais.append({"sampler": len(amostras) - 1, "target": {"node": nomes.index(no), "path": alvo}})
        anim.append({"name": nome, "channels": canais, "samplers": amostras})
    g.gravar(Path(caminho), {
        "scene": 0, "scenes": [{"nodes": [len(nos) - 1]}], "nodes": nos, "meshes": malhas,
        "materials": [material(c, b["cores"][c], RUG.get(c, 0.9)) for c in cores], "animations": anim,
    })


PROJETOS = {"templates/jogos/aventura-sobrevivencia": ("veado", "javali")}


def main():
    so = [a.replace("\\", "/").rstrip("/") for a in sys.argv[1:]]
    for projeto, nomes in PROJETOS.items():
        if so and projeto not in so:
            continue
        for nome in nomes:
            gravar(RAIZ / projeto / "assets" / f"{nome}.glb", BICHOS[nome])
            print(projeto, nome)


if __name__ == "__main__":
    main()
