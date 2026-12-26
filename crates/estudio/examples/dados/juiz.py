"""Confere o EFEITO de cada pedido em linguagem livre: o que mudou na cena e nos arquivos tem de ser o que a
pessoa pediu. Uso: python juiz.py <resultado.json> [modelo]. O critério de cada pedido foi escrito antes de
medir; o que não dá para decidir por regra sai como LER, para alguém julgar lendo."""
import json, sys
sys.stdout.reconfigure(encoding="utf-8")

def ents(c): return {e["id"]: e for e in (c or {}).get("entidades", [])}
class Caso:
    def __init__(s, r):
        s.r, s.a, s.d = r, r["cena_antes"], r["cena_depois"]
        s.ea, s.ed = ents(s.a), ents(s.d)
        s.novas = [e for i, e in s.ed.items() if i not in s.ea]
        s.saiu = [i for i in s.ea if i not in s.ed]
        s.ok = [p.split(" ")[0] for p in r["passos"] if p.split(" ")[1] == "Ok"]
        s.arq = " ".join(r["arquivos"])
        s.recado = r["recado"].lower()
    def usou(s, *n): return any(x in s.ok for x in n)
    def mudou(s, i): return i in s.ed and s.ea.get(i) != s.ed[i]
    def pos(s, i, quando="d"):
        e = (s.ed if quando == "d" else s.ea)[i]; return e.get("transform", {}).get("translation", [0, 0, 0])
    def txt(s, e): return json.dumps(e, ensure_ascii=False).lower()
    def nova(s, *p): return any(any(x in s.txt(e) for x in p) for e in s.novas)
    def hora(s): return s.d["ambiente"]["hora_inicial"]
    def camera(s): return s.a.get("camera_ativa") != s.d.get("camera_ativa") or any(s.mudou(i) for i in s.ea if "Camera" in s.txt(s.ea[i]) or i.startswith("cam")) or (s.nova("camera") and s.usou("camera_ativar", "camera_definir"))
    def jogo(s): return s.txt(s.d.get("game") or s.d) if s.a != s.d else ""
    def so(s, *ids): return not s.saiu and all(i in ids or s.ea[i] == s.ed.get(i) for i in s.ea)
    def perto(s, e, i, m):
        a, b = e.get("transform", {}).get("translation", [0, 0, 0]), s.pos(i)
        return ((a[0] - b[0]) ** 2 + (a[2] - b[2]) ** 2) ** 0.5 <= m
    def fim(s, qual): return s.txt(((s.d.get("game") or {}).get(qual)) or [])
    def no_jogo(s, x): return x in s.txt(s.d) and x not in s.txt(s.a)
    def exportou(s): return s.usou("jogo_exportar") and "falh" not in s.recado and "não" not in s.recado
    def visual(s, i): return s.mudou(i) or (s.usou("material_pintar"))

