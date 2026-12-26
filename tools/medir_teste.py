"""Prova que `medir.py --sozinho` nunca deixa processo congelado e acusa programa que gasta CPU ao lado. Uso: python tools/medir_teste.py

Congela só processos criados aqui, com fila e registro numa pasta temporária: não toca nas compilações das frentes.
"""
import ctypes
import os
import shutil
import subprocess
import sys
import tempfile
import time

AQUI = os.path.abspath(__file__)
DORME = [sys.executable, "-c", "import time\nwhile True: time.sleep(0.05)"]


def medidor(alvos: list[int], limite: int, segundos: float) -> int:
    """O medidor de verdade, com os alvos trocados."""
    import medir
    medir.compiladores = lambda: alvos
    # jogo aberto na máquina não é assunto deste teste
    medir.Intrusos.agora = lambda _: {}
    medir.LIMITE_S = limite
    sys.argv = ["medir.py", "--sozinho", sys.executable, "-c", f"import time; time.sleep({segundos})"]
    return medir.main()


GASTA = """import hashlib, sys, threading, time
b, fim = bytes(1 << 24), time.monotonic() + float(sys.argv[1])
def f():
    while time.monotonic() < fim: hashlib.sha256(b)
if sys.argv[2] == "1":
    for _ in range(6): threading.Thread(target=f).start()
else: time.sleep(float(sys.argv[1]))
"""


# um cargo de mentira: abre um programa atrás do outro, e só para quando o encerram
CARGO = """import subprocess, sys, time
while True:
    subprocess.run([sys.argv[1], "-c", sys.argv[2], sys.argv[3], "1"], creationflags=0x08000000)
"""


# o mesmo, para sempre, com o "compilador" recebendo na linha de comando a pasta em que trabalha
CARGO_RUSTC = """import subprocess, sys
subprocess.run([sys.argv[1], "-c", sys.argv[2], "240", "1", "--out-dir", sys.argv[3]], creationflags=0x08000000)
"""


def medidor_real(raiz: str, segundos: float, espera_s: int, voltas: int, cego: bool) -> int:
    """O medidor com a procura de verdade, limitada aos programas deste teste: a máquina pode estar em uso."""
    import medir
    tipo, compiladores = medir.tipo, medir.compiladores
    # `fora` fica ao lado, sem "evengia" no caminho
    daqui = lambda c: c.lower().startswith((raiz.lower(), fora_de(raiz).lower()))
    medir.tipo = lambda c: tipo(c) if daqui(c) else None
    linha = medir.linha_de_comando
    medir.linha_de_comando = lambda p: linha(p) if daqui((medir.consultar(p) or ("",))[0]) else ""
    ambiente = medir.pasta_e_ambiente
    medir.pasta_e_ambiente = lambda p: ambiente(p) if daqui((medir.consultar(p) or ("",))[0]) else []
    medir.compiladores = lambda: [] if cego else [p for p in compiladores() if daqui((medir.consultar(p) or ("",))[0])]
    medir.ESPERA_ABERTO_S, medir.VOLTAS, medir.PAUSA_S = espera_s, voltas, 1
    medir.FOLGA_MIN_S = 25.0
    sys.argv = ["medir.py", "--sozinho", sys.executable, "-c", f"print('MEDE', flush=True); import time; time.sleep({segundos})"]
    return medir.main()


def medidor_parado(codigo: str, placa: str) -> int:
    """O medidor com os prazos do comando parado encurtados. `placa`: com trabalho sempre, ou o uso de verdade."""
    import medir
    medir.AVISO_PARADO_S, medir.FIM_PARADO_S, medir.OLHA_PARADO_S = 6.0, 12.0, 1.0
    if placa == "ocupada":
        medir.uso_da_placa = lambda _: time.monotonic_ns() // 100
    # quem trava é o neto: o de cima só espera
    acima = "import subprocess, sys; sys.exit(subprocess.run([sys.executable, '-c', sys.argv[1]]).returncode)"
    sys.argv = ["medir.py", sys.executable, "-c", acima, codigo]
    return medir.main()


def fora_de(raiz: str) -> str:
    return os.path.join(os.path.dirname(raiz), os.path.basename(raiz).replace("evengia-medir", "medir-fora"))


