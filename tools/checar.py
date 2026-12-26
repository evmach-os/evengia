"""Checagem leve com vaga: no máximo quatro compilações ao mesmo tempo, por ordem de chegada.

Uma por pasta alvo: o cargo só deixa uma compilar de cada vez, e a segunda gastaria a vaga parada. Ela espera na fila,
e quem vem depois com outra pasta passa.

Uso: python tools/checar.py <frente> <comando...>
Ex.: python tools/checar.py sim cargo check -p sim-core --all-targets

Cada pasta alvo é de uma árvore só (o nome dela fica em <pasta>/dona.txt): o cargo compara apenas datas, e duas árvores
na mesma pasta recebem o programa uma da outra sem aviso. Lote que entra na árvore por conta própria (`cd` dentro do
script) diz qual é com EVENGIA_ARVORE=<pasta da árvore>.

Roda em prioridade baixa, com 7 tarefas e pasta alvo própria no SSD (D:). Senha e vaga são travas de
arquivo do sistema: se o processo morrer, elas se soltam sozinhas.
"""
import ctypes
import msvcrt
import os
import shutil
import subprocess
import sys
import time

VAGAS = 4
# As travas ficam no lugar de sempre, para valer entre todas as cópias do projeto.
RAIZ = os.environ.get("EVENGIA_TRAVAS", "F:/evengia-target")
ALVO = os.environ.get("EVENGIA_ALVO", "D:/evengia-target")
LIVRE_MINIMO_GB = 80
FILA = os.path.join(RAIZ, "fila")


class Tarefa:
    """Prende este processo e os filhos numa tarefa do Windows: encerrar o python do checar.py encerra tudo o que ele
    abriu, e só isso. Nunca encerre "a árvore" pelo número do pai: o Windows reaproveita números, e isso já derrubou
    pedidos de outras frentes."""

    def __init__(self):
        self.k = ctypes.WinDLL("kernel32", use_last_error=True)
        self.k.CreateJobObjectW.restype = ctypes.c_void_p
        self.k.GetCurrentProcess.restype = ctypes.c_void_p
        self.k.AssignProcessToJobObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        self.k.SetInformationJobObject.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32]
        self.job = self.k.CreateJobObjectW(None, None)
        self.fechar_junto(True)
        self.k.AssignProcessToJobObject(self.job, self.k.GetCurrentProcess())

    def fechar_junto(self, sim: bool):
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION (144 bytes); LimitFlags fica no byte 16
        dados = (ctypes.c_uint32 * 36)()
        dados[4] = 0x2000 if sim else 0
        self.k.SetInformationJobObject(self.job, 9, dados, ctypes.sizeof(dados))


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


def trava_da_pasta(chave: str):
    return travar(os.path.join(RAIZ, f"pasta-{chave}.trava"))


def pasta_ocupada(chave: str) -> bool:
    trava = trava_da_pasta(chave)
    if trava is None:
        return True
    trava.close()
    return False


def ha_alguem_antes(minha: str) -> bool:
    """Há senha mais antiga de um processo vivo que já poderia compilar. Senha de processo morto é retirada."""
    for nome in sorted(os.listdir(FILA)):
        if nome >= minha:
            return False
        caminho = os.path.join(FILA, nome)
        orfa = travar(caminho)
        if orfa is None:
            if os.path.exists(caminho) and not pasta_ocupada(nome.split("-", 2)[2]):
                return True
            continue
        orfa.close()
        try:
            os.remove(caminho)
        except OSError:
            pass
    return False


def raiz_da_arvore() -> str | None:
    pasta = os.path.realpath(os.environ.get("EVENGIA_ARVORE") or os.getcwd())
    while not os.path.exists(os.path.join(pasta, ".git")):
        pai = os.path.dirname(pasta)
        if pai == pasta:
            return None
        pasta = pai
    return os.path.normcase(pasta).replace("\\", "/")


def marcar_cache(alvo: str) -> None:
    """O cargo só marca a pasta que ele mesmo cria, e a engine reconhece a de compilação por essa marca."""
    marca = os.path.join(alvo, "CACHEDIR.TAG")
    if not os.path.exists(marca):
        with open(marca, "w", encoding="utf-8", newline="\n") as f:
            f.write("Signature: 8a477f597d28d172789f06886806bc55\n# Pasta de compilação, criada pelo tools/checar.py.\n")


