"""Texturas de chão pintadas por código, uma por cena: manchas, trilhas, lajes e desgaste.

O desenho é em metros, no espaço da cena (x para a direita, z para baixo na imagem). Sai um JPEG, que
precisa do `ffmpeg` no PATH.
"""

import math
import random
import subprocess


class Ruido:
    """Ruído de valor suave, com repetição a cada 256 células."""

    def __init__(self, semente):
        r = random.Random(semente)
        self.v = [r.random() for _ in range(65536)]

    def em(self, x, y):
        i, j = math.floor(x), math.floor(y)
        fx, fy = x - i, y - j
        fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
        i &= 255
        a, b = (j & 255) << 8, ((j + 1) & 255) << 8
        k = (i + 1) & 255
        v = self.v
        c, d = v[a | i], v[b | i]
        return (c + (v[a | k] - c) * fx) * (1 - fy) + (d + (v[b | k] - d) * fx) * fy

    def soma(self, x, y):
        return self.em(x + 1.3 * self.em(y * 1.7, x * 1.7), y + 1.3 * self.em(x * 1.9 + 9, y * 1.9)) * 0.5 + self.em(x * 2.13 + 7, y * 2.13 + x) * 0.28 + self.em(x * 5.7 + y, y * 5.7 + 3) * 0.22


def suave(a, b, x):
    t = min(1.0, max(0.0, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)


class Chao:
    """Camadas de cor linear sobre um retângulo de `largura` × `fundo` metros centrado em `centro`."""

    def __init__(self, centro, largura, fundo, semente, cor, outra, escala=0.18):
        self.c, self.w, self.d = centro, largura, fundo
        self.n = Ruido(semente)
        self.camadas = [lambda x, z, n, e=escala: (suave(0.35, 0.68, n.soma(x * e, z * e)), outra)]
        self.cor = cor

    def mancha(self, cor, escala=0.12, corte=0.6, borda=0.22, desvio=40.0, forca=1.0):
        self.camadas.append(lambda x, z, n: (forca * suave(corte, corte + borda, n.soma(x * escala + desvio, z * escala - desvio)), cor))
        return self

    def trilha(self, pontos, meia, cor, borda=0.8, forca=0.95):
        seg = list(zip(pontos, pontos[1:]))

        def f(x, z, n):
            m = 1e9
            for (x0, z0), (x1, z1) in seg:
                dx, dz = x1 - x0, z1 - z0
                t = min(1.0, max(0.0, ((x - x0) * dx + (z - z0) * dz) / (dx * dx + dz * dz or 1)))
                q = (x - x0 - dx * t) ** 2 + (z - z0 - dz * t) ** 2
                if q < m:
                    m = q
            if m > (meia + borda) ** 2 * 2:
                return 0.0, cor
            k = math.sqrt(m) + (n.em(x * 0.9, z * 0.9) - 0.5) * borda * 1.4
            return forca * (1 - suave(meia - borda * 0.4, meia + borda * 0.6, k)), cor

        self.camadas.append(f)
        return self

    def disco(self, x0, z0, raio, cor, borda=1.2, forca=0.95):
        def f(x, z, n):
            k = math.hypot(x - x0, z - z0)
            if k > raio + borda * 2:
                return 0.0, cor
            k += (n.em(x * 0.7, z * 0.7) - 0.5) * borda * 1.6
            return forca * (1 - suave(raio - borda * 0.5, raio + borda * 0.5, k)), cor

        self.camadas.append(f)
        return self

    def areia_na_borda(self, dentro, fora, cor):
        """Some a cor do meio e entra `cor` entre `dentro` e `fora` metros do centro, num quadrado de cantos moles."""
        self.camadas.append(lambda x, z, n: (suave(dentro, fora, (x**6 + z**6) ** (1 / 6) + (n.em(x * 0.25, z * 0.25) - 0.5) * 6), cor))
        return self

    def retangulo(self, x0, z0, x1, z1, cor, forca=1.0, borda=0.03):
        def f(x, z, n):
            k = min(x - x0, x1 - x, z - z0, z1 - z)
            return forca * suave(-borda, borda, k), cor

        self.camadas.append(f)
        return self

    def lajes(self, passo, cor, largura=0.05, forca=0.8, torto=0.0, desigual=0.10):
        """Juntas de lajes quadradas e um tom por laje."""

        def f(x, z, n):
            if torto:
                x, z = x + (n.em(x * 0.8, z * 0.8) - 0.5) * torto, z + (n.em(x * 0.8 + 50, z * 0.8) - 0.5) * torto
            i = math.floor(z / passo)
            u = x / passo + 0.5 * (i & 1)
            a, b = u % 1.0, z / passo % 1.0
            e = min(a, 1 - a, b, 1 - b) * passo
            return forca * (1 - suave(largura * 0.5, largura, e)), cor

        def tom(x, z, n):
            i = math.floor(z / passo)
            k = n.v[(math.floor(x / passo + 0.5 * (i & 1)) * 7919 + i * 104729) & 65535]
            return desigual * 2 * abs(k - 0.5), ((0.9,) * 3 if k > 0.5 else (0.01,) * 3)

        self.camadas += [tom, f]
        return self

    def gravar(self, jpg, px=1024, grao=0.16):
        w = px if self.w >= self.d else round(px * self.w / self.d / 8) * 8
        h = px if self.d >= self.w else round(px * self.d / self.w / 8) * 8
        n, r = self.n, random.Random(5)
        saida = bytearray()
        tab = [round(255 * (i / 4095) ** (1 / 2.2)) for i in range(4096)]
        for j in range(h):
            z = self.c[1] + self.d * ((j + 0.5) / h - 0.5)
            for i in range(w):
                x = self.c[0] + self.w * ((i + 0.5) / w - 0.5)
                a, b, c = self.cor
                for f in self.camadas:
                    k, q = f(x, z, n)
                    if k > 0:
                        a += (q[0] - a) * k
                        b += (q[1] - b) * k
                        c += (q[2] - c) * k
                g = (1 + grao * (n.em(x * 9, z * 9) + r.random() - 1.0)) * 4095
                saida += bytes((tab[min(4095, int(a * g))], tab[min(4095, int(b * g))], tab[min(4095, int(c * g))]))
        jpg.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["ffmpeg", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{w}x{h}", "-i", "-", "-q:v", "3", str(jpg)],
            input=bytes(saida), check=True,
        )
        return jpg
