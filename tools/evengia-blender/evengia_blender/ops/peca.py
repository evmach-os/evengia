# SPDX-License-Identifier: GPL-3.0-or-later
"""Móveis e construções por receita: monta, muda por medida e conta o que mudou medindo a malha."""

import json
import os
import tempfile
import zlib
from math import atan2, cos, pi, radians, sin

import bmesh
import bpy
from mathutils import Euler, Matrix, Vector

from .. import receitas, textura, util
from ..registro import ErroOperacao, arg, operacao
from . import arquivo as arquivos
from . import material as materiais

PROP = "evengia_peca"
# quem é cada face, para contar gavetas e portas na própria malha
CAMADA = "evengia_parte"
CHANFRO = {"simples": 0.003, "rustico": 0.006, "moderno": 0.0015}
CONTADAS = {"gaveta": "gavetas", "porta": "portas", "prateleira": "prateleiras", "degrau": "degraus", "vidro": "vidros", "aro": "aros"}
LENCOL = "#E9E4D8"
FERRO = "#3E4146"


# --- malha -------------------------------------------------------------------------------------


def _bloco(bm, parte, chanfro):
    l, a, h = parte["tam"]
    ponta = parte.get("ponta")
    if ponta:
        c = [(-l / 2, -h / 2), (l / 2, -h / 2), (l / 2, h / 2 - ponta), (0, h / 2), (-l / 2, h / 2 - ponta)]
        _extrudar(bm, [Vector((x, -a / 2, z)) for x, z in c], Vector((0, a, 0)))
    else:
        bmesh.ops.create_cube(bm, size=1)
        bm.transform(Matrix.Diagonal((l, a, h, 1)))
    fina = min(l, a, h)
    if not parte.get("liso") and fina > 0.009:
        bmesh.ops.bevel(bm, geom=bm.edges[:], offset=min(chanfro, fina * 0.22), segments=1, affect="EDGES", profile=0.5)


def _almofada(bm, parte, _):
    """Caixa de quinas redondas e meio estufado."""
    l, a, h = parte["tam"]
    bmesh.ops.create_cube(bm, size=1)
    bmesh.ops.subdivide_edges(bm, edges=bm.edges[:], cuts=3, use_grid_fill=True)
    for v in bm.verts:
        x, y, z = (2 * c for c in v.co)
        # aproxima de uma superelipse: as quinas recuam e as faces ficam
        k = (abs(x) ** 7 + abs(y) ** 7 + abs(z) ** 7) ** (1 / 7) or 1
        v.co = (x / k * l / 2, y / k * a / 2, z / k * h / 2)
    lo, hi = min(v.co.z for v in bm.verts), max(v.co.z for v in bm.verts)
    for v in bm.verts:
        v.co.z = (v.co.z - lo) / (hi - lo) * h - h / 2


def _extrudar(bm, contorno, desloca):
    baixo = [bm.verts.new(p) for p in contorno]
    alto = [bm.verts.new(p + desloca) for p in contorno]
    n = len(contorno)
    bm.faces.new(baixo)
    bm.faces.new(reversed(alto))
    for i in range(n):
        bm.faces.new((baixo[i], alto[i], alto[(i + 1) % n], baixo[(i + 1) % n]))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])


def _prisma(bm, parte, _):
    l, _a, h = parte["tam"]
    _extrudar(bm, [Vector((-l / 2, y, z - h / 2)) for y, z in parte["contorno"]], Vector((l, 0, 0)))


def _girar(bm, aneis, angulos):
    """Liga anéis de raio e altura; os extremos são tampados. `aneis`: [(raio por ângulo, z)]."""
    voltas = [[bm.verts.new((r(k) * cos(t), r(k) * sin(t), z)) for k, t in enumerate(angulos)] for r, z in aneis]
    n = len(angulos)
    for a, b in zip(voltas, voltas[1:]):
        for i in range(n):
            bm.faces.new((a[i], a[(i + 1) % n], b[(i + 1) % n], b[i]))
    return voltas


