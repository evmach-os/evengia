"""Exemplo do módulo evengia_gym (ambiente Gym da Evengia, feito em Rust com PyO3).

Uso (depois de compilar e copiar o módulo):

    cargo build -p agents-py --release
    copy target\\a-ai\\release\\evengia_gym.dll target\\a-ai\\python\\evengia_gym.pyd
    python crates\\agents-py\\python\\exemplo_gym.py [pasta_do_pyd]

Sem argumento, procura o `evengia_gym.pyd` em `target/a-ai/python` (relativo à raiz do repositório)
ou na variável EVENGIA_GYM_PASTA.

Mostra: um episódio com ações aleatórias, uma política simples (energia + PD) no pêndulo, o lote
(VecEnv) com reinício automático, o carrinho com terminação, snapshot/restauração, os corpos com
músculos (`criatura` na lama com chuva e `humano` do MPFB com músculos do OpenSim) e, se o
gymnasium estiver instalado, o wrapper gymnasium_env().
"""

import math
import os
import random
import sys
import time


def localizar_modulo():
    if len(sys.argv) > 1:
        pasta = sys.argv[1]
    elif os.environ.get("EVENGIA_GYM_PASTA"):
        pasta = os.environ["EVENGIA_GYM_PASTA"]
    else:
        raiz = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
        pasta = os.path.join(raiz, "target", "a-ai", "python")
    sys.path.insert(0, os.path.abspath(pasta))


localizar_modulo()
import evengia_gym as eg  # noqa: E402


def politica_pendulo(obs):
    """Sobe balançando (controle de energia) e equilibra no topo (PD).

    Com θ medido a partir do topo, E = ½ω² + g·cos θ e dE/dt = τ·ω: para ganhar energia, o torque
    acompanha o sinal de ω.
    """
    c, s, w = obs
    theta = math.atan2(s, c)
    if c > 0.95:
        u = -20.0 * theta - 6.0 * w
    else:
        energia = 0.5 * w * w + 9.81 * c
        u = (1.0 if w >= 0.0 else -1.0) * 4.0 * (9.81 - energia)
    return [max(-4.0, min(4.0, u))]


def episodio(env, politica, seed):
    obs, info = env.reset(seed=seed)
    total, passos = 0.0, 0
    while True:
        obs, r, terminou, truncado, info = env.step(politica(obs))
        total += r
        passos += 1
        if terminou or truncado:
            return total, passos


def main():
    print(f"evengia_gym {eg.__version__} — ambientes: {eg.ambientes()}")

    env = eg.Env("pendulo", seed=1)
    print(f"{env!r}")
    print("  observation_space:", env.observation_space)
    print("  action_space:", env.action_space)

    rng = random.Random(0)
    baixo, alto = env.action_space["low"][0], env.action_space["high"][0]
    aleatoria = lambda obs: [rng.uniform(baixo, alto)]  # noqa: E731
    total, passos = episodio(env, aleatoria, seed=123)
    print(f"episódio aleatório: {passos} passos, retorno {total:.1f}")

    retornos = [episodio(env, politica_pendulo, seed=s)[0] for s in range(10)]
    print(f"política simples (energia + PD), 10 episódios: retorno médio {sum(retornos) / 10:.1f}"
          f" (melhor {max(retornos):.1f}, pior {min(retornos):.1f})")

    # Mesmo seed, mesmo episódio.
    a = episodio(env, politica_pendulo, seed=42)
    b = episodio(env, politica_pendulo, seed=42)
    print(f"mesmo seed duas vezes: {a[0]:.6f} e {b[0]:.6f} → {'idênticos' if a == b else 'DIFERENTES'}")

    # Lote: 64 pêndulos em paralelo, com reinício automático.
    lote = eg.VecEnv("pendulo", n=64, seed=7)
    obs, infos = lote.reset()
    fins, soma = 0, 0.0
    t = time.perf_counter()
    for _ in range(400):
        obs, rec, terminou, truncado, infos = lote.step([politica_pendulo(o) for o in obs])
        for info in infos:
            if "episodio" in info:
                fins += 1
                soma += info["episodio"]["r"]
    dt = time.perf_counter() - t
    print(f"{lote!r}: 400 passos em {dt * 1000:.0f} ms ({64 * 400 / dt:.0f} passos de agente/s),"
          f" {fins} episódios completos, retorno médio {soma / max(fins, 1):.1f}")

    # Carrinho: termina quando a haste cai.
    carrinho = eg.Env("carrinho", seed=3)
    queda = episodio(carrinho, lambda o: [rng.uniform(-1.0, 1.0)], seed=5)
    controle = lambda o: [max(-1.0, min(1.0, 0.1 * o[0] + 0.3 * o[1] + 4.0 * o[2] + 0.8 * o[3]))]  # noqa: E731
    em_pe = episodio(carrinho, controle, seed=5)
    print(f"carrinho: aleatório caiu em {queda[1]} passos; controle linear ficou {em_pe[1]} passos em pé")

    # Parâmetros do ambiente e erro claro em parâmetro desconhecido.
    curto = eg.Env("pendulo", passos_max=50, torque_max=3.0)
    print("pendulo com passos_max=50:", episodio(curto, politica_pendulo, seed=1)[1], "passos")
    try:
        eg.Env("pendulo", vento=2.0)
    except ValueError as e:
        print("parâmetro desconhecido →", e)

    # Snapshot e restauração.
    env.reset(seed=9)
    for _ in range(30):
        env.step([1.0])
    estado = env.save_state()
    x = [env.step([0.3])[0] for _ in range(20)]
    env.load_state(estado)
    y = [env.step([0.3])[0] for _ in range(20)]
    print(f"snapshot de {len(estado)} bytes; trecho repetido igual: {x == y}")

    # Corpos com músculos num mundo completo: a criatura na lama (chuva ligada) e o humano do
    # MPFB com músculos do OpenSim. Mesma observação, ação e recompensa dos ambientes do Rust.
    for nome, kw in (("criatura", {"carne": 0.08, "segundos": 2.0}), ("humano", {"segundos": 2.0})):
        t = time.perf_counter()
        corpo = eg.Env(nome, **kw)
        montagem = time.perf_counter() - t
        o, a = corpo.observation_space, corpo.action_space
        obs, info = corpo.reset(seed=0)
        total, t = 0.0, time.perf_counter()
        for _ in range(60):
            obs, r, terminou, truncado, info = corpo.step([0.0] * a["shape"][0])
            total += r
            if terminou or truncado:
                break
        ms = (time.perf_counter() - t) / 60 * 1000
        print(f"{nome}: montado em {montagem:.1f} s; observação {o['shape']} ({o['names'][0]}, ...,"
              f" {o['names'][-1]}), ação {a['shape']} ({a['names'][0]}, ...); 1 s de CPG padrão:"
              f" recompensa {total:+.3f}, andou {info['distancia']:+.3f} m, caiu {bool(info['caiu'])},"
              f" {ms:.0f} ms/passo")

    # Wrapper do Gymnasium (se instalado).
    try:
        genv = eg.gymnasium_env("pendulo", seed=0)
        o, _ = genv.reset(seed=1)
        o, r, term, trunc, _ = genv.step(genv.action_space.sample())
        print(f"gymnasium_env: {type(genv).__name__}, obs {o.dtype}{o.shape}, recompensa {r:.3f}")
    except ImportError as e:
        print("gymnasium não instalado:", e)


if __name__ == "__main__":
    main()
