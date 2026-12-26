"""Cenário da fase-2d: barracão, farol, barco, árvores, morros e a frente do chão, feitos por código no Blender.

blender --background --python templates/ferramentas/cenario_enseada.py -- exemplos/fase-2d/assets/cenario

Só visual: nenhuma peça colide. Cada peça tem a origem no chão (ou no nível do chão) e a frente virada para a câmera lateral."""
import bpy, bmesh, math, os, random, shutil, sys
import numpy as np
from mathutils import Matrix, Vector, noise

SAIDA = os.path.abspath(sys.argv[sys.argv.index("--") + 1])
FONTE = f"{SAIDA}/fonte"
os.makedirs(FONTE, exist_ok=True)
N = 512


# ---------------------------------------------------------------- texturas (repetem nas bordas)
def ruido(semente, beta, ex=1.0, ey=1.0, n=N):
    """Ruído 1/f^beta que repete; `ex`/`ey` maiores = manchas mais compridas em x/y. Média 0, desvio 1."""
    r = np.random.default_rng(semente)
    fx, fy = np.meshgrid(np.fft.fftfreq(n) * n * ex, np.fft.fftfreq(n) * n * ey)
    f = np.hypot(fx, fy)
    f[0, 0] = 1
    e = np.fft.fft2(r.standard_normal((n, n))) / f**beta
    e[0, 0] = 0
    v = np.fft.ifft2(e).real
    return v / v.std()


def rampa(v, cores):
    """v em 0..1 pelas cores (sRGB 0..1)."""
    p = np.linspace(0, 1, len(cores))
    c = np.array(cores)
    return np.stack([np.interp(v, p, c[:, i]) for i in range(3)], -1)


def u(v, k=0.22):
    return np.clip(0.5 + v * k, 0, 1)


def imagem(nome, rgb, alfa=None, normal=False):
    h, w = rgb.shape[:2]
    a = np.ones((h, w, 4), np.float32)
    a[..., :3] = np.clip(rgb, 0, 1)
    if alfa is not None:
        a[..., 3] = alfa
    im = bpy.data.images.new(nome, w, h, alpha=alfa is not None)
    if normal:
        im.colorspace_settings.name = "Non-Color"
    im.pixels.foreach_set(a[::-1].ravel())
    # só a folhagem recortada precisa de transparência; o resto em JPEG ocupa um quarto
    ext, im.file_format = ("png", "PNG") if alfa is not None else ("jpg", "JPEG")
    im.filepath_raw = f"{FONTE}/{nome}.{ext}"
    im.save(quality=92)
    im.pack()
    return im


def relevo(alt, forca):
    gx = (np.roll(alt, -1, 1) - np.roll(alt, 1, 1)) * forca
    gy = (np.roll(alt, -1, 0) - np.roll(alt, 1, 0)) * forca
    n = np.stack([-gx, gy, np.ones_like(alt)], -1)
    return n / np.linalg.norm(n, axis=-1, keepdims=True) * 0.5 + 0.5


def tex_madeira(s, cores):
    veio = ruido(s, 1.1, 14, 1) + 0.5 * ruido(s + 1, 0.6, 30, 1) + 0.5 * ruido(s + 2, 1.6)
    return rampa(u(veio, 0.17), cores), veio


def tex_rocha(s, cores):
    base = ruido(s, 1.7)
    fenda = np.minimum(np.abs(ruido(s + 1, 1.5, 0.6, 1.6)), 0.35) / 0.35
    alt = 0.6 * base + 0.9 * fenda + 0.25 * ruido(s + 2, 0.8)
    return rampa(u(alt - alt.mean(), 0.2), cores), alt


def tex_corte(s, cores, dureza):
    """Corte do chão: repete só em x; em y vai do topo ao fundo, com camadas e escurecendo."""
    n = 1024
    y = np.linspace(0, 1, n)[:, None]
    onda = ruido(s, 2.0, 1, 3, n) * 0.012
    camada = np.sin((y + onda) * 47 + 5 * np.sin((y + onda) * 9))
    base = ruido(s + 1, 1.5, 1, 1.6, n)
    fenda = np.minimum(np.abs(ruido(s + 2, 1.35, 0.7, 1.3, n)), 0.30) / 0.30
    alt = 0.45 * base + dureza * fenda + 0.40 * camada + 0.30 * ruido(s + 3, 0.7, 1, 1, n)
    rgb = rampa(u(alt - alt.mean(), 0.2), cores) * (1.06 - 0.62 * np.clip(y * 1.5, 0, 1) ** 0.8)[..., None]
    return rgb, alt


def cartao(s, quantos, folha, cores):
    """Ramo de folhas com recorte, n x n."""
    from math import cos, sin

    r = random.Random(s)
    rgb = np.zeros((N, N, 3), np.float32) + np.array(cores[0])
    alfa = np.zeros((N, N), np.float32)
    yy, xx = np.mgrid[0:N, 0:N].astype(np.float32)
    itens = []
    galhos = [(r.uniform(0, 6.283), r.uniform(0.62, 1.0) * N * 0.42, r.uniform(-0.9, 0.9)) for _ in range(9)]
    for k in range(quantos):
        a, comp, curva = galhos[k % 9]
        f = r.random() ** 0.75
        d, a = f * comp, a + curva * f
        itens.append((N / 2 + d * cos(a), N / 2 + d * sin(a), a + r.choice((-1, 1)) * r.uniform(0.3, 1.1)))
    for i, (cx, cy, ang) in enumerate(itens):
        c, l = folha * r.uniform(0.75, 1.2), folha * r.uniform(0.28, 0.42)
        x0, x1, y0, y1 = (int(max(0, cx - c)), int(min(N, cx + c)), int(max(0, cy - c)), int(min(N, cy + c)))
        dx, dy = xx[y0:y1, x0:x1] - cx, yy[y0:y1, x0:x1] - cy
        p, q = dx * cos(ang) + dy * sin(ang), -dx * sin(ang) + dy * cos(ang)
        dentro = np.abs(q) < l * np.clip(1 - (p / c) ** 2, 0, 1)
        k = r.random() * 0.6 + 0.4 * i / quantos
        cor = np.array(cores[0]) * (1 - k) + np.array(cores[1]) * k
        som = 1 - 0.28 * (np.abs(q) < 1.6) + 0.12 * np.sign(q)
        rgb[y0:y1, x0:x1][dentro] = (cor * som[..., None])[dentro]
        alfa[y0:y1, x0:x1][dentro] = 1
    return rgb, alfa