def orfao(raiz: str, pasta: str) -> tuple[int, int]:
    """Cargo de mentira cujo pai já morreu, com um rustc de mentira gastando CPU em `pasta`. (cargo, rustc)."""
    cargo, rustc = copia_do_python(fora_de(raiz), "cargo.exe"), copia_do_python(fora_de(raiz), "rustc.exe")
    saida = subprocess.run(
        [sys.executable, "-c", "import subprocess, sys; print(subprocess.Popen(sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=0x08000000).pid)",
         cargo, "-c", CARGO_RUSTC, rustc, GASTA, pasta],
        env={**os.environ, "PYTHONHOME": sys.base_prefix}, capture_output=True, text=True, check=True,
    ).stdout
    import medir
    pid = int(saida)
    filho = lambda: next((p for p, (pai, n) in medir.retrato().items() if pai == pid and n == "rustc.exe"), 0)
    assert espera(filho, 10), "o rustc de mentira não abriu"
    return pid, filho()


def copia_do_python(raiz: str, nome: str) -> str:
    """Um programa solto numa pasta `evengia*`, fora de deps/ e examples/ e sem placa."""
    pasta = os.path.join(raiz, "bin")
    exe = os.path.join(pasta, nome)
    if not os.path.exists(exe):
        os.makedirs(pasta, exist_ok=True)
        base = sys.base_prefix
        shutil.copy2(os.path.join(base, "python.exe"), exe)
        for n in os.listdir(base):
            if n.lower().endswith(".dll") and not os.path.exists(os.path.join(pasta, n)):
                shutil.copy2(os.path.join(base, n), pasta)
    return exe


def programa(raiz: str, segundos: float, gasta: bool) -> subprocess.Popen:
    return subprocess.Popen(
        [copia_do_python(raiz, "ritmo.exe"), "-c", GASTA, str(segundos), "1" if gasta else "0"],
        env={**os.environ, "PYTHONHOME": sys.base_prefix}, creationflags=0x08000000,
    )


def lote(raiz: str, segundos: float) -> tuple[subprocess.Popen, int]:
    """Um `checar.py` de mentira com o cargo de mentira dentro. (o lote, pid do cargo)."""
    p = subprocess.Popen(
        [sys.executable, "-c", "import subprocess, sys\nc = subprocess.Popen(sys.argv[2:]); print(c.pid, flush=True); c.wait()",
         "checar.py", copia_do_python(raiz, "cargo.exe"), "-c", CARGO, copia_do_python(raiz, "ritmo.exe"), GASTA, str(segundos)],
        env={**os.environ, "PYTHONHOME": sys.base_prefix}, creationflags=0x08000000, stdout=subprocess.PIPE, text=True,
    )
    return p, int(p.stdout.readline())


def abertos(raiz: str) -> set[int]:
    """Os programas que o cargo de mentira abriu e ainda correm."""
    import medir
    exe = os.path.join(raiz, "bin", "ritmo.exe").lower()
    return {p for p, (_, n) in medir.retrato().items() if n == "ritmo.exe" and (medir.consultar(p) or ("",))[0].lower() == exe}


def suspenso(pid: int) -> bool:
    """Se tempo de processador não anda em 0,6 s; o alvo acorda 20 vezes por segundo."""
    import medir
    alca = ctypes.c_void_p(medir.k32.OpenProcess(0x1000, False, pid))
    def ciclos():
        n = ctypes.c_uint64()
        assert medir.k32.QueryProcessCycleTime(alca, ctypes.byref(n)), "alvo morreu"
        return n.value
    antes = ciclos()
    time.sleep(0.6)
    parado = ciclos() == antes
    medir.k32.CloseHandle(alca)
    return parado


class Fio(ctypes.Structure):
    """THREADENTRY32."""
    _fields_ = [(n, ctypes.c_uint32) for n in ("tamanho", "uso", "fio", "dono", "base", "delta", "marcas")]


