<#
.SYNOPSIS
    Monta o portátil autocontido da Evengia: dist\evengia-portatil-<versão>\ e o .zip.

.DESCRIPTION
    1. Compila com o perfil `dist` (release sem depuração, símbolos tirados, LTO fina; ver o
       Cargo.toml da raiz) e a CRT estática (RUSTFLAGS=-C target-feature=+crt-static só neste
       build, alvo x86_64-pc-windows-msvc explícito para os scripts de build e macros não
       herdarem a flag), numa pasta de compilação própria (target\dist): evengia, evengia-mcp,
       evengia-editor e evengia-runtime. Antes, confere se a lista de licenças que vai no jogo
       exportado (crates\exportar\licencas\) acompanha o Cargo.lock e o NuGet, e para se alguma for
       incompatível com a licença da Evengia; os caminhos desta
       máquina saem dos executáveis (--remap-path-prefix).
    2. Publica o host de scripts C# autocontido (dotnet publish -r win-x64 --self-contained:
       leva o .NET e o Roslyn; o Engine o acha ao lado dos executáveis, e o C# roda dentro do
       processo do jogo),
       com a licença e os avisos de terceiros do .NET.
    3. Roda `evengia dist --portatil --zip`: copia bin\, assets\, templates\ (com templates\jogos\),
       exemplos\, docs\, o add-on do Blender (tools\evengia-blender\, GPL, com a licença), os
       atalhos .cmd e o LEIA-ME-PORTATIL.md de tools\portatil\raiz\, confere as DLLs
       importadas (o equivalente ao `dumpbin /dependents`: sem VCRUNTIME/MSVCP) e mede o
       tamanho (critério: < 5 GB).
    Se o dumpbin do Visual Studio estiver instalado, mostra também o `dumpbin /dependents` dos
    quatro executáveis.

.PARAMETER Saida
    Pasta de saída (padrão: dist na raiz do repositório).

.PARAMETER SemCompilar
    Pula a compilação (usa o que já está em target\dist).

.PARAMETER Alvo
    Pasta de compilação (padrão: target\dist na raiz do repositório).