def tex_capim(s, cores):
    r = random.Random(s)
    rgb = np.zeros((N, N, 3), np.float32) + np.array(cores[0])
    alfa = np.zeros((N, N), np.float32)
    for _ in range(150):
        x, alt, curva, l = r.uniform(20, N - 20), r.uniform(0.35, 0.98) * N, r.uniform(-90, 90), r.uniform(2.5, 5.5)
        k = r.random()
        cor = np.array(cores[0]) * (1 - k) + np.array(cores[1]) * k
        for y in range(int(alt)):
            t = y / alt
            cx, m = x + curva * t * t, l * (1 - t) + 0.6
            a, b = int(max(0, cx - m)), int(min(N, cx + m + 1))
            if a < b:
                rgb[N - 1 - y, a:b] = cor * (0.55 + 0.55 * t)
                alfa[N - 1 - y, a:b] = 1
    return rgb, alfa


# ---------------------------------------------------------------- materiais
MATS = {}


def material(nome, rgb=None, alt=None, forca=0.0, fator=(1, 1, 1), rug=0.9, met=0.0, alfa=None, brilho=0.0, de=None):
    m = bpy.data.materials.new(nome)
    m.use_nodes = True
    t = m.node_tree
    b = t.nodes["Principled BSDF"]
    b.inputs["Roughness"].default_value = rug
    b.inputs["Metallic"].default_value = met
    if de:
        rgb = MATS[de]["base"]
    if rgb is None:
        b.inputs["Base Color"].default_value = (*fator, 1)
    else:
        im = rgb if isinstance(rgb, bpy.types.Image) else imagem(nome, rgb, alfa)
        m["base"] = im
        no = t.nodes.new("ShaderNodeTexImage")
        no.image = im
        if fator != (1, 1, 1):
            mix = t.nodes.new("ShaderNodeMix")
            mix.data_type, mix.blend_type = "RGBA", "MULTIPLY"
            mix.inputs["Factor"].default_value = 1
            t.links.new(no.outputs["Color"], mix.inputs["A"])
            mix.inputs["B"].default_value = (*fator, 1)
            t.links.new(mix.outputs["Result"], b.inputs["Base Color"])
        else:
            t.links.new(no.outputs["Color"], b.inputs["Base Color"])
        if alfa is not None:
            corte = t.nodes.new("ShaderNodeMath")
            corte.operation = "GREATER_THAN"
            corte.inputs[1].default_value = 0.5
            t.links.new(no.outputs["Alpha"], corte.inputs[0])
            t.links.new(corte.outputs[0], b.inputs["Alpha"])
    if alt is not None:
        nn = t.nodes.new("ShaderNodeTexImage")
        nn.image = imagem(nome + "_n", relevo(alt, forca), normal=True)
        nm = t.nodes.new("ShaderNodeNormalMap")
        t.links.new(nn.outputs["Color"], nm.inputs["Color"])
        t.links.new(nm.outputs["Normal"], b.inputs["Normal"])
    if brilho:
        b.inputs["Emission Color"].default_value = (*fator, 1)
        b.inputs["Emission Strength"].default_value = brilho
    m.use_backface_culling = alfa is None
    MATS[nome] = m
    return m


