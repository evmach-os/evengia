-- Preâmbulo dos scripts Lua: módulos, contexto e registro. Recebe os textos dos arquivos e o compilador.
local textos, compilar = ...
local evengia = evengia
local carregados, scripts, contextos = {}, {}, {}

math.randomseed(0) -- sorteio igual a cada carga

local function modulo(arquivo)
  local m = carregados[arquivo]
  if m == nil then
    carregados[arquivo] = false -- ciclo de require devolve false em vez de não acabar
    m = compilar(arquivo, textos[arquivo])()
    if m == nil then m = true end
    carregados[arquivo] = m
  end
  return m
end

function require(nome)
  local arquivo = tostring(nome):gsub("%.lua$", ""):gsub("%.", "/") .. ".lua"
  if textos[arquivo] == nil then
    error("módulo '" .. tostring(nome) .. "' não existe em scripts/", 2)
  end
  return modulo(arquivo)
end

local function registrar(nivel, origem, ...)
  local partes = table.pack(...)
  for i = 1, partes.n do partes[i] = tostring(partes[i]) end
  evengia.Engine.Log { level = nivel, source = origem, message = table.concat(partes, " ") }
end

function print(...) registrar("info", "script", ...) end

local function contexto(nome)
  local origem = "script:" .. nome
  return {
    name = nome,
    step = 0,
    time = 0,
    lostTime = 0,
    vars = {
      get = function(v, padrao)
        local ok, r = pcall(evengia.Game.GetVar, { name = v })
        if ok then return r end
        if tostring(r):find("não existe", 1, true) then return padrao end
        error(r, 2)
      end,
      set = function(v, valor) evengia.Game.SetVar { name = v, value = valor } end,
    },
    log = {
      info = function(...) registrar("info", origem, ...) end,
      warn = function(...) registrar("warn", origem, ...) end,
      error = function(...) registrar("error", origem, ...) end,
    },
  }
end

local ganchos = { "onStart", "onTick", "onEvent", "onStop" }

function __abrir(arquivo)
  local s = modulo(arquivo)
  if type(s) ~= "table" then return end
  for _, g in ipairs(ganchos) do
    if type(s[g]) == "function" then
      scripts[#scripts + 1] = s
      return #scripts, s.name, s.order, s.priority == "critical", s.every
    end
  end
end

function __chamar(numero, gancho, nome, passo, tempo, perdido, argumento)
  local f = scripts[numero][gancho]
  if not f then return end
  local ctx = contextos[numero]
  if not ctx then
    ctx = contexto(nome)
    contextos[numero] = ctx
  end
  ctx.step, ctx.time, ctx.lostTime = passo, tempo, perdido
  f(ctx, argumento)
end
