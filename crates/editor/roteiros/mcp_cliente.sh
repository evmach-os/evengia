#!/usr/bin/env bash
# Cliente MCP mínimo (curl) para o roteiro `mcp.ron`: espera o editor anunciar o servidor em
# <projeto>/.evengia/editor.json, inicializa a sessão, cria uma nuvem (autor Claude) e pede
# prints medindo o tempo de ida e volta.
# Uso: mcp_cliente.sh <pasta do projeto> <pasta de saída>
set -euo pipefail
PROJETO="$1"
SAIDA="$2"
mkdir -p "$SAIDA"
for _ in $(seq 1 120); do
    [ -f "$PROJETO/.evengia/editor.json" ] && break
    sleep 1
done
END=$(sed -n 's/.*"mcp_http": *"\([^"]*\)".*/\1/p' "$PROJETO/.evengia/editor.json")
URL="http://$END/mcp"
echo "MCP em $URL"
H=(-H "Content-Type: application/json" -H "Accept: application/json, text/event-stream")
SESSAO=$(curl -s -D - -o "$SAIDA/initialize.json" "${H[@]}" "$URL" \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"roteiro-curl","version":"1"}}}' \
    | tr -d '\r' | sed -n 's/^[Mm]cp-[Ss]ession-[Ii]d: *//p')
echo "sessão $SESSAO"
H+=(-H "Mcp-Session-Id: $SESSAO" -H "MCP-Protocol-Version: 2025-06-18")
curl -s -o /dev/null "${H[@]}" "$URL" -d '{"jsonrpc":"2.0","method":"notifications/initialized"}'
chamar() {
    local id="$1" nome="$2" args="$3" arquivo="$4"
    curl -s -o "$SAIDA/$arquivo" -w "$nome: %{time_total} s\n" "${H[@]}" "$URL" \
        -d "{\"jsonrpc\":\"2.0\",\"id\":$id,\"method\":\"tools/call\",\"params\":{\"name\":\"$nome\",\"arguments\":$args}}"
}
chamar 2 fonte_criar '{"tipo":"nuvem","id":"nuvem_claude","umidade":0.9,"altitude":8}' fonte.json
chamar 3 print '{"camera":"editor"}' print_editor.json
chamar 4 print '{"camera":"editor","largura":1280,"altura":720}' print_editor_720p.json
chamar 5 print '{"camera":"cam_principal","visualizacao":"temperatura"}' print_temperatura.json
chamar 6 print '{"camera":""}' print_ativa.json
