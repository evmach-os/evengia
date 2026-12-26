"""Confere um traçado sem abrir a engine: um modelo plano do veículo (mesmas contas de força,
direção e aderência de `crates/rigid/src/veiculo.rs`, com o peso igual nas quatro rodas) guiado
pelo mesmo piloto de `crates/game/src/runtime/corrida.rs`.

É uma estimativa: não tem suspensão, rampas, partículas nem batida entre carros. Serve para achar
curva apertada demais, ponto de volta fora do caminho e tempo limite sem folga.
"""

import math

DT = 1.0 / 60.0
G = 9.81
CORRECAO = 0.4
CONTAGEM = 3.0


def norm(v):
    m = math.hypot(*v)
    return (v[0] / m, v[1] / m) if m > 1e-9 else (0.0, 0.0)


def limita(x, a, b):
    return max(a, min(b, x))


class Carro:
    def __init__(self, def_, x, z, rumo):
        self.d = def_
        self.x, self.z, self.yaw = x, z, rumo
        self.vx = self.vz = self.w = self.dir = 0.0
        mx, _, mz = def_["meia"]
        self.inercia = def_["massa"] / 3.0 * (mx * mx + mz * mz)

    def frente(self, extra=0.0):
        return (math.sin(self.yaw + extra), math.cos(self.yaw + extra))

    def passo(self, acelerar, virar, frear):
        d, m = self.d, self.d["massa"]
        f = self.frente()
        vel = self.vx * f[0] + self.vz * f[1]
        rapidez = min(abs(vel) / d["velocidade_max"], 1.0)
        alvo = virar * math.radians(d["angulo_max"]) * (1.0 - 0.65 * rapidez)
        self.dir += limita(alvo - self.dir, -3.0 * DT, 3.0 * DT)
        contra = acelerar * vel < 0.0 and abs(vel) > 0.5
        sinal = 1.0 if acelerar >= 0 else -1.0
        motor = 0.0 if contra or vel * sinal >= d["velocidade_max"] else acelerar * d["forca_motor"]
        freio = (max(abs(acelerar), frear) if contra else frear) * d["forca_freio"]
        parte = m / 4.0
        direita = (-f[1], f[0])
        for nome, (px, pz) in d["rodas"].items():
            # no modelo a frente é -Z e a direita é +X
            dianteira = pz < 0
            rx, rz = px * direita[0] - pz * f[0], px * direita[1] - pz * f[1]
            vx, vz = self.vx + self.w * rz, self.vz - self.w * rx
            r = self.frente(-self.dir if dianteira else 0.0)
            lado = (-r[1], r[0])
            vl = vx * r[0] + vz * r[1]
            longo = 0.0 if dianteira else motor / 2.0 * DT
            trava = freio / 4.0 * DT + (parte * 0.15 * DT if motor == 0.0 else 0.0)
            longo += limita(-vl * parte, -trava, trava)
            lateral = -(vx * lado[0] + vz * lado[1]) * parte * CORRECAO
            forca = math.hypot(longo, lateral)
            teto = d["aderencia"] * parte * G * DT
            k = teto / forca if forca > teto else 1.0
            ix = (r[0] * longo + lado[0] * lateral) * k
            iz = (r[1] * longo + lado[1] * lateral) * k
            self.vx += ix / m
            self.vz += iz / m
            self.w += (rz * ix - rx * iz) / self.inercia
        amort = 1.0 - 0.05 * DT
        self.vx, self.vz, self.w = self.vx * amort, self.vz * amort, self.w * amort
        self.x += self.vx * DT
        self.z += self.vz * DT
        self.yaw += self.w * DT


def mira(pontos, i, desvio):
    n = len(pontos)
    p, antes = pontos[i % n], pontos[(i - 1) % n]
    d = norm((p[0] - antes[0], p[1] - antes[1]))
    return (p[0] - d[1] * desvio, p[1] + d[0] * desvio)


def correr(pista, pontos, eixo, largada, def_, hab, desvio, na_lama=None, voltas=3, teto_s=400.0):
    """Uma corrida sozinho. Devolve tempo, voltas, maior afastamento do eixo e velocidades."""
    c = Carro(def_, *largada)
    passados, t = 0, 0.0
    alvo_total = len(pontos) * voltas
    meia_l = pista["largura"] / 2 + 1.0
    hab = limita(hab, 0.1, 1.0)
    afast, maior_v, tempos, inicio, parado = 0.0, 0.0, [], 0.0, None
    lama_v, na = [], 0.0
    while t < teto_s:
        i = passados + 1
        alvo, depois = mira(pontos, i, desvio), mira(pontos, i + 1, desvio)
        ax, az = alvo[0] - c.x, alvo[1] - c.z
        dist = math.hypot(ax, az)
        k = limita(1.0 - dist / 14.0, 0.0, 0.6)
        m = (alvo[0] + (depois[0] - alvo[0]) * k, alvo[1] + (depois[1] - alvo[1]) * k)
        f = c.frente()
        para = norm((m[0] - c.x, m[1] - c.z))
        erro = math.atan2(para[0] * -f[1] + para[1] * f[0], para[0] * f[0] + para[1] * f[1])
        vel = math.hypot(c.vx, c.vz)
        d1, d2 = norm((depois[0] - alvo[0], depois[1] - alvo[1])), norm((ax, az))
        curva = math.acos(limita(d1[0] * d2[0] + d1[1] * d2[1], -1.0, 1.0))
        maxima = def_["velocidade_max"] * (0.55 + 0.45 * hab)
        na_curva = maxima * max(1.0 - 0.75 * curva / math.pi, 0.25)
        perto = limita(1.0 - dist / (6.0 + vel * (1.6 - 0.6 * hab)), 0.0, 1.0)
        quer = (maxima + (na_curva - maxima) * perto) * (1.0 - 0.5 * min(abs(erro), 1.0))
        acel = limita((quer - vel) / 3.0, -1.0, 1.0)
        virar = limita(erro / max(math.radians(def_["angulo_max"]), 0.1), -1.0, 1.0)
        na = na + DT if na_lama and na_lama(c.x, c.z) else 0.0
        lama = 0.0
        if na:
            a = pista["atoleiro"]
            lama = a["mergulho"] if na < a["mergulho_s"] else a["arraste"]
            lama_v.append(vel)
        antes = (c.x, c.z)
        c.passo(acel, virar, lama)
        t += DT
        maior_v = max(maior_v, vel)
        afast = max(afast, min(math.hypot(c.x - e[0], c.z - e[1]) for e in eixo))
        # cruzou o próximo ponto (caixa de 1 m para cada lado, na largura da pista)
        px, pz, dx, dz = pontos[i % len(pontos)]
        a = (antes[0] - px) * dx + (antes[1] - pz) * dz
        b = (c.x - px) * dx + (c.z - pz) * dz
        lateral = abs((c.x - px) * -dz + (c.z - pz) * dx)
        if min(a, b) <= 1.0 and max(a, b) >= -1.0 and lateral <= meia_l:
            passados += 1
            if passados % len(pontos) == 0:
                tempos.append(t - inicio)
                inicio = t
            if passados >= alvo_total:
                break
    return {
        "tempo": t,
        "terminou": passados >= alvo_total,
        "voltas": tempos,
        "afastamento": afast,
        "maior_v": maior_v,
        "lama": (max(lama_v), min(lama_v)) if lama_v else None,
    }
