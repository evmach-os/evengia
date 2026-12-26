"""Medição de desempenho com vaga única: só uma medição por vez na máquina.

Uso: python tools/medir.py [--sozinho] <comando...>

`--sozinho` congela os compiladores das frentes enquanto mede e os solta no fim: é o número que
vale, sem esperar a fila. Bloco de até 150 s; depois disso as compilações voltam sozinhas. Quem congela e solta é
um vigia fora da árvore de processos desta medição: derrubá-la, mesmo com os filhos, não o derruba. Se o próprio
vigia for derrubado, quem solta é esta medição, ou a próxima que tiver a vez.

Durante `--sozinho`, procura a cada 2 s outro programa da Evengia aberto (jogo, Studio, `evengia`, jogo exportado
ou teste e exemplo com a placa em uso), ou qualquer programa numa pasta `evengia*` gastando mais de um núcleo entre
duas olhadas, ou um compilador delas que escapou do congelamento (ou já solto, passados os 150 s), que não seja da própria medição, inclusive o que o usuário abriu. Se achar um
antes de começar, congela só os `cargo` das frentes (o teste aberto termina, e nenhum novo começa) e espera até 3 min.
Se ele não sair, solta os `cargo` e volta ao fim da fila, sem medir; depois de algumas voltas desiste, com saída 86. O
programa aberto nunca é congelado: há teste com prazo de relógio. Se a medida cruzar com algum, a medida não vale: o registro diz quem foi, e a saída é
86 (ou o código do comando, se ele falhou). Nada que não seja desta medição é encerrado. O registro traz ainda a CPU
gasta por tudo o que não é da medição, em núcleos (média, pior intervalo e os três que mais pesaram).

Depois de um bloco `--sozinho`, se há compilador das frentes aberto ou lote na fila do checar.py, o próximo `--sozinho`
só começa quando a compilação tiver andado solta pelo dobro do bloco (de 3 a 10 min). Medida sem `--sozinho` não para a
compilação e passa à frente nesse meio-tempo. EVENGIA_SEM_FOLGA=1 dispensa a espera (só com aval do coordenador).

Com ou sem `--sozinho`: se o comando e todos os filhos passam 1 min sem gastar CPU nem placa, o registro avisa. Aos
3 min parada, a medição guarda um despejo pequeno de quem travou em `travados/`, encerra só o que ela mesma abriu e
sai com 87. Comando que espera de propósito por mais de 3 min não deve segurar a vaga.
"""
import ctypes
import ctypes.wintypes as wt
import json
import msvcrt
import os
import subprocess
import sys
import threading
import time

RAIZ = os.environ.get("EVENGIA_TRAVAS", "F:/evengia-target")
NOMES = (
    "rustc.exe", "cargo.exe", "link.exe", "rust-lld.exe", "lld-link.exe", "cl.exe", "rustdoc.exe", "clippy-driver.exe", "dotnet.exe",
    "csc.exe", "vbcscompiler.exe", "msbuild.exe",
)
# o que no `dotnet` é compilação: um jogo aberto por ele nunca é congelado por isto
COMPILA_NO_DOTNET = (" build", "msbuild", "csc.dll", "vbcscompiler", " publish", " format")
# pastas em que só as frentes compilam; a compilação do usuário, no repositório dele, fica de fora
DAS_FRENTES = ("evengia-target", "evengia-frentes", "evengia-rascunho")
FILA = os.path.join(RAIZ, "fila-medida")
FILA_DO_CHECAR = os.path.join(RAIZ, "fila")
# quando a compilação voltou a andar, e por quanto tempo tem de andar antes do próximo bloco
FOLGA = os.path.join(RAIZ, "folga.json")
FOLGA_MIN_S, FOLGA_MAX_S = 180.0, 600.0
# os servidores do C# ficam abertos sem nada a fazer: não contam como compilação esperando
COMPILA_RUST = NOMES[:8]
REGISTRO = os.path.join(RAIZ, "medida.log")
LIMITE_S = 150
ACESSO = 0x0800 | 0x1000  # suspender/retomar e consulta limitada
SEM_JANELA = 0x08000000
CONTAMINADA = 86
TRAVADA = 87
# parado = a árvore inteira abaixo disto, em núcleos, e a placa sem trabalho
QUIETO = 0.02
AVISO_PARADO_S = 60.0
FIM_PARADO_S = 180.0
OLHA_PARADO_S = 5.0
ESPERA_ABERTO_S = 180
# quantas vezes volta ao fim da fila por causa de programa que não sai, e quanto espera antes de voltar
VOLTAS = 5
PAUSA_S = 60
CADA_S = 2.0
# CPU de um programa das frentes que já estraga a medida, em núcleos
NUCLEOS = 1.0
# e a de um compilador delas, que devia estar congelado
NUCLEOS_COMPILADOR = 0.2
PROGRAMAS = ("evengia-runtime.exe", "evengia-editor.exe", "evengia.exe")
# só um programa com a placa em uso carrega estas
DA_PLACA = ("vulkan-1.dll", "d3d12core.dll")

nt = ctypes.WinDLL("ntdll")
k32 = ctypes.WinDLL("kernel32", use_last_error=True)
k32.OpenProcess.restype = ctypes.c_void_p


