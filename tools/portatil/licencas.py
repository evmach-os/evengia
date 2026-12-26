"""Avisos de licença do que a Evengia distribui, e a conferência de que tudo cabe na licença dela.

Grava em crates/exportar/licencas/ o que vai no LICENCAS.txt de cada jogo exportado:

- engine.txt: dependências normais do crate `runtime` (sem as de teste e de compilação), com os
  arquivos de licença de cada pacote do registro do cargo, sem repetir textos iguais;
- dotnet.txt: pacotes do host de scripts autocontido (os do NuGet e o próprio .NET).

    python tools/portatil/licencas.py             grava os dois
    python tools/portatil/licencas.py --conferir  sai com 1 se um deles estiver desatualizado
    python tools/portatil/licencas.py --estudio ARQUIVO
                                                  o mesmo, para tudo o que vai no portátil

Sai com 1 também se qualquer dependência, do jogo ou do Studio, tiver licença fora da lista permitida
ou nenhuma declarada. Rode de novo quando o Cargo.lock ou os pacotes do NuGet mudarem.
"""

import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SAIDA = REPO / "crates/exportar/licencas/engine.txt"
SAIDA_DOTNET = REPO / "crates/exportar/licencas/dotnet.txt"
HOST = REPO / "scripting/src/Evengia.ScriptHost"
TEXTOS = Path(__file__).resolve().parent / "textos"
DO_JOGO = ("runtime",)
DO_ESTUDIO = ("runtime", "cli", "editor", "mcp")
ALVO = "x86_64-pc-windows-msvc"
# Compatíveis com a licença da Evengia: nada de GPL, LGPL ou AGPL (as OFL e UFL são de fontes, que vão junto sem virar parte do código).
PERMISSIVAS = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-1-Clause", "BSD-2-Clause",
    "BSD-3-Clause", "ISC", "Zlib", "0BSD", "CC0-1.0", "Unlicense", "Unicode-3.0", "Unicode-DFS-2016",
    "BSL-1.0", "OFL-1.1", "Ubuntu-font-1.0", "LicenseRef-UFL-1.0", "NCSA", "CDLA-Permissive-2.0",
    "MPL-2.0", "bzip2-1.0.6",
}
# Dependências de compilação que trazem código C posto dentro do executável.
EMBUTIDAS = {"lua-src"}
NOME = re.compile(r"^(un)?licen[cs]e|^copying|^copyright|^notice|^ofl|^ufl", re.I)


def permitida(expressao: str) -> bool:
    """Alguma alternativa (OR) da expressão tem só licenças permitidas (AND)."""
    e = expressao.replace("/", " OR ").replace("(", " ( ").replace(")", " ) ")
    fichas = re.findall(r"\(|\)|\bOR\b|\bAND\b|[^\s()]+(?:\s+WITH\s+[^\s()]+)?", e)
    fichas = [re.sub(r"\s+", " ", f) for f in fichas]
    pos = 0

    def fator():
        nonlocal pos
        f = fichas[pos]
        pos += 1
        if f == "(":
            v = ou()
            pos += 1
            return v
        return f in PERMISSIVAS

    def e_():
        nonlocal pos
        v = fator()
        while pos < len(fichas) and fichas[pos] == "AND":
            pos += 1
            v = fator() and v
        return v

    def ou():
        nonlocal pos
        v = e_()
        while pos < len(fichas) and fichas[pos] == "OR":
            pos += 1
            v = e_() or v
        return v

    return ou()


def pacotes(raizes):
    r = subprocess.run(
        ["cargo", "metadata", "--offline", "--format-version", "1", "--filter-platform", ALVO],
        cwd=REPO, capture_output=True, check=True)
    d = json.loads(r.stdout)
    por_id = {p["id"]: p for p in d["packages"]}
    nos = {n["id"]: n for n in d["resolve"]["nodes"]}
    fila = [p["id"] for p in d["packages"] if p["name"] in raizes and not p["source"]]
    if len(fila) != len(raizes):
        raise SystemExit(f"nem todos os crates {raizes} estão no workspace")
    vistos = set(fila)
    while fila:
        for dep in nos[fila.pop()]["deps"]:
            normal = any(k["kind"] is None for k in dep["dep_kinds"])
            normal = normal or por_id[dep["pkg"]]["name"] in EMBUTIDAS
            if normal and dep["pkg"] not in vistos:
                vistos.add(dep["pkg"])
                fila.append(dep["pkg"])
    return sorted((por_id[i] for i in vistos if por_id[i]["source"]),
                  key=lambda p: (p["name"], p["version"]))