def cria_materiais():
    c, a = tex_madeira(1, [(0.17, 0.12, 0.085), (0.36, 0.27, 0.19), (0.50, 0.40, 0.30)])
    material("tabua", c, a, 0.35)
    material("tabua_escura", fator=(0.52, 0.47, 0.44), de="tabua")
    material("tabua_clara", fator=(1.0, 0.92, 0.80), de="tabua")
    material("casco", fator=(0.42, 0.62, 0.72), de="tabua")
    c, a = tex_rocha(11, [(0.16, 0.15, 0.15), (0.35, 0.33, 0.31), (0.50, 0.47, 0.43)])
    material("rocha", c, a, 0.5)
    c, a = tex_corte(21, [(0.34, 0.24, 0.15), (0.54, 0.40, 0.26), (0.67, 0.53, 0.36)], 0.35)
    material("barranco", c, a, 0.8)
    c, a = tex_corte(25, [(0.13, 0.125, 0.125), (0.30, 0.285, 0.27), (0.44, 0.41, 0.37)], 0.8)
    material("rochedo", c, a, 1.0)
    g = ruido(31, 0.35) * 0.5 + ruido(32, 1.8) * 0.8
    material("areia", rampa(u(g, 0.16), [(0.60, 0.48, 0.32), (0.76, 0.63, 0.45), (0.86, 0.74, 0.56)]), g, 0.12)
    g = ruido(41, 0.7) * 0.7 + ruido(42, 1.8) * 0.8
    material("mato", rampa(u(g, 0.2), [(0.12, 0.16, 0.06), (0.24, 0.29, 0.11), (0.38, 0.39, 0.17)]), g, 0.3)
    v = ruido(51, 1.2, 1, 7) + 0.6 * np.minimum(np.abs(ruido(52, 1.1, 1, 5)), 0.6)
    material("casca", rampa(u(v, 0.2), [(0.18, 0.135, 0.10), (0.37, 0.29, 0.225), (0.52, 0.43, 0.35)]), v, 0.5)
    v = ruido(61, 1.9) * 0.6 + ruido(62, 1.3, 1, 9) * 0.8
    material("reboco", rampa(u(v, 0.2), [(0.66, 0.62, 0.55), (0.84, 0.81, 0.74), (0.92, 0.90, 0.85)]), v, 0.10)
    material("reboco_vermelho", rampa(u(v, 0.2), [(0.40, 0.10, 0.08), (0.60, 0.15, 0.11), (0.68, 0.24, 0.18)]), v, 0.10)
    v = ruido(71, 1.5) + ruido(72, 0.5) * 0.35
    material("vela", rampa(u(v, 0.18), [(0.70, 0.63, 0.51), (0.83, 0.77, 0.66), (0.90, 0.86, 0.77)]), v, 0.08)
    c, al = cartao(81, 230, 27, [(0.10, 0.17, 0.05), (0.33, 0.42, 0.13)])
    material("folhas", c, alfa=al)
    c, al = tex_capim(91, [(0.24, 0.29, 0.10), (0.55, 0.53, 0.24)])
    material("capim", c, alfa=al)
    material("rochedo_sombra", fator=(0.42, 0.42, 0.46), de="rochedo")
    v = ruido(98, 1.0, 9, 1) + 0.6 * ruido(99, 0.8, 16, 1)
    material("agua", rampa(u(v, 0.15), [(0.13, 0.22, 0.31), (0.19, 0.30, 0.40), (0.34, 0.43, 0.50)]), rug=0.6)
    material("agua_funda", fator=(0.62, 0.68, 0.74), de="agua")
    material("ferro", fator=(0.05, 0.05, 0.055), rug=0.5, met=0.7)
    material("telhado_ferro", fator=(0.33, 0.055, 0.04), rug=0.55)
    material("corda", fator=(0.36, 0.27, 0.15))
    material("escuro", fator=(0.02, 0.017, 0.015))
    material("luz", fator=(1.0, 0.62, 0.22), brilho=2.5, rug=0.4)
    mata = np.minimum(np.abs(ruido(97, 0.9)), 0.9)
    for i, (n, k) in enumerate(
        (("morro_longe", (0.50, 0.49, 0.58)), ("morro_meio", (0.36, 0.39, 0.46)), ("morro_perto", (0.20, 0.26, 0.24)))
    ):
        k = np.array(k)
        g = ruido(95 + i, 1.7) * 0.45 + (mata - mata.mean()) * (0.5 + 0.7 * i)
        material(n, rampa(u(g, 0.25), [k * (0.93 - 0.10 * i), k, k * (1.05 + 0.10 * i)]), rug=1.0)


# ---------------------------------------------------------------- malha
class Peca:
    """Junta geometria com material e UV (metros x `esc`), em coordenadas do jogo: x direita, y cima, z para a câmera."""

    def __init__(s, nome):
        s.nome, s.v, s.f, s.uv, s.m, s.liso, s.mats = nome, [], [], [], [], [], []

    def mat(s, n):
        if n not in s.mats:
            s.mats.append(n)
        return s.mats.index(n)

    def face(s, pts, uvs, m, liso=False):
        i = len(s.v)
        s.v += pts
        s.f.append(tuple(range(i, i + len(pts))))
        s.uv.append(uvs)
        s.m.append(s.mat(m))
        s.liso.append(liso)

    def caixa(s, c, t, m, rot=0.0, ao_longo="x", esc=0.6, chanfro=0.0, giro_x=0.0, sem=random.Random(5)):
        """Caixa com veio ao longo de x ou y, chanfro nas quatro arestas da frente e giro no plano da tela."""
        hx, hy, hz = t[0] / 2, t[1] / 2, t[2] / 2
        b = min(chanfro, hx * 0.4, hy * 0.4)
        M = Matrix.Translation(Vector(c)) @ Matrix.Rotation(rot, 4, "Z") @ Matrix.Rotation(giro_x, 4, "X")
        o = (sem.random(), sem.random())

        def q(pts):
            uv = [((p[0] if ao_longo == "x" else p[1]) * esc + o[0], (p[1] if ao_longo == "x" else p[0]) * esc + p[2] * esc + o[1]) for p in pts]
            s.face([M @ Vector(p) for p in pts], uv, m)

        F = [(-hx + b, -hy + b, hz), (hx - b, -hy + b, hz), (hx - b, hy - b, hz), (-hx + b, hy - b, hz)]
        R = [(-hx, -hy, hz - b), (hx, -hy, hz - b), (hx, hy, hz - b), (-hx, hy, hz - b)]
        T = [(-hx, -hy, -hz), (hx, -hy, -hz), (hx, hy, -hz), (-hx, hy, -hz)]
        q(F)
        for i in range(4):
            j = (i + 1) % 4
            if b:
                q([R[i], R[j], F[j], F[i]])
            q([T[i], T[j], R[j], R[i]])

    def tubo(s, pts, raios, m, lados=8, esc=0.6, tampa=False):
        """Tubo liso pelos pontos."""
        pts = [Vector(p) for p in pts]
        aneis, comp = [], 0.0
        for i, p in enumerate(pts):
            d = (pts[min(i + 1, len(pts) - 1)] - pts[max(i - 1, 0)]).normalized()
            a = d.cross(Vector((0, 0, 1)) if abs(d.z) < 0.9 else Vector((1, 0, 0))).normalized()
            b = d.cross(a)
            if i:
                comp += (p - pts[i - 1]).length
            aneis.append(([p + (a * math.cos(k * math.tau / lados) + b * math.sin(k * math.tau / lados)) * raios[i] for k in range(lados)], comp))
        volta = max(1, round(math.tau * max(raios) * esc))
        for (A, ca), (B, cb) in zip(aneis, aneis[1:]):
            for k in range(lados):
                l = (k + 1) % lados
                s.face([A[k], B[k], B[l], A[l]], [(k / lados * volta, ca * esc), (k / lados * volta, cb * esc), ((k + 1) / lados * volta, cb * esc), ((k + 1) / lados * volta, ca * esc)], m, True)
        if tampa:
            A = aneis[-1][0]
            s.face(list(reversed(A)), [(p.x * esc, p.z * esc) for p in reversed(A)], m)

    def cartao(s, c, l, a, m, rot=0.0, inclina=0.0, vira=0.0):
        M = Matrix.Translation(Vector(c)) @ Matrix.Rotation(vira, 4, "Y") @ Matrix.Rotation(inclina, 4, "X") @ Matrix.Rotation(rot, 4, "Z")
        s.face([M @ Vector(p) for p in ((-l / 2, -a / 2, 0), (l / 2, -a / 2, 0), (l / 2, a / 2, 0), (-l / 2, a / 2, 0))], [(0, 0), (1, 0), (1, 1), (0, 1)], m)

    def grava(s):
        me = bpy.data.meshes.new(s.nome)
        # o jogo vira o glTF meia-volta (a frente dele é -Z): sai virado para chegar como foi escrito
        me.from_pydata([(-p[0], p[2], p[1]) for p in s.v], [], s.f)
        for n in s.mats:
            me.materials.append(MATS[n])
        uv = me.uv_layers.new(name="UVMap")
        for p, us, m, l in zip(me.polygons, s.uv, s.m, s.liso):
            p.material_index, p.use_smooth = m, l
            for k, t in zip(p.loop_indices, us):
                uv.data[k].uv = t
        bm = bmesh.new()
        bm.from_mesh(me)
        bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-4)
        bm.to_mesh(me)
        bm.free()
        o = bpy.data.objects.new(s.nome, me)
        bpy.context.scene.collection.objects.link(o)
        bpy.ops.object.select_all(action="DESELECT")
        o.select_set(True)
        bpy.context.view_layer.objects.active = o
        bpy.ops.export_scene.gltf(filepath=f"{SAIDA}/{s.nome}.gltf", export_format="GLTF_SEPARATE", export_texture_dir="tex", use_selection=True, export_yup=True, export_image_format="AUTO", export_animations=False)
        print("PECA", s.nome, len(me.polygons), "faces")
        return o