def processos() -> list[tuple[int, int, str, str]]:
    """(pid, pai, nome, linha de comando) de todos os processos."""
    consulta = (
        "Get-CimInstance Win32_Process | ForEach-Object "
        "{ \"$($_.ProcessId)`t$($_.ParentProcessId)`t$($_.Name)`t$($_.CommandLine -replace '[\\r\\n]+', ' ')\" }"
    )
    saida = subprocess.run(
        ["powershell", "-NoProfile", "-Command", consulta],
        capture_output=True, text=True, errors="replace", creationflags=SEM_JANELA,
    ).stdout
    lista = []
    for linha in saida.splitlines():
        partes = linha.split("\t", 3)
        if len(partes) == 4 and partes[0].isdigit() and partes[1].isdigit():
            lista.append((int(partes[0]), int(partes[1]), partes[2].lower(), partes[3]))
    return lista


def compiladores() -> list[int]:
    """Compiladores das frentes: os que descendem de um `checar.py`, os que trabalham numa pasta delas, os `cargo` acima
    destes e tudo o que descende desses `cargo`. No Git Bash um `exec` quebra a cadeia de pais, e a descendência sozinha
    perde o lote inteiro. Nenhum outro é tocado."""
    todos = processos()
    por_pid = {p: (pai, nome) for p, pai, nome, _ in todos}
    dentro = {p for p, _, _, c in todos if "checar.py" in c}
    for p, pai, nome, c in todos:
        if not (das_frentes(c) or do_dotnet_das_frentes(p, nome, c)):
            continue
        # um jogo ou servidor de scripts aberto pelo `dotnet` não é compilação
        if nome in NOMES and (nome != "dotnet.exe" or compila_no_dotnet(c)):
            dentro.add(p)
        # também o programa de teste aberto denuncia o cargo dele
        while por_pid.get(pai, (0, ""))[1] in NOMES and nasceu_antes(pai, p):
            dentro.add(pai)
            p, pai = pai, por_pid[pai][0]
    cresceu = True
    while cresceu:
        novos = {p for p, pai, _, _ in todos if pai in dentro and p not in dentro}
        dentro |= novos
        cresceu = bool(novos)
    # o servidor do C# é um só para a máquina: com uma compilação do usuário aberta, congelá-lo a pararia
    do_usuario = any(n in ("dotnet.exe", "csc.exe", "msbuild.exe") and p not in dentro and (n != "dotnet.exe" or compila_no_dotnet(c)) for p, _, n, c in todos)
    return [p for p, _, nome, _ in todos if p in dentro and nome in NOMES and not (do_usuario and nome == "vbcscompiler.exe")]


def compila_no_dotnet(linha: str) -> bool:
    return any(x in linha.lower() for x in COMPILA_NO_DOTNET)


def das_frentes(linha: str) -> bool:
    linha = linha.lower()
    return any(p in linha for p in DAS_FRENTES)


def do_dotnet_das_frentes(pid: int, nome: str, linha: str) -> bool:
    """Compilação de C# das frentes. O servidor do compilador e os ajudantes do MSBuild ficam vivos sem pai e sem dizer
    a pasta na linha de comando: quem os abriu está na pasta de trabalho e no ambiente que herdaram."""
    if nome not in ("dotnet.exe", "csc.exe", "vbcscompiler.exe", "msbuild.exe"):
        return False
    if nome == "dotnet.exe" and not compila_no_dotnet(linha):
        return False
    return any(das_frentes(t) for t in pasta_e_ambiente(pid))


def pasta_e_ambiente(pid: int) -> list[str]:
    """A pasta de trabalho e as variáveis `PWD`/`OLDPWD` de um processo de 64 bits; vazia se não der para ler."""
    alca = k32.OpenProcess(0x1000 | 0x0010, False, pid)
    if not alca:
        return []
    alca = ctypes.c_void_p(alca)

    def ler(onde: int, n: int) -> bytes:
        dados, lidos = ctypes.create_string_buffer(n), ctypes.c_size_t()
        k32.ReadProcessMemory(alca, ctypes.c_void_p(onde), dados, ctypes.c_size_t(n), ctypes.byref(lidos))
        return dados.raw[: lidos.value]

    numero = lambda onde, n=8: int.from_bytes(ler(onde, n), "little")
    try:
        basico = (ctypes.c_void_p * 6)()  # PROCESS_BASIC_INFORMATION: o segundo é o PEB
        if nt.NtQueryInformationProcess(alca, 0, basico, ctypes.sizeof(basico), None) != 0 or not basico[1]:
            return []
        parametros = numero(basico[1] + 0x20)
        if not parametros:
            return []
        pasta = ler(numero(parametros + 0x40), numero(parametros + 0x38, 2)).decode("utf-16-le", "replace")
        ambiente = ler(numero(parametros + 0x80), min(numero(parametros + 0x3F0), 1 << 18)).decode("utf-16-le", "replace")
        return [pasta] + [v for v in ambiente.split("\0") if v.upper().startswith(("PWD=", "OLDPWD="))]
    finally:
        k32.CloseHandle(alca)


def nasceu_antes(pai: int, filho: int) -> bool:
    """O Windows reaproveita números: só é pai quem nasceu antes."""
    a, b = consultar(pai), consultar(filho)
    return bool(a and b and a[1] <= b[1])


def aplicar(pids: list[int], funcao) -> int:
    feitos = 0
    for pid in pids:
        alca = k32.OpenProcess(ACESSO, False, pid)
        if alca:
            feitos += funcao(ctypes.c_void_p(alca)) == 0
            k32.CloseHandle(ctypes.c_void_p(alca))
    return feitos


def soltar(pids: list[list[int]]) -> None:
    """Solta os congelados; número reaproveitado por outro processo fica de fora."""
    aplicar([p for p, nasceu in pids if (consultar(p) or ("", 0))[1] == nasceu], nt.NtResumeProcess)


