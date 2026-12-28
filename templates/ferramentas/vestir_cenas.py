"""Veste as cenas dos modelos de jogo: chão pintado, caixas revestidas, vegetação, horizonte e luzes.

O jogo não muda: as caixas trocadas mantêm id, posição, tamanho e colisão, e o que é acrescentado não
colide (fica fora do caminho, ou é rasteiro). O acréscimo fica entre as marcas `cenário: início` e
`cenário: fim`; rodar de novo refaz esse bloco. Fora dele, a cena é editada à mão.

Uso: python templates/ferramentas/vestir_cenas.py [cena ...]      (sem argumentos, todas)

Convenções: coordenadas da cena, em metros; `olha` é a direção (dx, dz) para onde a frente da peça aponta.
"""

import math
import random
import re
import sys
import zlib
from pathlib import Path

import kit_cenario as kit
from chao_pintado import Chao
from gerar_modelos import LICENCA, RAIZ, Glb, espessar, material

JOGOS = RAIZ / "templates" / "jogos"
INI, FIM = "        // ==== cenário: início (gerado por templates/ferramentas/vestir_cenas.py) ====", "        // ==== cenário: fim ===="


def num(x):
    s = f"{x:.3f}".rstrip("0").rstrip(".")
    s = "0" if s in ("-0", "") else s
    return s if "." in s else s + ".0"


def vetor(v):
    return "(" + ", ".join(num(x) for x in v) + ")"