def textos(pacote):
    pasta = Path(pacote["manifest_path"]).parent
    achados = [f for f in sorted(pasta.rglob("*"))
               if f.is_file() and len(f.relative_to(pasta).parts) <= 3 and NOME.match(f.name)
               and f.suffix.lower() not in {".rs", ".py", ".toml", ".json", ".html", ".hbs"}]
    if pacote.get("license_file"):
        f = pasta / pacote["license_file"]
        if f.is_file() and f not in achados:
            achados.append(f)
    for f in achados:
        t = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip("\ufeff\n ")
        if t:
            yield "\n".join(linha.rstrip() for linha in t.split("\n"))
    if pacote["name"] == "lua-src":
        # o LICENSE do pacote é de quem o empacotou; o do Lua fica no fim do lua.h
        achado = False
        for f in sorted(pasta.glob("lua-*/lua.h")):
            m = re.search(r"/\*{20,}\n(\* Copyright \(C\).*?)\n\*{20,}/",
                          f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n"), re.S)
            if m:
                achado = True
                yield "Lua\n\n" + re.sub(r"^\* ?", "", m.group(1), flags=re.M)
        if not achado:
            raise SystemExit(f"{pasta}: sem o aviso de licença do Lua em lua.h")


def pasta_nuget():
    return Path(os.environ.get("NUGET_PACKAGES") or Path.home() / ".nuget/packages")


def pacotes_dotnet():
    """(nome, versão, licença, direitos, endereço) do que o host autocontido leva."""
    ativos = HOST / "obj/project.assets.json"

    def ler():
        """Os pacotes restaurados, se incluem o .NET que vai junto."""
        if not ativos.is_file():
            return None
        d = json.loads(ativos.read_text(encoding="utf-8"))
        quadro = next(iter(d["project"]["frameworks"].values()))
        tem = any(".Runtime." in p["name"] for p in quadro.get("downloadDependencies", []))
        return d if tem else None

    d = ler()
    if d is None:
        # sem o alvo, a restauração deixa de fora o .NET do host autocontido
        subprocess.run(["dotnet", "restore", str(HOST), "-r", "win-x64", "-p:SelfContained=true"],
                       cwd=REPO, check=True)
        d = ler()
        if d is None:
            raise SystemExit(f"{ativos}: a restauração não trouxe o .NET do host autocontido")
    achados = {}
    for nome, p in next(iter(d["targets"].values())).items():
        # sem `runtime`, o pacote só serve para compilar
        if p["type"] == "package" and p.get("runtime"):
            n, v = nome.split("/")
            achados[n] = (v, v)
    quadro = next(iter(d["project"]["frameworks"].values()))
    for p in quadro.get("downloadDependencies", []):
        # o de área de trabalho é baixado junto, mas o host é de console e não o leva
        if ".Runtime." in p["name"] and "WindowsDesktop" not in p["name"]:
            v = p["version"].strip("[]").split(",")[0]
            # a correção instalada muda de máquina para máquina: na lista, só a versão principal
            achados[p["name"]] = (v, ".".join(v.split(".")[:2]))
    for n, (v, mostrada) in sorted(achados.items()):
        pasta = pasta_nuget() / n.lower() / v.lower()
        espec = next(pasta.glob("*.nuspec"), None)
        if espec is None:
            raise SystemExit(f"{n} {v} não está em {pasta}: rode dotnet restore {HOST}")
        dados = {}
        for e in ET.parse(espec).getroot().iter():
            campo = e.tag.rsplit("}", 1)[-1]
            if campo in ("license", "copyright", "projectUrl"):
                dados[campo] = e
        lic = dados.get("license")
        expressao = lic.text.strip() if lic is not None and lic.get("type") == "expression" else ""
        direitos, site = ((dados[c].text or "").strip() if c in dados else ""
                          for c in ("copyright", "projectUrl"))
        yield n, mostrada, expressao, direitos, site


def gerar_dotnet():
    lista, ruins = [], []
    for nome, versao, licenca, direitos, site in pacotes_dotnet():
        if not licenca or not permitida(licenca):
            ruins.append(f"{nome} {versao}: {licenca or 'sem expressão de licença'}")
        linha = f"- {nome} {versao} ({licenca or 'ver o texto'}) {site}".rstrip()
        lista.append(f"{linha}\n  {direitos}" if direitos else linha)
    partes = ["Bibliotecas do programa que executa os scripts C#\n\n" + "\n".join(lista)]
    # os pacotes do NuGet só dizem o nome da licença; os textos ficam no repositório
    partes += [f.read_text(encoding="utf-8").strip() for f in sorted(TEXTOS.glob("*.txt"))]
    risco = "\n\n" + "-" * 80 + "\n\n"
    return risco.join(partes) + "\n", ruins


def gerar(raizes, titulo):
    lista, por_texto, ruins, sem_texto = [], {}, [], []
    for p in pacotes(raizes):
        nome = f"{p['name']} {p['version']}"
        licenca = p["license"] or "ver o texto"
        # só com arquivo, sem expressão: alguém precisa ler e decidir
        if not p["license"] or not permitida(p["license"]):
            ruins.append(f"{nome}: {licenca}")
        lista.append(f"- {nome} ({licenca}) {p.get('repository') or ''}".rstrip())
        achou = False
        for t in textos(p):
            achou = True
            chave = re.sub(r"\s+", " ", t)
            por_texto.setdefault(chave, (t, []))[1].append(nome)
        if not achou:
            autores = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in p.get("authors") or [])
            sem_texto.append(f"- {nome} ({licenca}): {autores or 'os autores do ' + p['name']}")
    partes = [f"{titulo}\n\n" + "\n".join(lista)]
    if sem_texto:
        partes.append("Pacotes sem arquivo de licença próprio (vale o texto padrão da licença "
                      "indicada, reproduzido abaixo), com os autores declarados\n\n"
                      + "\n".join(sem_texto))
    for t, nomes in sorted(por_texto.values(), key=lambda x: x[1][0]):
        partes.append("Texto de licença de: " + ", ".join(sorted(set(nomes))) + "\n\n" + t)
    risco = "\n\n" + "-" * 80 + "\n\n"
    return risco.join(partes) + "\n", ruins