def recusa_da_pasta(alvo: str, raiz: str | None) -> str | None:
    """Motivo para não compilar em `alvo`; na primeira vez, a pasta vazia passa a ser da árvore."""
    if raiz is None:
        return "não sei de que árvore é este lote: rode de dentro dela ou defina EVENGIA_ARVORE=<pasta da árvore>"
    marca = os.path.join(alvo, "dona.txt")
    try:
        with open(marca, encoding="utf-8") as f:
            dona = f.read().strip()
    except FileNotFoundError:
        if os.path.isdir(alvo) and os.listdir(alvo):
            return (
                f"{alvo} já tem compilações e não diz de que árvore são. Use um nome novo de pasta; ou, se ela só serviu "
                f"a esta árvore, escreva {raiz} em {marca}"
            )
        os.makedirs(alvo, exist_ok=True)
        with open(marca, "w", encoding="utf-8") as f:
            f.write(raiz)
        marcar_cache(alvo)
        return None
    if dona == raiz:
        marcar_cache(alvo)
        return None
    return f"{alvo} é da árvore {dona}, e este lote é de {raiz}: use outro nome de pasta"


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    frente, comando = sys.argv[1], sys.argv[2:]
    os.makedirs(FILA, exist_ok=True)
    os.makedirs(ALVO, exist_ok=True)
    livre = shutil.disk_usage(ALVO).free >> 30
    if livre < LIVRE_MINIMO_GB:
        print(f"só {livre} GB livres em {ALVO}: avise o coordenador antes de compilar", file=sys.stderr)
        return 1
    alvo, raiz = os.path.join(ALVO, frente), raiz_da_arvore()
    if raiz is None:
        print(recusa_da_pasta(alvo, raiz), file=sys.stderr)
        return 1
    # EVENGIA_URGENTE=1 passa à frente; só com o aval do coordenador
    urgente = "0" if os.environ.get("EVENGIA_URGENTE") == "1" else "1"
    # EVENGIA_URGENTE=2: antes de todos; so para o lote que o coordenador disser
    hora = time.time_ns() // (1000 if os.environ.get("EVENGIA_URGENTE") == "2" else 1)
    urgente = "0" if os.environ.get("EVENGIA_URGENTE") == "2" else urgente
    # a mesma frente em outro disco é outra pasta
    disco = os.path.splitdrive(os.path.abspath(ALVO))[0].rstrip(":").upper()
    chave = frente if disco == "D" else f"{frente}@{disco}"
    minha = f"{urgente}{hora:020d}-{os.getpid()}-{chave}"
    senha = travar(os.path.join(FILA, minha))
    if senha is None:
        print("não consegui entrar na fila de compilação", file=sys.stderr)
        return 1
    vaga = pasta = None
    while vaga is None:
        if not ha_alguem_antes(minha) and (pasta := trava_da_pasta(chave)) is not None:
            for i in range(VAGAS):
                vaga = travar(os.path.join(RAIZ, f"vaga{i}.trava"))
                if vaga is not None:
                    break
            else:
                pasta.close()
        if vaga is None:
            time.sleep(1)
    senha.close()
    try:
        os.remove(os.path.join(FILA, minha))
    except OSError:
        pass
    with vaga, pasta:
        # com a trava da pasta na mão: duas árvores não a tomam ao mesmo tempo
        if recusa := recusa_da_pasta(alvo, raiz):
            print(recusa, file=sys.stderr)
            return 1
        ambiente = dict(
            os.environ,
            CARGO_TARGET_DIR=alvo,
            CARGO_BUILD_JOBS="7",
            CARGO_INCREMENTAL=os.environ.get("CARGO_INCREMENTAL", "1"),
        )
        baixa = subprocess.IDLE_PRIORITY_CLASS
        tarefa = Tarefa()
        codigo = subprocess.run(comando, env=ambiente, creationflags=baixa).returncode
        # fim normal: o que um filho deixou de propósito (ex.: servidor de PDB compartilhado) continua vivo
        tarefa.fechar_junto(False)
        return codigo


if __name__ == "__main__":
    sys.exit(main())
