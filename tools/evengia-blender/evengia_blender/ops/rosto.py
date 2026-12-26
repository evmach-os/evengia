# SPDX-License-Identifier: GPL-3.0-or-later
"""Visemas e expressões como formas (shape keys) da malha."""

from mathutils import Vector

from .. import rosto, util
from ..registro import ErroOperacao, arg, operacao


def _cabeca(o):
    """Índices e posições no mundo dos vértices da cabeça: pelos pesos do osso ou pelo alto da malha."""
    mundo = o.matrix_world
    pontos = [mundo @ v.co for v in o.data.vertices]
    g = o.vertex_groups.get("cabeca")
    if g:
        i = [v.index for v in o.data.vertices if any(x.group == g.index and x.weight > 0.5 for x in v.groups)]
    else:
        lo, hi = min(p.z for p in pontos), max(p.z for p in pontos)
        largura = max(max(p[k] for p in pontos) - min(p[k] for p in pontos) for k in (0, 1))
        # só a cabeça já é mais larga do que alta; num corpo ela é o oitavo de cima
        corte = lo if hi - lo < 1.8 * largura and hi - lo < 0.6 else hi - 0.13 * (hi - lo)
        i = [k for k, p in enumerate(pontos) if p.z >= corte]
    return i, pontos


@operacao(
    "rosto.expressoes",
    "Cria formas de fala e expressão numa malha com rosto, de frente para -y: "
    + ", ".join(rosto.NOMES)
    + ". São aproximadas: confira com render.previa. Faça por último, depois de reduzir e ligar à armadura.",
    objeto=arg("texto", "malha com a cabeça"),
    quais=arg("lista", "formas; vazia = todas", []),
    intensidade=arg("numero", "multiplica os movimentos", 1.0),
    marcos=arg("objeto", "correções: boca, canto.L, canto.R, queixo, olho.L, olho.R... → [x, y, z]", {}),
)
def expressoes(ctx, objeto, quais, intensidade, marcos):
    o = util.objeto(objeto, "MESH")
    nomes = quais or list(rosto.NOMES)
    ruins = [n for n in nomes if n not in rosto.NOMES]
    if ruins:
        raise ErroOperacao("argumento", f"forma desconhecida: {ruins} (há: {', '.join(rosto.NOMES)})")
    if not 0 < intensidade <= 3:
        raise ErroOperacao("argumento", "intensidade precisa ficar entre 0 e 3")
    if any(m.type != "ARMATURE" for m in o.modifiers):
        raise ErroOperacao("malha", "aplique os modificadores antes de criar as expressões")
    indices, pontos = _cabeca(o)
    giro = o.matrix_world.to_3x3().inverted().transposed()
    cabeca = [tuple(pontos[i]) for i in indices]
    normais = [tuple((giro @ o.data.vertices[i].normal).normalized()) for i in indices]
    lugar = {i: k for k, i in enumerate(indices)}
    vizinhos = [[] for _ in indices]
    for e in o.data.edges:
        a, b = (lugar.get(v) for v in e.vertices)
        if a is not None and b is not None:
            vizinhos[a].append(b)
            vizinhos[b].append(a)
    try:
        m = rosto.marcos(cabeca, marcos, normais)
    except ValueError as e:
        raise ErroOperacao("rosto", str(e)) from e
    embaixo = rosto.separar_labios(cabeca, normais, vizinhos, m)
    if o.data.users > 1:
        o.data = o.data.copy()
    if o.data.shape_keys is None:
        o.shape_key_add(name="Basis", from_mix=False)
    chaves = o.data.shape_keys.key_blocks
    volta = o.matrix_world.to_3x3().inverted()
    feitas = {}
    for k, nome in enumerate(nomes):
        yield ctx.passo(k / len(nomes), nome)
        if nome in chaves:
            o.shape_key_remove(chaves[nome])
        forma = o.shape_key_add(name=nome, from_mix=False)
        n = 0
        for j, i in enumerate(indices):
            d = Vector(rosto.deslocamento(nome, cabeca[j], m, embaixo[j])) * intensidade
            if d.length > 1e-6 * m["altura"]:
                forma.data[i].co = o.data.vertices[i].co + volta @ d
                n += 1
        forma.value = 0.0
        feitas[nome] = n
    paradas = [n for n, q in feitas.items() if q == 0]
    if paradas:
        ctx.avisar(f"não mexeram nenhum vértice: {', '.join(paradas)}")
    o.data.update()
    return {"formas": feitas, "marcos": {k: [round(x, 4) for x in v] for k, v in m.items() if k != "altura"}}


@operacao(
    "rosto.pesos",
    "Define o peso das formas na cena, para conferir com render.previa. Zere antes de exportar.",
    objeto=arg("texto", "malha"),
    pesos=arg("objeto", "nome da forma → peso; as que faltarem voltam a zero", {}),
)
def pesos(ctx, objeto, pesos):
    o = util.objeto(objeto, "MESH")
    chaves = o.data.shape_keys
    if chaves is None:
        raise ErroOperacao("malha", f"{objeto} não tem formas")
    blocos = chaves.key_blocks
    for n, p in pesos.items():
        if n not in blocos or blocos[n] == chaves.reference_key:
            raise ErroOperacao("argumento", f"forma não existe: {n}")
        if isinstance(p, bool) or not isinstance(p, (int, float)) or not -1 <= p <= 1:
            raise ErroOperacao("argumento", f"{n}: o peso precisa ficar entre -1 e 1")
    for b in blocos[1:]:
        b.value = float(pesos.get(b.name, 0.0))
    return {"pesos": {b.name: b.value for b in blocos[1:] if b.value}}