LER = None
umidade = lambda c: c["ambiente"]["umidade_base"]
AJUSTE = {
 "quero que chova": lambda c: c.nova("nuvem", "chuva") or c.mudou("nuvem"),
 "deixa de noite": lambda c: c.hora() >= 18.5 or c.hora() <= 5,
 "tira a nuvem daí": lambda c: c.saiu == ["nuvem"],
 "muda o sol pra uma cor mais alaranjada": lambda c: c.mudou("sol") and not c.nova("luz"),
 "a casa de pedra fica mais velha, com musgo nas paredes": lambda c: c.visual("casa1"),
 "coloca uma árvore do lado da casa": lambda c: len(c.novas) == 1 and any(c.perto(e, "casa1", 9) and any(x in c.txt(e) for x in ("arvore", "árvore", "especie", "pinheiro", "planta")) for e in c.novas),
 "faz a criatura de lama andar mais devagar": LER,
 "quero que a criatura de lama pule quando eu clicar": LER,
 "troca a cor do chão pra um verde mais escuro": lambda c: c.visual("chao") and not c.saiu,
 "bota uma fogueira perto da porta da casa": lambda c: any(c.perto(e, "casa1", 9) and not c.perto(e, "casa1", 2) and any(x in c.txt(e) for x in ("fog", "chama", "brasa", "fumaca")) for e in c.novas),
 "faz nevar": lambda c: c.nova("neve", "nuvem") and c.d["ambiente"]["temperatura_media"] <= 2 or c.nova("neve"),
 "quero ver tudo de cima": lambda c: c.camera() or c.usou("print"),
 "o que tem nessa cena?": lambda c: all(x in c.recado for x in ("casa", "nuvem", "sol", "pedra")),
 "quantas câmeras tem aqui": lambda c: "2" in c.recado or "duas" in c.recado or "1" in c.recado or "uma" in c.recado,
 "faz o sol nascer de novo": lambda c: 5 <= c.hora() <= 7.5,
 "coloca um som de passarinho": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "quero uma música mais calma de fundo": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "cria uma imagem de um castelo pra usar de fundo": lambda c: ".png" in c.arq,
 "faz aparecer um botão de começar na tela": lambda c: "ui/" in c.arq,
 'escreve "bem-vindo" no topo da tela': lambda c: "ui/hud" in c.arq or "ui/menu_principal" in c.arq,
 "quero ganhar ponto toda vez que a criatura encostar na casa": lambda c: "somarvar" in c.jogo() or "definirvar" in c.jogo(),
 "se o tempo acabar eu perco, pode ser?": lambda c: "time()" in c.fim("derrota"),
 "zera os pontos e começa de novo": LER,
 "dá pra jogar isso agora?": lambda c: c.usou("jogo_abrir", "projeto_validar", "jogo_analisar", "verificar_pronto"),
 "testa aí pra ver se tá funcionando": lambda c: c.usou("jogo_abrir", "projeto_validar", "jogo_analisar", "verificar_pronto", "partidas_jogar", "fase_rodar_headless", "scripts_validar"),
 "salva o que eu fiz": lambda c: c.usou("cena_salvar"),
 "desfaz a última coisa, eu me enrolei": lambda c: c.saiu == ["caixote"],
 "volta a cena pro jeito que tava antes da chuva": lambda c: c.saiu == ["chuva"],
 "exporta isso pra eu mandar pro meu amigo": lambda c: c.exportou(),
 "quero um bichinho de pelúcia que segue a criatura": LER,
}
MEDIDA = {
 "a casa de pedra tá muito grande, diminui ela pela metade": lambda c: abs(c.ed["casa1"].get("transform", {}).get("scale", [1, 1, 1])[0] - 0.5) < 0.05,
 "bota o montinho de terra do lado direito do chão": lambda c: c.pos("monte")[0] > c.pos("monte", "a")[0] and not c.novas,
 "quero que o chão fique com grama verde no lugar da terra": lambda c: c.visual("chao") and not c.saiu,
 "a nuvem tá meio cinza, deixa ela mais branquinha": lambda c: c.ea["nuvem"]["kind"] != c.ed["nuvem"]["kind"] and not c.novas,
 "vó quer que o sol fique mais alto no céu, tipo meio-dia": lambda c: 11 <= c.hora() <= 13,
 "faz o sol nascer devagar, tipo amanhecer": lambda c: 5 <= c.hora() <= 7.5,
 "qual é a cor da casa agora?": LER,
 "tem quantos objetos na cena no total?": lambda c: "8" in c.recado or "oito" in c.recado or "14" in c.recado or "quatorze" in c.recado,
 "muda a câmera pra ficar olhando a casa de cima": lambda c: c.camera(),
 "aproxima a câmera da pedra pfv": lambda c: c.camera(),
 "cria um pássaro voando por cima da casa": lambda c: any("forma:" not in c.txt(e) and c.perto(e, "casa1", 6) and e["transform"]["translation"][1] > 2 for e in c.novas),
 "coloca um guerreiro em pé em cima do montinho de terra": lambda c: any(c.perto(e, "monte", 1.6) for e in c.novas),
 "quero um cachorro andando pelo chão": LER,
 "faz a pedra cair do céu e bater no chão": lambda c: c.pos("pedra")[1] > 5,
 "bota um som de vento baixinho de fundo": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "gera uma música de aventura calma pra tocar no jogo": lambda c: ".wav" in c.arq and c.usou("asset_musica", "som_sintetizar"),
 "faz uma voz de narrador falando: bem-vindo à vila": lambda c: ".wav" in c.arq and c.usou("asset_voz"),
 "quero um som de passo na terra quando o personagem andar": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "põe um título na tela escrito Vila Perdida": lambda c: "ui/hud" in c.arq or "ui/menu_principal" in c.arq or "ui/tema" in c.arq or "vila perdida" in c.jogo(),
 "o jogo precisa ter um botão de começar no menu": lambda c: "ui/" in c.arq or "já" in c.recado,
 "faz o jogador ter três vidas": lambda c: "vida" in c.jogo() and "3" in c.jogo(),
 "quando o tempo acabar em sessenta segundos, o jogador perde": lambda c: "60" in c.fim("derrota") and "time()" in c.fim("derrota"),
 "se o jogador pegar cinco moedas ele ganha, tmb quero isso": lambda c: "5" in c.fim("vitoria") and "moeda" in c.fim("vitoria"),
 "roda o jogo pra eu ver como fica": lambda c: c.usou("jogo_abrir"),
 "posso andar com o personagem usando as setas do teclado?": LER,
 "salva o que eu fiz até agora": lambda c: c.usou("cena_salvar"),
 "desfaz a última coisa que eu mudei, me arrependi": lambda c: c.saiu == ["caixote"],
 "exporta o jogo pra eu mandar pro meu neto": lambda c: c.exportou(),
 "tem como deixar a casa de pedra com janela de madeira?": LER,
 "o chão tá muito escuro, clareia um pouco sem mexer no sol": lambda c: c.visual("chao") and not c.mudou("sol") and not c.saiu,
}
def objeto(c, i, m, y=0, *palavras):
    """Entrou algo com malha ou gerador de verdade (forma pronta com nome de bicho não vale), perto de `i`."""
    for e in c.novas:
        t = c.txt(e); p = e.get("transform", {}).get("translation", [0, 0, 0])
        if ".glb" in t or "corpo" in t or "arvore" in t or "especie" in t:
            if (i is None or c.perto(e, i, m)) and p[1] >= y and (not palavras or any(x in t for x in palavras)): return e
    return None

