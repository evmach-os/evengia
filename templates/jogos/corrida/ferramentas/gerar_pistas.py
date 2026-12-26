"""Gera as peças das pistas e escreve nas cenas.

Uso: python ferramentas/gerar_pistas.py [--conferir] [pista ...]

Lê `pistas.py` e troca, em cada cena, só o que está entre as linhas `// <gerado:nome>` e
`// </gerado:nome>`; o resto (luz, câmeras, sons, regras) é escrito à mão e fica como está.
Blocos: `chao`, `pista` (asfalto, zebras, muretas, pórticos), `cenario`, `carros`, `corrida` e, se a pista
tiver, `atoleiro` (o gatilho da lama) e `turbos` (os das placas). Com
`--conferir`, só mostra os tempos estimados e não escreve nada.
"""

import math
import random
import sys
from pathlib import Path

from conferir_pistas import CONTAGEM, correr
from pistas import CARRO, PISTAS, TURBO

RAIZ = Path(__file__).resolve().parents[1]
SEGMENTO = 7.0  # comprimento de uma peça, m
FOLGA_MURETA = 0.7  # da beira do asfalto ao meio da mureta, m
ARVORES = 22
PUBLICO = 8
TOPO = 0.04  # altura do asfalto: só desenho, o carro roda no chão


def n(x):
    s = f"{x:.4f}".rstrip("0")
    s = s + "0" if s.endswith(".") else s
    return "0.0" if s == "-0.0" else s


def vec(*v):
    return "(" + ", ".join(n(x) for x in v) + ")"


def giro_y(rumo):
    """Giro que leva +Z ao rumo. Serve às peças simétricas e aos volumes."""
    return f"(0.0, {math.sin(rumo / 2):.6f}, 0.0, {math.cos(rumo / 2):.6f})"


def de_frente(rumo):
    """Giro de quem tem frente (-Z, a convenção dos modelos da engine) para olhar no rumo."""
    return giro_y(math.remainder(rumo + math.pi, 2 * math.pi))


# ---- traçado --------------------------------------------------------------------------------


class Eixo:
    """Linha do meio da pista: retas e arcos, percorridos pela distância."""

    def __init__(self, pista):
        cantos = pista["cantos"]
        k = len(cantos)
        arcos = []
        for i, (x, z, r) in enumerate(cantos):
            a, b = cantos[i - 1], cantos[(i + 1) % k]
            u, v = self._dir(a, (x, z)), self._dir((x, z), b)
            ang = math.atan2(u[1] * v[0] - u[0] * v[1], u[0] * v[0] + u[1] * v[1])
            corte = r * math.tan(abs(ang) / 2)
            arcos.append({"p": (x, z), "u": u, "v": v, "ang": ang, "r": r, "corte": corte})
        self.pecas = []
        for i, a in enumerate(arcos):
            b = arcos[(i + 1) % k]
            ini = (a["p"][0] - a["u"][0] * a["corte"], a["p"][1] - a["u"][1] * a["corte"])
            self.pecas.append(("arco", ini, a["u"], a["ang"], a["r"], a["r"] * abs(a["ang"])))
            sai = (a["p"][0] + a["v"][0] * a["corte"], a["p"][1] + a["v"][1] * a["corte"])
            ent = (b["p"][0] - b["u"][0] * b["corte"], b["p"][1] - b["u"][1] * b["corte"])
            comp = (ent[0] - sai[0]) * a["v"][0] + (ent[1] - sai[1]) * a["v"][1]
            if comp < 0:
                raise SystemExit(f"cantos {i} e {(i + 1) % k}: os raios não cabem na reta ({comp:.1f} m)")
            self.pecas.append(("reta", sai, a["v"], 0.0, 0.0, comp))
        self.total = sum(p[5] for p in self.pecas)
        self.inicio = self.pecas[0][5] + pista["largada"]

    @staticmethod
    def _dir(a, b):
        d = (b[0] - a[0], b[1] - a[1])
        m = math.hypot(*d)
        return (d[0] / m, d[1] / m)

    def em(self, s):
        """Ponto e direção a `s` metros da largada."""
        s = (s + self.inicio) % self.total
        for tipo, p, u, ang, r, comp in self.pecas:
            if s <= comp:
                if tipo == "reta":
                    return (p[0] + u[0] * s, p[1] + u[1] * s, u[0], u[1])
                g = s / comp * ang  # positivo = vira para +X quando se olha para +Z (esquerda)
                rumo = math.atan2(u[0], u[1])
                lado = 1.0 if ang > 0 else -1.0
                # centro do arco: à esquerda (+) ou à direita (-)
                cx = p[0] + math.cos(rumo) * r * lado
                cz = p[1] - math.sin(rumo) * r * lado
                q = rumo + g
                return (
                    cx - math.cos(q) * r * lado,
                    cz + math.sin(q) * r * lado,
                    math.sin(q),
                    math.cos(q),
                )
            s -= comp
        return self.em(0.0)


