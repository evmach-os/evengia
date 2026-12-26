<#
.SYNOPSIS
    Demonstração automatizada da recarga a quente dos scripts C# da Evengia.

.DESCRIPTION
    1. Compila a solução scripting/ (pule com -SemBuild).
    2. Sobe a FakeEngine (núcleo falso, gRPC em memória) em portas livres, com a API HTTP de controle.
    3. Cria uma pasta temporária com Demo.cs e sobe o evengia-scripthost apontando para ela
       (--parent-pid: o host encerra sozinho quando a FakeEngine sair).
    4. Altera o script várias vezes com o jogo rodando e mede, de fora, quanto tempo leva do salvamento até o
       comportamento novo aparecer (a variável demo_versao, gravada pelo OnTick, na FakeEngine). Compara com o tempo
       medido pelo próprio host (Scripts.ReportStatus).
    5. Introduz um erro de compilação: mostra o diagnóstico com arquivo e linha (estado reportado ao núcleo e
       evengia-scripthost --check) e confere que a versão anterior continua rodando.
    6. Corrige, confirma a recarga e encerra tudo.

    Compatível com Windows PowerShell 5.1 e PowerShell 7.

.PARAMETER Rodadas
    Quantas alterações medir antes do erro de compilação (padrão 5).

.PARAMETER Configuracao
    Debug ou Release (padrão Debug).

.PARAMETER SemBuild
    Não compila a solução antes (usa os binários que já existem).

.PARAMETER ManterTemp
    Não apaga a pasta temporária com o script e os logs.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripting\tools\demo-hot-reload.ps1
#>
[CmdletBinding()]
param(
    [ValidateRange(1, 50)]
    [int]$Rodadas = 5,
    [ValidateSet('Debug', 'Release')]
    [string]$Configuracao = 'Debug',
    [switch]$SemBuild,
    [switch]$ManterTemp
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 3.0
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$MetaMs = 1000
$raiz = Split-Path -Parent $PSScriptRoot
$solucao = Join-Path $raiz 'Evengia.Scripting.sln'
$exeHost = Join-Path $raiz "src\Evengia.ScriptHost\bin\$Configuracao\net10.0\evengia-scripthost.exe"
$exeFake = Join-Path $raiz "tools\Evengia.FakeEngine\bin\$Configuracao\net10.0\Evengia.FakeEngine.exe"
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Write-Etapa([string]$texto) {
    Write-Host ''
    Write-Host "== $texto" -ForegroundColor Cyan
}

function Write-Ok([string]$texto) { Write-Host "   ok: $texto" -ForegroundColor Green }

function Write-Falha([string]$texto) { Write-Host "   FALHA: $texto" -ForegroundColor Red }

function Get-PortaLivre {
    $ouvinte = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
    $ouvinte.Start()
    $porta = $ouvinte.LocalEndpoint.Port
    $ouvinte.Stop()
    return $porta
}

# Script de demonstração: o OnTick grava a versão a cada tick (é o "comportamento" medido).
$modelo = @'
using Evengia.Sdk;

[Script("demo")]
public sealed class Demo : GameScript
{
    private const int Versao = __VERSAO__;

    public override void OnStart(ScriptContext ctx)
    {
        ctx.Log.Info($"demo v{Versao} começou");
    }

    public override void OnTick(ScriptContext ctx, float dt)
    {
        ctx.Vars.Set("demo_versao", Versao);
        if (ctx.Ticks % 30 == 0)
        {
            ctx.Vars.Set("demo_ticks_v" + Versao, ctx.Ticks);
        }
    }
}
'@
$linhaQuebrada = 15  # linha do ctx.Vars.Set("demo_versao", ...) no modelo acima

function Write-Script([string]$arquivo, [int]$versao, [switch]$Quebrado) {
    $texto = $modelo.Replace('__VERSAO__', [string]$versao)
    if ($Quebrado) {
        # Tira o ponto e vírgula: erro CS1002 na linha do Set.
        $texto = $texto.Replace('ctx.Vars.Set("demo_versao", Versao);', 'ctx.Vars.Set("demo_versao", Versao)')
    }
    [System.IO.File]::WriteAllText($arquivo, $texto.Replace("`r`n", "`n"), $utf8)
}

# ---------------------------------------------------------------- HTTP (API de controle da FakeEngine)

Add-Type -AssemblyName System.Net.Http
$handler = New-Object System.Net.Http.HttpClientHandler
$handler.UseProxy = $false
$http = New-Object System.Net.Http.HttpClient($handler)
$http.Timeout = [TimeSpan]::FromSeconds(5)
$script:base = ''

function Invoke-Controle([string]$metodo, [string]$caminho) {
    $url = "$($script:base)$caminho"
    if ($metodo -eq 'POST') {
        $conteudo = New-Object System.Net.Http.StringContent('', $utf8, 'application/json')
        $resposta = $http.PostAsync($url, $conteudo).GetAwaiter().GetResult()
    }
    else {
        $resposta = $http.GetAsync($url).GetAwaiter().GetResult()
    }
    $corpo = $resposta.Content.ReadAsStringAsync().GetAwaiter().GetResult()
    return @{ Codigo = [int]$resposta.StatusCode; Corpo = $corpo }
}

function Get-Var([string]$nome) {
    try {
        $r = Invoke-Controle 'GET' "/vars/$nome"
        if ($r.Codigo -ne 200) { return $null }
        return ($r.Corpo | ConvertFrom-Json).valor
    }
    catch { return $null }
}

function Get-StatusScripts {
    try {
        $r = Invoke-Controle 'GET' '/scripts'
        if ($r.Codigo -ne 200) { return $null }
        return ($r.Corpo | ConvertFrom-Json)
    }
    catch { return $null }
}

function Wait-Ate([scriptblock]$condicao, [int]$timeoutMs, [int]$intervaloMs = 5) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
        if (& $condicao) { return $true }
        Start-Sleep -Milliseconds $intervaloMs
    }
    return [bool](& $condicao)
}