# ---------------------------------------------------------------- peças
def barracao():
    p, r = Peca("barracao"), random.Random(3)
    x = -1.35
    while x < 1.33:
        l = min(r.uniform(0.17, 0.25), 1.36 - x)
        topo = 2.34 + r.uniform(-0.03, 0.03)
        p.caixa((x + l / 2, topo / 2 + 0.06, r.uniform(-0.012, 0.012)), (l - 0.012, topo - 0.12, 0.06), r.choice(["tabua", "tabua", "tabua_clara", "tabua_escura"]), ao_longo="y", chanfro=0.012, rot=r.uniform(-0.006, 0.006))
        x += l
    p.caixa((0, 1.2, -0.10), (2.6, 2.3, 0.02), "escuro")
    for cx in (-1.36, 1.36):
        p.caixa((cx, 1.2, 0.05), (0.15, 2.4, 0.16), "tabua_escura", ao_longo="y", chanfro=0.02)
    p.caixa((0, 0.07, 0.05), (2.86, 0.15, 0.18), "tabua_escura", chanfro=0.02)
    p.caixa((0, 2.36, 0.06), (2.9, 0.14, 0.18), "tabua_escura", chanfro=0.02)
    # porta, com travessas e ferragem
    for i in range(4):
        p.caixa((-0.62 + 0.19 * i, 0.98, 0.07), (0.18, 1.66, 0.05), "tabua_escura" if i % 2 else "tabua", ao_longo="y", chanfro=0.01)
    for y in (0.42, 1.55):
        p.caixa((-0.335, y, 0.11), (0.74, 0.13, 0.04), "tabua_escura", chanfro=0.012)
    p.caixa((-0.335, 0.985, 0.105), (1.18, 0.11, 0.03), "tabua_escura", rot=1.0, chanfro=0.012)
    for cx in (-0.79, 0.12):
        p.caixa((cx, 0.98, 0.09), (0.10, 1.80, 0.10), "tabua_clara", ao_longo="y", chanfro=0.015)
    p.caixa((-0.335, 1.92, 0.09), (1.06, 0.12, 0.12), "tabua_clara", chanfro=0.015)
    p.tubo([(-0.02, 0.92, 0.13), (-0.02, 1.08, 0.13)], [0.014, 0.014], "ferro", 6)
    # janela acesa
    p.caixa((0.78, 1.45, 0.05), (0.52, 0.52, 0.03), "luz")
    for a, b, l, h in ((0.78, 1.74, 0.70, 0.09), (0.78, 1.16, 0.74, 0.10), (0.49, 1.45, 0.08, 0.60), (1.07, 1.45, 0.08, 0.60), (0.78, 1.45, 0.03, 0.54), (0.78, 1.45, 0.54, 0.03)):
        p.caixa((a, b, 0.09), (l, h, 0.08), "tabua_clara", ao_longo="x" if l > h else "y", chanfro=0.01)
    # telhado: fiadas de tabuinhas, a de baixo por fora
    for f in range(6):
        y, z = 2.40 + 0.135 * f, 0.62 - 0.20 * f
        x = -1.72 + (0.05 if f % 2 else 0)
        while x < 1.70:
            l = min(r.uniform(0.12, 0.21), 1.75 - x)
            p.caixa((x + l / 2, y + r.uniform(-0.012, 0.012), z), (l - 0.010, 0.27, 0.035), r.choice(["tabua_escura", "tabua_escura", "tabua"]), ao_longo="y", giro_x=-0.95, chanfro=0.008)
            x += l
    p.caixa((0, 3.17, -0.40), (3.56, 0.10, 0.16), "tabua", chanfro=0.02)
    for cx in (-1.55, 1.55):
        p.caixa((cx, 2.15, 0.30), (0.08, 0.72, 0.08), "tabua_escura", ao_longo="y", rot=0, giro_x=0.75, chanfro=0.01)
    # lampião, barril, caixotes e rede
    p.tubo([(0.32, 2.12, 0.16), (0.32, 2.12, 0.34)], [0.012, 0.012], "ferro", 5)
    p.tubo([(0.32, 1.86, 0.34), (0.32, 2.00, 0.34)], [0.055, 0.05], "luz", 8)
    p.tubo([(0.32, 2.00, 0.34), (0.32, 2.09, 0.34)], [0.075, 0.012], "ferro", 8)
    p.tubo([(0.32, 1.83, 0.34), (0.32, 1.86, 0.34)], [0.065, 0.065], "ferro", 8)
    barril(p, 1.72, 0.0, 0.25, 0.30, 0.86)
    p.caixa((-1.78, 0.24, 0.20), (0.56, 0.48, 0.45), "tabua_clara", chanfro=0.015)
    for y in (0.05, 0.43):
        p.caixa((-1.78, y, 0.44), (0.58, 0.09, 0.03), "tabua", chanfro=0.008)
    p.caixa((-1.72, 0.66, 0.18), (0.42, 0.36, 0.38), "tabua", rot=0.05, chanfro=0.015)
    p.tubo([(1.28, 0.02, 0.42), (1.16, 1.0, 0.28), (1.02, 2.0, 0.14)], [0.022, 0.020, 0.018], "tabua_clara", 6)
    p.caixa((1.30, 0.16, 0.44), (0.15, 0.44, 0.03), "tabua_clara", ao_longo="y", rot=0.12, chanfro=0.01)
    return p