def livre(pid: int) -> bool:
    """Nenhum fio do processo está suspenso; serve para quem só espera um filho e não gasta tempo."""
    import medir
    k = medir.k32
    k.CreateToolhelp32Snapshot.restype = k.OpenThread.restype = ctypes.c_void_p
    foto = ctypes.c_void_p(k.CreateToolhelp32Snapshot(4, 0))
    f, presos, vistos = Fio(tamanho=ctypes.sizeof(Fio)), 0, 0
    ha = k.Thread32First(foto, ctypes.byref(f))
    while ha:
        if f.dono == pid and (alca := k.OpenThread(2, False, f.fio)):
            # a única leitura da conta é somar um e tirar
            presos += k.SuspendThread(ctypes.c_void_p(alca)) > 0
            k.ResumeThread(ctypes.c_void_p(alca))
            k.CloseHandle(ctypes.c_void_p(alca))
            vistos += 1
        ha = k.Thread32Next(foto, ctypes.byref(f))
    k.CloseHandle(foto)
    assert vistos, "o processo sumiu"
    return presos == 0


def espera(certo, segundos: float) -> bool:
    limite = time.monotonic() + segundos
    while time.monotonic() < limite:
        if certo():
            return True
        time.sleep(0.1)
    return False


def pid_do_vigia(raiz: str) -> int:
    import medir
    return next(p for p, _, _, c in medir.processos() if "--vigia" in c and os.path.basename(raiz) in c and "python" in c)


def matar(pid: int, *mais: str) -> None:
    subprocess.run(["taskkill", "/F", *mais, "/PID", str(pid)], capture_output=True, check=True)