function Format-Diagnostico($d) {
    return "$($d.file)($($d.line),$($d.column)): $($d.severity) $($d.code): $($d.message)"
}

# ---------------------------------------------------------------- execução

$temp = Join-Path ([System.IO.Path]::GetTempPath()) ('evengia-demo-' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$pastaScripts = Join-Path $temp 'scripts'
$arquivoScript = Join-Path $pastaScripts 'Demo.cs'
$logFake = Join-Path $temp 'fake.log'
$logHost = Join-Path $temp 'host.log'
$fake = $null
$hostProc = $null
$medidas = New-Object System.Collections.Generic.List[object]
$falhas = 0

try {
    if (-not $SemBuild) {
        Write-Etapa "compilando $solucao ($Configuracao)"
        & dotnet build $solucao -c $Configuracao --nologo -v q -warnaserror | Out-Host
        if ($LASTEXITCODE -ne 0) { throw "dotnet build falhou (código $LASTEXITCODE)" }
    }
    foreach ($exe in @($exeHost, $exeFake)) {
        if (-not (Test-Path $exe)) { throw "não encontrado: $exe (rode sem -SemBuild)" }
    }

    New-Item -ItemType Directory -Force -Path $pastaScripts | Out-Null
    Write-Script $arquivoScript 1

    $portaGrpc = Get-PortaLivre
    $portaControle = Get-PortaLivre
    $script:base = "http://127.0.0.1:$portaControle"

    Write-Etapa "subindo a FakeEngine (gRPC 127.0.0.1:$portaGrpc, controle $($script:base))"
    $fake = Start-Process -FilePath $exeFake -ArgumentList @('--port', $portaGrpc, '--control-port', $portaControle) `
        -RedirectStandardOutput $logFake -RedirectStandardError "$logFake.err" -NoNewWindow -PassThru
    $null = $fake.Handle
    if (-not (Wait-Ate { try { (Invoke-Controle 'GET' '/estado').Codigo -eq 200 } catch { $false } } 20000 50)) {
        throw 'a FakeEngine não respondeu em 20 s'
    }
    Write-Ok "FakeEngine no ar (pid $($fake.Id))"

    Write-Etapa "subindo o evengia-scripthost com $pastaScripts"
    $argsHost = @('--engine', "tcp://127.0.0.1:$portaGrpc", '--scripts', "`"$pastaScripts`"", '--parent-pid', $fake.Id)
    $hostProc = Start-Process -FilePath $exeHost -ArgumentList $argsHost `
        -RedirectStandardOutput $logHost -RedirectStandardError "$logHost.err" -NoNewWindow -PassThru
    $null = $hostProc.Handle
    $swInicio = [System.Diagnostics.Stopwatch]::StartNew()
    if (-not (Wait-Ate { (Get-Var 'demo_versao') -eq 1 } 60000 20)) {
        throw 'o script v1 não rodou em 60 s (veja o log do host)'
    }
    $status = Get-StatusScripts
    Write-Ok ("v1 rodando {0:N0} ms depois de subir o host (carga inicial com compilação a frio: {1} ms)" -f $swInicio.Elapsed.TotalMilliseconds, $status.lastReloadMs)

    Write-Etapa "alterando o script $Rodadas vez(es) com o jogo rodando"
    $versao = 1
    for ($i = 1; $i -le $Rodadas; $i++) {
        $versao++
        $recargasAntes = (Get-StatusScripts).reloadCount
        Start-Sleep -Milliseconds 400
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        Write-Script $arquivoScript $versao
        $v = $versao
        $viu = Wait-Ate { (Get-Var 'demo_versao') -eq $v } 10000
        $observado = $sw.Elapsed.TotalMilliseconds
        if (-not $viu) {
            Write-Falha "v$versao não apareceu em 10 s"
            $falhas++
            continue
        }
        $null = Wait-Ate { $s = Get-StatusScripts; $null -ne $s -and $s.reloadCount -gt $recargasAntes } 3000 10
        $status = Get-StatusScripts
        $medidas.Add([pscustomobject]@{
                Rodada      = $i
                Versao      = "v$versao"
                ObservadoMs = [math]::Round($observado)
                HostMs      = $status.lastReloadMs
                Recargas    = $status.reloadCount
            })
        Write-Host ("   v{0}: comportamento novo visto em {1,4:N0} ms (host mediu {2} ms do salvamento ao OnStart)" -f $versao, $observado, $status.lastReloadMs)
    }

    Write-Etapa 'introduzindo um erro de compilação'
    $ultimaBoa = $versao
    Start-Sleep -Milliseconds 800
    $antes = Get-Var "demo_ticks_v$ultimaBoa"
    Write-Script $arquivoScript ($versao + 1) -Quebrado
    if (-not (Wait-Ate { $s = Get-StatusScripts; $null -ne $s -and $s.state -eq 'error' } 10000 10)) {
        Write-Falha 'o host não reportou o erro em 10 s'
        $falhas++
    }
    else {
        $status = Get-StatusScripts
        Write-Host '   diagnósticos reportados ao núcleo (Scripts.ReportStatus):'
        foreach ($d in $status.diagnostics) { Write-Host "     $(Format-Diagnostico $d)" -ForegroundColor Yellow }
        $esperado = $status.diagnostics | Where-Object { $_.file -eq 'Demo.cs' -and $_.line -eq $linhaQuebrada -and $_.code -eq 'CS1002' }
        if ($esperado) { Write-Ok "erro CS1002 em Demo.cs linha $linhaQuebrada, como esperado" }
        else { Write-Falha "esperava CS1002 em Demo.cs($linhaQuebrada,...)"; $falhas++ }

        Start-Sleep -Milliseconds 700
        $depois = Get-Var "demo_ticks_v$ultimaBoa"
        if ((Get-Var 'demo_versao') -eq $ultimaBoa -and $null -ne $depois -and $depois -gt $antes) {
            Write-Ok "a v$ultimaBoa continua rodando (demo_ticks_v$ultimaBoa foi de $antes para $depois)"
        }
        else { Write-Falha "a versão anterior parou de rodar"; $falhas++ }
    }

    Write-Host '   evengia-scripthost --check (a validação usada pelo MCP/CLI):'
    # No PowerShell 5.1, stderr de executável com 2>&1 vira ErrorRecord: sem 'Stop' enquanto roda o --check.
    $preferencia = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    $saida = & $exeHost --check --scripts $pastaScripts 2>&1 | ForEach-Object { "$_" }
    $codigo = $LASTEXITCODE
    $ErrorActionPreference = $preferencia
    foreach ($linha in $saida) { Write-Host "     $linha" -ForegroundColor Yellow }
    if ($codigo -eq 1) { Write-Ok '--check saiu com código 1' } else { Write-Falha "--check saiu com código $codigo"; $falhas++ }

    Write-Etapa 'corrigindo o script'
    $versao += 2
    $recargasAntes = (Get-StatusScripts).reloadCount
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Write-Script $arquivoScript $versao
    $v = $versao
    if (Wait-Ate { (Get-Var 'demo_versao') -eq $v } 10000) {
        $observado = $sw.Elapsed.TotalMilliseconds
        $null = Wait-Ate { $s = Get-StatusScripts; $null -ne $s -and $s.reloadCount -gt $recargasAntes } 3000 10
        $status = Get-StatusScripts
        $medidas.Add([pscustomobject]@{
                Rodada      = $Rodadas + 1
                Versao      = "v$versao (após erro)"
                ObservadoMs = [math]::Round($observado)
                HostMs      = $status.lastReloadMs
                Recargas    = $status.reloadCount
            })
        Write-Ok ("v{0} rodando em {1:N0} ms; estado {2}, {3} diagnóstico(s)" -f $versao, $observado, $status.state, @($status.diagnostics).Count)
    }
    else { Write-Falha "v$versao não apareceu em 10 s"; $falhas++ }

    Write-Etapa 'encerrando (POST /sair na FakeEngine; o host sai junto por --parent-pid)'
    $null = Invoke-Controle 'POST' '/sair'
    if (-not $fake.WaitForExit(15000)) { Write-Falha 'a FakeEngine não saiu'; $falhas++ }
    if (-not $hostProc.WaitForExit(20000)) { Write-Falha 'o host não saiu'; $falhas++ }
    else { Write-Ok "host saiu com código $($hostProc.ExitCode)" }

    Write-Etapa 'trechos do log do host'
    Get-Content -Path $logHost -Encoding UTF8 |
        Where-Object { $_ -match 'carga inicial|recarga #|descarregada|compilação falhou|error|encerrad' } |
        ForEach-Object { Write-Host "   $_" }
}
catch {
    Write-Falha $_.Exception.Message
    $falhas++
    foreach ($log in @($logHost, $logFake)) {
        if (Test-Path $log) {
            Write-Host "--- $log" -ForegroundColor DarkGray
            Get-Content -Path $log -Encoding UTF8 -Tail 30 | ForEach-Object { Write-Host "   $_" }
        }
    }
}
finally {
    foreach ($p in @($hostProc, $fake)) {
        if ($null -ne $p -and -not $p.HasExited) {
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        }
    }
    $http.Dispose()
    if (-not $ManterTemp -and (Test-Path $temp)) {
        Start-Sleep -Milliseconds 300
        Remove-Item -Recurse -Force $temp -ErrorAction SilentlyContinue
    }
    elseif (Test-Path $temp) {
        Write-Host "pasta mantida: $temp"
    }
}

Write-Etapa 'resumo'
if ($medidas.Count -gt 0) {
    $medidas | Format-Table -AutoSize | Out-Host
    $obs = $medidas | Measure-Object -Property ObservadoMs -Average -Maximum
    $hst = $medidas | Measure-Object -Property HostMs -Average -Maximum
    Write-Host ("   salvamento → comportamento novo (visto de fora): média {0:N0} ms, pior {1:N0} ms" -f $obs.Average, $obs.Maximum)
    Write-Host ("   salvamento → OnStart da versão nova (medido pelo host): média {0:N0} ms, pior {1:N0} ms" -f $hst.Average, $hst.Maximum)
    if ($obs.Maximum -lt $MetaMs) { Write-Ok "todas as recargas abaixo de $MetaMs ms" }
    else { Write-Falha "alguma recarga passou de $MetaMs ms"; $falhas++ }
}

if ($falhas -gt 0) {
    Write-Host "demo terminou com $falhas falha(s)" -ForegroundColor Red
    exit 1
}
Write-Host 'demo concluída sem falhas' -ForegroundColor Green
exit 0