def ao_lado(p, desvio):
    """Ponto deslocado para a direita de quem corre."""
    return (p[0] - p[3] * desvio, p[1] + p[2] * desvio)


def pontos_de(pista, eixo):
    k = pista["pontos"]
    return [eixo.em(eixo.total * i / k) for i in range(k)]


def grade(pista, eixo):
    """Largada: dois por fila, cada um na faixa do próprio desvio; o jogador sai por último."""
    ordem = [(a[0], a[1], a[3]) for a in pista["adversarios"]] + [("jogador", "carro_azul", 0.0)]
    saida = []
    for i, (ident, modelo, desvio) in enumerate(ordem):
        p = eixo.em(-(6.0 + 7.0 * (i // 2)))
        x, z = ao_lado(p, desvio)
        saida.append((ident, modelo, x, z, math.atan2(p[2], p[3])))
    return saida


# ---- peças ----------------------------------------------------------------------------------


def caixa(ident, x, y, z, rumo, escala, cor, fisica=None, sombra=True):
    f = f', material: "{fisica}", fisica: Some((tipo: Estatico))' if fisica else ""
    s = "" if sombra else ", sem_sombra: true"
    return (
        f'(id: "{ident}", transform: (translation: {vec(x, y, z)}, rotation: {giro_y(rumo)}, '
        f"scale: {vec(*escala)}), kind: Modelo((caminho: \"forma:caixa\", "
        f"cor: Some({vec(*cor, 1.0)}){f}{s}))),"
    )


def vala(pista):
    """Retângulo da vala: centro, meia medida ao longo e atravessada, e se corre em X."""
    a = pista.get("atoleiro")
    if not a:
        return None
    eixo_x = a["_em_x"]
    meio = a["plano"] / 2 + a["rampa"]
    return a, a["centro"], meio, pista["largura"] / 2 + 2.0, eixo_x


def na_vala(pista, x, z, folga=0.0):
    v = vala(pista)
    if not v:
        return False
    _, c, meio, lado, em_x = v
    dx, dz = abs(x - c[0]), abs(z - c[1])
    ao_longo, atraves = (dx, dz) if em_x else (dz, dx)
    return ao_longo <= meio + folga and atraves <= lado


def bloco_chao(pista, limites):
    x0, z0, x1, z1 = limites
    cor = pista["cores"]["chao"]
    chao = lambda i, a, b, c, d: caixa(  # noqa: E731
        i, (a + c) / 2, -0.5, (b + d) / 2, 0.0, (c - a, 1.0, d - b), cor, "terra", False
    )
    v = vala(pista)
    if not v:
        return [chao("chao", x0, z0, x1, z1)]
    a, (cx, cz), meio, lado, em_x = v
    mx, mz = (meio, lado) if em_x else (lado, meio)
    f = a["fundo"]
    out = [
        chao("chao_oeste", x0, z0, cx - mx, z1),
        chao("chao_leste", cx + mx, z0, x1, z1),
        chao("chao_norte", cx - mx, z0, cx + mx, cz - mz),
        chao("chao_sul", cx - mx, cz + mz, cx + mx, z1),
        caixa("vala_fundo", cx, -f - 0.5, cz, 0.0, (2 * mx, 1.0, 2 * mz), cor, "terra", False),
    ]
    # rampas: caixas inclinadas cuja face de cima liga a beira (0) ao fundo (-f)
    comp = math.hypot(a["rampa"], f)
    ang = math.atan2(f, a["rampa"])
    for nome, s in (("vala_entrada", -1.0), ("vala_saida", 1.0)):
        dist = a["plano"] / 2 + a["rampa"] / 2
        # meio da face de cima, menos meia espessura na direção da normal
        rec, alt = dist * s + 0.25 * math.sin(ang) * s, -f / 2 - 0.25 * math.cos(ang)
        g = ang * s / 2
        if em_x:
            x, z, q, e = cx + rec, cz, (0.0, 0.0, math.sin(g), math.cos(g)), (comp, 0.5, 2 * mz)
        else:
            x, z, q, e = cx, cz + rec, (math.sin(-g), 0.0, 0.0, math.cos(g)), (2 * mx, 0.5, comp)
        rot = "(" + ", ".join(f"{c:.6f}" for c in q) + ")"
        out.append(
            f'(id: "{nome}", transform: (translation: {vec(x, alt, z)}, rotation: {rot}, '
            f'scale: {vec(*e)}), kind: Modelo((caminho: "forma:caixa", cor: Some({vec(*cor, 1.0)}), '
            f'material: "terra", fisica: Some((tipo: Estatico)), sem_sombra: true))),'
        )
    esp = 2 * a["raio"]
    larg = pista["largura"] + 2 * (FOLGA_MURETA - 0.2 - a["raio"])  # entre as muretas
    tam = (a["plano"], a["camadas"] * esp, larg) if em_x else (larg, a["camadas"] * esp, a["plano"])
    out.append(
        f'(id: "lama", nome: "Lama do atoleiro", transform: (translation: '
        f'{vec(cx, -f + tam[1] / 2 + 0.01, cz)}), kind: Gerador(tipo: "bloco", params: '
        f'{{"material": "{a["material"]}", "tamanho": (x: {n(tam[0])}, y: {n(tam[1])}, z: {n(tam[2])}), '
        f'"raio": {n(a["raio"])}, "umidade": {n(a["umidade"])}}})),'
    )
    out.append(
        f'(id: "respingo", nome: "Respingo da lama", transform: (translation: {vec(cx, -f + 0.3, cz)}), '
        "kind: Emissor((taxa: 90.0, vida: (0.4, 0.8), velocidade: (2.0, 4.5), cone: 50.0, raio: 2.0, tamanho: (0.16, 0.05), "
        "cor_inicio: (0.24, 0.17, 0.10, 0.9), cor_fim: (0.24, 0.17, 0.10, 0.0), gravidade: 1.0, desligado: true))),"
    )
    return out


def bloco_cenario(nome, pista, eixo, limites):
    """Árvores longe do asfalto e o público na reta da largada. Sorteio fixo pelo nome da pista."""
    sorteio = random.Random(nome)
    x0, z0, x1, z1 = limites
    fino = [eixo.em(s) for s in range(0, int(eixo.total), 3)]
    out = []
    while len(out) < 2 * ARVORES:
        x, z = sorteio.uniform(x0 + 20, x1 - 20), sorteio.uniform(z0 + 20, z1 - 20)
        if min(math.dist((x, z), p[:2]) for p in fino) < pista["largura"] / 2 + 9.0:
            continue
        i, alt = len(out) // 2, sorteio.uniform(4.0, 7.0)
        for parte, forma, y, e, cor in (
            ("tronco", "cilindro", 0.75, (0.5, 1.5, 0.5), (0.20, 0.12, 0.06)),
            ("copa", "cone", 1.2 + alt / 2, (alt * 0.55, alt, alt * 0.55), (0.05, 0.20 + 0.08 * sorteio.random(), 0.07)),
        ):
            out.append(
                f'(id: "arvore_{i:02}_{parte}", transform: (translation: {vec(x, y, z)}, scale: {vec(*e)}), '
                f'kind: Modelo((caminho: "forma:{forma}", cor: Some({vec(*cor, 1.0)})))),'
            )
    larg = pista["largura"] / 2 + 5.0
    p = eixo.em(-8.0)
    x, z = ao_lado(p, -(larg + 1.0))
    out.append(caixa("arquibancada", x, 0.3, z, math.atan2(p[2], p[3]), (3.0, 0.6, 16.0), (0.45, 0.45, 0.50)))
    for i in range(PUBLICO):
        p = eixo.em(-15.0 + 2.0 * i)
        x, z = ao_lado(p, -larg)
        clipe = ("comemorar", "parado", "acenar")[i % 3]
        quem = ("torcedor", "torcedora", "morador", "torcedora", "torcedor")[i % 5]
        out.append(
            f'(id: "publico_{i}", transform: (translation: {vec(x, 0.6, z)}, rotation: {de_frente(math.atan2(-p[3], p[2]))}), '
            f'kind: Modelo((caminho: "assets/{quem}.glb", animacao: Some((inicial: "{clipe}"))))),'
        )
    return out


def bloco_pista(pista, eixo):
    cores, larg = pista["cores"], pista["largura"]
    k = math.ceil(eixo.total / SEGMENTO)
    passo = eixo.total / k
    out = []
    for i in range(k):
        s = (i + 0.5) * passo
        p, a, b = eixo.em(s), eixo.em(s - passo / 2), eixo.em(s + passo / 2)
        rumo = math.atan2(b[0] - a[0], b[1] - a[1])
        r = (p[0], p[1], math.sin(rumo), math.cos(rumo))
        # o ponto do meio do arco fica fora da corda: usa o meio da corda
        meio = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2, r[2], r[3])
        if not na_vala(pista, *meio[:2], folga=passo / 2):
            abre = abs(math.remainder(math.atan2(b[2], b[3]) - math.atan2(a[2], a[3]), 2 * math.pi))
            comp = passo + larg * math.sin(abre / 2) + 0.05
            out.append(
                caixa(f"asfalto_{i:02}", meio[0], TOPO / 2, meio[1], rumo, (larg, TOPO, comp), cores["asfalto"], None, False)
            )
            for nome, lado in (("e", -1.0), ("d", 1.0)):
                x, z = ao_lado(meio, lado * (larg / 2 - 0.25))
                cor = (0.75, 0.08, 0.06) if i % 2 else (0.85, 0.85, 0.85)
                out.append(caixa(f"zebra_{nome}_{i:02}", x, TOPO / 2 + 0.01, z, rumo, (0.5, TOPO + 0.02, passo + 0.1), cor, None, False))
        for nome, lado in (("e", -1.0), ("d", 1.0)):
            q = [ao_lado(t, lado * (larg / 2 + FOLGA_MURETA)) for t in (a, b)]
            dx, dz = q[1][0] - q[0][0], q[1][1] - q[0][1]
            out.append(
                caixa(
                    f"mureta_{nome}_{i:02}",
                    (q[0][0] + q[1][0]) / 2, 0.25, (q[0][1] + q[1][1]) / 2,
                    math.atan2(dx, dz), (0.4, 1.5, math.hypot(dx, dz) + 0.3), cores["mureta"], "pedra",
                )
            )
    # placas de turbo: base clara e três setas de luz no sentido da corrida
    for i, (s, desvio) in enumerate(pista.get("turbos", [])):
        p = eixo.em(s)
        rumo = math.atan2(p[2], p[3])
        x, z = ao_lado(p, desvio)
        out.append(caixa(f"turbo_{i}_base", x, TOPO + 0.012, z, rumo, (2.6, 0.02, 3.4), (0.05, 0.20, 0.30), None, False))
        for k in range(3):
            d = 1.05 * (k - 1)
            for lado in (-1.0, 1.0):
                q = ao_lado((x + p[2] * d, z + p[3] * d, p[2], p[3]), lado * 0.5)
                out.append(caixa(f"turbo_{i}_seta_{k}_{'d' if lado > 0 else 'e'}", q[0], TOPO + 0.028, q[1], rumo + lado * 0.8, (0.28, 0.02, 1.35), (0.10, 0.85, 1.0), None, False))
    # pórticos: o da largada é branco, os dos pontos de volta em meia pista são laranja
    pts = pontos_de(pista, eixo)
    for i in range(0, len(pts), max(len(pts) // 4, 1)):
        p = pts[i]
        rumo = math.atan2(p[2], p[3])
        cor = (0.92, 0.92, 0.92) if i == 0 else (0.90, 0.42, 0.05)
        vao = larg / 2 + 1.4
        for nome, lado in (("e", -1.0), ("d", 1.0)):
            x, z = ao_lado(p, lado * vao)
            out.append(caixa(f"portico_{i:02}_{nome}", x, 2.6, z, rumo, (0.4, 5.2, 0.4), cor))
        out.append(caixa(f"portico_{i:02}_topo", p[0], 5.4, p[1], rumo, (2 * vao + 0.4, 0.8, 0.5), cor))
        if i == 0:
            out.append(caixa("faixa_largada", p[0], TOPO + 0.01, p[1], rumo, (larg, 0.02, 1.0), (0.95, 0.95, 0.95), None, False))
    return out


def bloco_carros(pista, eixo):
    c = CARRO
    out = []
    for ident, modelo, x, z, rumo in grade(pista, eixo):
        eu = ident == "jogador"
        nome = "Você" if eu else ident.replace("rival_", "Rival ")
        tags = '["jogador", "carro"]' if eu else '["adversario", "carro"]'
        rodas = "".join(
            f'\n                    (no: Some("{r}"), posicao: {vec(px, c["roda_y"], pz)}, raio: {n(c["raio"])}, '
            f'direcao: {str(pz < 0).lower()}, tracao: {str(pz > 0).lower()}),'
            for r, (px, pz) in c["rodas"].items()
        )
        campos = ", ".join(
            f"{k}: {n(c[k])}"
            for k in ("forca_motor", "forca_freio", "angulo_max", "velocidade_max", "suspensao", "rigidez", "amortecimento", "aderencia")
        )
        out.append(
            f"""(
            id: "{ident}",
            nome: "{nome}",
            tags: {tags},
            transform: (translation: {vec(x, 0.1, z)}, rotation: {de_frente(rumo)}),
            kind: Modelo((
                caminho: "assets/{modelo}.glb",
                material: "lataria",
                fisica: Some((tipo: Dinamico, forma: Caixa({vec(*c["meia"])}), centro: {vec(*c["centro"])}, massa: Some({n(c["massa"])}), atrito: Some(0.2), amortecimento_angular: 0.4, continua: true)),
                veiculo: Some((rodas: [{rodas}
                ], {campos})),
            )),
        ),"""
        )
    return out


def bloco_corrida(pista, eixo):
    out = [f'id: "{pista["corrida"]}",', f"voltas: {pista['voltas']},", "pontos: ["]
    for x, z, dx, dz in pontos_de(pista, eixo):
        out.append(
            f"    Caixa(centro: {vec(x, 1.5, z)}, meia: {vec(pista['largura'] / 2 + 1.0, 2.5, 1.0)}, rotacao: {giro_y(math.atan2(dx, dz))}),"
        )
    out += ["],", 'corredores: ["@jogador"],', "adversarios: ["]
    for ident, _, hab, desvio in pista["adversarios"]:
        out.append(f'    (entidade: "{ident}", habilidade: {n(hab)}, desvio: {n(desvio)}),')
    out += ["],", f"contagem_s: {n(CONTAGEM)},", f"limite_s: {n(pista['limite_s'])},"]
    return out


def bloco_atoleiro(pista):
    """Início do gatilho que segura os carros enquanto houver lama na vala."""
    v = vala(pista)
    if not v:
        return None
    a, (cx, cz), meio, lado, em_x = v
    mx, mz = (meio, lado) if em_x else (lado, meio)
    tem = f"particles_in('{a['material']}', 'atoleiro') > 200"
    return [
        f"volume: Caixa(centro: {vec(cx, 0.0, cz)}, meia: {vec(mx, 1.5, mz)}),",
        f'ao_entrar: [Se(condicao: "{tem}", entao: [Acao(entidade: "@ator", acao: "frear", valor: {n(a["mergulho"])}), Emitir(entidade: "respingo")])],',
        f'ao_permanecer: Some((segundos: {n(a["mergulho_s"])}, efeitos: [Se(condicao: "{tem}", entao: [Acao(entidade: "@ator", acao: "frear", valor: {n(a["arraste"])})])])),',
        'ao_sair: [Acao(entidade: "@ator", acao: "frear", valor: 0.0), Emitir(entidade: "respingo", ligado: false)],',
    ]


def bloco_turbos(pista, eixo):
    """Um gatilho por placa. A regra é a mesma para todas: mude-a em `TURBO`."""
    if not pista.get("turbos"):
        return None
    t, out = TURBO, []
    for i, (s, desvio) in enumerate(pista["turbos"]):
        x, z = ao_lado(eixo.em(s), desvio)
        out += [
            f'(id: "turbo_{i}", nome: "Turbo", volume: Esfera(centro: {vec(x, 0.4, z)}, raio: {n(t["raio"])}), filtro: (tags: ["carro"]),',
            f'    ao_entrar: [Turbo(entidade: "@ator", aceleracao: {n(t["aceleracao"])}, segundos: {n(t["segundos"])}), TocarSom(som: "turbo", entidade: "@ator")]),',
        ]
    return out


def trocar(texto, nome, linhas, cena):
    abre, fecha = f"// <gerado:{nome}>", f"// </gerado:{nome}>"
    i, j = texto.find(abre), texto.find(fecha)
    if i < 0 or j < i:
        raise SystemExit(f"{cena}: faltam as linhas '{abre}' e '{fecha}'")
    recuo = texto[texto.rfind("\n", 0, i) + 1 : i]
    corpo = "".join(f"{recuo}{linha}\n" for linha in linhas)
    return texto[: i + len(abre)] + "\n" + corpo + recuo + texto[j:]


# ---- conferência ----------------------------------------------------------------------------


def conferir(nome, pista, eixo):
    pts = pontos_de(pista, eixo)
    fino = [eixo.em(s) for s in range(int(eixo.total))]
    gr = {g[0]: g[2:] for g in grade(pista, eixo)}
    lama = None
    if pista.get("atoleiro"):
        lama = lambda x, z: na_vala(pista, x, z)  # noqa: E731
    folga = pista["largura"] / 2 + FOLGA_MURETA - 0.2 - 1.1  # meia largura do carro + guinada
    print(f"{nome}: {eixo.total:.0f} m, {len(pts)} pontos a cada {eixo.total / len(pts):.1f} m")
    corredores = [("jogador", 1.0, 0.0), ("jogador", 0.1, 0.0)]
    corredores += [(a[0], a[2], a[3]) for a in pista["adversarios"]]
    ok = True
    for ident, hab, desvio in corredores:
        r = correr(pista, pts, fino, gr[ident], CARRO, hab, desvio, lama, pista["voltas"])
        bate = r["afastamento"] > folga
        ok &= r["terminou"] and not bate
        extra = f", lama {r['lama'][0]:.0f}->{r['lama'][1]:.0f} m/s" if r["lama"] else ""
        print(
            f"  {ident:<16} hab {hab:.2f}: {'' if r['terminou'] else 'NÃO TERMINOU '}{r['tempo']:6.1f} s, "
            f"voltas {', '.join(f'{v:.1f}' for v in r['voltas'])}, máx {r['maior_v']:.0f} m/s, "
            f"afastamento {r['afastamento']:.1f} m (mureta a {folga:.1f}){' BATE' if bate else ''}{extra}"
        )
    print(f"  tempo limite: {pista['limite_s']:.0f} s")
    return ok


def main():
    escolha = [a for a in sys.argv[1:] if not a.startswith("--")] or list(PISTAS)
    so_conferir = "--conferir" in sys.argv
    tudo = True
    for nome in escolha:
        pista = PISTAS[nome]
        eixo = Eixo(pista)
        if a := pista.get("atoleiro"):
            perto = min((eixo.em(s) for s in range(int(eixo.total))), key=lambda p: math.dist(p[:2], a["centro"]))
            a["_em_x"] = abs(perto[2]) > 0.999
            if not a["_em_x"] and abs(perto[3]) < 0.999:
                raise SystemExit(f"{nome}: o atoleiro precisa ficar numa reta paralela a X ou Z")
        tudo &= conferir(nome, pista, eixo)
        if so_conferir:
            continue
        xs, zs = [c[0] for c in pista["cantos"]], [c[1] for c in pista["cantos"]]
        limites = (min(xs) - 60, min(zs) - 60, max(xs) + 60, max(zs) + 60)
        cena = RAIZ / pista["cena"]
        texto = cena.read_text(encoding="utf-8")
        for bloco, linhas in (
            ("chao", bloco_chao(pista, limites)),
            ("pista", bloco_pista(pista, eixo)),
            ("cenario", bloco_cenario(nome, pista, eixo, limites)),
            ("carros", bloco_carros(pista, eixo)),
            ("corrida", bloco_corrida(pista, eixo)),
            ("atoleiro", bloco_atoleiro(pista)),
            ("turbos", bloco_turbos(pista, eixo)),
        ):
            if linhas is None:
                continue
            texto = trocar(texto, bloco, linhas, pista["cena"])
        cena.write_text(texto, encoding="utf-8", newline="\n")
        print(f"  escrita: {pista['cena']}")
    if not tudo:
        raise SystemExit("ATENÇÃO: há corredor que bate ou não termina; ajuste raios, pontos ou largura")


if __name__ == "__main__":
    main()