def gravar(caminho: str, dados) -> None:
    """Troca o arquivo de uma vez: quem lê nunca vê metade."""
    with open(caminho + ".novo", "w", encoding="utf-8") as f:
        json.dump(dados, f)
    os.replace(caminho + ".novo", caminho)


def limpar(estado: str) -> None:
    # a lista sai por último: enquanto ela existe, alguém ainda tem de soltar
    for fim in (".gelou", ".mais", ".mais.novo", ".novo", ".solte", ""):
        try:
            os.remove(estado + fim)
        except OSError:
            pass


def vigiar(estado: str) -> int:
    """Congela os da lista, e os que o dono acrescentar, e solta quando ele pede, quando ele some ou quando o prazo acaba."""
    trava = travar(estado + ".trava")
    if trava is None:
        return 1
    with open(estado, encoding="utf-8") as f:
        e = json.load(f)
    dono = k32.OpenProcess(0x00100000, False, e["dono"][0])
    if dono and (consultar(e["dono"][0]) or ("", 0))[1] == e["dono"][1]:
        fim = time.monotonic() + e["limite"]
        gelar = lambda pids: aplicar([p for p, nasceu in pids if (consultar(p) or ("", 0))[1] == nasceu], nt.NtSuspendProcess)
        try:
            n = gelar(e["pids"])
            with open(estado + ".gelou", "w", encoding="utf-8") as f:
                f.write(str(n))
            while time.monotonic() < fim and not os.path.exists(estado + ".solte"):
                if os.path.exists(estado + ".mais"):
                    with open(estado + ".mais", encoding="utf-8") as f:
                        mais = json.load(f)
                    # congelar duas vezes pediria soltar duas vezes
                    novos = [p for p in mais["pids"] if p not in e["pids"]]
                    e["pids"] += novos
                    # na lista antes de congelar: se o vigia cair no meio, alguém sabe soltar
                    gravar(estado, e)
                    gelar(novos)
                    if mais["limite"]:
                        fim = time.monotonic() + mais["limite"]
                    os.remove(estado + ".mais")
                if k32.WaitForSingleObject(ctypes.c_void_p(dono), 100) == 0:
                    break
        finally:
            soltar(e["pids"])
    limpar(estado)
    trava.close()
    try:
        os.remove(estado + ".trava")
    except OSError:
        pass
    return 0


def soltar_orfaos() -> int:
    """Solta o que ficou congelado sem vigia vivo. Só chama quem tem a vez de medir."""
    achados = 0
    for nome in os.listdir(RAIZ):
        if not (nome.startswith("congelados-") and nome.endswith(".json")):
            continue
        estado = os.path.join(RAIZ, nome)
        trava = travar(estado + ".trava")
        if trava is None:
            continue
        try:
            with open(estado, encoding="utf-8") as f:
                pids = json.load(f)["pids"]
        except (OSError, ValueError):
            pids = []
        # sem a marca de congelado o vigia pode ter parado no meio: soltar quem já corre não faz nada
        soltar(pids)
        limpar(estado)
        trava.close()
        try:
            os.remove(estado + ".trava")
        except OSError:
            pass
        achados += len(pids)
    return achados


def so_cargo(pids: list[int]) -> list[int]:
    return [p for p in pids if os.path.basename((consultar(p) or ("",))[0]).lower() == "cargo.exe"]


def congelar_mais(estado: str, ativos: list[int], limite: int | None) -> bool:
    """Acrescenta ao que o vigia já segura; `limite` começa o prazo de novo. Falso se ele não respondeu."""
    gravar(estado + ".mais", {"pids": [(p, c[1]) for p in ativos if (c := consultar(p))], "limite": limite})
    fim = time.monotonic() + 20
    while os.path.exists(estado + ".mais"):
        if time.monotonic() >= fim or not os.path.exists(estado):
            return False
        time.sleep(0.05)
    return True


def congelar(ativos: list[int], limite_s: int) -> str | None:
    """Chama o vigia e espera ele congelar; `None` se ele não respondeu (e então nada fica congelado)."""
    estado = os.path.join(os.path.abspath(RAIZ), f"congelados-{os.getpid()}.json")
    eu = os.getpid()
    pids = [(p, c[1]) for p in ativos if (c := consultar(p))]
    with open(estado, "w", encoding="utf-8") as f:
        json.dump({"dono": (eu, consultar(eu)[1]), "limite": limite_s, "pids": pids}, f)
    linha = subprocess.list2cmdline([sys.executable, os.path.abspath(__file__), "--vigia", estado])
    # criado pelo serviço do Windows, e não por nós: fica fora da árvore e de qualquer tarefa que nos encerre
    ordem = (
        "$j = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{ShowWindow=[uint16]0}; "
        "exit (Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments "
        "@{CommandLine=$env:EVENGIA_VIGIA; ProcessStartupInformation=$j}).ReturnValue"
    )
    subprocess.run(
        ["powershell", "-NoProfile", "-Command", ordem],
        env={**os.environ, "EVENGIA_VIGIA": linha}, creationflags=SEM_JANELA, stdout=subprocess.DEVNULL,
    )
    limite = time.monotonic() + 20
    while time.monotonic() < limite:
        if os.path.exists(estado + ".gelou"):
            return estado
        time.sleep(0.05)
    descongelar(estado)
    return None