def barril(p, x, y, z, r, h):
    n = 14
    perfil = [(0, 0.84), (0.12, 0.92), (0.5, 1.0), (0.88, 0.92), (1, 0.84)]
    for a, b in zip(perfil, perfil[1:]):
        for k in range(n):
            t0, t1 = k / n * math.tau, (k + 1) / n * math.tau
            P = lambda t, q: Vector((x + math.cos(t) * r * q[1], y + q[0] * h, z + math.sin(t) * r * q[1]))
            o = k * 0.37
            p.face([P(t0, a), P(t0, b), P(t1, b), P(t1, a)], [(a[0] * h * 0.6 + o, 0), (b[0] * h * 0.6 + o, 0), (b[0] * h * 0.6 + o, 0.08), (a[0] * h * 0.6 + o, 0.08)], "tabua")
    for q, f in ((0.10, 0.93), (0.36, 1.0), (0.64, 1.0), (0.90, 0.93)):
        p.tubo([(x, y + q * h - 0.022, z), (x, y + q * h + 0.022, z)], [r * f + 0.008] * 2, "ferro", 14)
    p.tubo([(x, y + h - 0.02, z), (x, y + h - 0.019, z)], [r * 0.8] * 2, "tabua_escura", 14, tampa=True)


def farol():
    p = Peca("farol")
    R = lambda y: 1.20 - 0.40 * (y / 7.9) ** 0.8
    # base de pedra
    r = random.Random(8)
    for f in range(3):
        y, raio, n = 0.17 + 0.32 * f, R(0.3 * f) + 0.16 - 0.04 * f, 15
        for k in range(n):
            t = (k + (0.5 if f % 2 else 0)) / n * math.tau
            if math.sin(t) < -0.4:
                continue
            l = math.tau * raio / n * 0.97
            M = Matrix.Rotation(-t + math.pi / 2, 4, "Y")
            q = Peca("t")
            q.caixa((0, y, raio - 0.1), (l, 0.31, 0.22 + r.uniform(-0.02, 0.02)), "rocha", chanfro=0.03, sem=r)
            for F, uv in zip(q.f, q.uv):
                p.face([M @ Vector(q.v[i]) for i in F], uv, "rocha")
    ys = [0.9, 1.05, 2.15, 2.2, 3.85, 3.9, 4.95, 5.0, 6.65, 6.7, 7.75, 7.9]
    for a, b in zip(ys, ys[1:]):
        meio = (a + b) / 2
        cor = "reboco_vermelho" if (1.05 < meio < 2.15 or 3.9 < meio < 4.95 or 6.7 < meio < 7.75) else "reboco"
        p.tubo([(0, a, 0), (0, b, 0)], [R(a), R(b)], cor, 32, esc=0.45)
    # porta e janelas
    p.caixa((-0.35, 0.98, R(1) + 0.02), (0.74, 1.70, 0.12), "tabua_escura", ao_longo="y", chanfro=0.02)
    for cx in (-0.76, 0.06):
        p.caixa((cx, 0.98, R(1) + 0.06), (0.12, 1.86, 0.14), "rocha", chanfro=0.02)
    p.caixa((-0.35, 1.95, R(1) + 0.06), (0.98, 0.18, 0.16), "rocha", chanfro=0.02)
    for x, y in ((0.12, 3.05), (-0.10, 5.80)):
        z = R(y) - 0.01
        p.caixa((x, y, z), (0.34, 0.62, 0.06), "luz")
        for a, b, l, h in ((0, 0.36, 0.52, 0.11), (0, -0.36, 0.54, 0.12), (-0.21, 0, 0.10, 0.62), (0.21, 0, 0.10, 0.62), (0, 0, 0.03, 0.62), (0, 0, 0.36, 0.03)):
            p.caixa((x + a, y + b, z + 0.03), (l, h, 0.10), "rocha" if max(l, h) > 0.4 and min(l, h) > 0.05 else "ferro", chanfro=0.012)
    # galeria, lanterna e cúpula
    p.tubo([(0, 7.72, 0), (0, 7.95, 0), (0, 8.02, 0), (0, 8.03, 0)], [0.84, 1.20, 1.22, 0.7], "rocha", 32)
    for k in range(20):
        t = k / 20 * math.tau
        x, z = math.cos(t) * 1.15, math.sin(t) * 1.15
        p.tubo([(x, 8.0, z), (x, 8.48, z)], [0.014, 0.014], "ferro", 5)
    for y in (8.24, 8.48):
        volta = [(math.cos(k / 32 * math.tau) * 1.15, y, math.sin(k / 32 * math.tau) * 1.15) for k in range(33)]
        p.tubo(volta, [0.017] * 33, "ferro", 5)
    p.tubo([(0, 8.0, 0), (0, 8.22, 0)], [0.74, 0.74], "reboco", 24)
    p.tubo([(0, 8.22, 0), (0, 9.12, 0)], [0.60, 0.60], "luz", 24)
    for k in range(12):
        t = k / 12 * math.tau
        x, z = math.cos(t) * 0.68, math.sin(t) * 0.68
        p.tubo([(x, 8.2, z), (x, 9.14, z)], [0.022, 0.022], "ferro", 5)
    p.tubo([(0, 9.08, 0), (0, 9.16, 0), (0, 9.45, 0), (0, 9.75, 0), (0, 9.95, 0)], [0.86, 0.86, 0.66, 0.32, 0.05], "telhado_ferro", 24)
    p.tubo([(0, 9.92, 0), (0, 10.05, 0), (0, 10.12, 0), (0, 10.5, 0)], [0.05, 0.10, 0.03, 0.008], "ferro", 10)
    return p


