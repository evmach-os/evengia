<#
.SYNOPSIS
  Sobe a engine com o adaptador nativo do ModBridge e roda o host C# do ModBridge contra ela.

.DESCRIPTION
  1. Compila e sobe o exemplo `modbridge_ponte` (engine + API gRPC + Control API do ModBridge em
     127.0.0.1:<Porta>) e espera a linha EVENGIA_MODBRIDGE_PRONTO.
  2. Copia os scripts/projeto escolhidos do repositório do ModBridge para uma pasta temporária
     (o repositório do ModBridge não é alterado).
  3. Roda o host do ModBridge (`ModBridge.Host`) com MODBRIDGE_CONTROL=tcp://127.0.0.1:<Porta>,
     --once <Ticks> e --no-state, e mostra a saída.
  4. Encerra a engine (e apaga a cópia).

  O host vem de -HostExe, ou da saída de compilação do repositório do ModBridge
  (host\src\ModBridge.Host\bin\{Release,Debug}\net10.0\ModBridge.Host.exe, a mais recente), ou é
  compilado com --artifacts-path numa pasta temporária (bin e obj fora do repositório dele).

.EXAMPLE
  pwsh crates/api/tools/modbridge_demo.ps1
  pwsh crates/api/tools/modbridge_demo.ps1 -Exemplo host/examples/geral/04-CompanheiroAmigo -Ticks 300
#>
[CmdletBinding()]
param(
    [int]$Porta = 47910,
    [string]$Exemplo = "host/scripts",
    [int]$Ticks = 400,
    [string]$ModBridge = (Join-Path $PSScriptRoot "..\..\..\..\modbridge"),
    [string]$HostExe = "",
    [int]$SegundosEngine = 600
)

$ErrorActionPreference = "Stop"
$raiz = (Resolve-Path (Join-Path $PSScriptRoot "..\..\..")).Path
$alvo = Join-Path $raiz "target\c-api"
$env:CARGO_TARGET_DIR = $alvo

Write-Host "== compilando o exemplo modbridge_ponte =="
# pelo cmd: a saída de erro do cargo (o progresso) não vira erro do PowerShell 5.1
& cmd /c "cargo build -p api --example modbridge_ponte 2>&1" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "cargo build falhou" }
$engineExe = Join-Path $alvo "debug\examples\modbridge_ponte.exe"

if (-not $HostExe) {
    # a saída de compilação mais recente do repositório do ModBridge
    $achado = @("Release", "Debug") |
        ForEach-Object { Join-Path $ModBridge "host\src\ModBridge.Host\bin\$_\net10.0\ModBridge.Host.exe" } |
        Where-Object { Test-Path $_ } |
        Sort-Object { (Get-Item $_).LastWriteTime } -Descending |
        Select-Object -First 1
    if ($achado) { $HostExe = $achado }
}
if (-not $HostExe) {
    $saida = Join-Path $env:TEMP "evengia-modbridge-host"
    Write-Host "== compilando o host do ModBridge em $saida =="
    # --artifacts-path: bin e obj ficam na pasta temporária (o repositório do ModBridge não muda)
    & cmd /c "dotnet build `"$(Join-Path $ModBridge 'host\src\ModBridge.Host\ModBridge.Host.csproj')`" --artifacts-path `"$saida`" -m:2 -nr:false 2>&1" | Out-Host
    $codigoBuild = $LASTEXITCODE
    & cmd /c "dotnet build-server shutdown 2>&1" | Out-Null
    if ($codigoBuild -ne 0) { throw "dotnet build do host falhou" }
    $HostExe = Join-Path $saida "bin\ModBridge.Host\debug\ModBridge.Host.exe"
}
Write-Host "host: $HostExe"

$origem = Join-Path $ModBridge $Exemplo
if (-not (Test-Path $origem)) { throw "exemplo '$origem' não existe" }
$copia = Join-Path $env:TEMP ("evengia-mb-exemplo-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
Copy-Item -Recurse $origem $copia
$modo = if (Test-Path (Join-Path $copia "modbridge.project.json")) { "--project" } else { "--scripts" }

$log = Join-Path $env:TEMP ("evengia-mb-engine-" + [guid]::NewGuid().ToString("N").Substring(0, 8) + ".log")
$engine = $null
$codigo = 1
try {
    Write-Host "== subindo a engine (porta $Porta) =="
    $engine = Start-Process -FilePath $engineExe -ArgumentList @("--porta", "$Porta", "--segundos", "$SegundosEngine") `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err" -PassThru -WindowStyle Hidden
    $prazo = (Get-Date).AddSeconds(120)
    $pronto = $null
    while (-not $pronto) {
        if ((Get-Date) -gt $prazo) { throw "a engine não ficou pronta em 120 s (veja $log)" }
        if ($engine.HasExited) { throw "a engine saiu (código $($engine.ExitCode); veja $log.err)" }
        Start-Sleep -Milliseconds 200
        if (Test-Path $log) { $pronto = Select-String -Path $log -Pattern "EVENGIA_MODBRIDGE_PRONTO" -SimpleMatch | Select-Object -First 1 }
    }
    Write-Host $pronto.Line

    Write-Host "== host do ModBridge: $Exemplo ($modo, $Ticks ticks) =="
    $env:MODBRIDGE_CONTROL = "tcp://127.0.0.1:$Porta"
    & $HostExe $modo $copia --control "tcp://127.0.0.1:$Porta" --once $Ticks --no-state | Out-Host
    $codigo = $LASTEXITCODE
    Write-Host "== host terminou com código $codigo =="
}
finally {
    if ($engine -and -not $engine.HasExited) {
        Stop-Process -Id $engine.Id -Force -ErrorAction SilentlyContinue
        $engine.WaitForExit(5000) | Out-Null
    }
    if ($engine) {
        # o projeto temporário do exemplo (apagado por ele mesmo quando sai sozinho)
        Remove-Item -Recurse -Force (Join-Path $env:TEMP ("evengia-api-modbridge-" + $engine.Id)) -ErrorAction SilentlyContinue
    }
    Remove-Item -Recurse -Force $copia -ErrorAction SilentlyContinue
    if ($codigo -eq 0) {
        Remove-Item -Force $log, "$log.err" -ErrorAction SilentlyContinue
    }
    else {
        Write-Host "log da engine (mantido por causa da falha): $log"
    }
}
exit $codigo