def _cilindro(bm, parte, chanfro):
    l, _a, h = parte["tam"]
    r0, r1, n = l / 2 * parte.get("pe", 1.0), parte["topo"], parte["lados"]
    c = min(chanfro, h * 0.2, min(r0, r1) * 0.3) if h > 0.02 else 0
    angulos = [2 * pi * (k + 0.5) / n for k in range(n)]
    pts = [(r0 - c, -h / 2), (r0, -h / 2 + c), (r1, h / 2 - c), (r1 - c, h / 2)] if c else [(r0, -h / 2), (r1, h / 2)]
    voltas = _girar(bm, [(lambda _k, r=r: r, z) for r, z in pts], angulos)
    bm.faces.new(reversed(voltas[0]))
    bm.faces.new(voltas[-1])


def _torno(bm, parte, _):
    h, n = parte["tam"][2], parte["lados"]
    perfil = [(r, z - h / 2) for r, z in parte["perfil"]]
    if parte.get("aduelas"):
        # quatro pontos por tábua: a fenda entre elas e a face
        angulos = [2 * pi * (k + f) / n for k in range(n) for f in (0.0, 0.07, 0.5, 0.93)]
        # no rústico, cada tábua sai um pouco mais ou menos que a vizinha
        solta = parte.get("irregular", 0.0)
        recuo = [solta * (zlib.crc32(f"aduela {k}".encode()) % 100) / 100 for k in range(n)]
        fenda = lambda r: (lambda k: r - recuo[k // 4] - (0.005 + solta / 2 if k % 4 == 0 else 0))  # noqa: E731
        reto = lambda r: (lambda _k: r)  # noqa: E731
        t, parede = parte["tampa"], 0.022
        (ra, za), (rb, zb) = perfil[0], perfil[-1]
        aneis = [(reto(ra - parede), za + t + 0.004), (reto(ra - parede), za)]
        aneis += [(fenda(r), z) for r, z in perfil]
        aneis += [(reto(rb - parede), zb), (reto(rb - parede), zb - t - 0.004)]
        voltas = _girar(bm, aneis, angulos)
        bm.faces.new(reversed(voltas[0]))
        bm.faces.new(voltas[-1])
        return
    angulos = [2 * pi * k / n for k in range(n)]
    if parte.get("faixa"):
        d = parte["faixa"]
        volta = [*perfil, *((r - d, z) for r, z in reversed(perfil)), perfil[0]]
        _girar(bm, [(lambda _k, r=r: r, z) for r, z in volta], angulos)
        bmesh.ops.remove_doubles(bm, verts=bm.verts[:], dist=1e-5)
        return
    voltas = _girar(bm, [(lambda _k, r=r: r, z) for r, z in perfil], angulos)
    bm.faces.new(reversed(voltas[0]))
    bm.faces.new(voltas[-1])


FORMAS = {"bloco": _bloco, "almofada": _almofada, "prisma": _prisma, "cilindro": _cilindro, "torno": _torno}


def _desdobrar(bm, parte, aparencia, semente):
    """UV em metros, com o veio ao longo da parte. Cada parte pega um pedaço diferente da imagem."""
    cu, cv = textura.COBRE.get(aparencia, (1, 1))
    camada = bm.loops.layers.uv.verify()
    du, dv = (semente % 997) / 997, (semente // 997 % 991) / 991
    redonda = parte["forma"] in ("cilindro", "torno")
    eixo = 2 if redonda else max(range(3), key=lambda i: parte["tam"][i])
    for f in bm.faces:
        n = f.normal
        if redonda and abs(n.z) < 0.75:
            # em volta: inteiro de repetições, para fechar sem emenda
            raio = parte["tam"][0] / 2
            voltas = max(1, round(2 * pi * raio / cv))
            angs = [atan2(c.vert.co.y, c.vert.co.x) / (2 * pi) for c in f.loops]
            base = angs[0]
            for c, a in zip(f.loops, angs):
                a += round(base - a)
                c[camada].uv = (c.vert.co.z / cu + du, a * voltas + dv)
            continue
        normal = max(range(3), key=lambda i: abs(n[i]))
        outros = [i for i in range(3) if i != normal]
        # o veio segue o comprimento da parte; na ponta dela, o outro lado
        u = eixo if eixo in outros else outros[0]
        v = next(i for i in outros if i != u)
        for c in f.loops:
            c[camada].uv = (c.vert.co[u] / cu + du, c.vert.co[v] / cv + dv)


# desgaste das quinas e diferença de tom entre as partes, por estilo
GASTO = {"simples": 1.10, "rustico": 1.28, "moderno": 1.0}
VARIA = {"simples": 0.12, "rustico": 0.22, "moderno": 0.04}
# a cor de vértice só escurece; a imagem sai mais clara na mesma conta
TOM_MEDIO = 0.80


def _tingir(bm, parte, estilo, aparencia, semente):
    """Cor de vértice que multiplica a imagem: cada tábua num tom e a quina gasta mais clara."""
    cor = bm.loops.layers.float_color.new("Tom")
    if aparencia not in receitas.MATERIAIS:
        for f in bm.faces:
            for c in f.loops:
                c[cor] = (1, 1, 1, 1)
        return
    varia = VARIA[estilo] if aparencia in ("madeira", "pedra") else 0.0
    tom = TOM_MEDIO * (1 + varia * ((semente % 1000) / 999 - 0.5))
    gasto = GASTO[estilo] if aparencia in ("madeira", "metal", "pedra") else 1.0
    for f in bm.faces:
        n = f.normal
        # face que não olha para um dos eixos da parte: é o chanfro
        quina = parte["forma"] == "bloco" and max(abs(n.x), abs(n.y), abs(n.z)) < 0.95
        x = min(tom * (gasto if quina else 1.0), 1.0)
        for c in f.loops:
            c[cor] = (x, x, x, 1)


def _malha(nome, partes, estilo, aparencias, indice):
    """Uma malha com todas as partes; `indice` diz o material de cada papel."""
    tudo = bmesh.new()
    try:
        malha = bpy.data.meshes.new(nome)
        for i, parte in enumerate(partes):
            bm = bmesh.new()
            try:
                FORMAS[parte["forma"]](bm, parte, CHANFRO[estilo])
                bm.normal_update()
                _desdobrar(bm, parte, aparencias[parte["papel"]], zlib.crc32(f"{i}:{parte['nome']}".encode()))
                _tingir(bm, parte, estilo, aparencias[parte["papel"]], zlib.crc32(f"tom {i}:{parte['nome']}".encode()))
                centro = Vector(parte["pos"]) + Vector((0, 0, parte["tam"][2] / 2))
                bm.transform(Matrix.Translation(centro) @ Euler([radians(g) for g in parte["giro"]]).to_matrix().to_4x4())
                quem = bm.faces.layers.int.new(CAMADA)
                for f in bm.faces:
                    f.material_index = indice[parte["papel"]]
                    f.smooth = True
                    f[quem] = i + 1
                for e in bm.edges:
                    e.smooth = len(e.link_faces) == 2 and e.calc_face_angle(pi) < radians(32)
                solta = bpy.data.meshes.new("Evengia parte")
                bm.to_mesh(solta)
            finally:
                bm.free()
            tudo.from_mesh(solta)
            bpy.data.meshes.remove(solta)
        # nenhum polígono de muitos lados: cada programa cortaria de um jeito
        bmesh.ops.triangulate(tudo, faces=[f for f in tudo.faces if len(f.verts) > 4], ngon_method="EAR_CLIP")
        tudo.to_mesh(malha)
    finally:
        tudo.free()
    tons = malha.color_attributes.get("Tom")
    if tons:
        malha.color_attributes.active_color = tons
        malha.color_attributes.render_color_index = malha.color_attributes.find("Tom")
    malha["evengia_partes"] = json.dumps([p["nome"] for p in partes], ensure_ascii=False)
    return malha


# --- material ----------------------------------------------------------------------------------


def _imagem(nome, pixels, dado):
    """Imagem embutida no .blend, em JPEG para o jogo ficar leve."""
    velha = bpy.data.images.get(nome)
    if velha:
        return velha
    pasta = tempfile.mkdtemp(prefix="evengia-textura-")
    p = os.path.join(pasta, "t.jpg")
    img = bpy.data.images.new("Evengia textura", pixels.shape[1], pixels.shape[0], alpha=False)
    try:
        if dado:
            img.colorspace_settings.name = "Non-Color"
        img.pixels.foreach_set(pixels.ravel())
        img.filepath_raw = p
        img.file_format = "JPEG"
        img.save(quality=92)
        pronta = bpy.data.images.load(p)
        pronta.name = nome
        if dado:
            pronta.colorspace_settings.name = "Non-Color"
        pronta.pack()
        pronta.filepath_raw = f"//{nome}.jpg"
    finally:
        bpy.data.images.remove(img)
        if os.path.exists(p):
            os.remove(p)
        os.rmdir(pasta)
    return pronta


def imagem_leve(img, nome):
    """A mesma imagem, embutida em JPEG."""
    import numpy as np

    px = np.empty(img.size[0] * img.size[1] * 4, dtype=np.float32)
    img.pixels.foreach_get(px)
    velha = bpy.data.images.get(nome)
    if velha:
        velha.name = f"{nome}_velha"
    return _imagem(nome, px.reshape(img.size[1], img.size[0], 4), img.colorspace_settings.name == "Non-Color")


def _escurecer(h, f):
    return textura.para_hex([x * f for x in textura.de_hex(h)])


def _multiplicar_tom(mat):
    """Imagem × cor de vértice, como o jogo faz com o GLB."""
    t = mat.node_tree
    p = materiais.no_principal(mat)
    liga = p.inputs["Base Color"].links[0]
    imagem = liga.from_socket
    mistura, tom = t.nodes.new("ShaderNodeMix"), t.nodes.new("ShaderNodeVertexColor")
    mistura.data_type, mistura.blend_type = "RGBA", "MULTIPLY"
    tom.layer_name = "Tom"
    mistura.location, tom.location = (-250, 400), (-700, 700)
    mistura.inputs[0].default_value = 1.0
    a, b = [s for s in mistura.inputs if s.type == "RGBA"]
    t.links.new(imagem, a)
    t.links.new(tom.outputs["Color"], b)
    t.links.new(next(s for s in mistura.outputs if s.type == "RGBA"), p.inputs["Base Color"])


def _material(papel, aparencia, cor, estilo):
    """Material de um papel, dividido entre as peças que o têm igual."""
    import numpy as np

    # só a madeira tem três aparências; nas outras, o moderno é igual ao simples
    jeito = estilo if aparencia == "madeira" or estilo == "rustico" else "simples"
    rustico = estilo == "rustico"
    marca = cor.lstrip("#").lower()
    nome = f"{aparencia}_{jeito}_{marca}"
    velho = bpy.data.materials.get(nome)
    if velho:
        return velho
    mat = bpy.data.materials.new(nome)
    valores = {**materiais.PADRAO}
    imagens = {}
    base = textura.linear(textura.de_hex(cor))
    if aparencia == "vidro":
        valores.update(cor=(*base, 0.35), rugosidade=0.05, transparencia="mistura")
    elif aparencia == "luz":
        valores.update(cor=(*base, 1), rugosidade=0.4, emissao=(*base, 1), forca_emissao=4.0)
    else:
        valores.update(
            rugosidade={"madeira": 0.72 if rustico else 0.52, "metal": 0.6 if rustico else 0.36, "pedra": 0.88, "tecido": 0.95}[aparencia],
            metalico=0.85 if aparencia == "metal" else 0.0,
        )
        # a cor de vértice escurece a imagem: em luz linear, a cor pedida volta na soma
        clara = [min(x, 1.0) for x in textura.srgb([x / TOM_MEDIO for x in base])]
        familia = f"{aparencia}_{jeito}"
        imagens = {
            "cor": _imagem(f"{familia}_{marca}", textura.cor(np, aparencia, jeito, clara), False),
            "normal": _imagem(f"{familia}_relevo", textura.normal(np, aparencia, jeito), True),
        }
    materiais.montar(mat, valores, imagens)
    if imagens:
        _multiplicar_tom(mat)
    mat["evengia_cor"] = cor.upper()
    mat["evengia_aparencia"] = aparencia
    return mat


def _aparencias(ficha):
    """(aparência, cor) de cada papel."""
    principal = ficha["material"] if ficha["material"] != "tecido" else "madeira"
    metal_escuro = _escurecer(ficha["cor"], 0.8) if principal == "metal" else FERRO
    return {
        "corpo": (principal, ficha["cor"]),
        "detalhe": (principal, _escurecer(ficha["cor"], 0.8)),
        "metal": ("metal", metal_escuro),
        "tecido": ("tecido", ficha["cor_do_tecido"]),
        "lencol": ("tecido", LENCOL),
        "vidro": ("vidro", "#BFD9E0"),
        "luz": ("luz", "#FFD9A0"),
    }


# --- peça --------------------------------------------------------------------------------------


def ficha_de(o):
    """Os valores com que a peça foi montada, ou None."""
    try:
        return json.loads(o[PROP]) if o is not None and PROP in o else None
    except (TypeError, ValueError):
        return None


def _cor_media(o, i):
    """Cor que se vê no material `i`: a imagem dele vezes a cor de vértice das faces, pesadas pela área."""
    import numpy as np

    mat = o.data.materials[i]
    img = next((n.image for n in mat.node_tree.nodes if n.type == "TEX_IMAGE" and n.image and n.image.colorspace_settings.name == "sRGB"), None)
    if img is None:
        return None
    px = np.empty(img.size[0] * img.size[1] * 4, dtype=np.float32)
    img.pixels.foreach_get(px)
    media = textura.linear([float(x) for x in px.reshape(-1, 4)[:, :3].mean(0)])
    tons = o.data.color_attributes.get("Tom")
    soma = area = 0.0
    if tons:
        for f in o.data.polygons:
            if f.material_index == i:
                soma += tons.data[f.loop_start].color[0] * f.area
                area += f.area
    k = soma / area if area else 1.0
    return textura.para_hex(textura.srgb([x * k for x in media]))


def medir(o):
    """O que a peça é agora, contado e medido na malha, e não na ficha."""
    a = [min(v.co[i] for v in o.data.vertices) * o.scale[i] for i in range(3)]
    b = [max(v.co[i] for v in o.data.vertices) * o.scale[i] for i in range(3)]
    r = {
        "largura": round(b[0] - a[0], 3),
        "profundidade": round(b[1] - a[1], 3),
        "altura": round(b[2] - a[2], 3),
        "triangulos": util.triangulos(o),
        "cores": {},
        "quantos": {},
    }
    # a cor de cada material é a da parte principal; a roupa de cama é sempre clara e não conta
    for papel in ("corpo", "tecido", "metal"):
        papeis = o.data.get("evengia_papeis", "").split(",")
        i = papeis.index(papel) if papel in papeis else len(o.data.materials)
        m = o.data.materials[i] if i < len(o.data.materials) else None
        if m and m.get("evengia_aparencia") in receitas.MATERIAIS:
            r["cores"].setdefault(m["evengia_aparencia"], _cor_media(o, i))
    camada = o.data.attributes.get(CAMADA)
    if camada and "evengia_partes" in o.data:
        nomes = json.loads(o.data["evengia_partes"])
        achadas = {x.value for x in camada.data}
        for i, n in enumerate(nomes):
            palavra = n.split(" ")[0]
            if i + 1 in achadas and palavra in CONTADAS:
                r["quantos"][CONTADAS[palavra]] = r["quantos"].get(CONTADAS[palavra], 0) + 1
        r["partes"] = len(achadas)
    return r


def _marca_da_malha(o):
    """Muda se alguém mexer na malha à mão."""
    m = o.data
    soma = sum((v.co.x * 3 + v.co.y * 5 + v.co.z * 7) for v in m.vertices)
    return f"{len(m.vertices)}:{len(m.polygons)}:{soma:.2f}"


def _colisor(o, caixas):
    nome = o.name + util.SUFIXO_COLISOR
    velho = bpy.data.objects.get(nome)
    if velho:
        util.apagar([velho])
    bm = bmesh.new()
    try:
        for tam, (x, y, z) in caixas:
            uma = bmesh.ops.create_cube(bm, size=1)["verts"]
            bmesh.ops.transform(bm, matrix=Matrix.Translation((x, y, z + tam[2] / 2)) @ Matrix.Diagonal((*tam, 1)), verts=uma)
        m = bpy.data.meshes.new(nome)
        bm.to_mesh(m)
    finally:
        bm.free()
    c = util.ligar(bpy.data.objects.new(nome, m))
    c.parent = o
    c.display_type = "WIRE"
    c.hide_render = True
    c.hide_set(True)


def _construir(o, ficha, nome):
    """Monta a malha da ficha. `o` = None cria o objeto; senão troca só a malha e o material dele."""
    p = receitas.montar(ficha["receita"], ficha["estilo"], ficha["material"], ficha["medidas"])
    ap = _aparencias(ficha)
    papeis = list(dict.fromkeys(x["papel"] for x in p.partes))
    malha = _malha(nome, p.partes, ficha["estilo"], {k: a for k, (a, _) in ap.items()}, {k: i for i, k in enumerate(papeis)})
    malha["evengia_papeis"] = ",".join(papeis)
    for k in papeis:
        malha.materials.append(_material(k, *ap[k], ficha["estilo"]))
    if o is None:
        o = util.ligar(bpy.data.objects.new(nome, malha))
    else:
        velha = o.data
        o.data = malha
        if velha.users == 0:
            bpy.data.meshes.remove(velha)
        malha.name = nome
    for x in list(bpy.data.materials):
        if x.users == 0 and "evengia_aparencia" in x:
            bpy.data.materials.remove(x)
    for x in list(bpy.data.images):
        if x.users == 0 and x.name.split("_")[0] in receitas.MATERIAIS:
            bpy.data.images.remove(x)
    _colisor(o, p.colisores)
    ficha["marca"] = _marca_da_malha(o)
    o[PROP] = json.dumps(ficha, ensure_ascii=False)
    bpy.context.view_layer.update()
    return o, p.avisos


def _cor_certa(h, campo):
    try:
        return textura.para_hex(textura.de_hex(h))
    except ValueError:
        raise ErroOperacao("argumento", f"{campo} precisa ser como #A1B2C3") from None


def _ficha(o):
    f = ficha_de(o)
    if f is None:
        raise ErroOperacao("objeto", f"{o.name} não foi feito por receita: mude com as operações de malha e material")
    return f


def _diferencas(antes, depois, f0, f1):
    """O que mudou de verdade, em frases, do medido antes e depois."""
    r = []
    n = lambda v: receitas.numero(round(v, 2 if v >= 0.1 else 3))  # noqa: E731
    for k in ("largura", "profundidade", "altura"):
        if abs(antes[k] - depois[k]) > 0.0015:
            r.append(f"{k}: de {n(antes[k])} para {n(depois[k])} m")
    for k in sorted({*antes["quantos"], *depois["quantos"]}):
        a, b = antes["quantos"].get(k, 0), depois["quantos"].get(k, 0)
        if a != b:
            r.append(f"{k}: de {a} para {b}")
    for k in sorted({*antes["cores"], *depois["cores"]}):
        a, b = antes["cores"].get(k), depois["cores"].get(k)
        if a is None or b is None:
            r.append(f"{'agora tem' if a is None else 'não tem mais'} partes de {k}")
        elif max(abs(x - y) for x, y in zip(textura.de_hex(a), textura.de_hex(b))) > 0.02:
            r.append(f"cor de {k}: de {a} para {b}")
    if f0["estilo"] != f1["estilo"]:
        r.append(f"estilo: de {f0['estilo']} para {f1['estilo']}".replace("rustico", "rústico"))
    # o que as medidas de fora não mostram (assento, encosto, grossura), se a malha mudou mesmo
    if f0["marca"] != f1["marca"]:
        for d in receitas.medidas_de(f1["receita"]):
            k = d["nome"]
            if d["tipo"] == "metros" and k not in ("largura", "profundidade", "altura", "comprimento", "diametro"):
                a, b = f0["medidas"][k], f1["medidas"][k]
                if abs(a - b) > 0.0015:
                    r.append(f"{k.replace('_', ' ')}: de {n(a)} para {n(b)} m")
    return r


@operacao(
    "peca.montar",
    "Faz um móvel ou construção por receita: " + ", ".join(receitas.RECEITAS) + ". Sai firme, com material, UV e "
    "colisor; as medidas que faltam são as comuns.",
    receita=arg("texto", "o que é", opcoes=list(receitas.RECEITAS)),
    nome=arg("texto", "nome do objeto; vazio = o da receita", None),
    estilo=arg("texto", "jeito", "simples", opcoes=list(receitas.ESTILOS)),
    material=arg("texto", "de que é feito; vazio = o comum da peça", None, opcoes=list(receitas.MATERIAIS)),
    cor=arg("texto", "#RRGGBB do material; vazia = a comum dele", None),
    cor_do_tecido=arg("texto", "#RRGGBB do estofado ou da colcha", None),
    medidas=arg("objeto", "medida → valor, em metros ou quantidade; só as pedidas", {}),
)
def montar(ctx, receita, nome, estilo, material, cor, cor_do_tecido, medidas):
    prontas, avisos = receitas.completar(receita, medidas)
    comum = receitas.RECEITAS[receita][2]
    material = material or comum
    if material == "tecido" and receita not in ("cadeira", "banco"):
        material = comum
        avisos.append(f"{receita} de tecido não fica em pé: usei {comum}")
    base = "madeira" if material == "tecido" else material
    if material == "tecido" and cor and not cor_do_tecido:
        cor, cor_do_tecido = None, cor
    ficha = {
        "receita": receita,
        "estilo": estilo,
        "material": material,
        "cor": _cor_certa(cor or receitas.COR_PADRAO[base], "cor"),
        "cor_do_tecido": _cor_certa(cor_do_tecido or receitas.COR_PADRAO["tecido"], "cor_do_tecido"),
        "medidas": prontas,
    }
    pedido = nome or receita
    nome, k = pedido, 2
    while bpy.data.objects.get(nome):
        nome, k = f"{pedido}_{k}", k + 1
    ctx.passo(0.2, f"montando {nome}")
    # ao lado do que já existe, para uma peça não nascer dentro da outra
    outras = [o for o in util.visiveis() if o.type == "MESH" and not o.name.endswith(util.SUFIXO_COLISOR)]
    o, mais = _construir(None, ficha, nome)
    m = medir(o)
    if outras:
        o.location.x = util.caixa(outras)[1].x + 0.5 + m["largura"] / 2
        bpy.context.view_layer.update()
    for a in avisos + mais:
        ctx.avisar(a)
    return {"nome": o.name, "receita": receita, "estilo": estilo, "material": material, "medidas": prontas, "medido": m}


@operacao(
    "peca.mudar",
    "Muda uma peça feita por receita e a remonta no mesmo lugar: medidas (mais alta, mais gavetas), estilo, material ou "
    "cor. Conta o que mudou medindo a malha antes e depois.",
    objeto=arg("texto", "nome"),
    trocas=arg("lista", 'medidas: [{"medida": "altura", "valor": 1.0}], ou "fator": 1.25, ou "soma": 2', []),
    estilo=arg("texto", "outro jeito", None, opcoes=list(receitas.ESTILOS)),
    material=arg("texto", "outro material", None, opcoes=list(receitas.MATERIAIS)),
    cor=arg("texto", "#RRGGBB", None),
    cor_do_tecido=arg("texto", "#RRGGBB do estofado ou da colcha", None),
    forcar=arg("logico", "remonta mesmo que a malha tenha sido mexida à mão, perdendo o que foi feito", False),
)
def mudar(ctx, objeto, trocas, estilo, material, cor, cor_do_tecido, forcar):
    o = util.objeto(objeto, "MESH")
    util.modo_objeto()
    f0 = _ficha(o)
    if f0["marca"] != _marca_da_malha(o) and not forcar:
        raise ErroOperacao("objeto", f"{objeto} foi mexida à mão no Blender: remontar perderia o que foi feito nela")
    antes = medir(o)
    f1 = json.loads(json.dumps(f0))
    avisos = []
    if not all(isinstance(t, dict) for t in trocas):
        raise ErroOperacao("argumento", 'cada troca precisa ser como {"medida": "altura", "valor": 1.0}')
    if trocas:
        f1["medidas"], avisos = receitas.mudar(f0["receita"], f0["medidas"], trocas)
    if estilo:
        f1["estilo"] = estilo
    if material and material != f0["material"]:
        if material == "tecido" and f0["receita"] not in ("cadeira", "banco"):
            raise ErroOperacao("argumento", f"{f0['receita']} de tecido não fica em pé")
        f1["material"] = material
        # pedra nova tem cor de pedra; só estofar não muda a madeira
        if "tecido" not in (material, f0["material"]):
            f1["cor"] = receitas.COR_PADRAO[material]
    if cor:
        f1["cor"] = _cor_certa(cor, "cor")
    if cor_do_tecido:
        f1["cor_do_tecido"] = _cor_certa(cor_do_tecido, "cor_do_tecido")
    ctx.passo(0.3, f"remontando {objeto}")
    _, mais = _construir(o, f1, o.name)
    depois = medir(o)
    for a in avisos + mais:
        ctx.avisar(a)
    return {
        "nome": o.name,
        "receita": f1["receita"],
        "medidas": f1["medidas"],
        "medido": depois,
        "mudou": _diferencas(antes, depois, f0, f1),
    }


@operacao(
    "peca.levar",
    "Grava um objeto num GLB para o jogo, com a origem no meio da base dele, onde quer que ele esteja na cena.",
    objeto=arg("texto", "nome"),
    arquivo=arg("texto", "destino .glb no projeto"),
)
def levar(ctx, objeto, arquivo):
    o = util.objeto(objeto, "MESH")
    destino = ctx.gravar(arquivo, (".glb",))
    a, b = util.caixa([o, *(x for x in o.children_recursive if x.type == "MESH")])
    antes = o.matrix_world.copy()
    m = Matrix.Translation((-(a.x + b.x) / 2, -(a.y + b.y) / 2, -a.z)) @ antes
    if ficha_de(o):
        # a origem da peça já é o meio dela no chão
        m = Matrix.Translation(-antes.translation) @ antes
    try:
        o.matrix_world = m
        bpy.context.view_layer.update()
        arquivos.gravar_trocando(ctx, [o], destino, False)
    finally:
        o.matrix_world = antes
        bpy.context.view_layer.update()
    return {
        "arquivo": ctx.relativo(destino),
        "bytes": os.path.getsize(destino),
        "tamanho": [round(b[i] - a[i], 3) for i in range(3)],
        "triangulos": util.triangulos(o),
    }
