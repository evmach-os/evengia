---@meta
-- Gerado pela Evengia a partir de proto/evengia/v1. Não edite: é refeito ao abrir o projeto.

---@alias Valor boolean|number|string|Vec3|Valor[]|nil

---@class Evento
---@field type string
---@field step integer
---@field time_s number
---@field source string
---@field target string
---@field data table<string, Valor>

---@class Contexto
---@field name string Nome do script.
---@field step integer Passo da simulação.
---@field time number Tempo simulado, s.
---@field lostTime number Tempo simulado perdido, s: a soma do dt dos onTick interrompidos pelo tempo máximo desde o último que chegou ao fim.
---@field vars { get: (fun(nome: string, padrao: any): any), set: fun(nome: string, valor: Valor) }
---@field log { info: fun(texto: any), warn: fun(texto: any), error: fun(texto: any) }

--- O que cada arquivo de scripts/ devolve. Arquivo sem isso é só módulo dos outros (`require`).
---@class Script
---@field order? integer Ordem de execução (menor primeiro; empate pelo nome).
---@field priority? "normal"|"critical" "critical" = roda em todo passo, sem esperar o orçamento de tempo dos scripts.
---@field every? integer De quantos em quantos passos o onTick roda (padrão 1). O dt traz o tempo de todos eles. Não vale para "critical".
---@field onStart? fun(ctx: Contexto)
---@field onTick? fun(ctx: Contexto, dt: number)
---@field onEvent? fun(ctx: Contexto, e: Evento)
---@field onStop? fun(ctx: Contexto)