def barco():
    p = Peca("barco")
    n, fi = 22, 6
    L = 1.9

    def casco(t, f, lado):
        """t -1..1 da popa à proa; f 0 (quilha) a 1 (borda)."""
        larg = 0.62 * (1 - max(0, t) ** 2.4) * (1 - 0.35 * max(0, -t) ** 3)
        borda = 0.72 + 0.34 * max(0, t) ** 2.2 + 0.12 * max(0, -t) ** 2
        fundo = 0.05 + 0.30 * max(0, t) ** 4 + 0.10 * max(0, -t) ** 5
        x = t * L * (0.90 + 0.10 * f) + 0.10 * f * max(0, t)
        return Vector((x, fundo + (borda - fundo) * f**1.1, lado * larg * math.sin(min(1, f * 1.15) * math.pi / 2) ** 0.8))

    for lado in (1, -1):
        for j in range(fi):
            f0, f1 = j / fi, (j + 1) / fi + 0.012
            m = "casco" if j < 5 else "tabua_clara"
            for i in range(n):
                t0, t1 = -1 + 2 * i / n, -1 + 2 * (i + 1) / n
                d = Vector((0, 0, lado * 0.018))
                a, b, c, e = casco(t0, f0, lado) + d, casco(t1, f0, lado) + d, casco(t1, f1, lado), casco(t0, f1, lado)
                uv = [(t0 * 1.1 + j * 0.31, 0.10 * j), (t1 * 1.1 + j * 0.31, 0.10 * j), (t1 * 1.1 + j * 0.31, 0.10 * j + 0.09), (t0 * 1.1 + j * 0.31, 0.10 * j + 0.09)]
                p.face([a, b, c, e] if lado > 0 else [b, a, e, c], uv if lado > 0 else [uv[1], uv[0], uv[3], uv[2]], m, True)
                p.face([b, a, e, c] if lado > 0 else [a, b, c, e], uv, "tabua_escura", True)
        p.tubo([casco(-1 + 2 * i / n, 1, lado) for i in range(n + 1)], [0.035] * (n + 1), "tabua_escura", 6)
    p.caixa((-1.83, 0.52, 0), (0.06, 0.62, 0.72), "tabua_escura", chanfro=0.01)
    p.tubo([casco(1, k / 6, 1) * 1.0 + Vector((0.02, 0, 0)) for k in range(7)], [0.045] * 7, "tabua_escura", 6)
    p.tubo([(-1.7, 0.10, 0), (0, 0.02, 0), (1.2, 0.09, 0), (1.72, 0.33, 0)], [0.05, 0.06, 0.05, 0.04], "tabua_escura", 6)
    # leme, bancos, mastro, retranca
    p.caixa((-1.96, 0.42, 0), (0.22, 0.72, 0.05), "tabua", ao_longo="y", chanfro=0.02)
    for x in (-0.9, 0.05, 0.85):
        p.caixa((x, 0.60, 0), (0.24, 0.04, 1.0), "tabua")
    p.tubo([(0.32, 0.1, 0), (0.32, 2.2, 0), (0.30, 4.0, 0)], [0.055, 0.048, 0.028], "tabua_clara", 8)
    p.tubo([(0.30, 1.18, 0), (-1.65, 1.30, 0.10)], [0.036, 0.028], "tabua_clara", 6)
    # vela latina com barriga de vento, dos dois lados
    na, nb = 10, 12
    A, B, C = Vector((0.24, 1.26, 0)), Vector((0.26, 3.82, 0)), Vector((-1.58, 1.37, 0.10))

    def v(i, j):
        a, b = i / na, j / nb
        q = A.lerp(B, b).lerp(C.lerp(B, b), a)
        return q + Vector((0.06 * math.sin(b * math.pi) * a, 0, 0.34 * math.sin(a * math.pi) * math.sin(min(1, b * 1.15) * math.pi)))

    for i in range(na):
        for j in range(nb):
            q = [v(i, j), v(i, j + 1), v(i + 1, j + 1), v(i + 1, j)]
            uv = [(w.x * 0.45, w.y * 0.45) for w in q]
            p.face(q, uv, "vela", True)
            p.face(list(reversed(q)), list(reversed(uv)), "vela", True)
    # costuras da vela, estais e âncora
    for k in range(1, 5):
        j = k / 5
        p.tubo([v(i, nb * j) + Vector((0, 0, 0.004)) for i in range(na + 1)], [0.006] * (na + 1), "corda", 4)
    for a, b in (((0.30, 3.95, 0), (1.95, 1.08, 0)), ((0.30, 3.95, 0), (-1.85, 0.86, 0)), ((0.30, 3.9, 0), (0.0, 0.76, 0.58))):
        p.tubo([a, b], [0.009, 0.009], "corda", 4)
    return p