.PARAMETER ComMudancas
    Aceita mudanças sem commit. Sem isto, para: o commit gravado no Studio e nos jogos exportados
    diria outra coisa. Para montar enquanto a árvore muda, use uma cópia separada (git worktree).

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File tools\portatil.ps1
#>
param(
    [string]$Saida = "",
    [switch]$SemCompilar,
    [string]$Alvo = "",
    [switch]$ComMudancas
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if ($Saida -eq "") { $Saida = Join-Path $repo 'dist' }
if ($Alvo -eq "") { $Alvo = Join-Path $repo 'target\dist' }
$triplo = 'x86_64-pc-windows-msvc'
$release = Join-Path $alvo "$triplo\dist"
$host_pub = Join-Path $alvo 'scripthost'
$licencas = Join-Path $alvo 'LICENCAS-TERCEIROS.txt'

function Invoke-Etapa([string]$titulo, [scriptblock]$bloco) {
    Write-Host ""
    Write-Host "== $titulo" -ForegroundColor Cyan
    $t = [Diagnostics.Stopwatch]::StartNew()
    & $bloco
    if ($LASTEXITCODE -ne 0) { throw "$titulo falhou (código $LASTEXITCODE)" }
    Write-Host ("   ({0:N0} s)" -f $t.Elapsed.TotalSeconds)
}

Push-Location $repo
try {
    if (-not $SemCompilar) {
        $python = Get-Command python -ErrorAction SilentlyContinue
        if ($python) {
            Invoke-Etapa "licenças das bibliotecas" {
                & $python.Source (Join-Path $PSScriptRoot 'portatil\licencas.py') --conferir
            }
            Invoke-Etapa "avisos de licença do Studio" {
                & $python.Source (Join-Path $PSScriptRoot 'portatil\licencas.py') --estudio $licencas
            }
        } else {
            throw "sem Python no PATH: as licenças das bibliotecas não podem ser conferidas (tools\portatil\licencas.py)"
        }
        # o LICENCAS.txt de cada jogo exportado aponta para o código desta versão
        $commit = git rev-parse HEAD
        if ($LASTEXITCODE -ne 0) { $commit = '' }
        elseif (git status --porcelain --untracked-files=no) {
            if (-not $ComMudancas) { throw "há mudanças sem commit: faça o commit, use uma cópia separada ou -ComMudancas" }
            $commit = "$commit-com-mudancas"
        }
        $antes = @{
            CARGO_TARGET_DIR = $env:CARGO_TARGET_DIR
            RUSTFLAGS = $env:RUSTFLAGS
            CARGO_ENCODED_RUSTFLAGS = $env:CARGO_ENCODED_RUSTFLAGS
            EVENGIA_COMMIT = $env:EVENGIA_COMMIT
        }
        $env:EVENGIA_COMMIT = $commit
        $env:CARGO_TARGET_DIR = $alvo
        # separadas por 0x1F: os caminhos podem ter espaços. A última regra que casa é a que vale.
        $cargo_home = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
        $env:RUSTFLAGS = $null
        $env:CARGO_ENCODED_RUSTFLAGS = @(
            '-C', 'target-feature=+crt-static',
            "--remap-path-prefix=$env:USERPROFILE=usuario",
            "--remap-path-prefix=$cargo_home=cargo",
            "--remap-path-prefix=$repo=evengia"
        ) -join [string][char]0x1F
        try {
            Invoke-Etapa "cargo build --profile dist (CRT estática) em $alvo" {
                # as ferramentas de IA (feature `ia`) já entram no build padrão do cli
                cargo build --profile dist --target $triplo -p cli -p editor -p runtime
            }
        } finally {
            $env:CARGO_TARGET_DIR = $antes.CARGO_TARGET_DIR
            $env:RUSTFLAGS = $antes.RUSTFLAGS
            $env:CARGO_ENCODED_RUSTFLAGS = $antes.CARGO_ENCODED_RUSTFLAGS
            $env:EVENGIA_COMMIT = $antes.EVENGIA_COMMIT
        }
        if (Test-Path $host_pub) { Remove-Item -Recurse -Force $host_pub }
        Invoke-Etapa "dotnet publish do host de scripts (autocontido, win-x64)" {
            dotnet publish scripting/src/Evengia.ScriptHost -c Release -r win-x64 --self-contained true -o $host_pub
        }
        # o jogo carrega o .NET desta pasta, no próprio processo: sem um destes, dependeria do .NET
        # instalado na máquina
        foreach ($nome in 'evengia-scripthost.exe', 'evengia-scripthost.dll', 'evengia-scripthost.deps.json',
            'evengia-scripthost.runtimeconfig.json', 'hostfxr.dll', 'hostpolicy.dll', 'coreclr.dll',
            'System.Private.CoreLib.dll', 'Evengia.Sdk.dll', 'Microsoft.CodeAnalysis.CSharp.dll') {
            if (-not (Test-Path (Join-Path $host_pub $nome))) { throw "o host de scripts saiu sem $nome" }
        }
        # o jogo exportado repete estes textos no LICENCAS.txt
        $dotnet = Split-Path -Parent (Get-Command dotnet).Source
        foreach ($par in @(@('LICENSE.txt', 'LICENCA-DOTNET.txt'), @('ThirdPartyNotices.txt', 'THIRD-PARTY-NOTICES.txt'))) {
            $texto = Join-Path $dotnet $par[0]
            if (Test-Path $texto) {
                Copy-Item $texto (Join-Path $host_pub $par[1])
            } else {
                Write-Warning "sem $($par[0]) em ${dotnet}: o host vai sem esse texto"
            }
        }
    }

    $dumpbin = $null
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (Test-Path $vswhere) {
        $vs = & $vswhere -latest -products * -property installationPath
        if ($vs) {
            $dumpbin = Get-ChildItem -Path (Join-Path $vs 'VC\Tools\MSVC') -Recurse -Filter dumpbin.exe -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -like '*Hostx64\x64*' } | Select-Object -First 1
        }
    }
    if ($dumpbin) {
        Write-Host ""
        Write-Host "== dumpbin /dependents" -ForegroundColor Cyan
        foreach ($exe in 'evengia', 'evengia-mcp', 'evengia-editor', 'evengia-runtime') {
            $deps = & $dumpbin.FullName /nologo /dependents (Join-Path $release "$exe.exe") |
                Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
            Write-Host ("   {0}: {1}" -f $exe, ($deps -join ', '))
            if ($deps | Where-Object { $_ -match '^(vcruntime|msvcp)' }) {
                throw "$exe.exe depende do redistribuível do Visual C++"
            }
        }
    }

    if (-not $SemCompilar -and (git rev-parse HEAD) -ne ($commit -replace '-com-mudancas$', '')) {
        throw "o commit mudou durante a compilação: monte de novo, numa cópia separada"
    }
    if (-not $SemCompilar -and -not $ComMudancas -and (git status --porcelain --untracked-files=no)) {
        throw "os arquivos mudaram durante a compilação: monte de novo, numa cópia separada"
    }
    Invoke-Etapa "evengia dist --portatil --zip" {
        & (Join-Path $release 'evengia.exe') dist --portatil --zip --repo $repo --bins $release --host $host_pub --licencas $licencas --saida $Saida
    }
} finally {
    Pop-Location
}