def grava_peca(arq, m, jpg=None, uv=None):
    """GLB de uma peça. `jpg` vira a textura do material `chao`."""
    ordem = list(m.partes)
    g = Glb()
    prim = g.primitivas(m, ordem)
    mats = [material(k, *kit.CORES[k]) if k != "chao" else material("chao", (1, 1, 1), 0.95) for k in ordem]
    doc = {
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": arq.stem, "mesh": 0}],
        "meshes": [{"name": arq.stem, "primitives": prim}],
        "materials": mats,
    }
    if jpg:
        dados = jpg.read_bytes()
        while len(g.bin) % 4:
            g.bin.append(0)
        g.vistas.append({"buffer": 0, "byteOffset": len(g.bin), "byteLength": len(dados)})
        g.bin += dados
        doc["images"] = [{"bufferView": len(g.vistas) - 1, "mimeType": "image/jpeg"}]
        doc["samplers"] = [{"magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33071}]
        doc["textures"] = [{"source": 0, "sampler": 0}]
        mats[ordem.index("chao")]["pbrMetallicRoughness"]["baseColorTexture"] = {"index": 0}
        jpg.unlink()
    g.gravar(arq, doc)


# ---- árvores ---------------------------------------------------------------------------------
# São as da engine (gerador `arvore_cenario`: o mesmo desenho da `arvore`, sem partículas). As de mesmos parâmetros
# partilham a malha: por isso as idades e as sementes são poucas, e giro, escala e tom da copa fazem a variedade.

ARVORES = {
    # espécie, altura da peça em escala 1 (m) e o que muda nos parâmetros
    "arvore_a": ("Carvalho", 6.4, {}),
    "arvore_b": ("Betula", 7.6, {}),
    "arvore_c": ("Carvalho", 5.0, {}),
    "pinheiro_a": ("Pinheiro", 7.4, {}),
    "pinheiro_b": ("Pinheiro", 9.5, {}),
    "pinheiro_c": ("Pinheiro", 5.4, {}),
    "outono_a": ("Carvalho", 6.4, {"material_folha": "folha_outono"}),
    "arvore_seca": ("Carvalho", 4.7, {"folhas": False}),
    "coqueiro_a": ("Coqueiro", 6.5, {}),
    "coqueiro_b": ("Coqueiro", 5.2, {}),
}
# Arbustos: várias espécies para a mesma peça, uma depois da outra; a altura (m), em escala 1, dá à planta o
# volume da peça, que era baixa e larga
ARBUSTOS = {
    "arbusto_a": (("Azaleia", "Buxo", "AlecrimDoCampo", "Azaleia", "Hibisco"), 1.1),
    "arbusto_b": (("Sabugueiro", "Hibisco", "Buxo", "Aveleira"), 1.6),
    "juncos": (("Bambu",), 1.42),
}
IDADES = {"Carvalho": (8, 12, 17, 24), "Betula": (6, 9, 14), "Pinheiro": (8, 12, 17, 24), "Coqueiro": (8, 12),
          "Azaleia": (4, 7, 30), "Buxo": (7, 12, 30), "AlecrimDoCampo": (2, 4, 30), "Lavanda": (3,),
          "Sabugueiro": (2, 3, 5, 30), "Hibisco": (2, 4, 30), "Aveleira": (3, 5, 9, 30), "Bambu": (1, 2, 30)}
# altura pela idade: a curva de `TreeSpecies::height_at_age`
CURVA = {"Carvalho": (28.0, 0.03, 1.3), "Betula": (25.0, 0.06, 1.2), "Pinheiro": (30.0, 0.035, 1.4), "Coqueiro": (20.0, 0.045, 1.2),
         "Azaleia": (1.2, 0.18, 1), "Buxo": (1.05, 0.12, 1), "AlecrimDoCampo": (1.5, 0.35, 1), "Lavanda": (0.55, 0.7, 1),
         "Sabugueiro": (3.0, 0.25, 1), "Hibisco": (2.3, 0.25, 1), "Aveleira": (3.3, 0.16, 1), "Bambu": (3.5, 0.5, 1)}
SEMENTES = 2


def altura_aos(especie, idade):
    h, k, p = CURVA[especie]
    return h * (1 - math.exp(-k * idade)) ** p


def arvore(peca, escala, n, colisor):
    """Gerador da árvore que tem a altura de `peca` nessa escala, e a escala que sobra."""
    if peca in ARBUSTOS:
        return arbusto(peca, escala, n)
    especie, h, extra = ARVORES[peca]
    alvo = h * escala
    idade = min(IDADES[especie], key=lambda i: abs(math.log(altura_aos(especie, i) / alvo)))
    p = {"especie": especie, "idade_anos": float(idade)}
    if especie == "Coqueiro":
        # sem partículas para espaçar; a curva do tronco vem da semente
        p |= {"seed": 1 + n % 3}
    else:
        p |= {"seed": 1 + n % SEMENTES, "espacamento": 0.2, "folhas_por_ponta": 1}
    p |= {**extra, "colisor": colisor}
    return gerador(p), alvo / altura_aos(especie, idade)


def arbusto(peca, escala, n):
    """O mesmo de `arvore` para os arbustos: quem passa abre caminho, então nenhum colide."""
    especies, h = ARBUSTOS[peca]
    especie = especies[n % len(especies)]
    alvo = h * escala
    idade = min(IDADES[especie], key=lambda i: abs(math.log(altura_aos(especie, i) / alvo)))
    p = {"especie": especie, "idade_anos": float(idade), "seed": 1 + n % 3, "folhas_por_ponta": 1}
    return gerador(p), alvo / altura_aos(especie, idade)


def gerador(p):
    ron = ", ".join(f'"{k}": ' + (f'"{v}"' if isinstance(v, str) else str(v).lower()) for k, v in p.items())
    return f'Gerador(tipo: "arvore_cenario", params: {{{ron}}})'


class Cena:
    def __init__(self, jogo, cena, semente):
        self.pasta = JOGOS / jogo
        self.arq = self.pasta / "cenas" / f"{cena}.scene.ron"
        self.nome = cena
        self.r = random.Random(semente)
        self.novas = []
        self.usadas = {}
        self.contas = {}
        t = self.arq.read_text(encoding="utf-8")
        t = re.sub(r"\n[^\n]*==== cenário: início.*?==== cenário: fim ====", "", t, flags=re.S)
        self.linhas = t.split("\n")

    # ---- modelos -----------------------------------------------------------------------

    def modelo(self, nome, faz=None, jpg=None):
        """Grava (uma vez) o GLB da peça e devolve o caminho dela no projeto."""
        if nome not in self.usadas:
            m = (faz or kit.PECAS[nome])()
            grava_peca(self.pasta / "assets" / "cenario" / f"{nome}.glb", m, jpg)
            self.usadas[nome] = m
        return f"assets/cenario/{nome}.glb"

    # ---- caixas existentes -------------------------------------------------------------

    def _achar(self, ident):
        for i, l in enumerate(self.linhas):
            if l.lstrip().startswith(f'(id: "{ident}"'):
                return i
        raise SystemExit(f"{self.arq.name}: sem entidade '{ident}'")

    def medida(self, ident):
        """(índice da linha, centro, tamanho) de uma caixa, já vestida ou não."""
        i = self._achar(ident)
        l = self.linhas[i]
        c = [float(x) for x in re.search(r"translation: \(([^)]*)\)", l)[1].split(",")]
        e = re.search(r"scale: \(([^)]*)\)", l)
        if "assets/cenario/" in l:
            e = [2 * float(x) for x in re.search(r"forma: Caixa\(\(([^)]*)\)\)", l)[1].split(",")]
        else:
            e = [float(x) for x in e[1].split(",")]
        return i, c, e

    def vestir(self, ident, faz, chave=None, cor=None):
        """Troca a forma de uma caixa por `faz(largura, altura, fundo)`, com a mesma colisão."""
        i, _, (w, h, d) = self.medida(ident)
        nome = (chave or faz.__name__).replace("caixa_", "") + f"_{round(w * 100)}x{round(h * 100)}x{round(d * 100)}"
        cam = self.modelo(nome, lambda: faz(w, h, d))
        l = self.linhas[i]
        l = re.sub(r", scale: \([^)]*\)", "", l)
        l = re.sub(r'caminho: "[^"]*"', f'caminho: "{cam}"', l)
        l = re.sub(r"cor: Some\(\([^)]*\)\), ", "", l)
        forma = f"forma: Caixa({vetor((w / 2, h / 2, d / 2))})"
        l = re.sub(r"forma: Caixa\(\([^)]*\)\)", forma, l) if "forma: Caixa((" in l else re.sub(r"(tipo: \w+)", rf"\1, {forma}", l, count=1)
        self.linhas[i] = l

    def tirar(self, padrao):
        """Tira entidades de só visual (sem `fisica`) que a peça nova já inclui."""
        fica = []
        for l in self.linhas:
            m = re.match(r'\s*\(id: "([^"]+)"', l)
            if m and re.fullmatch(padrao, m[1]):
                if "fisica" in l:
                    raise SystemExit(f"{self.arq.name}: '{m[1]}' colide; não tiro")
                continue
            fica.append(l)
        self.linhas = fica

    def arvore_de(self, tronco, peca, escala=1.0):
        """Tronco (cilindro com colisão) + copa solta viram uma árvore; o tronco dela segue colidindo."""
        i = self._achar(tronco)
        l = self.linhas[i]
        c = [float(x) for x in re.search(r"translation: \(([^)]*)\)", l)[1].split(",")]
        self.r.uniform(0, 1)
        q = self.r.uniform(0, math.pi)
        kind, e = arvore(peca, escala, sum(map(ord, tronco)), True)
        l = re.sub(r"transform: \(.*?\)\), (?=(tags|kind))", f"transform: (translation: {vetor((c[0], 0, c[2]))}, rotation: {vetor((0, math.sin(q), 0, math.cos(q)))}, scale: {vetor((e,) * 3)}), ", l)
        self.linhas[i] = re.sub(r"kind: .*$", lambda _: f"kind: {kind}),", l)

    def medida_tronco(self, ident):
        i = self._achar(ident)
        l = self.linhas[i]
        c = [float(x) for x in re.search(r"translation: \(([^)]*)\)", l)[1].split(",")]
        return i, c, [float(x) for x in re.search(r"scale: \(([^)]*)\)", l)[1].split(",")]

    # ---- acréscimos --------------------------------------------------------------------

    def _id(self, peca):
        base = "cen_" + peca
        n = self.contas[base] = self.contas.get(base, 0) + 1
        return f"{base}_{n}"

    def agua(self, nome, x, z, y, forma):
        """Água de cenário (gerador `agua_cenario`): só a superfície, com o visual da água da engine."""
        self.novas.append(f'        (id: "{self._id(nome)}", transform: (translation: {vetor((x, y, z))}), kind: Gerador(tipo: "agua_cenario", params: {{{forma}}})),')

    def por(self, peca, x, z, y=0.0, olha=None, giro=None, escala=1.0, faz=None, sombra=True):
        """Acrescenta uma peça só visual."""
        nome = self._id(peca)
        if peca in ARVORES or peca in ARBUSTOS:
            kind, escala = arvore(peca, escala, self.contas["cen_" + peca], False)
        else:
            kind = f'Modelo((caminho: "{self.modelo(peca, faz)}"{"" if sombra else ", sem_sombra: true"}))'
        if olha:
            giro = math.degrees(math.atan2(-olha[0], -olha[1]))
        t = [f"translation: {vetor((x, y, z))}"]
        if giro:
            a = math.radians(giro) / 2
            t.append(f"rotation: {vetor((0, math.sin(a), 0, math.cos(a)))}")
        if escala != 1.0:
            t.append(f"scale: {vetor((escala,) * 3)}")
        self.novas.append(f'        (id: "{nome}", transform: ({", ".join(t)}), kind: {kind}),')

    def luz(self, nome, x, y, z, cor, intensidade, alcance, sombra=False):
        self.novas.append(
            f'        (id: "luz_{nome}", transform: (translation: {vetor((x, y, z))}), kind: Luz((tipo: Ponto, cor: {vetor(cor)}, '
            f"intensidade: {num(intensidade)}, alcance: {num(alcance)}, sombras: {str(sombra).lower()}, acompanha_sol: false))),"
        )

    def espalhar(self, pecas, area, n, evitar=(), escala=(0.85, 1.2), folga=0.0, sombra=True):
        """Espalha peças numa área (x0, z0, x1, z1) longe dos círculos e retângulos a evitar."""
        r, postos, tenta = self.r, [], 0
        while len(postos) < n and tenta < n * 60:
            tenta += 1
            x, z = r.uniform(area[0], area[2]), r.uniform(area[1], area[3])
            if any(self._dentro(x, z, e) for e in evitar) or any(math.hypot(x - a, z - b) < folga for a, b in postos):
                continue
            postos.append((x, z))
            self.por(r.choice(pecas), x, z, giro=r.uniform(0, 360), escala=round(r.uniform(*escala), 2), sombra=sombra)

    @staticmethod
    def _dentro(x, z, e):
        if len(e) == 3:
            return math.hypot(x - e[0], z - e[1]) < e[2]
        return e[0] <= x <= e[2] and e[1] <= z <= e[3]

    def anel(self, pecas, centro, raios, n, escala=(0.8, 1.3), evitar=()):
        """Espalha fora do mapa, entre dois raios."""
        r, k = self.r, 0
        for _ in range(n * 40):
            if k == n:
                break
            g, d = r.uniform(0, 6.2832), math.sqrt(r.uniform(raios[0] ** 2, raios[1] ** 2))
            x, z = centro[0] + d * math.cos(g), centro[1] + d * math.sin(g)
            if any(self._dentro(x, z, e) for e in evitar):
                continue
            k += 1
            self.por(r.choice(pecas), x, z, giro=r.uniform(0, 360), escala=round(r.uniform(*escala), 2))

    def cerco(self, pecas, x0, z0, x1, z1, passo=6.8, fora=1.6, escala=(0.95, 1.25), falhas=()):
        """Fileira de encostas em volta de um retângulo, com a frente para dentro."""
        r = self.r
        for (ax, az), (bx, bz), olha in (
            ((x0, z0 - fora), (x1, z0 - fora), (0, 1)),
            ((x0, z1 + fora), (x1, z1 + fora), (0, -1)),
            ((x0 - fora, z0), (x0 - fora, z1), (1, 0)),
            ((x1 + fora, z0), (x1 + fora, z1), (-1, 0)),
        ):
            c = math.hypot(bx - ax, bz - az)
            n = max(1, round(c / passo))
            for i in range(n):
                t = (i + 0.5) / n
                x, z = ax + (bx - ax) * t, az + (bz - az) * t
                if any(self._dentro(x, z, e) for e in falhas):
                    continue
                self.por(r.choice(pecas), x, z, olha=olha, escala=round(r.uniform(*escala), 2))

    def horizonte(self, centro=(0, 0), cor=(0.12, 0.19, 0.06), outra=(0.17, 0.23, 0.08), raio=360.0, y=-0.08, serras=("serra_perto", "serra_longe"), perto=1.0, buraco=None):
        """Campo até o horizonte e dois anéis de montanhas."""
        jpg = Chao(centro, raio * 2, raio * 2, 11, cor, outra, 0.022).mancha(tuple(c * 0.62 for c in cor), 0.035, 0.55).gravar(self.pasta / "arredores.jpg", 768, 0.10)

        def campo():
            m = kit.Peca()
            n = 40
            p = [(raio * math.cos(6.2832 * i / n), raio * math.sin(6.2832 * i / n)) for i in range(n)]
            uv = lambda a: (0.5 - a[0] / raio / 2, 0.5 - a[1] / raio / 2)
            for i in range(n):
                a, b = p[i], p[(i + 1) % n]
                m.tri("chao", (0, 0, 0), (b[0], 0, b[1]), (a[0], 0, a[1]), (uv((0, 0)), uv(b), uv(a)))
            return espessar(m, (0, -0.5, 0))

        self.modelo(f"arredores_{self.nome}", campo, jpg)
        self.por(f"arredores_{self.nome}", *centro, y=y, sombra=False)
        for s, k in zip(serras, (perto, 1.0)):
            self.por(s, *centro, y=-1.0, escala=k, sombra=False)

    def chao(self, ident, pinta, px=1024, lado="pedra_escura"):
        """Pinta a face de cima de uma caixa de piso; `pinta` recebe e devolve um `Chao`."""
        _, c, (w, h, d) = self.medida(ident)
        jpg = pinta(lambda *a, **k: Chao((c[0], c[2]), w, d, *a, **k)).gravar(self.pasta / f"chao_{ident}.jpg", px)

        def placa(w, h, d):
            m = kit.Peca()
            y, a, b = h / 2, w / 2, d / 2
            # a peça sai virada para +Z: x e z trocam de sinal no jogo, e o mapa acompanha
            p = [(-a, y, -b), (-a, y, b), (a, y, b), (a, y, -b)]
            u = [(1, 1), (1, 0), (0, 0), (0, 1)]
            m.tri("chao", p[0], p[1], p[2], (u[0], u[1], u[2]))
            m.tri("chao", p[0], p[2], p[3], (u[0], u[2], u[3]))
            f = [(x, -h / 2, z) for x, _, z in p]
            m.quad(lado, f[3], f[2], f[1], f[0])
            for i in range(4):
                j = (i + 1) % 4
                m.quad(lado, p[j], p[i], f[i], f[j])
            return m

        nome = f"chao_{self.nome}_{ident}"
        i, _, _ = self.medida(ident)
        self.modelo(nome, lambda: placa(w, h, d), jpg)
        l = self.linhas[i]
        l = re.sub(r", scale: \([^)]*\)", "", l)
        l = re.sub(r'caminho: "[^"]*"', f'caminho: "assets/cenario/{nome}.glb"', l)
        l = re.sub(r"cor: Some\(\([^)]*\)\), ", "", l)
        forma = f"forma: Caixa({vetor((w / 2, h / 2, d / 2))})"
        l = re.sub(r"forma: Caixa\(\([^)]*\)\)", forma, l) if "forma: Caixa((" in l else re.sub(r"(tipo: \w+)", rf"\1, {forma}", l, count=1)
        self.linhas[i] = l

    def folha(self, nome, lado, y, pinta, px):
        """Chão pintado só visual, um quadrado de `lado` metros no centro da cena."""
        jpg = pinta(lambda *a, **k: Chao((0.0, 0.0), lado, lado, *a, **k)).gravar(self.pasta / f"{nome}.jpg", px)

        def placa():
            m, a = kit.Peca(), lado / 2
            p = [(-a, 0, -a), (-a, 0, a), (a, 0, a), (a, 0, -a)]
            u = [(1, 1), (1, 0), (0, 0), (0, 1)]
            m.tri("chao", p[0], p[1], p[2], (u[0], u[1], u[2]))
            m.tri("chao", p[0], p[2], p[3], (u[0], u[2], u[3]))
            return espessar(m, (0, -0.05, 0))

        self.modelo(nome, placa, jpg)
        self.por(nome, 0, 0, y=y, sombra=False)

    def fechar(self):
        i = next(k for k, l in enumerate(self.linhas) if l == "    entidades: [")
        j = next(k for k in range(i, len(self.linhas)) if self.linhas[k] == "    ],")
        self.linhas[j:j] = [INI, *self.novas, FIM]
        self.arq.write_text("\n".join(self.linhas), encoding="utf-8", newline="\n")
        tri = {n: sum(len(p["ind"]) // 3 for p in m.partes.values()) for n, m in self.usadas.items()}
        total = sum(tri[re.search(r"cenario/([^.]+)", l)[1]] for l in self.novas if "cenario/" in l)
        print(f"{self.arq.relative_to(JOGOS)}: {len(self.novas)} acréscimos, {len(self.usadas)} peças, {total} triângulos")
        return set(self.usadas)


# ---- paletas e atalhos ----------------------------------------------------------------------

GRAMA, GRAMA_B, GRAMA_C = (0.095, 0.175, 0.042), (0.155, 0.235, 0.060), (0.065, 0.125, 0.038)
TERRA, TERRA_B = (0.27, 0.185, 0.10), (0.17, 0.115, 0.065)
CONCRETO, CONCRETO_B, CONCRETO_C = (0.24, 0.235, 0.22), (0.30, 0.29, 0.27), (0.15, 0.148, 0.14)
LAJE, LAJE_B = (0.30, 0.285, 0.255), (0.38, 0.36, 0.32)
AREIA, AREIA_B = (0.58, 0.47, 0.30), (0.66, 0.55, 0.37)
MATO = ["capim_a", "capim_a", "capim_b", "capim_c"]
BOSQUE = ["pinheiro_a", "pinheiro_b", "pinheiro_c", "arvore_a", "arvore_b"]


def pedra(s):
    f = lambda w, h, d: kit.caixa_blocos(w, h, d, s)
    f.__name__ = f"caixa_blocos{s}"
    return f


def concreto(faixa=None):
    f = lambda w, h, d: kit.caixa_concreto(w, h, d, faixa=faixa)
    f.__name__ = "caixa_concreto" + ("_" + faixa if faixa else "")
    return f


def metal(cor, listra=None):
    f = lambda w, h, d: kit.caixa_metal(w, h, d, cor, listra)
    f.__name__ = f"caixa_metal_{cor}" + ("_l" if listra else "")
    return f


# ---- ação em primeira pessoa: posto militar ao entardecer, no meio da mata -------------------


def fps_fase1(c):
    base = lambda C: (
        C(21, CONCRETO, CONCRETO_B, 0.10).lajes(4.0, CONCRETO_C, 0.07, 0.8, 0.0, 0.05)
        .mancha((0.10, 0.095, 0.085), 0.14, 0.60, 0.2, forca=0.6).mancha((0.20, 0.15, 0.09), 0.08, 0.58, 0.2, 90, 0.75)
        .mancha(GRAMA_C, 0.20, 0.72, 0.1, 140, 0.85)
        .trilha([(0, 31), (-2, 20), (-6, 11), (-5, 2), (0, -8), (0, -17), (0, -48)], 1.9, (0.17, 0.165, 0.155), 1.0, 0.6)
        .disco(0, -48, 2.9, (0.62, 0.40, 0.03), 0.02, 0.9).disco(0, -48, 2.5, (0.20, 0.195, 0.18), 0.02, 1.0)
        .retangulo(-0.35, -49.6, 0.35, -46.4, (0.6, 0.6, 0.58), 0.9).retangulo(-1.5, -49.6, -0.9, -46.4, (0.6, 0.6, 0.58), 0.9)
        .retangulo(0.9, -49.6, 1.5, -46.4, (0.6, 0.6, 0.58), 0.9).retangulo(-1.5, -48.3, 1.5, -47.7, (0.6, 0.6, 0.58), 0.9)
        .disco(-19, 8, 1.3, (0.05, 0.045, 0.04), 1.2, 0.8).disco(6.5, -5, 1.0, (0.06, 0.05, 0.04), 1.0, 0.7)
    )
    c.chao("piso", base, 1280, "concreto_escuro")
    for m in ("muro_sul", "muro_norte", "muro_leste", "muro_oeste"):
        c.vestir(m, concreto())
    for m in ("divisa_1a", "divisa_1b", "divisa_2a", "divisa_2b"):
        c.vestir(m, concreto("tinta_amarela"))
    c.vestir("portao", metal("tinta_verde", "tinta_amarela"))
    c.vestir("painel_portao", metal("metal_claro"))
    for m in ("mesa_rifle", "mesa_cartao"):
        c.vestir(m, kit.mesa)
    for m in ("caixote_e1", "caixote_e2", "cobertura_1", "cobertura_2", "cobertura_3"):
        c.vestir(m, kit.caixa_madeira)
    c.vestir("caixote_e3", metal("tinta_azul"))
    c.vestir("cobertura_5", metal("ferrugem"))
    for m in ("cobertura_4", "cobertura_6"):
        c.vestir(m, concreto("tinta_amarela"))
    for m in ("pilar_1", "pilar_2", "pilar_3", "pilar_4"):
        c.vestir(m, concreto("tinta_amarela"))
    c.vestir("radio", metal("tinta_verde"))
    c.vestir("caixa_municao", metal("tinta_verde"))
    # dentro do posto: encostado nos muros, fora das rotas
    c.por("torre_vigia", -19.6, 28.4, olha=(1, -1))
    c.por("torre_vigia", 19.6, -13.2, olha=(-1, 1))
    c.por("bunker", 16.8, 29.3, olha=(0, -1), escala=0.9)
    c.por("tenda_militar", -18.6, 20.0, olha=(1, 0))
    c.por("tenda_militar", 18.6, -44.5, olha=(-1, 0))
    c.por("container_verde", 18.4, 15.5, giro=90)
    c.por("container_ferrugem", -20.2, 1.0, giro=90)
    c.por("container_azul", -17.6, -47.6, giro=0)
    c.por("container_verde", -17.6, -47.6, y=2.6, giro=4)
    c.por("antena", 18.8, -31.0)
    for x, z, g in ((-8.0, 11.0, 0), (17.5, 9.0, 0), (20.6, -4, 90), (-20.8, -30, 90), (13.5, -17.2, 0), (-13.5, -17.2, 0)):
        c.por("barreira", x, z, giro=g)
    for x, z, g in ((-6, 29.8, 0), (6, 29.8, 0), (20.6, 21, 90), (-20.8, -20, 90), (20.6, -24, 90), (-12, -51.2, 0), (10, -51.2, 0)):
        c.por("sacos", x, z, giro=g)
    for x, z in ((-20.4, 12.2), (-19.7, 12.6), (20.6, 11.5), (20.4, -9.2), (-21, -15), (19.9, -49.6), (-20.9, -36)):
        c.por("tambor_verde", x, z, giro=c.r.uniform(0, 360))
    for x, z in ((20.4, 18.8), (-20.6, 15.6), (20.8, -36.2), (-20.6, -41), (-20.9, 26)):
        c.por("caixote", x, z, giro=c.r.uniform(-12, 12), escala=1.25)
    for i, (x, z, o) in enumerate(((-21.4, 8.8, (1, 0)), (21.4, 0.0, (-1, 0)), (-21.4, -24.0, (1, 0)), (21.4, -41.0, (-1, 0)), (0, 31.6, (0, -1)))):
        c.por("refletor", x, z, olha=o)
        c.luz(f"refletor_{i + 1}", x + o[0] * 1.4, 5.2, z + o[1] * 1.4, (1.0, 0.84, 0.6), 520, 20)
    c.espalhar(MATO, (-21.5, -51, 21.5, 31), 46, [(-4.5, -52, 4.5, 32), (-14, -40, 14, -28)], (0.6, 1.0), 2.0, False)
    # fora do muro: cerca, mata e serra
    for x in range(-22, 23, 4):
        c.por("alambrado", x, 34.6, giro=180)
        c.por("alambrado", x, -54.6)
    c.anel(BOSQUE + ["pinheiro_a", "pinheiro_b"], (0, -10), (52, 104), 105, (0.9, 1.7))
    c.anel(["rocha_b", "arbusto_b", "arbusto_a"], (0, -10), (50, 74), 26, (1.0, 2.0))
    for x, z in ((-29, 24), (29, 18), (-29, -2), (30, -16), (-30, -30), (29, -42), (-12, 41), (14, 42), (-16, -62), (13, -63), (2, 44), (0, -66)):
        c.por(c.r.choice(BOSQUE), x, z, giro=c.r.uniform(0, 360), escala=c.r.uniform(1.2, 1.7))
    c.horizonte((0, -10), (0.085, 0.13, 0.045), (0.13, 0.15, 0.06))


def fps_fase2(c):
    c.chao("piso", lambda C: (
        C(8, CONCRETO_C, CONCRETO, 0.12).lajes(2.0, (0.07, 0.07, 0.068), 0.05, 0.9, 0.0, 0.10)
        .mancha((0.05, 0.05, 0.05), 0.2, 0.62, 0.2, forca=0.6)
        .retangulo(-1.1, 2.0, 1.1, 28, (0.30, 0.035, 0.025), 0.75).retangulo(-1.35, 2.0, -1.2, 28, (0.6, 0.4, 0.03), 0.9).retangulo(1.2, 2.0, 1.35, 28, (0.6, 0.4, 0.03), 0.9)
        .disco(0, -16, 9.2, (0.60, 0.38, 0.03), 0.04, 0.8).disco(0, -16, 8.9, (0.13, 0.13, 0.127), 0.04, 1.0).disco(0, -16, 3.2, (0.32, 0.04, 0.03), 0.04, 0.85).disco(0, -16, 2.7, (0.13, 0.13, 0.127), 0.04, 1.0)
    ), 1024, "concreto_escuro")
    for m in ("muro_sul", "muro_norte", "muro_leste", "muro_oeste", "corredor_leste", "corredor_oeste", "divisa_a", "divisa_b"):
        c.vestir(m, concreto("tinta_vermelha"))
    c.vestir("porta_arena", metal("tinta_vermelha", "tinta_amarela"))
    c.vestir("cobertura_1", concreto("tinta_amarela"))
    for m in ("cobertura_2", "cobertura_3"):
        c.vestir(m, kit.caixa_madeira)
    for m in ("pilar_1", "pilar_2", "pilar_3", "pilar_4"):
        c.vestir(m, concreto("tinta_vermelha"))
    c.vestir("trono", kit.trono)
    for m in ("caixa_municao", "caixa_arena"):
        c.vestir(m, metal("tinta_verde"))
    for i, z in enumerate((25, 18, 11, 5)):
        for sx in (-1, 1):
            c.por("luminaria", sx * 6.95, z, y=3.1, olha=(-sx, 0))
        c.luz(f"corredor_{i + 1}", 0, 3.6, z, (1.0, 0.80, 0.55), 260, 11)
    for i, (x, z) in enumerate(((-9, -9), (9, -9), (-9, -24), (9, -24))):
        c.por("braseiro", x, z, y=3.0)
        c.luz(f"arena_{i + 1}", x, 4.9, z, (1.0, 0.48, 0.20), 420, 14, i < 2)
    for x in (-13, -7, 7, 13):
        c.por("estandarte", x, -35.6, olha=(0, 1), escala=1.15)
    for z in (-6, -18, -30):
        for sx in (-1, 1):
            c.por("estandarte", sx * 17.6, z, olha=(-sx, 0), escala=1.1)
    for x, z in ((16.4, 0.2), (15.6, 0.4), (-16.6, -34.8), (16.6, -34.6), (-16.4, 0.2)):
        c.por("tambor_verde", x, z)
    for x, z, g in ((16.6, -9, 90), (-16.6, -21, 90)):
        c.por("sacos", x, z, giro=g)
    c.por("maquina", -15.8, -32.2, olha=(1, 0))
    c.por("maquina", 16.0, -5.0, olha=(-1, 0))
    c.anel(["pinheiro_a", "pinheiro_b", "arvore_seca"], (0, -4), (46, 95), 70, (1.0, 1.8))
    c.anel(["penhasco_nu"], (0, -4), (48, 60), 14, (1.4, 2.4))
    c.horizonte((0, -4), (0.05, 0.075, 0.035), (0.075, 0.085, 0.045))


def fps_menu(c):
    c.chao("piso", lambda C: C(4, CONCRETO, CONCRETO_B, 0.12).lajes(4.0, CONCRETO_C, 0.07, 0.8).mancha((0.10, 0.09, 0.08), 0.15, 0.58, forca=0.7).mancha(GRAMA_C, 0.2, 0.7, 0.1, 140, 0.8), 768, "concreto_escuro")
    for m in ("muro_a", "muro_b"):
        c.vestir(m, concreto("tinta_amarela"))
    c.vestir("caixote_a", kit.caixa_madeira)
    c.vestir("caixote_b", metal("tinta_verde"))
    c.por("torre_vigia", 6.5, -7.5, olha=(-0.4, 1))
    c.por("refletor", -7.6, -8.6, olha=(1, 1))
    c.luz("refletor", -6.4, 5.0, -7.2, (1.0, 0.84, 0.6), 420, 16)
    c.por("sacos", 4.6, -1.8, giro=-24)
    c.por("tambor_verde", 1.8, -3.2)
    c.por("tenda_militar", 12.5, -5.5, olha=(-1, 0.6))
    c.por("barreira", -3.2, -3.6, giro=14)
    c.anel(BOSQUE, (0, 0), (23, 70), 70, (1.0, 1.7))
    c.horizonte((0, 0), (0.085, 0.13, 0.045), (0.13, 0.15, 0.06))


# ---- ação em terceira pessoa: vale de manhã, ruínas ao entardecer ----------------------------

TRILHA = [(0, 31), (0.5, 24), (-0.4, 14), (0.6, 5), (-1.4, -6), (1, -14), (6, -19)]


def tps_fase1(c):
    c.chao("piso", lambda C: (
        C(3, GRAMA, GRAMA_B).mancha(GRAMA_C, 0.10, 0.50).mancha((0.25, 0.25, 0.09), 0.13, 0.66, 0.16, 90)
        .disco(2, 18, 5.5, TERRA, 2.6).trilha(TRILHA, 1.35, TERRA, 0.9).trilha([(0.5, 20), (8, 19.5), (12, 18.2)], 0.8, TERRA, 0.7)
        .trilha([(0, 18.5), (-7, 17.6), (-14, 17.2)], 0.9, TERRA, 0.7).trilha([(-1.4, -6), (-8, -8), (-12, -8.4)], 0.8, TERRA, 0.7)
        .trilha([(0.5, 13), (8, 13), (16, 12.5)], 0.6, TERRA, 0.7).disco(6, 11.2, 2.4, LAJE, 0.5, 0.9)
        .disco(7, -20, 3.2, TERRA_B, 1.6).trilha([(7, -20), (14, -25.4)], 0.8, TERRA, 0.7).disco(-12, -8, 2.6, TERRA_B, 1.4, 0.8)
    ), 1280)
    c.tirar(r"trilha")
    for i, m in enumerate(("encosta_sul", "encosta_norte", "encosta_leste", "encosta_oeste")):
        c.vestir(m, pedra(3 + i))
    c.cerco(["penhasco_a", "penhasco_b"], -26.5, -32.5, 26.5, 30.5, 6.4, 1.0, (1.0, 1.35))
    # casas inteiras no lugar das caixas; o telhado antigo (com colisão) fica dentro do novo
    casa = lambda s, p, t: (lambda w, h, d: _casa_centrada(s, w, h, d, p, t))
    c.vestir("casa_a", casa(1, "reboco", "telha"), "casa_reboco")
    c.vestir("casa_b", casa(2, "tabua", "palha"), "casa_tabua")
    for t in ("telhado_a", "telhado_b"):
        c.vestir(t, lambda w, h, d: _miolo(w * 0.80, h, d * 0.5), "miolo")
    c.vestir("banca", kit.mesa)
    c.por("banca", -7.0, 19.0, olha=(0, -1), escala=1.0)
    for m in ("cerca_a", "cerca_b"):
        c.vestir(m, lambda w, h, d: _cerca_centrada(w, h), "cerca")
    for i, m in enumerate(("fonte_n", "fonte_s", "fonte_l", "fonte_o")):
        c.vestir(m, pedra(8))
    for i, (t, p, e) in enumerate((("tronco_1", "arvore_a", 1.05), ("tronco_2", "pinheiro_a", 1.0), ("tronco_3", "arvore_b", 1.0), ("tronco_4", "pinheiro_b", 0.9), ("tronco_5", "arvore_a", 1.2), ("tronco_6", "pinheiro_a", 1.1))):
        c.arvore_de(t, p, e)
    c.tirar(r"copa_\d")
    for m in ("rocha_1", "rocha_2"):
        c.vestir(m, lambda w, h, d: _rocha_centrada(w, h, d), "rocha")
    for m in ("tenda_a", "tenda_b"):
        c.vestir(m, lambda w, h, d: _centrada(kit.barraca(1, "pano", w * 1.15, d * 1.2, h * 1.25), h), "tenda")
    for i, m in enumerate(("plataforma_1", "plataforma_2", "plataforma_3", "plataforma_4")):
        c.vestir(m, pedra(12))
    c.vestir("balsa", pedra(14))
    c.por("fogueira", 7.0, -20.0)
    # vila
    c.por("poco", -3.6, 22.6)
    c.por("placa", 2.2, 6.6, olha=(0, 1))
    c.por("casa_b", 20.5, 26.6, olha=(-0.5, -1), escala=0.95)
    c.por("casa_a", -21.0, 27.2, olha=(0.5, -1), escala=0.95)
    for i, (x, z) in enumerate(((2.4, 25.6), (-2.6, 14.2), (2.6, 7.4), (9.3, 17.6), (-10.4, 17.0))):
        c.por("lampiao", x, z, giro=c.r.choice((0, 180)))
    for x, z in ((-9.2, 20.4), (-9.6, 19.6), (15.9, 18.3), (16.2, 24.6)):
        c.por("barril", x, z)
    for x, z in ((-4.6, 20.4), (-17.9, 17.6), (8.1, 24.4)):
        c.por("caixote", x, z, giro=c.r.uniform(0, 40), escala=0.85)
    c.por("cerca", 5.8, 26.6, giro=90)
    c.por("cerca", 5.8, 23.4, giro=90)
    c.por("cerca", -8.4, 26.6, giro=90)
    c.por("cerca", -8.4, 23.4, giro=90)
    # acampamento dos bandidos e mata
    for x, z, o in ((-14.6, -8.6, (1, 0.4)), (4.2, -28.4, (0.2, 1)), (17.4, -27.2, (-1, 0.3))):
        c.por("estandarte", x, z, olha=o)
    for x, z in ((10.6, -27.4), (16.2, -24.2), (-10.2, -11.6)):
        c.por("caixote", x, z, giro=c.r.uniform(0, 90))
    c.por("tora", 7.2, -17.4, giro=8)
    c.por("tora", 9.6, -20.4, giro=96)
    c.por("coluna_quebrada", 22.6, 0.4)
    c.por("coluna_quebrada", 15.6, 1.2, giro=120)
    livre = [(x, z, 3.4) for x, z in TRILHA] + [(0, 10, 3), (-0.3, -1, 3), (0, -10, 3), (3, -17, 3), (12, 22, 6.5), (-14, 21, 6.5), (-7, 18.5, 4), (6, 11.2, 3), (3.5, 17, 3), (8, 13, 2.5), (12, 13, 2.5), (18, 12, 3), (18, 8, 3), (18, 4, 3), (20, 0, 4), (22, -4, 3), (-12, -10, 3.4), (-6, -7.6, 2.4), (8, -27, 3), (7, -20, 4), (14, -26, 3), (11, -23, 3)]
    mata = [(-26, 6.8, 26, 31)]
    c.espalhar(["arbusto_a", "arbusto_b"], (-25, -31, 25, 5), 20, livre, (0.7, 1.15), 2.5)
    c.espalhar(["arbusto_a", "rocha_c"], (-25, 7, 25, 29), 12, livre + [(-9, 6, 7, 31)], (0.7, 1.0), 3)
    c.espalhar(["toco", "rocha_c", "tora"], (-25, -31, 25, 4), 9, livre, (0.8, 1.2), 4)
    c.espalhar(MATO, (-25.5, -31.5, 25.5, 29.5), 120, [(x, z, 2.2) for x, z, _ in livre], (0.7, 1.25), 1.5, False)
    # além das encostas
    c.anel(BOSQUE, (0, -1), (39, 92), 110, (1.0, 1.8))
    for x, z in ((-29.5, 20), (-29.8, 6), (-29.6, -9), (-29.7, -23), (29.8, 22), (30, 8), (29.8, -12), (29.6, -26), (-18, -36), (-6, -36.4), (6, -36.2), (18, -36), (-20, 34), (-7, 34.4), (8, 34), (20, 34)):
        c.por(c.r.choice(BOSQUE), x, z, y=1.2, giro=c.r.uniform(0, 360), escala=c.r.uniform(1.0, 1.45))
    # ruína no morro: alvo visual ao norte
    c.por("arco", 2.0, -47.0, y=3.0, olha=(0, 1), escala=2.6)
    c.por("muro_ruina_b", -10.5, -47.6, y=3.0, escala=1.9)
    c.por("muro_ruina_a", 14.0, -47.4, y=3.0, escala=1.9)
    c.por("penhasco_b", -4, -45.5, y=-1, olha=(0, 1), escala=1.7)
    c.por("penhasco_a", 9, -45.5, y=-1, olha=(0, 1), escala=1.7)
    c.horizonte((0, -1), GRAMA, GRAMA_B)


def tps_fase2(c):
    c.chao("piso", lambda C: (
        C(5, LAJE, LAJE_B, 0.16).lajes(1.5, (0.12, 0.12, 0.10), 0.07, 0.85, 0.35, 0.10).mancha(GRAMA_C, 0.17, 0.60, 0.12, forca=0.85)
        .mancha((0.17, 0.15, 0.12), 0.11, 0.62, 0.2, 90, 0.7)
        .trilha([(0, 31), (0, 2), (0, -14)], 1.7, (0.36, 0.33, 0.28), 0.6, 0.7)
        .disco(0, -17, 8.4, (0.16, 0.14, 0.12), 0.1, 0.8).disco(0, -17, 7.9, LAJE_B, 0.1, 0.9).disco(0, -17, 3.1, (0.33, 0.07, 0.05), 0.1, 0.7).disco(0, -17, 2.6, LAJE, 0.1, 0.9)
    ), 1152)
    for i, m in enumerate(("muralha_sul", "muralha_norte", "muralha_leste", "muralha_oeste", "divisa_a", "divisa_b")):
        c.vestir(m, pedra(21 + i))
    c.vestir("portao", kit.caixa_porta)
    c.vestir("pedestal", kit.caixa_altar)
    c.vestir("coluna_1", pedra(30))
    for m in ("coluna_2", "coluna_3", "pilar_1", "pilar_2", "pilar_3", "pilar_4"):
        c.vestir(m, pedra(31))
    c.vestir("trono", kit.trono)
    for m in ("jaula_frente", "jaula_lado"):
        c.vestir(m, kit.caixa_grade)
    # ruínas: colunata, arcos e muros encostados
    for z in (25, 14, 6):
        c.por("coluna" if z != 14 else "coluna_quebrada", -15.8, z)
        c.por("coluna_quebrada" if z != 14 else "coluna", 15.8, z)
    c.por("arco", 0, 2.0, y=0, olha=(0, 1), escala=1.62)
    c.por("muro_ruina_b", -12.6, 24.5, giro=78)
    c.por("muro_ruina_a", 12.8, 12.0, giro=96)
    for x, z in ((-16.4, -5), (16.4, -7), (-16.4, -18), (16.4, -21)):
        c.por("coluna", x, z, escala=1.15)
    for i, (x, z) in enumerate(((-3.4, 26), (3.4, 26), (-3.4, 12), (3.4, 12), (-3.2, 3.6), (3.2, 3.6))):
        c.por("braseiro", x * 1.25, z)
        if i % 2 == 0 or i > 3:
            c.luz(f"braseiro_{i + 1}", x * 1.25, 1.8, z, (1.0, 0.50, 0.20), 170, 9)
    for i, (x, z) in enumerate(((-9, -8), (9, -8), (-9, -24), (9, -24))):
        c.por("braseiro", x, z, y=3.5)
        c.luz(f"arena_{i + 1}", x, 5.4, z, (1.0, 0.46, 0.18), 380, 13, i < 2)
    for x in (-8, 8):
        c.por("estandarte", x, -35.7, olha=(0, 1), escala=1.1)
    for x in (-3, 3):
        c.por("estandarte", x, -35.6, olha=(0, 1), escala=1.1)
    c.espalhar(["rocha_c", "coluna_quebrada", "arbusto_a"], (-17, -34, 17, 29), 14, [(-9.5, -31, 9.5, -2), (-5.5, 0, 5.5, 31), (-15.5, 4.5, -12.5, 7.5), (5, 2, 9, 6), (10.5, -36, 18, -27), (13, -14, 17, -10), (-17, -14, -13, -10)], (0.7, 1.1), 3)
    c.espalhar(MATO + ["capim_seco"], (-17.5, -35, 17.5, 29.5), 55, [(-2.2, -30, 2.2, 31), (-6, -24, 6, -10)], (0.6, 1.1), 1.8, False)
    c.anel(["outono_a", "arvore_b", "pinheiro_b", "outono_a"], (0, -3), (45, 95), 95, (1.1, 1.9))
    c.cerco(["penhasco_a", "penhasco_b"], -19, -37, 19, 31, 8.0, 5.5, (1.3, 1.9))
    c.horizonte((0, -3), (0.12, 0.15, 0.05), (0.19, 0.18, 0.07))


def tps_menu(c):
    c.chao("piso", lambda C: C(6, GRAMA, GRAMA_B).mancha(GRAMA_C, 0.12, 0.5).trilha([(-4, 20), (-1, 6), (-1.5, -1), (-5.5, -3.6)], 1.2, TERRA, 0.8).trilha([(-1.5, -1), (6, -9), (9, -20)], 1.0, TERRA, 0.8), 896)
    c.vestir("casa", lambda w, h, d: _casa_centrada(1, w, h, d, "reboco", "telha"), "casa_reboco")
    c.vestir("telhado", lambda w, h, d: _miolo(w * 0.80, h, d * 0.5), "miolo")
    c.arvore_de("tronco", "arvore_b", 1.0)
    c.tirar("copa")
    c.por("poco", 2.6, -8.6)
    c.por("lampiao", -2.4, -2.6)
    c.luz("lampiao", -1.9, 2.3, -2.6, (1.0, 0.72, 0.4), 90, 7)
    c.por("barril", -1.6, -5.6)
    c.por("caixote", -10.2, -3.4, giro=20)
    for i in range(4):
        c.por("cerca", 8.5 + 3 * i, -4.6, giro=0)
    c.espalhar(MATO, (-19, -19, 19, 12), 60, [(-2, 0, 2.6), (-6, -7, 5.5), (0, -1, 2), (3, -5, 2)], (0.8, 1.2), 1.4, False)
    c.espalhar(["arbusto_a", "rocha_c", "rocha_a"], (-18, -19, 18, -9), 9, [(-6, -8, 7), (2.6, -8.6, 2.5)], (0.8, 1.2), 3)
    c.anel(BOSQUE, (0, 0), (21, 78), 85, (0.9, 1.6), [(-6, 4, 6, 40)])
    c.horizonte((0, 0), GRAMA, GRAMA_B)


def _centrada(m, h):
    """Peça com a origem no chão passa a ter a origem no centro da caixa de altura `h`."""
    for p in m.partes.values():
        for q in p["pos"]:
            q[1] -= h / 2
    return m


def _miolo(w, h, d):
    m = kit.Peca()
    m.bloco("madeira_escura", (0, 0, 0), (w / 2, h / 2, d / 2))
    return m


def _casa_centrada(s, w, h, d, parede, telhado):
    return _centrada(kit.casa(s, w, d, h, parede, telhado), h)


def _cerca_centrada(w, h):
    return _centrada(kit.cerca(w), h)


def _rocha_centrada(w, h, d):
    m = kit.Peca()
    r = random.Random(round(w * 100))
    m.massa("pedra", (0, -h * 0.1, 0), (w * 0.56, h * 0.62, d * 0.58), r, 0.14, 1, True, -h / 2 - 0.1)
    m.massa("musgo", (0, h * 0.40, 0), (w * 0.36, h * 0.13, d * 0.36), r, 0.15, 1, True)
    m.massa("pedra_clara", (w * 0.5, -h * 0.4, d * 0.3), h * 0.28, r, 0.2, 1, True, -h / 2 - 0.1)
    return m


# ---- sobrevivência: ilha tropical -----------------------------------------------------------


def ilha(c):
    for i, m in enumerate(("borda_norte", "borda_sul", "borda_oeste", "borda_leste")):
        c.vestir(m, lambda w, h, d: _duna(w, h, d), "duna")
    for i, m in enumerate(("poco_n", "poco_s", "poco_o", "poco_l")):
        c.vestir(m, pedra(41))
    # relva pintada por cima do terreno liso: grama no meio, areia perto da praia, terra batida nas trilhas
    c.folha("chao_ilha", 71.6, 0.012, lambda C: (
        C(9, GRAMA, GRAMA_B)
        .mancha(GRAMA_C, 0.10, 0.52)
        .mancha((0.30, 0.27, 0.11), 0.16, 0.62, 0.15, 90, 0.7)
        .trilha([(0, 3), (0, -8), (0, -20)], 0.9, TERRA, 0.9)
        .trilha([(0, 1), (-6, -2)], 0.7, TERRA, 0.8)
        .trilha([(1, 1), (6, -1), (11, 5)], 0.7, TERRA, 0.8)
        .disco(3, 1, 2.6, TERRA, 1.6, 0.75)
        .areia_na_borda(27.0, 32.0, AREIA)), 1152)
    # mar, praia e ilhotas
    c.agua("mar", 0, 0, -0.95, MAR)
    c.modelo("praia", _praia)
    c.por("praia", 0, 0, y=0.0, sombra=False)
    c.por("serra_perto", 40, -60, y=-3, escala=1.7, sombra=False)
    c.cerco(["penhasco_a", "penhasco_nu"], -31, -31, 31, 31, 11.5, 1.2, (0.7, 1.0), [(-13, 26, 24, 40), (24, -12, 40, 14)])
    c.por("destroco", 6.0, 37.0, y=-0.5, giro=24, escala=1.15)
    c.por("cais", 40.0, 2.0, y=-0.75, giro=90)
    for i, (x, z) in enumerate(((-24, 24), (-20, 27), (-26, 18), (24, 20), (27, 14), (26, -8), (27, -15), (22, -24), (12, -27), (-10, -27), (-26, -8), (-27, 4), (14, 27.4), (-6, 28), (3, 27.6), (20, 27))):
        c.por("coqueiro_a" if i % 2 else "coqueiro_b", x, z, giro=c.r.uniform(0, 360), escala=c.r.uniform(0.9, 1.2))
    for x, z in ((36, 24), (37, -20), (-37, 21), (-36, -14), (-18, 37), (17, 38), (-14, -37), (13, -37), (37, 10)):
        c.por(c.r.choice(["coqueiro_a", "coqueiro_b"]), x, z, y=-0.3, giro=c.r.uniform(0, 360), escala=c.r.uniform(0.95, 1.25))
    # acampamento
    c.por("barraca", 7.6, 3.2, olha=(-1, -0.2), faz=lambda: kit.barraca(1, "pano_cru"))
    c.por("tora", 0.4, -2.6, giro=30)
    c.por("caixote", 8.4, -2.0, giro=14)
    c.por("barril", 9.0, -1.1)
    c.por("lampiao", 5.4, -1.0)
    c.luz("acampamento", 5.9, 2.3, -1.0, (1.0, 0.70, 0.38), 110, 9)
    c.por("placa", -1.4, -8.0, olha=(0, 1))
    for g in range(6):
        a = 6.2832 * g / 6
        c.por("coluna_quebrada" if g % 2 else "rocha_a", 4.3 * math.cos(a), -22 + 4.3 * math.sin(a), escala=0.7)
    livre = [(3, 1, 3.5), (-6, -3, 4), (4, -3, 2.5), (7, -1, 2.5), (12, 6, 4), (0, -22, 3.5), (0, 0, 3), (0, -10, 2.2), (0, -15, 2.2)]
    c.espalhar(["arbusto_a", "arbusto_b", "juncos"], (-28, -28, 28, 28), 34, livre, (0.7, 1.2), 3.0)
    c.espalhar(["rocha_a", "rocha_c", "tora", "toco"], (-28, -28, 28, 28), 16, livre, (0.7, 1.2), 5.0)
    c.espalhar(["capim_a", "capim_b", "capim_c", "capim_seco"], (-29, -29, 29, 29), 150, [(x, z, r * 0.7) for x, z, r in livre], (0.8, 1.4), 1.6, False)


def _duna(w, h, d):
    """Barreira natural da ilha: morro comprido de areia e mato."""
    m, r = kit.Peca(), random.Random(round(w + d))
    c, g = (w, 0) if w >= d else (d, 90)
    e = min(w, d)
    n = round(c / 4.2)
    for i in range(n):
        x = c * ((i + 0.5) / n - 0.5)
        y = r.uniform(0.55, 0.95)
        m.massa("palha" if i % 3 else "pedra_clara", kit._no_lado(g, x, -h * 0.30, 0), ((c / n * 0.85) if g == 0 else e * 0.62, h * 0.52 * y, e * 0.62 if g == 0 else c / n * 0.85), r, 0.10, 2)
        m.massa("folha" if i % 2 else "folha_clara", kit._no_lado(g, x, h * (0.60 * y - 0.35), 0), ((c / n * 0.62) if g == 0 else e * 0.40, h * 0.20, e * 0.40 if g == 0 else c / n * 0.62), r, 0.22, 1)
    return m


MAR = '"raio": 420.0'


def _praia():
    """Areia que desce do fim do terreno (36 m) até o fundo do mar: a água encosta nela."""
    m, r = kit.Peca(), random.Random(3)
    n = 64
    p = []
    for i in range(n):
        g = 6.2832 * i / n
        q = 35.6 / max(abs(math.cos(g)), abs(math.sin(g)))
        larg = 7 + 4 * math.sin(3 * g + 1) + r.uniform(-1, 1)
        p.append([(x * math.cos(g), y, x * math.sin(g)) for x, y in ((q - 0.1, 0.025), (q + 0.7, 0.02), (q + larg * 0.6, -0.55), (q + larg * 1.1, -1.05), (q + larg * 2.2, -2.4), (q + larg * 4.0, -5.5))])
    for i in range(n):
        a, b = p[i], p[(i + 1) % n]
        for k in range(5):
            m.quad("areia", a[k], b[k], b[k + 1], a[k + 1])
    return espessar(m, (0, -0.3, 0))


def ilha_menu(c):
    c.chao("chao", lambda C: C(9, AREIA, AREIA_B, 0.2).mancha(GRAMA, 0.12, 0.60, 0.12).disco(0, 0, 2.2, (0.30, 0.23, 0.15), 1.5, 0.8), 768, "palha")
    c.agua("mar", 0, 0, -0.9, MAR)
    c.por("destroco", 9.0, -15.0, y=-0.3, giro=-20)
    for x, z in ((-9, -9), (-12, -4), (-6.5, -13), (11, -7), (13, 2), (-14, 4), (4.5, -13)):
        c.por(c.r.choice(["coqueiro_a", "coqueiro_b"]), x, z, giro=c.r.uniform(0, 360), escala=c.r.uniform(0.9, 1.15))
    c.por("tora", -1.7, 2.0, giro=60)
    c.por("caixote", -5.4, 0.8, giro=20)
    c.por("barril", -5.8, 1.8)
    c.espalhar(["arbusto_a", "rocha_a", "juncos", "arbusto_b"], (-16, -16, 16, 4), 14, [(0, 0, 4.5), (-3.5, -1.5, 3), (9, -14, 5)], (0.7, 1.1), 2.5)
    c.espalhar(["capim_a", "capim_seco"], (-16, -16, 16, 8), 34, [(0, 0, 3)], (0.7, 1.2), 1.6, False)
    c.por("serra_perto", -40, -60, y=-3, escala=1.6, sombra=False)


# ---- quebra-cabeça: galerias da represa -----------------------------------------------------


def _represa(c, x, z0, z1, piso_y=-4.0):
    """Fora das salas: paredão ao fundo, lago embaixo, pilares e canos ao longo das galerias."""
    c.agua("lago", 0, (z0 + z1) / 2, piso_y - 5.0, MAR)
    # o render estende um chão logo abaixo do corpo mais baixo da cena: este bloco o leva para o fundo do lago
    c.novas.append(f'        (id: "fundo_do_lago", transform: (translation: (0.0, {piso_y - 6.5}, {(z0 + z1) / 2}), scale: (1.0, 0.4, 1.0)), kind: Modelo((caminho: "forma:caixa", cor: Some((0.05, 0.07, 0.07, 1.0)), material: "pedra", fisica: Some((tipo: Estatico))))),')
    c.por("barragem", 0, z1 - 34, y=piso_y - 5.0, olha=(0, 1), faz=lambda: kit.barragem(120.0, 30.0))
    n = round((z0 - z1) / 8.5)
    for i in range(n + 1):
        z = z0 + (z1 - z0) * i / n
        for sx in (-1, 1):
            c.por("pilar", sx * (x + 0.75), z, y=-6.0, faz=lambda: kit.pilar(11.0))
    for sx in (-1, 1):
        k = round((z0 - z1) / 6)
        for i in range(k):
            z = z0 - (i + 0.5) * (z0 - z1) / k
            c.por("tubulacao", sx * (x + 1.7), z, y=-0.6, giro=90)
            c.por("tubulacao_v", sx * (x + 1.7), z, y=1.2, giro=90, faz=lambda: kit.tubulacao(6.0, 0.16, "tinta_vermelha"))
    c.cerco(["penhasco_nu", "penhasco_b"], -46, z1 - 30, 46, z0 + 30, 13, 2, (3.6, 5.2), [(-30, z1 - 60, 30, z1 - 20)])
    for i in range(26):
        s = -1 if i % 2 else 1
        c.por(c.r.choice(["pinheiro_a", "pinheiro_b"]), s * c.r.uniform(49, 74), c.r.uniform(z1 - 40, z0 + 40), y=c.r.uniform(9, 14), escala=c.r.uniform(1.0, 1.7))
    c.por("serra_longe", 0, (z0 + z1) / 2, y=-6, escala=0.8, sombra=False)


CAIXAS_REPRESA = r"(tanque|reserv|parede|balanca|silos|gelo|cisterna|bacia|muro|calha|degrau|fosso|borda|fornalha|piso)\w*"


def _vestir_represa(c, azul=("comporta", "portao", "tampa", "placa_desvio")):
    ids = [m[1] for l in c.linhas if (m := re.match(r'\s*\(id: "([^"]+)"', l)) and ("forma:caixa" in l or "assets/cenario/" in l)]
    for i in ids:
        if i.startswith("altar") or i == "pedestal":
            c.vestir(i, kit.caixa_altar)
        elif i.startswith(azul):
            c.vestir(i, metal("tinta_azul" if not i.startswith("portao") else "tinta_amarela", "tinta_amarela" if i.startswith("portao") else None))
        elif i.startswith("piso"):
            c.chao(i, lambda C: (
                C(zlib.crc32(i.encode()) % 99, CONCRETO, CONCRETO_B, 0.35).lajes(1.25, CONCRETO_C, 0.05, 0.9, 0.0, 0.08)
                .mancha((0.10, 0.115, 0.11), 0.45, 0.60, 0.2, forca=0.7).mancha((0.09, 0.13, 0.06), 0.5, 0.70, 0.15, 90, 0.6)
                .trilha([(0, 6), (0, -40)], 0.75, (0.33, 0.32, 0.30), 0.25, 0.5)
            ), 768, "concreto_escuro")
        elif re.fullmatch(CAIXAS_REPRESA, i):
            c.vestir(i, concreto("tinta_azul" if i.startswith("parede") else None))
        elif i in ("placa_balanca", "pilha_lenha"):
            c.vestir(i, kit.caixa_madeira)


def puzzle1(c):
    _vestir_represa(c)
    _represa(c, 5.0, 8.0, -38.0)
    for sx in (-1, 1):
        for i in range(15):
            z = 6.5 - 3 * i
            if -23.6 < z < -20.8 or z < -37:
                continue
            c.por("guarda_corpo", sx * 4.86, z, giro=90)
    for i, (z, cor) in enumerate(((3.2, (1.0, 0.86, 0.62)), (-7.5, (1.0, 0.86, 0.62)), (-18.8, (1.0, 0.86, 0.62)), (-31.5, (1.0, 0.86, 0.62)))):
        c.por("lampiao_i", -4.6, z, faz=_poste)
        c.luz(f"galeria_{i + 1}", -4.2, 2.9, z, cor, 120, 9)
    c.por("maquina", -3.7, -18.6, olha=(1, 0), escala=0.8)
    c.por("valvula", -4.2, -5.6)
    c.por("valvula", -4.2, -7.0)
    c.por("barril", -4.3, -26.2)
    c.por("caixote", -4.2, -0.6, giro=8, escala=0.8)


def _poste():
    m = kit.Peca()
    m.tubo("ferro", (0, 0, 0), (0, 3.0, 0), 0.05, 0.04, 7)
    m.bloco("ferro", (-0.2, 3.02, 0), (0.30, 0.04, 0.08))
    m.bloco("lampada", (-0.33, 2.96, 0), (0.15, 0.03, 0.06))
    return m


def puzzle2(c):
    _vestir_represa(c)
    _represa(c, 8.4, 9.0, -20.0)
    for sx in (-1, 1):
        for z in (6.5, 3.5):
            c.por("guarda_corpo", sx * 3.86, z, giro=90)
        c.por("guarda_corpo", sx * 3.86, -14.7, giro=90)
    c.por("guarda_corpo", 0, 7.86)
    c.por("guarda_corpo", 0, -16.36)
    for i, (x, z) in enumerate(((-3.5, 6.6), (3.4, -7.4), (-3.4, -15.4))):
        c.por("lampiao_i", x, z, giro=0 if x < 0 else 180, faz=_poste)
        c.luz(f"galeria_{i + 1}", x * 0.88, 2.9, z, (1.0, 0.86, 0.62), 110, 8)
    c.luz("cristal", 0, 1.9, -15.6, (0.45, 0.8, 1.0), 70, 5)
    c.por("maquina", -3.1, 3.4, olha=(1, 0), escala=0.7)
    c.por("valvula", 3.3, 3.6)


def puzzle_menu(c):
    c.chao("piso", lambda C: C(7, CONCRETO, CONCRETO_B, 0.3).lajes(1.25, CONCRETO_C, 0.05, 0.9).mancha((0.10, 0.12, 0.11), 0.4, 0.55, 0.2, forca=0.8), 640, "concreto_escuro")
    for b in ("borda_n", "borda_s", "borda_o", "borda_l"):
        c.vestir(b, concreto("tinta_azul"))
    _represa(c, 9.0, 9.0, -12.0)
    for x in (-6.5, -3.5, 3.5, 6.5):
        c.por("guarda_corpo", x, -7.8)
    c.por("guarda_corpo", 0, -7.8)
    c.por("maquina", -5.4, -4.6, olha=(1, 0.6))
    c.por("valvula", 3.4, -3.2)
    c.por("valvula", 4.4, -3.2)
    c.por("lampiao_i", -2.6, -2.6, faz=_poste)
    c.luz("patio", -2.2, 2.9, -2.6, (1.0, 0.86, 0.62), 130, 9)


# ---- corrida: autódromo no vale -------------------------------------------------------------


def _pista(c, eixo_ids, arvores, largura=7.0):
    """Pontos do eixo da pista, tirados das placas de asfalto da própria cena."""
    pts = []
    for l in c.linhas:
        m = re.match(r'\s*\(id: "asfalto_\d+".*?translation: \(([^)]*)\)', l)
        if m:
            x, _, z = (float(v) for v in m[1].split(","))
            pts.append((x, z))
    return pts


def _corrida(c, pal, bosque, serra):
    pts = _pista(c, None, None)
    longe = lambda x, z, r: all(math.hypot(x - a, z - b) > r for a, b in pts)
    pisos = [m[1] for l in c.linhas if (m := re.match(r'\s*\(id: "((?:chao|vala)\w*)"', l))]
    cantos = []
    for p in pisos:
        _, q, (w, _, d) = c.medida(p)
        cantos += [(q[0] - w / 2, q[2] - d / 2), (q[0] + w / 2, q[2] + d / 2)]
        c.chao(p, lambda C: (
            C(13, pal[0], pal[1], 0.05).mancha(pal[2], 0.03, 0.52).mancha(pal[3], 0.045, 0.64, 0.16, 90)
            .trilha(pts + pts[:1], 10.5, pal[3], 1.6, 0.85)
        ), 1536 if max(w, d) > 150 else 768 if max(w, d) > 60 else 256, "madeira_escura")
    lados = [min(x for x, _ in cantos), min(z for _, z in cantos), max(x for x, _ in cantos), max(z for _, z in cantos)]
    cc, w, d = ((lados[0] + lados[2]) / 2, 0, (lados[1] + lados[3]) / 2), lados[2] - lados[0], lados[3] - lados[1]
    # árvores que já existiam: mesma posição, árvore inteira
    n = 0
    for l in list(c.linhas):
        m = re.match(r'\s*\(id: "(arvore_\d+)_tronco"', l)
        if m:
            i, p, _ = c.medida_tronco(m[1] + "_tronco")
            c.linhas[i] = None
            c.linhas = [k for k in c.linhas if k is not None and not re.match(rf'\s*\(id: "{m[1]}_copa"', k)]
            c.por(bosque[n % len(bosque)], p[0], p[2], giro=c.r.uniform(0, 360), escala=c.r.uniform(0.95, 1.5))
            n += 1
    x0, z0, x1, z1 = cc[0] - w / 2 + 6, cc[2] - d / 2 + 6, cc[0] + w / 2 - 6, cc[2] + d / 2 - 6
    k = 0
    while k < 90:
        x, z = c.r.uniform(x0, x1), c.r.uniform(z0, z1)
        if longe(x, z, 16.5):
            c.por(c.r.choice(bosque), x, z, giro=c.r.uniform(0, 360), escala=c.r.uniform(0.9, 1.6))
            k += 1
    k = 0
    while k < 36:
        x, z = c.r.uniform(x0, x1), c.r.uniform(z0, z1)
        if longe(x, z, 12.5):
            c.por(c.r.choice(["arbusto_a", "rocha_a", "arbusto_b", "rocha_b"]), x, z, giro=c.r.uniform(0, 360), escala=c.r.uniform(0.8, 1.5))
            k += 1
    # placas e pneus por fora das curvas; anúncios nas retas
    m = len(pts)
    ant = -9
    for i in range(m):
        a, b, e = pts[i - 1], pts[i], pts[(i + 1) % m]
        d0, d1 = (b[0] - a[0], b[1] - a[1]), (e[0] - b[0], e[1] - b[1])
        n0, n1 = math.hypot(*d0) or 1, math.hypot(*d1) or 1
        cruz = (d0[0] * d1[1] - d0[1] * d1[0]) / n0 / n1
        lado = -1 if cruz > 0 else 1  # por fora da curva
        t = (d1[0] / n1, d1[1] / n1)
        f = (-t[1] * lado, t[0] * lado)
        if abs(cruz) > 0.09 and i - ant >= 2:
            ant = i
            x, z = b[0] + f[0] * 9.6, b[1] + f[1] * 9.6
            if longe(x, z, 8.8):
                c.por("pneus", x, z, olha=(-f[0], -f[1]))
                c.por("seta_curva" if lado * 1 > 0 else "seta_curva_e", b[0] + f[0] * 11.0, b[1] + f[1] * 11.0, olha=(-f[0], -f[1]), faz=None if lado > 0 else _seta_esquerda)
        elif abs(cruz) < 0.02 and i % 5 == 2:
            for s in (-1, 1):
                x, z = b[0] - t[1] * s * 12.5, b[1] + t[0] * s * 12.5
                if longe(x, z, 11):
                    c.por("outdoor_a" if (i // 5 + s) % 2 else "outdoor_b", x, z, olha=(t[1] * s - t[0] * 0.6, -t[0] * s - t[1] * 0.6))
    c.anel(bosque, (cc[0], cc[2]), (max(w, d) * 0.62, max(w, d) * 0.80), 60, (1.2, 2.2))
    c.horizonte((cc[0], cc[2]), pal[0], pal[1], 620.0, serras=("serra_perto", "serra_longe"), perto=1.55)
    return pts


def _seta_esquerda():
    m = kit.seta_curva()
    for i, p in enumerate(m.partes["branco"]["pos"]):
        p[0] = -p[0]
    b = m.partes["branco"]
    b["nor"] = [[-n[0], n[1], n[2]] for n in b["nor"]]
    b["ind"] = [b["ind"][k + j] for k in range(0, len(b["ind"]), 3) for j in (0, 2, 1)]
    return m


def pista1(c):
    _corrida(c, (GRAMA, GRAMA_B, GRAMA_C, TERRA), ["arvore_a", "arvore_b", "pinheiro_a", "arvore_c"], 0)
    c.por("arquibancada", -4, -56.0, olha=(0, 1), escala=1.25)
    c.por("arquibancada", 14, -56.0, olha=(0, 1), escala=1.25)
    c.por("torre_controle", 26, -57.0, olha=(0, 1))
    c.modelo("margem_do_lago", _margem_do_lago)
    c.por("margem_do_lago", 6, 0, sombra=False)
    beira = ", ".join(f"(x: {num(1.02 * x)}, y: 0.0, z: {num(1.02 * z)})" for x, z in _contorno_do_lago())
    c.agua("lago", 6, 0, 0.2, f'"contorno": [{beira}]')
    for i in range(14):
        g = 6.2832 * i / 14
        c.por("juncos" if i % 3 else "rocha_b", 6 + 24.5 * math.cos(g), 13.5 * math.sin(g), escala=1.2)


def _contorno_do_lago(n=40):
    r = random.Random(6)
    return [((23 + r.uniform(-1.5, 1.5)) * math.cos(6.2832 * i / n), (12 + r.uniform(-1, 1)) * math.sin(6.2832 * i / n)) for i in range(n)]


def _margem_do_lago():
    """Fundo de lodo e uma beira baixa de areia em volta: o chão da pista é plano, então o lago fica sobre ele."""
    m, p = kit.Peca(), _contorno_do_lago()
    perfil = ((0.78, 0.02), (0.90, 0.08), (1.04, 0.25), (1.08, 0.24), (1.17, -0.03))
    for i in range(len(p)):
        a, b = p[i], p[(i + 1) % len(p)]
        k, y = perfil[0]
        m.tri("lodo", (0, y, 0), (b[0] * k, y, b[1] * k), (a[0] * k, y, a[1] * k))
        for ((k, y), (l, w)), mat in zip(zip(perfil, perfil[1:]), ("lodo", "areia", "areia", "areia")):
            m.quad(mat, (a[0] * k, y, a[1] * k), (b[0] * k, y, b[1] * k), (b[0] * l, w, b[1] * l), (a[0] * l, w, a[1] * l))
    return espessar(m, (0, -0.2, 0))


def pista2(c):
    _corrida(c, ((0.20, 0.17, 0.075), (0.27, 0.215, 0.10), (0.13, 0.135, 0.055), (0.29, 0.165, 0.085)), ["outono_a", "arvore_c", "pinheiro_c", "outono_a", "arvore_seca"], 1)


def corrida_menu(c):
    c.por("torre_controle", -13, -14, olha=(0.6, 1))
    c.por("arquibancada", 2, -16, olha=(0, 1), escala=1.2)
    c.por("outdoor_a", 13, -12, olha=(-0.6, 1))
    c.por("outdoor_b", -20, -6, olha=(1, 0.8))
    for x in (-9, -5.5, 5.5, 9):
        c.por("pneus", x, -9.5)
    for i, x in enumerate((-7, 7)):
        c.por("refletor", x, -8, olha=(-x, 8))
        c.luz(f"refletor_{i + 1}", x * 0.8, 5.2, -6.6, (1.0, 0.9, 0.72), 420, 17, i == 0)
    c.anel(["pinheiro_a", "pinheiro_b", "arvore_a"], (0, 0), (30, 90), 70, (1.1, 2.0))
    c.horizonte((0, 0), GRAMA_C, GRAMA, y=-0.12)


kit.CORES["areia"] = (AREIA, 0.95, 0.0)
kit.CORES["lodo"] = ((0.075, 0.062, 0.038), 0.95, 0.0)

CENAS = {
    ("acao-primeira-pessoa", "fase1"): fps_fase1, ("acao-primeira-pessoa", "fase2"): fps_fase2, ("acao-primeira-pessoa", "menu"): fps_menu,
    ("acao-terceira-pessoa", "fase1"): tps_fase1, ("acao-terceira-pessoa", "fase2"): tps_fase2, ("acao-terceira-pessoa", "menu"): tps_menu,
    ("aventura-sobrevivencia", "ilha"): ilha, ("aventura-sobrevivencia", "menu"): ilha_menu,
    ("quebra-cabeca-particulas", "fase1"): puzzle1, ("quebra-cabeca-particulas", "fase2"): puzzle2, ("quebra-cabeca-particulas", "menu"): puzzle_menu,
    ("corrida", "pista1"): pista1, ("corrida", "pista2"): pista2, ("corrida", "menu"): corrida_menu,
}


def procedencia(jogo):
    """Junta as peças de `assets/cenario` ao registro de origem do projeto e tira as que sobraram."""
    pasta = JOGOS / jogo
    citadas = set(re.findall(r'assets/cenario/[^"]+\.glb', "".join(p.read_text(encoding="utf-8") for p in pasta.rglob("*.ron") if p.name != "procedencia.ron" and ".evengia" not in p.parts)))
    for g in (pasta / "assets" / "cenario").glob("*.glb"):
        if f"assets/cenario/{g.name}" not in citadas:
            g.unlink()
    arq = pasta / "assets" / "procedencia.ron"
    linhas = [l for l in arq.read_text(encoding="utf-8").split("\n") if "assets/cenario/" not in l]
    j = linhas.index("    },")
    linhas[j:j] = [f'        "{a}": (origem: "proprio", licenca: "{LICENCA}", pedido: "templates/ferramentas/vestir_cenas.py", data: "2026-12-23T00:00:00Z"),' for a in sorted(citadas)]
    arq.write_text("\n".join(linhas), encoding="utf-8", newline="\n")


def main():
    pedidas = sys.argv[1:]
    jogos = set()
    for (jogo, cena), f in CENAS.items():
        if pedidas and cena not in pedidas and jogo not in pedidas and f"{jogo}/{cena}" not in pedidas:
            continue
        c = Cena(jogo, cena, zlib.crc32(f"{jogo}/{cena}".encode()))
        f(c)
        c.fechar()
        jogos.add(jogo)
    for j in sorted(jogos):
        procedencia(j)


if __name__ == "__main__":
    main()