def main():
    args = sys.argv[1:]
    engine, ruins = gerar(DO_JOGO, "Bibliotecas de código aberto no executável do jogo")
    dotnet, r = gerar_dotnet()
    ruins += r
    estudio, r = gerar(DO_ESTUDIO, "Bibliotecas de código aberto nos executáveis da Evengia")
    ruins += [x for x in r if x not in ruins]
    for r in ruins:
        print(f"licença fora da lista permitida: {r}", file=sys.stderr)
    falhou = bool(ruins)
    if "--estudio" in args:
        saidas = [(Path(args[args.index("--estudio") + 1]), estudio + "\n" + "=" * 80 + "\n\n" + dotnet)]
    else:
        saidas = [(SAIDA, engine), (SAIDA_DOTNET, dotnet)]
    for arquivo, texto in saidas:
        if "--conferir" in args:
            atual = arquivo.read_text(encoding="utf-8") if arquivo.is_file() else ""
            if atual != texto:
                print(f"{arquivo} está desatualizado: rode python tools/portatil/licencas.py",
                      file=sys.stderr)
                falhou = True
        else:
            arquivo.parent.mkdir(parents=True, exist_ok=True)
            arquivo.write_text(texto, encoding="utf-8", newline="\n")
            print(f"{arquivo}: {len(texto) // 1024} KiB")
    return 1 if falhou else 0


if __name__ == "__main__":
    sys.exit(main())