def descongelar(estado: str) -> None:
    """Pede ao vigia que solte e espera; se ele não está mais lá, solta aqui mesmo."""
    with open(estado + ".solte", "w", encoding="utf-8"):
        pass
    limite = time.monotonic() + 5
    while os.path.exists(estado) and time.monotonic() < limite:
        time.sleep(0.05)
    soltar_orfaos()
    if not os.path.exists(estado):
        limpar(estado)


class Entrada(ctypes.Structure):
    """PROCESSENTRY32W."""
    _fields_ = [
        ("tamanho", wt.DWORD), ("uso", wt.DWORD), ("pid", wt.DWORD), ("pilha", ctypes.c_size_t),
        ("modulo", wt.DWORD), ("linhas", wt.DWORD), ("pai", wt.DWORD), ("base", wt.LONG),
        ("marcas", wt.DWORD), ("nome", wt.WCHAR * 260),
    ]


def retrato() -> dict[int, tuple[int, str]]:
    """pid -> (pai, nome) de todos os processos, em poucos milissegundos: não pesa na medida."""
    k32.CreateToolhelp32Snapshot.restype = ctypes.c_void_p
    alca = ctypes.c_void_p(k32.CreateToolhelp32Snapshot(2, 0))
    e = Entrada(tamanho=ctypes.sizeof(Entrada))
    todos = {}
    ha = k32.Process32FirstW(alca, ctypes.byref(e))
    while ha:
        todos[e.pid] = (e.pai, e.nome.lower())
        ha = k32.Process32NextW(alca, ctypes.byref(e))
    k32.CloseHandle(alca)
    return todos


def consultar(pid: int) -> tuple[str, int, int] | None:
    """(caminho, nascimento, CPU gasta) de um processo, em centenas de ns; `None` se já saiu ou é do sistema."""
    alca = k32.OpenProcess(0x1000, False, pid)
    if not alca:
        return None
    alca = ctypes.c_void_p(alca)
    try:
        texto, n = ctypes.create_unicode_buffer(32768), wt.DWORD(32768)
        horas = [wt.FILETIME() for _ in range(4)]
        if not k32.QueryFullProcessImageNameW(alca, 0, texto, ctypes.byref(n)):
            return None
        if not k32.GetProcessTimes(alca, *(ctypes.byref(h) for h in horas)):
            return None
        nasceu, _, nucleo, usuario = (h.dwHighDateTime << 32 | h.dwLowDateTime for h in horas)
        return texto.value, nasceu, nucleo + usuario
    finally:
        k32.CloseHandle(alca)


