# SPDX-License-Identifier: GPL-3.0-or-later
"""Criação e edição de malhas."""

from math import cos, pi, radians, sin

import bmesh
import bpy
from mathutils import Matrix, Vector

from .. import ajuste, util
from ..registro import ErroOperacao, arg, operacao

EIXOS = {"x": Vector((1, 0, 0)), "y": Vector((0, 1, 0)), "z": Vector((0, 0, 1))}


@operacao(
    "malha.criar",
    "Cria uma primitiva com a base ou o centro na posição dada.",
    tipo=arg(
        "texto",
        "forma",
        opcoes=["cubo", "esfera", "icoesfera", "cilindro", "cone", "toro", "plano", "circulo", "grade"],
    ),
    nome=arg("texto", "nome do objeto"),
    tamanho=arg("vetor3", "largura, profundidade e altura, m", [1, 1, 1]),
    posicao=arg("vetor3", "m, Z para cima", [0, 0, 0]),
    segmentos=arg("inteiro", "divisões em volta", 32),
    base=arg("logico", "a posição é o meio da base, não o centro", False),
)
def criar(ctx, tipo, nome, tamanho, posicao, segmentos, base):
    if not 3 <= segmentos <= 256:
        raise ErroOperacao("argumento", "segmentos precisa ficar entre 3 e 256")
    if any(t <= 0 for t in tamanho):
        raise ErroOperacao("argumento", "o tamanho precisa ser positivo")
    n = segmentos
    bm = bmesh.new()
    try:
        # sem a camada criada antes, o calc_uvs não grava nada
        bm.loops.layers.uv.new("UVMap")
        if tipo == "cubo":
            bmesh.ops.create_cube(bm, size=1, calc_uvs=True)
        elif tipo == "esfera":
            bmesh.ops.create_uvsphere(bm, u_segments=n, v_segments=max(3, n // 2), radius=0.5, calc_uvs=True)
        elif tipo == "icoesfera":
            bmesh.ops.create_icosphere(bm, subdivisions=min(6, max(1, n // 10)), radius=0.5, calc_uvs=True)
        elif tipo in ("cilindro", "cone"):
            bmesh.ops.create_cone(
                bm,
                cap_ends=True,
                segments=n,
                radius1=0.5,
                radius2=0.5 if tipo == "cilindro" else 0.0,
                depth=1,
                calc_uvs=True,
            )
        elif tipo == "plano":
            bmesh.ops.create_grid(bm, x_segments=1, y_segments=1, size=0.5, calc_uvs=True)
        elif tipo == "grade":
            bmesh.ops.create_grid(bm, x_segments=n, y_segments=n, size=0.5, calc_uvs=True)
        elif tipo == "circulo":
            bmesh.ops.create_circle(bm, cap_ends=True, segments=n, radius=0.5, calc_uvs=True)
        else:
            _toro(bm, n, max(6, n // 2))
        bm.transform(Matrix.Diagonal((*tamanho, 1)))
        if base:
            baixo = min(v.co.z for v in bm.verts)
            bm.transform(Matrix.Translation((0, 0, -baixo)))
        m = bpy.data.meshes.new(nome)
        bm.to_mesh(m)
    finally:
        bm.free()
    if tipo in ("esfera", "icoesfera", "toro", "cilindro", "cone"):
        m.shade_smooth()
        m.set_sharp_from_angle(angle=radians(35))
    o = util.ligar(bpy.data.objects.new(nome, m))
    o.location = posicao
    bpy.context.view_layer.update()
    return util.resumo(o)


def _toro(bm, voltas, secao):
    aneis = []
    for i in range(voltas):
        a = 2 * pi * i / voltas
        anel = []
        for j in range(secao):
            b = 2 * pi * j / secao
            r = 0.375 + 0.125 * cos(b)
            # a altura vai a 1 m, como nas outras formas, para o tamanho valer nos três eixos
            anel.append(bm.verts.new((r * cos(a), r * sin(a), 0.5 * sin(b))))
        aneis.append(anel)
    uv = bm.loops.layers.uv.active
    for i in range(voltas):
        for j in range(secao):
            p, q = aneis[i], aneis[(i + 1) % voltas]
            k = (j + 1) % secao
            f = bm.faces.new((p[j], q[j], q[k], p[k]))
            for canto, (a, b) in zip(f.loops, ((i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)), strict=True):
                canto[uv].uv = (a / voltas, b / secao)


@operacao(
    "malha.de_dados",
    "Cria uma malha a partir de vértices e faces.",
    nome=arg("texto", "nome do objeto"),
    vertices=arg("lista", "[[x, y, z], ...], m, Z para cima"),
    faces=arg("lista", "[[i, j, k, ...], ...], anti-horárias vistas de fora"),
)
def de_dados(ctx, nome, vertices, faces):
    try:
        vs = [tuple(float(c) for c in v) for v in vertices]
        fs = [tuple(int(i) for i in f) for f in faces]
    except (TypeError, ValueError):
        raise ErroOperacao("argumento", "vértices ou faces com valor que não é número") from None
    if any(len(v) != 3 for v in vs) or not vs:
        raise ErroOperacao("argumento", "cada vértice precisa de três números")
    if any(len(f) < 3 or min(f) < 0 or max(f) >= len(vs) or len(set(f)) != len(f) for f in fs):
        raise ErroOperacao("argumento", "face com índice repetido ou inexistente")
    return util.resumo(util.criar_malha(nome, vs, fs))


@operacao(
    "malha.extrudar",
    "Extruda as faces voltadas para uma direção.",
    objeto=arg("texto", "nome"),
    direcao=arg("vetor3", "direção local das faces escolhidas"),
    distancia=arg("numero", "m"),
    tolerancia=arg("numero", "ângulo máximo até a direção, graus", 30),
    escala=arg("numero", "escala da ponta", 1.0),
)
def extrudar(ctx, objeto, direcao, distancia, tolerancia, escala):
    o = util.objeto(objeto, "MESH")
    d = Vector(direcao)
    if d.length < 1e-6:
        raise ErroOperacao("argumento", "direção nula")
    d.normalize()
    with util.malha_bm(o) as bm:
        bm.normal_update()
        faces = [f for f in bm.faces if f.normal.length > 0 and f.normal.angle(d) <= radians(tolerancia)]
        if not faces:
            raise ErroOperacao("malha", "nenhuma face voltada para essa direção")
        r = bmesh.ops.extrude_face_region(bm, geom=faces)
        novos = [g for g in r["geom"] if isinstance(g, bmesh.types.BMVert)]
        bmesh.ops.delete(bm, geom=faces, context="FACES")
        bmesh.ops.translate(bm, verts=novos, vec=d * distancia)
        if escala != 1.0:
            c = sum((v.co for v in novos), Vector()) / len(novos)
            bmesh.ops.scale(bm, verts=novos, vec=(escala,) * 3, space=Matrix.Translation(-c))
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    return util.resumo(o)


@operacao(
    "malha.cortar",
    "Corta a malha por um plano; opcionalmente tira um lado e tampa o corte.",
    objeto=arg("texto", "nome"),
    ponto=arg("vetor3", "ponto do plano, local"),
    normal=arg("vetor3", "normal do plano, local"),
    tirar=arg("texto", "lado a tirar", "nenhum", opcoes=["nenhum", "frente", "tras"]),
    tampar=arg("logico", "fecha o corte", True),
)
def cortar(ctx, objeto, ponto, normal, tirar, tampar):
    o = util.objeto(objeto, "MESH")
    if Vector(normal).length < 1e-6:
        raise ErroOperacao("argumento", "normal nula")
    with util.malha_bm(o) as bm:
        r = bmesh.ops.bisect_plane(
            bm,
            geom=[*bm.verts, *bm.edges, *bm.faces],
            plane_co=ponto,
            plane_no=normal,
            clear_outer=tirar == "frente",
            clear_inner=tirar == "tras",
        )
        arestas = [g for g in r["geom_cut"] if isinstance(g, bmesh.types.BMEdge) and g.is_boundary]
        if tampar and tirar != "nenhum" and arestas:
            bmesh.ops.holes_fill(bm, edges=arestas, sides=0)
    return util.resumo(o)


@operacao(
    "malha.suavizar",
    "Define o sombreado: liso com arestas vivas acima do ângulo, ou facetado.",
    objeto=arg("texto", "nome"),
    angulo=arg("numero", "graus; 0 = facetado, 180 = todo liso", 35),
)
def suavizar(ctx, objeto, angulo):
    o = util.objeto(objeto, "MESH")
    if angulo <= 0:
        o.data.shade_flat()
    else:
        o.data.shade_smooth()
        o.data.set_sharp_from_angle(angle=radians(min(angulo, 180)))
    return {}


# nome: (tipo do Blender, {argumento: propriedade})
MODIFICADORES = {
    "chanfro": ("BEVEL", {"largura": "width", "segmentos": "segments"}),
    "subdividir": ("SUBSURF", {"niveis": "levels"}),
    "espelhar": ("MIRROR", {}),
    "repetir": ("ARRAY", {"quantidade": "count"}),
    "espessura": ("SOLIDIFY", {"espessura": "thickness"}),
    "refazer": ("REMESH", {"voxel": "voxel_size"}),
    "alisar": ("SMOOTH", {"fator": "factor", "repeticoes": "iterations"}),
    "torcer": ("SIMPLE_DEFORM", {}),
    "dobrar": ("SIMPLE_DEFORM", {}),
    "afinar": ("SIMPLE_DEFORM", {}),
    "arame": ("WIREFRAME", {"espessura": "thickness"}),
    "triangular": ("TRIANGULATE", {}),
    "soldar": ("WELD", {"distancia": "merge_threshold"}),
    "normais_ponderadas": ("WEIGHTED_NORMAL", {}),
}


@operacao(
    "malha.modificador",
    "Aplica um modificador. Valores: chanfro {largura, segmentos}; subdividir {niveis}; espelhar {eixo}; "
    "repetir {quantidade, distancia: [x, y, z]}; espessura {espessura}; refazer {voxel}; "
    "alisar {fator, repeticoes}; torcer, dobrar {angulo, eixo}; afinar {fator, eixo}; arame {espessura}; "
    "soldar {distancia}.",
    objeto=arg("texto", "nome"),
    tipo=arg("texto", "modificador", opcoes=sorted(MODIFICADORES)),
    valores=arg("objeto", "valores do modificador", {}),
    aplicar=arg("logico", "aplica já; senão, fica editável e a exportação aplica", True),
)
def modificador(ctx, objeto, tipo, valores, aplicar):
    o = util.objeto(objeto, "MESH")
    alvo, mapa = MODIFICADORES[tipo]
    especiais = {
        "espelhar": {"eixo"},
        "repetir": {"distancia"},
        "torcer": {"angulo", "eixo"},
        "dobrar": {"angulo", "eixo"},
        "afinar": {"fator", "eixo"},
    }.get(tipo, set())
    sobra = set(valores) - set(mapa) - especiais
    if sobra:
        raise ErroOperacao("argumento", f"{tipo} não tem {', '.join(sorted(sobra))}")
    eixo = str(valores.get("eixo", "x" if tipo == "espelhar" else "z")).lower()
    if eixo not in EIXOS:
        raise ErroOperacao("argumento", "eixo precisa ser x, y ou z")
    if tipo == "subdividir" and not 0 < valores.get("niveis", 1) <= 5:
        raise ErroOperacao("argumento", "niveis precisa ficar entre 1 e 5")
    if tipo == "refazer":
        maior = max(o.dimensions)
        if valores.get("voxel", maior / 64) < maior / 1024:
            raise ErroOperacao("argumento", "voxel pequeno demais para o tamanho do objeto")
        valores = {"voxel": maior / 64, **valores}
    m = o.modifiers.new(tipo, alvo)
    try:
        for a, v in valores.items():
            if a in mapa:
                setattr(m, mapa[a], v)
        if tipo == "chanfro":
            m.limit_method = "ANGLE"
        elif tipo == "subdividir":
            m.render_levels = m.levels
        elif tipo == "refazer":
            m.mode = "VOXEL"
        elif tipo == "espessura":
            m.offset = -1
            m.use_even_offset = True
        elif tipo == "espelhar":
            m.use_axis = [eixo == e for e in "xyz"]
            m.use_clip = True
        elif tipo == "repetir":
            m.use_relative_offset = "distancia" not in valores
            if "distancia" in valores:
                m.use_constant_offset = True
                m.constant_offset_displace = valores["distancia"]
        elif tipo in ("torcer", "dobrar", "afinar"):
            m.deform_method = {"torcer": "TWIST", "dobrar": "BEND", "afinar": "TAPER"}[tipo]
            m.deform_axis = eixo.upper()
            if tipo == "afinar":
                m.factor = valores.get("fator", 0.5)
            else:
                m.angle = radians(valores.get("angulo", 45))
    except (TypeError, ValueError) as e:
        o.modifiers.remove(m)
        raise ErroOperacao("argumento", f"{tipo}: {e}") from e
    if aplicar:
        util.aplicar_modificador(o, m.name)
    return util.resumo(o)


@operacao(
    "malha.booleana",
    "Une, subtrai ou cruza dois sólidos.",
    objeto=arg("texto", "sólido que fica"),
    outro=arg("texto", "sólido usado na conta"),
    modo=arg("texto", "conta", "diferenca", opcoes=["uniao", "diferenca", "intersecao"]),
    manter=arg("logico", "mantém o outro sólido na cena", False),
)
def booleana(ctx, objeto, outro, modo, manter):
    a, b = util.objeto(objeto, "MESH"), util.objeto(outro, "MESH")
    if a == b:
        raise ErroOperacao("argumento", "são o mesmo objeto")
    for o in (a, b):
        if util.arestas_abertas(o):
            ctx.avisar(f"{o.name} não é fechado: o resultado pode sair errado, rode malha.limpar antes")
    m = a.modifiers.new("booleana", "BOOLEAN")
    m.object = b
    m.operation = {"uniao": "UNION", "diferenca": "DIFFERENCE", "intersecao": "INTERSECT"}[modo]
    m.solver = "EXACT"
    util.aplicar_modificador(a, m.name)
    if not manter:
        util.apagar([b])
    if not a.data.polygons:
        raise ErroOperacao("malha", "a conta não deixou nenhuma face: os sólidos se tocam?")
    return util.resumo(a)


def _ilhas(bm):
    vistas, saida = set(), []
    for f in bm.faces:
        if f in vistas:
            continue
        vistas.add(f)
        ilha, pilha = [], [f]
        while pilha:
            x = pilha.pop()
            ilha.append(x)
            for v in x.verts:
                for g in v.link_faces:
                    if g not in vistas:
                        vistas.add(g)
                        pilha.append(g)
        saida.append(ilha)
    return saida


GIRO_FRENTE = {"-y": 0, "+y": 180, "+x": -90, "-x": 90}
CONFIANCA_MIN = 0.35


@operacao(
    "malha.limpar",
    "Conserta malha gerada por IA: solda, tira soltos, fecha buracos, desvira faces, orienta, ajusta a "
    "altura e põe a origem no meio da base.",
    objeto=arg("texto", "nome"),
    soldar=arg("numero", "distância de solda como fração do tamanho", 0.0002),
    soltos=arg("numero", "tira pedaços menores do que esta fração das faces do maior", 0.01),
    buracos=arg("inteiro", "fecha buracos de até tantas arestas; 0 = nenhum, -1 = todos", -1),
    altura=arg("numero", "altura final, m", None),
    frente=arg(
        "texto",
        "para onde o modelo olha hoje; é virado para -y. rosto = descobre pelo rosto e pelos pés (corpo em pé)",
        "-y",
        opcoes=[*sorted(GIRO_FRENTE), "rosto"],
    ),
    origem_na_base=arg("logico", "origem no meio da base", True),
)
def limpar(ctx, objeto, soldar, soltos, buracos, altura, frente, origem_na_base):
    o = util.objeto(objeto, "MESH")
    if o.vertex_groups or any(m.type == "ARMATURE" for m in o.modifiers):
        raise ErroOperacao("malha", "limpe a malha antes de ligar à armadura")
    if altura is not None and altura <= 0:
        raise ErroOperacao("argumento", "a altura precisa ser positiva")
    if o.data.shape_keys:
        raise ErroOperacao("malha", "limpe a malha antes de criar as expressões")
    util.aplicar_transformacao(o)
    if frente == "rosto":
        try:
            frente, certeza = ajuste.estimar_frente([tuple(v.co) for v in o.data.vertices])
        except ValueError as e:
            raise ErroOperacao("malha", str(e)) from e
        if certeza < CONFIANCA_MIN:
            raise ErroOperacao(
                "frente",
                f"não deu para saber para onde o modelo olha (palpite: {frente}): veja render.previa e informe o eixo",
            )
    antes = util.triangulos(o)
    tamanho = max(o.dimensions) or 1.0
    yield ctx.passo(0.1, "soldando")
    with util.malha_bm(o) as bm:
        bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=max(0.0, soldar) * tamanho)
        bmesh.ops.dissolve_degenerate(bm, edges=bm.edges, dist=1e-7 * tamanho)
        ctx.passo(0.3, "tirando soltos")
        ilhas = _ilhas(bm)
        if not ilhas:
            raise ErroOperacao("malha", "a malha não tem faces")
        maior = max(map(len, ilhas))
        lixo = [f for i in ilhas if len(i) < maior * soltos for f in i]
        if lixo:
            bmesh.ops.delete(bm, geom=lixo, context="FACES")
        fios = [e for e in bm.edges if not e.link_faces]
        if fios:
            bmesh.ops.delete(bm, geom=fios, context="EDGES")
        pontos = [v for v in bm.verts if not v.link_edges]
        if pontos:
            bmesh.ops.delete(bm, geom=pontos, context="VERTS")
        ctx.passo(0.5, "fechando buracos")
        if buracos != 0:
            borda = [e for e in bm.edges if e.is_boundary]
            if borda:
                novas = bmesh.ops.holes_fill(bm, edges=borda, sides=max(0, buracos))["faces"]
                if novas:
                    bmesh.ops.triangulate(bm, faces=novas)
        ctx.passo(0.7, "desvirando faces")
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        bm.transform(Matrix.Rotation(radians(GIRO_FRENTE[frente]), 4, "Z"))
        lo = [min(v.co[i] for v in bm.verts) for i in range(3)]
        hi = [max(v.co[i] for v in bm.verts) for i in range(3)]
        if altura is not None:
            if hi[2] - lo[2] < 1e-9:
                raise ErroOperacao("malha", "a malha não tem altura")
            e = altura / (hi[2] - lo[2])
            bm.transform(Matrix.Scale(e, 4))
            lo, hi = [x * e for x in lo], [x * e for x in hi]
        if origem_na_base:
            bm.transform(Matrix.Translation((-(lo[0] + hi[0]) / 2, -(lo[1] + hi[1]) / 2, -lo[2])))
        restantes = sum(1 for e in bm.edges if len(e.link_faces) != 2)
    if restantes:
        ctx.avisar(f"ainda há {restantes} arestas abertas ou com mais de duas faces: tente o modificador refazer")
    r = util.resumo(o)
    r["frente_antes"] = frente
    r["triangulos_antes"] = antes
    r["pedacos_tirados"] = sum(1 for i in ilhas if len(i) < maior * soltos)
    return r


def reduzir_para(o, alvo):
    """Decimação até perto de `alvo` triângulos. Mantém pesos e UV."""
    atual = util.triangulos(o)
    if atual <= alvo:
        return
    if o.data.shape_keys:
        raise ErroOperacao(
            "malha", f"{o.name} tem expressões: reduza antes de criá-las (a engine gera os níveis de detalhe sozinha)"
        )
    m = o.modifiers.new("reduzir", "DECIMATE")
    m.decimate_type = "COLLAPSE"
    m.ratio = max(alvo / atual, 0.0001)
    m.use_collapse_triangulate = True
    # antes da armadura: a redução é da forma de repouso
    o.modifiers.move(len(o.modifiers) - 1, 0)
    util.aplicar_modificador(o, m.name)


@operacao(
    "malha.reduzir",
    "Reduz a quantidade de triângulos mantendo forma, UV e pesos.",
    objeto=arg("texto", "nome"),
    triangulos=arg("inteiro", "quantidade desejada"),
)
def reduzir(ctx, objeto, triangulos):
    o = util.objeto(objeto, "MESH")
    if triangulos < 4:
        raise ErroOperacao("argumento", "peça ao menos 4 triângulos")
    antes = util.triangulos(o)
    reduzir_para(o, triangulos)
    r = util.resumo(o)
    r["triangulos_antes"] = antes
    if r["triangulos"] > triangulos * 1.2:
        ctx.avisar("a malha não chega a tão poucos triângulos sem perder a forma: use refazer antes")
    return r


@operacao(
    "malha.niveis",
    "Cria níveis de detalhe prontos (nome_lod1, nome_lod2...). Sem isto, a engine gera os dela.",
    objeto=arg("texto", "nome"),
    fracoes=arg("lista", "fração dos triângulos de cada nível", [0.5, 0.22, 0.08]),
)
def niveis(ctx, objeto, fracoes):
    o = util.objeto(objeto, "MESH")
    if not fracoes or len(fracoes) > 8 or not all(isinstance(f, (int, float)) and 0 < f < 1 for f in fracoes):
        raise ErroOperacao("argumento", "de uma a oito frações entre 0 e 1")
    total = util.triangulos(o)
    criados = []
    for i, f in enumerate(sorted(fracoes, reverse=True), 1):
        yield ctx.passo((i - 1) / len(fracoes), f"nível {i}")
        nome = f"{o.name}_lod{i}"
        velho = bpy.data.objects.get(nome)
        if velho:
            util.apagar([velho])
        c = o.copy()
        c.data = o.data.copy()
        c.name = nome
        util.ligar(c, o.users_collection[0] if o.users_collection else None)
        reduzir_para(c, max(4, int(total * f)))
        c.hide_set(True)
        criados.append({"nome": c.name, "triangulos": util.triangulos(c)})
    return {"niveis": criados}


def _envolver(bm):
    """Troca a malha pela casca convexa dos pontos dela."""
    pontos = [v.co.copy() for v in bm.verts]
    bm.clear()
    r = bmesh.ops.convex_hull(bm, input=[bm.verts.new(p) for p in pontos])
    # um vértice pode vir nas duas listas
    sobra = {v for k in ("geom_interior", "geom_unused") for v in r[k] if isinstance(v, bmesh.types.BMVert)}
    bmesh.ops.delete(bm, geom=list(sobra), context="VERTS")
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)


@operacao(
    "malha.colisor",
    "Cria um colisor simples (nome_col), que a física usa e o jogo não desenha.",
    objeto=arg("texto", "nome"),
    tipo=arg("texto", "forma", "convexo", opcoes=["caixa", "esfera", "cilindro", "capsula", "convexo", "reduzido"]),
    triangulos=arg("inteiro", "máximo no convexo e no reduzido", 64),
)
def colisor(ctx, objeto, tipo, triangulos):
    o = util.objeto(objeto, "MESH")
    if not 8 <= triangulos <= 20000:
        raise ErroOperacao("argumento", "triangulos precisa ficar entre 8 e 20000")
    nome = o.name + util.SUFIXO_COLISOR
    velho = bpy.data.objects.get(nome)
    if velho:
        util.apagar([velho])
    bracos = {
        g.index for g in o.vertex_groups if g.name.split(".")[0] in ("clavicula", "braco", "antebraco", "mao")
    }
    ps = [v.co for v in o.data.vertices]
    if tipo in ("capsula", "cilindro") and "cabeca" in o.vertex_groups and "cauda1" not in o.vertex_groups:
        # personagem em T: os braços abertos fariam uma cápsula da largura deles
        ps = [
            v.co for v in o.data.vertices if sum(g.weight for g in v.groups if g.group in bracos) < 0.3
        ] or ps
    if len(ps) < 4:
        raise ErroOperacao("malha", "malha com pontos de menos")
    lo = Vector([min(p[i] for p in ps) for i in range(3)])
    hi = Vector([max(p[i] for p in ps) for i in range(3)])
    centro, meio = (lo + hi) / 2, (hi - lo) / 2
    raio = max(((p.x - centro.x) ** 2 + (p.y - centro.y) ** 2) ** 0.5 for p in ps)
    bm = bmesh.new()
    try:
        if tipo == "caixa":
            bmesh.ops.create_cube(bm, size=1)
            bm.transform(Matrix.Translation(centro) @ Matrix.Diagonal((*(meio * 2), 1)))
        elif tipo == "esfera":
            r = max((p - centro).length for p in ps)
            bmesh.ops.create_icosphere(bm, subdivisions=2, radius=r)
            bm.transform(Matrix.Translation(centro))
        elif tipo == "cilindro":
            bmesh.ops.create_cone(bm, cap_ends=True, segments=16, radius1=raio, radius2=raio, depth=meio.z * 2)
            bm.transform(Matrix.Translation(centro))
        elif tipo == "capsula":
            bmesh.ops.create_uvsphere(bm, u_segments=16, v_segments=8, radius=raio)
            sobe = max(0.0, meio.z - raio)
            for v in bm.verts:
                if abs(v.co.z) > 1e-6 * raio:
                    v.co.z += sobe if v.co.z > 0 else -sobe
            bm.transform(Matrix.Translation(centro))
        else:
            bm.from_mesh(o.data)
            if tipo == "convexo":
                _envolver(bm)
        m = bpy.data.meshes.new(nome)
        bm.to_mesh(m)
    finally:
        bm.free()
    c = util.ligar(bpy.data.objects.new(nome, m))
    c.matrix_world = o.matrix_world.copy()
    if tipo in ("convexo", "reduzido"):
        reduzir_para(c, triangulos)
    if tipo == "convexo":
        # a redução pode deixar a casca levemente côncava
        with util.malha_bm(c) as bm:
            _envolver(bm)
    c.data.materials.clear()
    mundo = c.matrix_world.copy()
    # filho de malha com pele vira um nó a mais no glTF: nesse caso o colisor fica na armadura
    c.parent = o.find_armature() or o
    bpy.context.view_layer.update()
    c.matrix_world = mundo
    c.display_type = "WIRE"
    c.hide_render = True
    return util.resumo(c)