def arvore(nome, s, alt):
    p, r = Peca(nome), random.Random(s)
    pontas = []

    def ramo(o, d, comp, raio, nivel):
        pts, raios, q = [o], [raio], o
        n = 5 if nivel == 0 else 4
        for i in range(n):
            d = (d + Vector((r.uniform(-1, 1), r.uniform(-0.3, 0.6), r.uniform(-0.6, 0.6))) * (0.10 if nivel == 0 else 0.22)).normalized()
            q = q + d * comp / n
            pts.append(q)
            raios.append(raio * (1 - (0.45 if nivel == 0 else 0.7) * (i + 1) / n))
        if nivel == 0:
            raios[0] *= 1.45
        p.tubo(pts, raios, "casca", 9 - 2 * nivel, esc=1.1)
        if nivel >= 2:
            pontas.extend(pts[2:])
            return
        for k in range(6 if nivel == 0 else 4):
            i = (len(pts) - 1) if k < 2 else r.randint(3 if nivel == 0 else 1, len(pts) - 1)
            a = (k / 6 + r.uniform(-0.08, 0.08)) * math.tau
            e = Vector((math.cos(a), r.uniform(0.15, 0.75), math.sin(a) * 0.6)).normalized()
            ramo(pts[i], (e + d * 0.45).normalized(), comp * r.uniform(0.46, 0.66), raios[i] * 0.72, nivel + 1)

    ramo(Vector((0, -0.05, 0)), Vector((r.uniform(-0.12, 0.12), 1, 0)), alt * 0.55, 0.15, 0)
    r.shuffle(pontas)
    for q in (pontas * 4)[:480]:
        l = r.uniform(0.55, 0.90)
        p.cartao(q + Vector((r.gauss(0, 0.20), r.gauss(0.06, 0.17), r.gauss(0, 0.16))), l, l, "folhas", r.uniform(0, 6.28), r.uniform(-0.6, 0.6), r.uniform(-0.7, 0.7))
    return p


def morros(nome, mat, larg, base, topos, semente, copas, passo, esc):
    """Faixa com a crista irregular (e copas de árvore, nas de perto), 0 = pé da faixa."""
    p = Peca(nome)
    n = int(larg / passo)
    def h(x):
        y = base
        for cx, a, l in topos:
            y = max(y, a * math.exp(-(((x - cx) / l) ** 2)))
        y += 0.10 * y * noise.fractal(Vector((x * 0.10, semente, 0)), 1.0, 2.0, 5)
        if copas:
            c = noise.noise(Vector((x * 2.1, semente + 9, 0)))
            y += copas * (0.5 + abs(c) + 0.5 * abs(noise.noise(Vector((x * 5.3, semente + 4, 0)))))
        return y
    for i in range(n):
        x0, x1 = -larg / 2 + i * passo, -larg / 2 + (i + 1) * passo
        a, b = h(x0), h(x1)
        k = 5
        for j in range(k):
            f0, f1 = j / k, (j + 1) / k
            q = [Vector((x0, a * f0, 1.5 * (1 - f0))), Vector((x1, b * f0, 1.5 * (1 - f0))), Vector((x1, b * f1, 1.5 * (1 - f1))), Vector((x0, a * f1, 1.5 * (1 - f1)))]
            p.face(q, [(w.x * esc, w.y * esc * 1.3) for w in q], mat, True)
    return p


def frente(nome, larg, fundo, corpo, capa, semente, esp=0.16):
    """Frente do chão: parede com relevo de `larg` por `fundo`, e a capa fina por cima, rente a y = 0."""
    p = Peca(nome)
    nx, ny = int(larg / 0.35), int(fundo / 0.35)

    def q(i, j):
        x, y = -larg / 2 + larg * i / nx, -fundo * j / ny
        borda = min(1, min(i, nx - i) / 2)
        w = Vector((x * 0.55, y * 0.9, semente))
        z = 0.20 * noise.fractal(w, 1.0, 2.0, 4) + 0.10 * abs(noise.noise(w * 2.7))
        return Vector((x, y, 0.27 + max(-0.02, z) * (0.35 + 0.65 * min(1, -y)) * borda))

    for i in range(nx):
        for j in range(ny):
            f = [q(i, j + 1), q(i + 1, j + 1), q(i + 1, j), q(i, j)]
            p.face(f, [(w.x * 0.10, 1 + w.y / fundo) for w in f], corpo, True)
    r = random.Random(semente)
    for _ in range(int(larg * 1.3)):
        t = r.uniform(0.10, 0.34) * (1.5 if corpo == "rochedo" else 1)
        pedra(p, Vector((r.uniform(-larg / 2 + 0.6, larg / 2 - 0.6), -0.5 - r.random() ** 1.5 * 6, 0.22)), t, semente + _, 0.45)
    n = int(larg / 0.12)
    beira = lambda x: -esp * (0.55 + 0.9 * abs(noise.fractal(Vector((x * 1.6, semente + 3, 0)), 1.0, 2.0, 3)))
    for i in range(n):
        x0, x1 = -larg / 2 + larg * i / n, -larg / 2 + larg * (i + 1) / n
        a, b = beira(x0), beira(x1)
        f = [Vector((x0, a, 0.36)), Vector((x1, b, 0.36)), Vector((x1, -0.01, 0.42)), Vector((x0, -0.01, 0.42))]
        p.face(f, [(w.x * 0.5, w.y * 0.5) for w in f], capa, True)
        f = [Vector((x0, -0.01, 0.42)), Vector((x1, -0.01, 0.42)), Vector((x1, -0.002, -0.45)), Vector((x0, -0.002, -0.45))]
        p.face(f, [(w.x * 0.5, w.z * 0.5) for w in f], capa, True)
    return p


