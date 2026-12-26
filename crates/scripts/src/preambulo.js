// Preâmbulo dos scripts TypeScript: a tabela `evengia`, o contexto e o registro. As funções internas somem do global
// antes de o primeiro script ser chamado.
(() => {
  const api = globalThis.__api;
  const evengia = {};
  globalThis.__funcoes.forEach(([servico, nome], i) => {
    (evengia[servico] ??= {})[nome] = (pedido) => JSON.parse(api(i, JSON.stringify(pedido ?? {})));
  });
  Object.values(evengia).forEach(Object.freeze);
  globalThis.evengia = Object.freeze(evengia);

  // sorteio igual a cada carga
  let semente = 0x6d2b79f5;
  Math.random = () => {
    semente = (semente + 0x6d2b79f5) | 0;
    let t = Math.imul(semente ^ (semente >>> 15), 1 | semente);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };

  const texto = (v) => (typeof v === "string" ? v : v instanceof Error ? String(v) : JSON.stringify(v) ?? String(v));
  const registro = (source) => {
    const nivel = (level) => (...v) => {
      evengia.Engine.Log({ level, source, message: v.map(texto).join(" ") });
    };
    return { info: nivel("info"), warn: nivel("warn"), error: nivel("error"), log: nivel("info") };
  };
  globalThis.console = registro("script");

  const ganchos = ["onStart", "onTick", "onEvent", "onStop"];
  const scripts = [];
  const contextos = [];
  const contexto = (name) => ({
    name,
    step: 0,
    time: 0,
    lostTime: 0,
    vars: {
      get(nome, padrao) {
        try {
          return evengia.Game.GetVar({ name: nome });
        } catch (e) {
          if (String(e.message).includes("não existe")) return padrao;
          throw e;
        }
      },
      set(name, value) {
        evengia.Game.SetVar({ name, value });
      },
    },
    log: registro("script:" + name),
  });

  globalThis.__abrir = (modulo) => {
    const s = modulo.default;
    if (s === null || typeof s !== "object" || !ganchos.some((g) => typeof s[g] === "function")) return null;
    scripts.push(s);
    return JSON.stringify({ numero: scripts.length - 1, name: s.name, order: s.order, priority: s.priority, every: s.every });
  };

  globalThis.__chamar = (numero, gancho, nome, passo, tempo, perdido, argumento) => {
    const s = scripts[numero];
    if (typeof s[gancho] !== "function") return;
    const ctx = (contextos[numero] ??= contexto(nome));
    ctx.step = passo;
    ctx.time = tempo;
    ctx.lostTime = perdido;
    s[gancho](ctx, JSON.parse(argumento));
  };
})();