def linha_de_comando(pid: int) -> str:
    """Direto do Windows, sem abrir outro programa: serve no meio da medida."""
    class Texto(ctypes.Structure):
        _fields_ = [("bytes", ctypes.c_ushort), ("maximo", ctypes.c_ushort), ("texto", ctypes.c_void_p)]

    alca = k32.OpenProcess(0x1000, False, pid)
    if not alca:
        return ""
    alca = ctypes.c_void_p(alca)
    try:
        dados, n = ctypes.create_string_buffer(1 << 17), ctypes.c_ulong()
        if nt.NtQueryInformationProcess(alca, 60, dados, ctypes.sizeof(dados), ctypes.byref(n)) != 0:
            return ""
        t = Texto.from_buffer(dados)
        return ctypes.wstring_at(t.texto, t.bytes // 2) if t.texto else ""
    finally:
        k32.CloseHandle(alca)


def cpu_da_maquina() -> int:
    """CPU gasta por todos os processos desde que o Windows abriu, em centenas de ns."""
    parado, nucleo, usuario = (wt.FILETIME() for _ in range(3))
    k32.GetSystemTimes(ctypes.byref(parado), ctypes.byref(nucleo), ctypes.byref(usuario))
    valor = lambda h: h.dwHighDateTime << 32 | h.dwLowDateTime
    # o tempo do núcleo inclui o parado
    return valor(nucleo) + valor(usuario) - valor(parado)


def cpu_de_cada_um() -> dict[tuple[int, int], tuple[str, int]]:
    """(pid, nascimento) -> (nome, CPU gasta)."""
    todos = {}
    for pid, (_, nome) in retrato().items():
        if c := consultar(pid):
            todos[pid, c[1]] = (nome, c[2])
    return todos


def usa_a_placa(pid: int) -> bool:
    alca = k32.OpenProcess(0x0400 | 0x0010, False, pid)
    if not alca:
        return False
    alca = ctypes.c_void_p(alca)
    try:
        modulos, bytes_ = (ctypes.c_void_p * 1024)(), wt.DWORD()
        if not k32.K32EnumProcessModules(alca, modulos, ctypes.sizeof(modulos), ctypes.byref(bytes_)):
            return False
        nome = ctypes.create_unicode_buffer(260)
        for m in modulos[: min(1024, bytes_.value // ctypes.sizeof(ctypes.c_void_p))]:
            k32.K32GetModuleBaseNameW(alca, ctypes.c_void_p(m), nome, 260)
            if nome.value.lower() in DA_PLACA:
                return True
        return False
    finally:
        k32.CloseHandle(alca)


def tipo(caminho: str) -> str | None:
    """O que o programa é para a medida: `sempre` atrapalha, só com a `placa`, só com `cpu`, ou nada."""
    pasta, nome = os.path.split(caminho)
    partes = [p.lower() for p in caminho.split(os.sep)]
    if nome.lower() in PROGRAMAS:
        return "sempre"
    if os.path.isfile(os.path.join(pasta, "jogo.ron")) and os.path.isfile(os.path.join(pasta, "dados.evpack")):
        return "sempre"
    if any("evengia" in p for p in partes) and partes[-2:-1] and partes[-2] in ("deps", "examples"):
        return "placa"
    if any(p.startswith("evengia") for p in partes[:-1]):
        return "cpu"
    return None


class Intrusos:
    """Programas da Evengia abertos que não descendem desta medição."""

    def __init__(self):
        k32.CreateJobObjectW.restype = ctypes.c_void_p
        k32.GetCurrentProcess.restype = ctypes.c_void_p
        # a tarefa do Windows alcança também o neto cujo pai já saiu; sem limites, não muda nada no que roda
        self.tarefa = ctypes.c_void_p(k32.CreateJobObjectW(None, None))
        k32.AssignProcessToJobObject(self.tarefa, ctypes.c_void_p(k32.GetCurrentProcess()))
        # pid -> (pai, nome, chave, caminho, tipo): só processo novo é consultado, para a olhada não pesar
        self.conhecidos: dict[int, tuple] = {}
        self.vistos: dict[tuple[int, int], dict] = {}
        # chave -> (instante, CPU gasta) na olhada anterior
        self.gastos: dict[tuple[int, int], tuple[float, int]] = {}
        self.pior_fora = 0.0
        self.medindo = False
        self.fim = threading.Event()
        self.fio = threading.Thread(target=self._vigiar, daemon=True)

    def _meu(self, pid: int, todos: dict[int, tuple[int, str]]) -> bool:
        alca = k32.OpenProcess(0x1000, False, pid)
        if alca:
            dentro = wt.BOOL()
            k32.IsProcessInJob(ctypes.c_void_p(alca), self.tarefa, ctypes.byref(dentro))
            k32.CloseHandle(ctypes.c_void_p(alca))
            if dentro.value:
                return True
        # o Windows reaproveita números: só é pai quem nasceu antes
        filho = consultar(pid)
        while filho and pid in todos:
            if pid == os.getpid():
                return True
            pid = todos[pid][0]
            pai = consultar(pid)
            if not pai or pai[1] > filho[1]:
                return False
            filho = pai
        return False

    def _cpu_da_tarefa(self) -> int:
        """CPU gasta por esta medição e pelos filhos dela, mesmo os que já saíram, em centenas de ns."""
        conta = (ctypes.c_int64 * 6)()  # JOBOBJECT_BASIC_ACCOUNTING_INFORMATION: usuário e núcleo vêm primeiro
        k32.QueryInformationJobObject(self.tarefa, 1, ctypes.byref(conta), ctypes.sizeof(conta), None)
        return conta[0] + conta[1]

    def _fora(self) -> tuple[float, int]:
        """(instante, CPU gasta pelo que não é da medição)."""
        return time.monotonic(), cpu_da_maquina() - self._cpu_da_tarefa()

    def _gasta_cpu(self, pid: int, chave: tuple[int, int], nucleos: float) -> bool:
        """Passou de `nucleos` desde a olhada anterior. Compilador congelado não gasta."""
        c = consultar(pid)
        if not c or (pid, c[1]) != chave:
            return False
        agora, antes = time.monotonic(), self.gastos.get(chave)
        if antes and agora - antes[0] < CADA_S / 4:
            return False
        self.gastos[chave] = (agora, c[2])
        return antes is not None and c[2] - antes[1] > nucleos * 1e7 * (agora - antes[0])

    def comecar(self) -> None:
        # o que gastaram antes, à espera ou na compilação, não conta
        self.gastos.clear()
        self.medindo = True
        self.cada_um = cpu_de_cada_um()
        self.inicio = self.antes = self._fora()
        self.fio.start()

    def agora(self) -> dict[tuple[int, int], str]:
        """(pid, nascimento) -> caminho de cada um aberto neste instante."""
        todos = retrato()
        antes, self.conhecidos = self.conhecidos, {}
        achados = {}
        for pid, (pai, nome) in todos.items():
            c = antes.get(pid)
            if c is None or c[:2] != (pai, nome):
                caminho, nasceu = (consultar(pid) or ("", 0))[:2]
                linha = linha_de_comando(pid) if nome in NOMES else ""
                que = "compila" if das_frentes(linha) or do_dotnet_das_frentes(pid, nome, linha) else tipo(caminho)
                c = (pai, nome, (pid, nasceu), caminho, que)
            self.conhecidos[pid] = c
            _, _, chave, caminho, que = c
            # antes da medida os compiladores ainda correm: serão congelados
            if que is None or (que == "compila" and not self.medindo):
                continue
            nucleos = NUCLEOS_COMPILADOR if que == "compila" else NUCLEOS
            if que != "sempre" and not (que == "placa" and usa_a_placa(pid)) and not self._gasta_cpu(pid, chave, nucleos):
                continue
            if not self._meu(pid, todos):
                achados[chave] = caminho
        return achados

    def _vigiar(self):
        ultima = False
        while True:
            hora = time.strftime("%H:%M:%S")
            for chave, caminho in self.agora().items():
                v = self.vistos.setdefault(chave, {"caminho": caminho, "de": hora})
                v["ate"] = hora
            fora = self._fora()
            if fora[0] - self.antes[0] >= CADA_S / 4:
                self.pior_fora = max(self.pior_fora, self._nucleos(self.antes, fora))
                self.antes = fora
            if ultima:
                return
            # avisada do fim, olha mais uma vez
            ultima = self.fim.wait(CADA_S)

    @staticmethod
    def _nucleos(antes: tuple[float, int], depois: tuple[float, int]) -> float:
        return max(0.0, (depois[1] - antes[1]) / 1e7 / max(depois[0] - antes[0], 1e-3))

    def cpu_de_fora(self) -> str:
        """Depois de [`terminar`]: quanto o resto da máquina gastou durante a medida."""
        s = max(self.antes[0] - self.inicio[0], 1e-3)
        media = self._nucleos(self.inicio, self.antes)
        todos = retrato()
        gastos = []
        for (pid, nasceu), (nome, cpu) in cpu_de_cada_um().items():
            n = (cpu - self.cada_um.get((pid, nasceu), ("", 0))[1]) / 1e7 / s
            if n >= 0.1 and not self._meu(pid, todos):
                gastos.append((n, f"{nome} {pid}: {n:.1f}"))
        quem = ", ".join(t for _, t in sorted(gastos, reverse=True)[:3])
        return f"CPU de fora: média {media:.1f} núcleos, pior {max(self.pior_fora, media):.1f}{f' ({quem})' if quem else ''}"

    def terminar(self) -> list[str]:
        """Para de vigiar e diz quem cruzou com a medida."""
        self.fim.set()
        self.fio.join()
        return [f"PID {pid} {v['caminho']} ({v['de']} a {v['ate']})" for (pid, _), v in self.vistos.items()]


def uso_da_placa(pids: list[int]) -> int | None:
    """Tempo de placa gasto por estes processos, em centenas de ns; `None` se o Windows não respondeu. Abre outro
    programa: só para quem já parece parado."""
    consulta = (
        "Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -ErrorAction Stop | "
        "ForEach-Object { \"$($_.Name)`t$($_.RunningTime)\" }; 'fim'"
    )
    try:
        saida = subprocess.run(
            ["powershell", "-NoProfile", "-Command", consulta],
            capture_output=True, text=True, errors="replace", creationflags=SEM_JANELA, timeout=30,
        ).stdout.split("\n")
    except (OSError, subprocess.TimeoutExpired):
        return None
    if "fim" not in (x.strip() for x in saida):
        return None
    soma = 0
    for linha in saida:
        nome, _, gasto = linha.strip().partition("\t")
        partes = nome.split("_")
        if partes[0] == "pid" and partes[1:2] and partes[1].isdigit() and int(partes[1]) in pids and gasto.isdigit():
            soma += int(gasto)
    return soma


def despejar(pid: int, arquivo: str) -> bool:
    """Guarda as pilhas de um processo, sem a memória inteira dele."""
    alca = k32.OpenProcess(0x0400 | 0x0010 | 0x0040, False, pid)
    if not alca:
        return False
    alca = ctypes.c_void_p(alca)
    try:
        os.makedirs(os.path.dirname(arquivo), exist_ok=True)
        with open(arquivo, "wb") as f:
            # dados globais, alças, memória apontada pelas pilhas e tempos das linhas de execução
            return bool(ctypes.WinDLL("dbghelp").MiniDumpWriteDump(
                alca, pid, ctypes.c_void_p(msvcrt.get_osfhandle(f.fileno())), 0x1 | 0x4 | 0x40 | 0x1000, None, None, None,
            ))
    except OSError:
        return False
    finally:
        k32.CloseHandle(alca)


class Medido:
    """O comando medido e tudo o que ele abre, vigiado para não segurar a vaga travado."""

    def __init__(self, argumentos: list[str], resumo: str):
        self.resumo = resumo
        k32.CreateJobObjectW.restype = ctypes.c_void_p
        self.tarefa = ctypes.c_void_p(k32.CreateJobObjectW(None, None))
        # nasce suspenso: nenhum filho dele escapa da tarefa
        self.filho = subprocess.Popen(argumentos, creationflags=0x4)
        alca = ctypes.c_void_p(int(self.filho._handle))
        k32.AssignProcessToJobObject(self.tarefa, alca)
        nt.NtResumeProcess(alca)
        self.travou = ""

    def _pids(self) -> list[int]:
        lista = (ctypes.c_size_t * 2049)()  # dois DWORD de contagem e os números
        k32.QueryInformationJobObject(self.tarefa, 3, ctypes.byref(lista), ctypes.sizeof(lista), None)
        return [p for p in lista[1 : 1 + (lista[0] >> 32)] if p]

    def _cpu(self) -> int:
        conta = (ctypes.c_int64 * 6)()
        k32.QueryInformationJobObject(self.tarefa, 1, ctypes.byref(conta), ctypes.sizeof(conta), None)
        return conta[0] + conta[1]

    def _culpado(self) -> tuple[int, str]:
        """O da ponta que mais gastou: os outros só esperam por ele."""
        pids, todos = self._pids(), retrato()
        pais = {todos[p][0] for p in pids if p in todos and todos[p][1] != "conhost.exe"}
        ponta = [p for p in pids if p not in pais and todos.get(p, (0, "conhost.exe"))[1] != "conhost.exe"] or pids
        achados = [(c[2], p, c[0]) for p in ponta if (c := consultar(p))]
        return max(achados)[1:] if achados else (self.filho.pid, "?")

    def esperar(self) -> int:
        desde, antes, cpu, placa, avisou = time.monotonic(), time.monotonic(), self._cpu(), None, False
        while True:
            try:
                return self.filho.wait(OLHA_PARADO_S)
            except subprocess.TimeoutExpired:
                pass
            except BaseException:
                self.filho.kill()
                raise
            agora, gasta = time.monotonic(), self._cpu()
            if gasta - cpu > QUIETO * 1e7 * (agora - antes):
                desde, placa, avisou = agora, None, False
            antes, cpu = agora, gasta
            parado = agora - desde
            if placa is None and parado >= AVISO_PARADO_S / 3:
                # sem resposta do Windows, só a CPU decide
                placa = uso_da_placa(self._pids()) or 0
            if parado < (FIM_PARADO_S if avisou else AVISO_PARADO_S):
                continue
            nova = uso_da_placa(self._pids()) or 0
            if nova - (placa or 0) > QUIETO * 1e7 * parado:
                desde, placa, avisou = agora, None, False
                continue
            pid, caminho = self._culpado()
            if not avisou:
                avisou = True
                print(f"[medida] parada há {parado:.0f} s, sem CPU nem placa: PID {pid} {caminho}", file=sys.stderr, flush=True)
                registrar(f"parada há {parado:.0f} s: PID {pid} {caminho} | {self.resumo}")
                continue
            despejo = os.path.join(RAIZ, "travados", f"{time.strftime('%d%m-%H%M%S')}-{os.path.basename(caminho)}-{pid}.dmp")
            guardou = despejar(pid, despejo)
            self.travou = f"PID {pid} {caminho}, despejo {despejo if guardou else 'não saiu'}"
            k32.TerminateJobObject(self.tarefa, TRAVADA)
            self.filho.wait()
            return TRAVADA


def esperar_fechar(intrusos: Intrusos) -> tuple[bool, str | None]:
    """Dá tempo a quem já está aberto de terminar, com os `cargo` congelados para não abrirem o próximo. Não fecha
    ninguém. Devolve se saíram todos, e o vigia que segura os `cargo`."""
    vigia, presos, limpo, avisados = None, set(), False, set()
    limite = time.monotonic() + ESPERA_ABERTO_S
    while True:
        # a cada volta: outra frente pode ter começado a compilar
        novos = [p for p in so_cargo(compiladores()) if p not in presos]
        if novos:
            presos.update(novos)
            if vigia is None:
                vigia = congelar(novos, ESPERA_ABERTO_S + 60)
            else:
                congelar_mais(vigia, novos, None)
        abertos = intrusos.agora()
        # a CPU só se conhece entre duas olhadas: vale a segunda depois do último cargo parado
        if not abertos and limpo and not novos:
            return True, vigia
        limpo = not abertos
        for chave, caminho in abertos.items():
            if chave not in avisados:
                avisados.add(chave)
                print(f"[medida] já está aberto: PID {chave[0]} {caminho}; espero até {ESPERA_ABERTO_S // 60} min", file=sys.stderr, flush=True)
                registrar(f"espera por PID {chave[0]} {caminho}")
        if time.monotonic() >= limite:
            return False, vigia
        time.sleep(CADA_S)


def travar(caminho: str):
    """Abre e trava o arquivo; `None` se outro processo o tem."""
    try:
        arquivo = open(caminho, "a+b")
    except OSError:
        return None
    try:
        arquivo.seek(0)
        msvcrt.locking(arquivo.fileno(), msvcrt.LK_NBLCK, 1)
        return arquivo
    except OSError:
        arquivo.close()
        return None


def folga_devida(bloco_s: float) -> float:
    return min(FOLGA_MAX_S, max(FOLGA_MIN_S, 2 * bloco_s))


def dever_folga(bloco_s: float) -> None:
    try:
        gravar(FOLGA, {"solta_desde": time.time(), "deve_s": folga_devida(bloco_s)})
    except OSError as e:
        registrar(f"não gravei a folga da compilação: {e}")


def falta_folga() -> float:
    """Segundos que a compilação ainda tem de andar solta; 0 se nada é devido."""
    if os.environ.get("EVENGIA_SEM_FOLGA") == "1":
        return 0.0
    try:
        with open(FOLGA, encoding="utf-8") as f:
            d = json.load(f)
        # relógio acertado para trás não pode alongar a espera
        return max(0.0, d["deve_s"] - max(0.0, time.time() - d["solta_desde"]))
    except (OSError, ValueError, KeyError, TypeError):
        return 0.0


def compilacao_esperando() -> bool:
    """Lote na fila do checar.py ou compilador das frentes aberto."""
    try:
        senhas = os.listdir(FILA_DO_CHECAR)
    except OSError:
        senhas = []
    # só lê o número do nome: travar a senha para ver se está viva atrapalharia quem acaba de criá-la
    if any(len(p := s.split("-", 2)) > 1 and p[1].isdigit() and consultar(int(p[1])) for s in senhas):
        return True
    todos = retrato()
    return any(todos.get(p, (0, ""))[1] in COMPILA_RUST for p in compiladores())


def ha_alguem_antes(minha: str) -> bool:
    """Há senha mais antiga de um processo vivo. Senha de processo morto é retirada."""
    passa = not minha.endswith("-s") and falta_folga() > 0
    for nome in sorted(os.listdir(FILA)):
        if nome >= minha:
            return False
        if passa and nome.endswith("-s"):
            continue
        caminho = os.path.join(FILA, nome)
        orfa = travar(caminho)
        if orfa is None:
            if os.path.exists(caminho):
                return True
            continue
        orfa.close()
        try:
            os.remove(caminho)
        except OSError:
            pass
    return False


def registrar(texto: str) -> None:
    """Quem teve a vez e quando: é por aqui que se liga uma travada a uma medição ou geração."""
    try:
        with open(REGISTRO, "a", encoding="utf-8") as r:
            r.write(f"{time.strftime('%d/%m %H:%M:%S')} {os.getpid()} {texto}\n")
    except OSError:
        pass


def main() -> int:
    argumentos = sys.argv[1:]
    if argumentos[:1] == ["--vigia"]:
        return vigiar(argumentos[1])
    sozinho = argumentos[:1] == ["--sozinho"]
    if sozinho:
        argumentos = argumentos[1:]
    if not argumentos:
        print(__doc__)
        return 2
    os.makedirs(FILA, exist_ok=True)
    # por ordem de chegada; EVENGIA_URGENTE=2 (só com aval do coordenador) passa à frente
    nivel = "0" if os.environ.get("EVENGIA_URGENTE") == "2" else "1"
    for volta in range(VOLTAS):
        if volta:
            time.sleep(PAUSA_S)
        codigo = medir(argumentos, sozinho, nivel)
        if codigo is not None:
            return codigo
        nivel = "1"
    print(f"[medida] desisto depois de {VOLTAS} voltas à fila: sempre havia outro programa aberto. NÃO MEDI", file=sys.stderr)
    registrar(f"desistiu depois de {VOLTAS} voltas | {' '.join(argumentos)[:160]}")
    return CONTAMINADA


def medir(argumentos: list[str], sozinho: bool, nivel: str) -> int | None:
    """Espera a vez e mede. `None` = não mediu, porque um programa ao lado não saiu."""
    minha = f"{nivel}{time.time_ns():020d}-{os.getpid()}{'-s' if sozinho else ''}"
    senha = travar(os.path.join(FILA, minha))
    if senha is None:
        print("não consegui entrar na fila de medida", file=sys.stderr)
        return 1
    vaga, avisou = None, False
    while vaga is None:
        if not ha_alguem_antes(minha):
            vaga = travar(os.path.join(RAIZ, "medida.trava"))
        # com a vaga na mão: o bloco anterior grava o que deve antes de largá-la
        if vaga is not None and sozinho and (falta := falta_folga()) > 0 and compilacao_esperando():
            vaga.close()
            vaga = None
            if not avisou:
                avisou = True
                print(f"[medida] a compilação espera: começo em até {falta:.0f} s", file=sys.stderr, flush=True)
                registrar(f"dá {falta:.0f} s à compilação | {' '.join(argumentos)[:160]}")
            time.sleep(min(falta, 5))
        if vaga is None:
            time.sleep(1)
    senha.close()
    try:
        os.remove(os.path.join(FILA, minha))
    except OSError:
        pass
    resumo = f"{os.getcwd()} | {' '.join(argumentos)[:160]}"
    registrar(f"começou{' sozinho' if sozinho else ''} | {resumo}")
    with vaga:
        if n := soltar_orfaos():
            print(f"[medida] soltei {n} compiladores que outra medição deixou congelados", file=sys.stderr)
            registrar(f"soltou {n} congelados sem vigia")
        intrusos, vigia, parada = Intrusos() if sozinho else None, None, time.monotonic()
        if intrusos:
            # se esta medição for derrubada, ao menos o mínimo fica devido
            dever_folga(0)
            sairam, vigia = esperar_fechar(intrusos)
            if not sairam:
                if vigia is not None:
                    descongelar(vigia)
                dever_folga(time.monotonic() - parada)
                print("[medida] continua aberto: não meço, e volto ao fim da fila", file=sys.stderr, flush=True)
                registrar(f"voltou à fila, programa ao lado não saiu | {resumo}")
                return None
        ativos = compiladores()
        if sozinho and (ativos or vigia):
            if vigia is None:
                vigia = congelar(ativos, LIMITE_S)
            elif not congelar_mais(vigia, ativos, LIMITE_S):
                descongelar(vigia)
                vigia = None
            if vigia is None:
                print("[medida] o vigia não respondeu: não congelo ninguém e não meço", file=sys.stderr)
                registrar(f"desistiu, sem vigia | {resumo}")
                return 1
            print(f"[medida] {len(ativos)} compiladores congelados", file=sys.stderr)
        if intrusos:
            intrusos.comecar()
        cruzaram, fora = [], ""
        try:
            inicio = time.monotonic()
            medido = Medido(argumentos, resumo)
            codigo = medido.esperar()
            gasto = time.monotonic() - inicio
            if intrusos:
                # antes de soltar os compiladores: o que eles gastam depois não é da medida
                cruzaram = intrusos.terminar()
                fora = intrusos.cpu_de_fora()
        finally:
            if vigia is not None:
                descongelar(vigia)
            if sozinho:
                # passado o limite, as compilações já andavam
                dever_folga(min(time.monotonic() - parada, ESPERA_ABERTO_S + LIMITE_S))
        registrar(f"terminou em {gasto:.0f} s, código {codigo}{fora and ', ' + fora} | {resumo}")
        if medido.travou:
            print(f"[medida] TRAVOU, encerrei: {medido.travou}", file=sys.stderr)
            registrar(f"travou e foi encerrada: {medido.travou} | {resumo}")
        if fora:
            print(f"[medida] {fora}", file=sys.stderr)
        if sozinho and gasto >= LIMITE_S:
            print(f"[medida] passou de {LIMITE_S} s: o fim foi medido com compilações, e a medida não vale se elas gastaram CPU", file=sys.stderr)
        if not sozinho:
            print(f"[medida] compiladores ativos no começo: {len(ativos)}", file=sys.stderr)
        if cruzaram:
            print("[medida] MEDIDA CONTAMINADA, REPITA: outro programa da Evengia atrapalhou", file=sys.stderr)
            for c in cruzaram:
                print(f"[medida]   {c}", file=sys.stderr)
                registrar(f"contaminada por {c} | {resumo}")
            return codigo or CONTAMINADA
        return codigo


if __name__ == "__main__":
    sys.exit(main())