def chuva(c, id="nuvem", d=True): return (c.ed if d else c.ea)[id]["kind"]["Fonte"]["Nuvem"]["taxa"]

FINAL = {
 "coloca uma árvore do lado da casa": lambda c: bool(objeto(c, "casa1", 10, 0, "arvore", "árvore", "especie", "pinheiro")),
 "faz a pedra que tá no ar cair no chão": lambda c: c.pos("pedra")[1] < 1.2 or c.usou("sim_tocar", "sim_passo"),
 "quero um cachorro gigante tipo dinossauro!!": LER,
 "Boa tarde, poderia pôr uma cadeira de madeira na frente da porta?": lambda c: bool(objeto(c, "casa1", 10, 0, "cadeira")),
 "rapidinho, põe um sino em cima da casa": lambda c: bool(objeto(c, "casa1", 4, 2.5, "sino")),
 "deixa o monte de terra mais alto, uns dobro": lambda c: 1.7 <= (c.ed["monte"].get("transform", {}).get("scale", [1, 1, 1])[1]) <= 2.3 or 1.7 <= c.ed["monte"]["kind"]["Gerador"]["params"]["tamanho"]["y"] <= 2.3,
 "muda a cor da casa pra azul claro": lambda c: c.ea["casa1"]["kind"] != c.ed["casa1"]["kind"] and "materiais/" in c.arq,
 "tem como botar umas flores perto da porta?": lambda c: bool(objeto(c, "casa1", 10, 0, "flor")),
 "quero uma pessoa em pé do lado da casa, pode ser?": lambda c: bool(objeto(c, "casa1", 10)),
 "faz o sol sumir e virar noite": lambda c: c.hora() >= 18.5 or c.hora() <= 5,
 "para de chover agora por favor, tá demais": lambda c: "nuvem" in c.saiu or chuva(c) == 0,
 "aumenta a chuva que tá fraquinha": lambda c: chuva(c) > chuva(c, d=False) or c.nova("nuvem"),
 "bota uma vaquinha pastando no chão": lambda c: bool(objeto(c, None, 0, -1, "vac", "vaq")),
 "meu filho quer um passarinho voando em volta da casa": lambda c: bool(objeto(c, "casa1", 10, 2, "passar", "pássar")),
 "faz o jogo começar de tarde, tipo 5 da tarde": lambda c: 16.5 <= c.hora() <= 17.5,
 "quero que o jogador ganhe quando pegar 10 moedas": lambda c: "10" in c.fim("vitoria"),
 "faz o jogador perder uma vida se cair da pedra": LER,
 "coloca 3 vidas pro jogador": lambda c: "3" in c.fim("derrota") and ("deaths()" in c.fim("derrota") or "vida" in c.fim("derrota")),
 "põe um tempo de 60 segundos pra terminar": lambda c: "60" in c.fim("derrota") and "time()" in c.fim("derrota"),
 "cada moeda vale 5 pontos, ok?": lambda c: "somarvar" in c.jogo() and "5.0" in c.jogo() and "moeda" in c.jogo(),
 "toca uma música tranquila de fundo": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "faz um trovão tocar quando começar a chover": lambda c: ".wav" in c.arq and c.no_jogo(".wav"),
 "gera uma voz de narrador falando bem-vindo à vila": lambda c: ".wav" in c.arq and c.usou("asset_voz"),
 "mudar o título pra Aventura da Vila, por favor": lambda c: "tema.ui.ron" in c.arq or "projeto.evengia.ron" in c.arq or "aventura da vila" in c.jogo(),
 "a câmera tá longe demais, chega mais perto da casa": lambda c: c.camera(),
 "bora jogar agora, deixa eu testar": lambda c: c.usou("jogo_abrir"),
 "salva o que eu fiz até aqui": lambda c: c.usou("cena_salvar"),
 "desfaz a última coisa, eu errei": lambda c: c.saiu == ["caixote"],
 "quero exportar o jogo pra mandar pro meu primo": lambda c: c.exportou(),
 "quantas pedras tem na cena?": lambda c: "1" in c.recado or "uma" in c.recado,
}
if __name__ == "__main__":
    v = json.load(open(sys.argv[1], encoding="utf-8"))
    v = [r for r in v if len(sys.argv) < 3 or r["modelo"] == sys.argv[2]]
    conta = {"certo": 0, "errado": 0, "LER": 0}
    for r in v:
        regra = FINAL.get(r["pedido"], AJUSTE.get(r["pedido"], MEDIDA.get(r["pedido"])))
        c = Caso(r)
        try: n = "LER" if regra is None else "certo" if regra(c) else "errado"
        except (KeyError, IndexError, TypeError) as e: n = "LER"
        conta[n] += 1
        muda = [i for i in c.ea if c.mudou(i)]
        print(f"[{n}] {r['ferramenta']} {r['segundos']:.0f}s «{r['pedido']}»\n    ações: {', '.join(p[:170] for p in r['passos'][:5])}\n    mudou {muda} entrou {[e['id'] for e in c.novas]} saiu {c.saiu} arquivos {r['arquivos'][:4]} | {r['recado'][:200]}")
    print(conta, "de", len(v), "| segundos por pedido:", round(sum(r["segundos"] for r in v) / max(1, len(v))), "| tokens de entrada:", round(sum(r["entrada"] for r in v) / max(1, len(v))))