def parede():
    """Fundo de pedra do poço e do fosso, na sombra."""
    p = Peca("parede_buraco")
    q = lambda i, j: Vector((-2.3 + 4.6 * i / 16, -9 * j / 30, 0.25 * noise.fractal(Vector((i * 0.35, j * 0.35, 5)), 1.0, 2.0, 4)))
    for i in range(16):
        for j in range(30):
            f = [q(i, j + 1), q(i + 1, j + 1), q(i + 1, j), q(i, j)]
            p.face(f, [(w.x * 0.12, 0.82 + w.y / 14) for w in f], "rochedo_sombra", True)
    return p


def mar():
    p = Peca("mar")
    for i in range(20):
        for y0, y1, z0, z1 in ((-12, -3, 3, 1), (-3, 0.35, 1, 0)):
            x0, x1 = -100 + 10 * i, -90 + 10 * i
            f = [Vector((x0, y0, z0)), Vector((x1, y0, z0)), Vector((x1, y1, z1)), Vector((x0, y1, z1))]
            p.face(f, [(w.x * 0.05, w.y * 0.10) for w in f], "agua_funda" if y0 < -5 else "agua")
    return p


def moitas(nome, larg, quantas, semente):
    """Tufos de capim atrás do caminho e alguns baixos à frente."""
    p, r = Peca(nome), random.Random(semente)
    for i in range(quantas):
        x = r.uniform(-larg / 2 + 0.3, larg / 2 - 0.3)
        tras = r.random() < 0.75
        a = r.uniform(0.22, 0.55) if tras else r.uniform(0.09, 0.15)
        p.cartao((x, a / 2 - 0.02, r.uniform(-1.0, -0.42) if tras else 0.44), a * r.uniform(1.1, 1.7), a, "capim")
    return p


def pedra(p, c, t, s, achata=1.0):
    lat, lon = 7, 11

    def P(i, j):
        a, b = i / lat * math.pi, j / lon * math.tau
        v = Vector((math.cos(b) * math.sin(a), math.cos(a), math.sin(b) * math.sin(a)))
        k = 1 + 0.38 * noise.fractal(v * 1.5 + Vector((s * 3.7, s, 0)), 1.0, 2.0, 3)
        return c + Vector((v.x * t * k, v.y * t * 0.72 * k, v.z * t * k * achata))

    for i in range(lat):
        for j in range(lon):
            if P(i, j).z < c.z - t * achata * 0.5 and achata < 1:
                continue
            f = [P(i, j), P(i, j + 1), P(i + 1, j + 1), P(i + 1, j)]
            p.face(f, [(w.x * 0.7, w.y * 0.7 + w.z * 0.4) for w in f], "rocha", True)


def pedras(nome, semente):
    p = Peca(nome)
    for i, (x, t) in enumerate(((0, 0.42), (0.55, 0.26), (-0.48, 0.20))):
        pedra(p, Vector((x, t * 0.25, 0)), t, semente + i)
    return p


bpy.ops.wm.read_factory_settings(use_empty=True)
cria_materiais()
PECAS = {
    "barracao": barracao, "farol": farol, "barco": barco,
    "arvore_a": lambda: arvore("arvore_a", 5, 4.2), "arvore_b": lambda: arvore("arvore_b", 12, 3.7), "arvore_c": lambda: arvore("arvore_c", 27, 3.3),
    "morros_longe": lambda: morros("morros_longe", "morro_longe", 130, 1.2, [(-34, 5.5, 13), (-10, 3.8, 9), (14, 7.2, 14), (42, 4.8, 12)], 3, 0.05, 0.25, 0.10),
    "morros_meio": lambda: morros("morros_meio", "morro_meio", 120, 0.9, [(-24, 3.6, 10), (3, 2.7, 8), (33, 3.9, 10)], 17, 0.14, 0.16, 0.16),
    "morros_perto": lambda: morros("morros_perto", "morro_perto", 110, 0.5, [(-38, 1.9, 8), (-13, 1.3, 7), (22, 1.7, 9), (45, 2.0, 8)], 29, 0.40, 0.10, 0.28),
    "frente_oeste": lambda: frente("frente_oeste", 38, 14, "barranco", "areia", 2), "frente_meio": lambda: frente("frente_meio", 14, 14, "rochedo", "mato", 7),
    "frente_leste": lambda: frente("frente_leste", 22, 14, "rochedo", "mato", 13),
    "moitas_oeste": lambda: moitas("moitas_oeste", 30, 34, 4), "moitas_meio": lambda: moitas("moitas_meio", 13, 40, 5), "moitas_leste": lambda: moitas("moitas_leste", 21, 60, 6),
    "parede_buraco": parede, "mar": mar,
    "pedras": lambda: pedras("pedras", 3),
}
for nome in PECAS:
    PECAS[nome]().grava()
shutil.rmtree(FONTE)
print("FIM CENARIO")