def main() -> int:
    raiz = tempfile.mkdtemp(prefix="evengia-medir-teste-")
    os.environ["EVENGIA_TRAVAS"] = raiz
    # a espera entre blocos tem casos próprios, no fim
    os.environ["EVENGIA_SEM_FOLGA"] = "1"
    # só depois da pasta: é na abertura que o medidor a lê
    import medir
    alvos = [subprocess.Popen(DORME, creationflags=0x08000000) for _ in range(2)]
    pids = [a.pid for a in alvos]
    livres = lambda: not any(suspenso(p) for p in pids)
    presos = lambda: all(suspenso(p) for p in pids)
    falhas = []

    def medir_(limite, segundos):
        m = subprocess.Popen([sys.executable, AQUI, "--medidor", str(limite), str(segundos), *map(str, pids)])
        assert espera(presos, 40), "não congelou"
        return m

    def diz(nome, certo):
        print(f"{'ok   ' if certo else 'FALHA'} {nome}", flush=True)
        if not certo:
            falhas.append(nome)

    try:
        assert livres()
        m = medir_(60, 6)
        diz("termina sozinho", m.wait() == 0 and livres())
        m = medir_(60, 60)
        matar(m.pid, "/T")
        diz("medidor morto com a árvore", espera(livres, 5))
        m = medir_(60, 60)
        matar(m.pid)
        diz("só o medidor morto", espera(livres, 5))
        m = medir_(5, 15)
        diz("passou do limite", espera(livres, 8) and m.poll() is None)
        m.wait()
        m = medir_(60, 10)
        matar(pid_do_vigia(raiz))
        diz("vigia morto: o medidor solta", m.wait() == 0 and livres())
        m = medir_(60, 60)
        matar(pid_do_vigia(raiz))
        matar(m.pid, "/T")
        ficou = presos()
        subprocess.run([sys.executable, os.path.join(os.path.dirname(AQUI), "medir.py"), sys.executable, "-c", ""])
        diz("os dois mortos: a próxima medição solta", ficou and livres())

        def real(espera_s: int, voltas: int, segundos=8.0, cego=0):
            return subprocess.Popen(
                [sys.executable, AQUI, "--real", raiz, str(segundos), str(espera_s), str(voltas), str(cego)],
                stdout=subprocess.PIPE, text=True,
            )

        def mediu(m) -> bool:
            """Espera a medida começar; falso se o medidor saiu sem medir."""
            return any(l.strip() == "MEDE" for l in iter(m.stdout.readline, ""))

        def registro() -> str:
            with open(os.path.join(raiz, "medida.log"), encoding="utf-8") as r:
                return r.read()

        p = programa(raiz, 60, True)
        m = real(4, 2)
        diz("quem gasta CPU desde antes não deixa medir", not mediu(m) and m.wait() == 86)
        diz("volta ao fim da fila e registra", registro().count("voltou à fila") == 2 and "desistiu depois de 2" in registro())
        p.kill()
        m = real(4, 1)
        certo = mediu(m)
        time.sleep(3)
        p = programa(raiz, 60, True)
        diz("quem gasta CPU a partir do meio reprova", certo and m.wait() == 86)
        p.kill()
        p = programa(raiz, 60, False)
        m = real(4, 1)
        diz("quem fica parado não reprova", mediu(m) and m.wait() == 0 and p.poll() is None)
        p.kill()
        linhas = [l for l in registro().splitlines() if "MEDE" in l and "terminou" in l]
        diz("a CPU de fora vai para o registro", len(linhas) == 2 and all("CPU de fora" in l for l in linhas))

        l, cargo = lote(raiz, 6)
        assert espera(lambda: abertos(raiz), 10), "o cargo de mentira não abriu nada"
        m = real(40, 1)
        certo = mediu(m) and not abertos(raiz)
        diz("o cargo parado deixa o aberto sair e não abre o próximo", certo and m.wait() == 0)
        diz("depois ele continua a abrir", espera(lambda: abertos(raiz), 10))
        matar(l.pid, "/T")

        l, cargo = lote(raiz, 90)
        assert espera(lambda: abertos(raiz), 10)
        m = real(8, 1)
        diz("aberto que não sai: não mede, e solta o cargo", not mediu(m) and m.wait() == 86 and livre(cargo))
        m = real(60, 1)
        diz("a espera congela só o cargo", espera(lambda: not livre(cargo), 30) and not any(map(suspenso, abertos(raiz))))
        matar(m.pid, "/T")
        diz("medidor morto na espera: o cargo volta", espera(lambda: livre(cargo), 8))
        matar(l.pid, "/T")
        cargo, rustc = orfao(raiz, "D:/evengia-target/x/release/deps")
        m = real(4, 1)
        certo = mediu(m) and not livre(cargo) and not livre(rustc)
        diz("cargo das frentes com o pai morto é congelado", certo and m.wait() == 0 and livre(cargo) and livre(rustc))
        m = real(4, 1, cego=1)
        diz("compilador das frentes que escapa reprova", mediu(m) and livre(rustc) and m.wait() == 86)
        matar(cargo, "/T")
        cargo, rustc = orfao(raiz, "D:/outro/target/release/deps")
        m = real(4, 1)
        diz("compilação de fora das frentes não é tocada nem reprova", mediu(m) and livre(cargo) and livre(rustc) and m.wait() == 0)
        matar(cargo, "/T")

        diz("a folga é o dobro do bloco, de 3 a 10 min", [medir.folga_devida(s) for s in (10, 120, 400)] == [180, 240, 600])
        deu = lambda: registro().count("à compilação |")
        del os.environ["EVENGIA_SEM_FOLGA"]
        antes = deu()
        certo = all(mediu(m) and m.wait() == 0 for m in (real(4, 1, 1), real(4, 1, 1)))
        diz("sem compilação esperando, o próximo começa na hora", certo and deu() == antes)
        cargo, rustc = orfao(raiz, "D:/evengia-target/x/release/deps")
        m = real(4, 1, 1)
        esperou = espera(lambda: deu() == antes + 1, 20)
        diz("com compilador aberto, o próximo espera e não congela", esperou and livre(cargo) and livre(rustc) and m.poll() is None)
        comum = subprocess.run([sys.executable, os.path.join(os.path.dirname(AQUI), "medir.py"), sys.executable, "-c", ""], timeout=30)
        diz("medida comum passa à frente de quem espera", comum.returncode == 0 and m.poll() is None and "começou sozinho" not in registro().split("à compilação |")[-1])
        certo = mediu(m) and m.wait() == 0
        # solto pelo bloco sem compilação de antes: o prazo é o de quem gravou por último
        solta = time.time()
        m = real(4, 1, 1)
        certo = certo and mediu(m)
        passou = time.time() - solta
        diz(f"a compilação anda solta o tempo devido ({passou:.0f} s)", certo and m.wait() == 0 and 24 <= passou < 60)
        antes = deu()
        os.environ["EVENGIA_SEM_FOLGA"] = "1"
        m = real(4, 1, 1)
        diz("a variável dispensa a espera", mediu(m) and m.wait() == 0 and deu() == antes)
        matar(cargo, "/T")
        del os.environ["EVENGIA_SEM_FOLGA"]
        os.makedirs(os.path.join(raiz, "fila"), exist_ok=True)
        senha = os.path.join(raiz, "fila", f"1{time.time_ns():020d}-{os.getpid()}-x")
        open(senha, "w").close()
        m = real(4, 1, 1)
        esperou = espera(lambda: deu() == antes + 1, 20)
        os.remove(senha)
        inicio = time.monotonic()
        diz("lote na fila também conta, e quando sai a medida começa", esperou and mediu(m) and m.wait() == 0 and time.monotonic() - inicio < 25)
        os.environ["EVENGIA_SEM_FOLGA"] = "1"

        def servidor(pasta: str) -> subprocess.Popen:
            """Servidor do compilador de C# de mentira, sem pai conhecido, aberto por quem estava em `pasta`."""
            return subprocess.Popen(
                [copia_do_python(fora_de(raiz), "vbcscompiler.exe"), "-c", GASTA, "90", "1"],
                env={**os.environ, "PYTHONHOME": sys.base_prefix, "PWD": pasta, "OLDPWD": ""}, cwd=raiz, creationflags=0x08000000,
            )

        nosso, outro = servidor("/d/evengia-frentes/x"), servidor("/d/outro")
        m = real(4, 1)
        certo = mediu(m) and not livre(nosso.pid) and livre(outro.pid)
        diz("servidor do C# das frentes é congelado, o do usuário não", certo and m.wait() == 0 and livre(nosso.pid) and livre(outro.pid))
        nosso.kill()
        outro.kill()
        todos = medir.processos()
        diz("a pasta de um processo é lida de verdade", any(os.getcwd().lower() in t.lower() for t in medir.pasta_e_ambiente(os.getpid())))

        def parado(codigo: str, placa="real"):
            p = subprocess.run([sys.executable, AQUI, "--parado", codigo, placa], cwd=raiz, capture_output=True, text=True, errors="replace", timeout=90)
            return p.returncode, p.stderr

        c, e = parado("import os, time; print(os.getpid(), file=open('neto.pid', 'w')); time.sleep(80)")
        with open(os.path.join(raiz, "neto.pid")) as a:
            neto = int(a.read())
        despejos = os.listdir(os.path.join(raiz, "travados")) if os.path.isdir(os.path.join(raiz, "travados")) else []
        diz("comando travado é encerrado com saída própria", c == 87 and medir.consultar(neto) is None)
        diz("o registro avisa antes e diz quem travou", f"s: PID {neto}" in registro() and f"encerrada: PID {neto}" in registro())
        diz("guarda o despejo", len(despejos) == 1 and os.path.getsize(os.path.join(raiz, "travados", despejos[0])) > 10_000)
        diz("trabalho aos poucos não é travamento", parado("import time\nfor _ in range(5):\n time.sleep(4); f = time.monotonic() + .5\n while time.monotonic() < f: pass")[0] == 0)
        diz("placa ocupada não é travamento", parado("import time; time.sleep(18)", "ocupada")[0] == 0)
        diz("comando que falha mantém o código", parado("raise SystemExit(5)")[0] == 5)
        todos = medir.retrato()
        diz("o uso da placa é lido de verdade", (medir.uso_da_placa(list(todos)) or 0) > 0 and medir.uso_da_placa([]) == 0)

        sobras = [n for n in os.listdir(raiz) if n.startswith("congelados-")]
        diz(f"sem sobras na pasta {sobras}", not sobras)
    finally:
        for a in alvos:
            a.kill()
        # um caso que parou no meio não pode deixar o cargo de mentira abrindo programas na máquina
        minhas = (raiz.lower(), fora_de(raiz).lower())
        while restos := [p for p in medir.retrato() if (medir.consultar(p) or ("",))[0].lower().startswith(minhas)]:
            for p in restos:
                subprocess.run(["taskkill", "/F", "/PID", str(p)], capture_output=True)
        shutil.rmtree(raiz, ignore_errors=True)
        shutil.rmtree(fora_de(raiz), ignore_errors=True)
    return bool(falhas)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--medidor"]:
        sys.exit(medidor([int(p) for p in sys.argv[4:]], int(sys.argv[2]), float(sys.argv[3])))
    if sys.argv[1:2] == ["--real"]:
        sys.exit(medidor_real(sys.argv[2], float(sys.argv[3]), int(sys.argv[4]), int(sys.argv[5]), sys.argv[6] == "1"))
    if sys.argv[1:2] == ["--parado"]:
        sys.exit(medidor_parado(sys.argv[2], sys.argv[3]))
    sys.exit(main())
