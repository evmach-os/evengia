"""Desenho das pistas: é aqui que se cria ou muda um traçado.

Uma pista é uma lista de cantos `(x, z, raio)` no chão, na ordem da corrida, fechada sozinha (o
último canto liga no primeiro). `raio` arredonda o canto, em metros. A largada fica `largada`
metros depois do começo da reta que sai do primeiro canto.

Depois de mudar, rode `python ferramentas/gerar_pistas.py`: ele confere o traçado com um modelo
simples do carro e reescreve os trechos gerados das cenas.
"""

# Medidas do carro (as mesmas em todas as cenas). O modelo olha para -Z.
CARRO = {
    "massa": 900.0,
    "meia": (0.80, 0.30, 2.00),  # colisor da carroceria
    "centro": (0.0, 0.63, 0.0),
    "rodas": {  # nó do modelo: (x, z); a direita do carro é +X
        "roda_fe": (-0.78, -1.25),
        "roda_fd": (0.78, -1.25),
        "roda_te": (-0.78, 1.20),
        "roda_td": (0.78, 1.20),
    },
    "roda_y": 0.465,  # altura do nó (0,34) + metade do curso da suspensão
    "raio": 0.30,
    "forca_motor": 7000.0,
    "forca_freio": 14000.0,
    # volante todo virado a 15 m/s pede 26 m/s² de lado: cabe na aderência (2,8 x 9,81 = 27), e o carro
    # só derrapa quando se entra rápido demais
    "angulo_max": 23.0,
    "velocidade_max": 28.0,
    "suspensao": 0.25,
    "rigidez": 30.0,
    "amortecimento": 0.6,
    "aderencia": 2.8,
}

# Placa de turbo: quem passa por cima ganha velocidade por um instante, inclusive os rivais.
TURBO = {"raio": 1.7, "aceleracao": 9.0, "segundos": 0.9}

PISTAS = {
    "lago": {
        "cena": "cenas/pista1.scene.ron",
        "corrida": "gp_lago",
        "cantos": [
            (-60.0, -40.0, 26.0),
            (60.0, -40.0, 26.0),
            (60.0, 14.0, 24.0),
            (12.0, 44.0, 26.0),
            (-60.0, 44.0, 26.0),
        ],
        "largada": 42.0,
        "largura": 14.0,
        "voltas": 4,
        "pontos": 22,  # pontos de volta (o primeiro é a largada e a chegada)
        "limite_s": 130.0,
        # placas de turbo: metros depois da largada e desvio para a direita, m
        "turbos": [(8.0, 3.6), (164.0, -3.6)],
        # entidade: (modelo, habilidade, desvio lateral em m; positivo = direita)
        "adversarios": [
            ("rival_vermelho", "carro_vermelho", 0.72, -2.2),
            ("rival_verde", "carro_verde", 0.50, 2.1),
            ("rival_amarelo", "carro_amarelo", 0.42, -4.0),
        ],
        "cores": {"asfalto": (0.10, 0.10, 0.12), "mureta": (0.62, 0.64, 0.68), "chao": (0.14, 0.30, 0.10)},
    },
    "barranco": {
        "cena": "cenas/pista2.scene.ron",
        "corrida": "gp_barranco",
        "cantos": [
            (-70.0, -45.0, 24.0),
            (20.0, -45.0, 24.0),
            (34.0, -6.0, 24.0),
            (74.0, 4.0, 22.0),
            (74.0, 50.0, 22.0),
            (-6.0, 50.0, 24.0),
            (-26.0, 12.0, 24.0),
            (-70.0, 12.0, 24.0),
        ],
        "largada": 46.0,
        "largura": 14.0,
        "voltas": 4,
        "pontos": 26,
        "limite_s": 170.0,
        "turbos": [(157.0, 3.8), (356.0, -3.6)],
        "adversarios": [
            ("rival_vermelho", "carro_vermelho", 0.74, -2.2),
            ("rival_verde", "carro_verde", 0.62, 2.1),
            ("rival_amarelo", "carro_amarelo", 0.45, -3.8),
        ],
        "cores": {"asfalto": (0.17, 0.13, 0.10), "mureta": (0.55, 0.38, 0.24), "chao": (0.42, 0.29, 0.17)},
        # Vala com lama atravessada na pista. Fica numa reta paralela ao eixo X ou Z.
        "atoleiro": {
            "centro": (36.0, 50.0),
            "fundo": 0.36,  # profundidade, m
            "plano": 5.0,  # trecho plano do fundo, m
            "rampa": 4.0,  # rampa de cada lado, m
            "material": "lama_da_pista",  # em materiais/: leve; com os 1.700 kg/m³ da `lama` o carro para e não sai
            "umidade": 0.5,
            "raio": 0.12,  # raio da partícula, m
            "camadas": 1,  # contorno: desde 23/12 duas camadas prendem o carro de vez
            # (prova em exemplos-verif/tests/dados/atoleiro_fundo). Corrigido na sim, volte a 2,
            # mergulho 1.0 e arraste 0.35
            # resistência (0..1 do freio): o mergulho segura por `mergulho_s`; depois sobra uma menor que
            # a força do motor, para ninguém ficar preso (arraste * forca_freio < forca_motor)
            "mergulho": 0.6,
            "mergulho_s": 0.6,
            "arraste": 0.15,
        },
    },
}
