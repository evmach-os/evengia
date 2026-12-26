//! O básico de Lua e TypeScript: o script é chamado, lê e escreve variável, recebe evento; erro mostra arquivo e linha; e
//! laço infinito é interrompido sem derrubar o jogo.

mod apoio;

use apoio::Jogo;
use world::Value;

const LUA: &str = r#"
local script = {}
function script.onStart(ctx)
  ctx.vars.set("comecou", true)
end
function script.onTick(ctx, dt)
  ctx.vars.set("ticks", ctx.vars.get("ticks", 0) + 1)
end
function script.onEvent(ctx, e)
  if e.type == "teste.oi" then ctx.vars.set("ouvi", e.data.numero * 2) end
end
return script
"#;

const TS: &str = r#"
interface Conta { total: number }
const conta: Conta = { total: 0 };
export default {
  onStart(ctx) { ctx.vars.set("comecou", true); },
  onTick(ctx, dt: number) { conta.total++; ctx.vars.set("ticks", ctx.vars.get("ticks", 0) + 1); },
  onEvent(ctx, e) { if (e.type === "teste.oi") ctx.vars.set("ouvi", (e.data.numero as number) * 2); },
} satisfies Script;
"#;

fn funciona(arquivo: &str, texto: &str) {
    let j = Jogo::abrir(&[(arquivo, texto)]);
    j.passos(3);
    j.evento("teste.oi", 21);
    j.passos(2);
    assert_eq!(j.var("comecou"), Some(Value::Bool(true)));
    assert_eq!(j.var("ticks"), Some(Value::Int(5)));
    assert_eq!(j.var("ouvi"), Some(Value::Int(42)));
}

fn erro_com_linha(arquivo: &str, texto: &str, linha: u32) {
    let j = Jogo::abrir(&[(arquivo, texto)]);
    let s = j.estado();
    assert!(s.has_errors(), "{s:?}");
    let d = &s.diagnosticos[0];
    assert_eq!(d.arquivo, format!("scripts/{arquivo}"), "{d}");
    assert_eq!(d.linha, linha, "{d}");
}

/// Interrompido, desligado depois de três estouros com um aviso só, o jogo segue, e volta quando o arquivo é salvo.
/// `linhas`: onde o lugar apontado pode cair.
fn laco_infinito(arquivo: &str, texto: &str, linhas: std::ops::RangeInclusive<u32>, bom: &str) {
    let j = Jogo::abrir(&[(arquivo, texto)]);
    j.passos(10);
    assert_eq!(j.passo(), 10);
    let s = j.estado();
    assert_eq!(s.diagnosticos.len(), 1, "um aviso só: {s:?}");
    let d = &s.diagnosticos[0];
    assert_eq!(d.codigo, "EVS0021", "{d}");
    assert_eq!(d.arquivo, format!("scripts/{arquivo}"), "{d}");
    assert!(linhas.contains(&d.linha), "{d}");
    j.escrever(arquivo, bom);
    assert!(j.esperar(|j| !j.estado().has_errors()), "{:?}", j.estado());
    j.passos(2);
    assert_eq!(j.var("ticks"), Some(Value::Int(2)));
}

#[test]
fn lua_funciona() {
    funciona("a.lua", LUA);
}

/// Ticks adiados viram um só, com o tempo de todos somado, e `every` conta passos. Vale igual nas duas linguagens.
/// `pesado` passa do orçamento do passo (4 ms). O tempo máximo da chamada é o maior que o projeto aceita: aqui só se
/// conta o que foi adiado, e uma chamada cortada no meio levaria consigo os passos que juntou.
fn tempo_nao_se_perde(ext: &str, pesado: &str, leve: &str) {
    const FOLGA: Option<i64> = Some(60_000);
    let (a, b) = (format!("a.{ext}"), format!("b.{ext}"));
    let (c, d) = (format!("c.{ext}"), format!("d.{ext}"));
    let p = |n: &str| pesado.replace("NOME", n);
    let l = |n: &str| leve.replace("NOME", n);
    let (pa, pb, lc, ld) = (p("a"), p("b"), l("c"), l("d"));
    let todos = [
        (a.as_str(), pa.as_str()),
        (b.as_str(), pb.as_str()),
        (c.as_str(), lc.as_str()),
        (d.as_str(), ld.as_str()),
    ];
    let j = Jogo::com_tempo_maximo(FOLGA, api::engine::Ritmo::Adaptativo, &todos);
    j.tocar_ate(40);
    let passos = j.passo() as i64;
    assert!(!j.estado().has_errors(), "{:?}", j.estado());
    assert!(j.inteiro("a") < passos, "algum tick foi adiado");
    // dois passos à mão entregam o que faltava, inclusive a quem roda de 2 em 2
    j.passos(2);
    for n in ["a", "b"] {
        let (tempo, total) = (j.numero(&format!("{n}_tempo")), j.tempo());
        assert!((tempo - total).abs() < 1e-3, "{n}: {tempo} de {total} s");
    }
    let j = Jogo::com_tempo_maximo(FOLGA, api::engine::Ritmo::Fixo(1.0 / 60.0), &todos);
    j.passos(10);
    assert!(!j.estado().has_errors(), "{:?}", j.estado());
    let n = ["a", "b", "c", "d"].map(|n| j.inteiro(n));
    assert_eq!(n, [10, 10, 5, 5], "no ritmo fixo nada é adiado");
}

#[test]
fn lua_tempo_adiado_chega_somado() {
    tempo_nao_se_perde(
        "lua",
        "local s, n, t = {}, 0, 0\nfunction s.onTick(ctx, dt)\n  local x = 0\n  for i = 1, 250000 do x = x + i % 7 end\n  n = n + 1; t = t + dt\n  ctx.vars.set('NOME', n); ctx.vars.set('NOME_tempo', t)\nend\nreturn s\n",
        "local s, n = { every = 2 }, 0\nfunction s.onTick(ctx, dt) n = n + 1; ctx.vars.set('NOME', n) end\nreturn s\n",
    );
}

#[test]
fn typescript_tempo_adiado_chega_somado() {
    tempo_nao_se_perde(
        "ts",
        "let n = 0, t = 0;\nexport default {\n  onTick(ctx, dt: number) {\n    let x = 0;\n    for (let i = 0; i < 300000; i++) x += i % 7;\n    n++; t += dt; ctx.vars.set('NOME', n); ctx.vars.set('NOME_tempo', t);\n  },\n} satisfies Script;\n",
        "let n = 0;\nexport default { every: 2, onTick(ctx, dt: number) { n++; ctx.vars.set('NOME', n); } } satisfies Script;\n",
    );
}

#[test]
fn lua_erro_mostra_arquivo_e_linha() {
    erro_com_linha("a.lua", "local x = 1\n\nlocal y = = 2\n", 3);
}

#[test]
fn lua_laco_infinito_e_interrompido() {
    laco_infinito(
        "a.lua",
        "return {\n  onTick = function()\n    while true do end\n  end,\n}\n",
        3..=3,
        LUA,
    );
}

#[test]
fn typescript_funciona() {
    funciona("a.ts", TS);
}

#[test]
fn javascript_roda_junto_com_typescript() {
    let j = Jogo::abrir(&[
        (
            "a.js",
            "import { dobro } from \"./conta\";\nexport default {\n  onStart(ctx) { ctx.vars.set(\"dobro\", dobro(21)); },\n  onTick() { nada.aqui; },\n};\n",
        ),
        (
            "conta.ts",
            "export const dobro = (n: number): number => n * 2;\n",
        ),
    ]);
    assert_eq!(j.var("dobro"), Some(Value::Int(42)), "{:?}", j.estado());
    j.passos(2);
    assert_eq!(j.passo(), 2, "a exceção do .js não para o jogo");
}

#[test]
fn typescript_erro_mostra_arquivo_e_linha() {
    // sintaxe na conversão e, com os tipos já fora, exceção na carga
    erro_com_linha("a.ts", "const x: number = 1;\n\nconst y = = 2;\n", 3);
    erro_com_linha(
        "b.ts",
        "interface A {\n  b: number;\n}\nconst a: A | null = null;\na!.b;\nexport default {};\n",
        5,
    );
}

#[test]
fn typescript_laco_infinito_e_interrompido() {
    laco_infinito(
        "a.ts",
        "export default {\n  onTick(): void {\n    for (;;) {}\n  },\n};\n",
        // o QuickJS não guarda a linha de um laço vazio: aponta o começo da função ou do arquivo
        1..=3,
        TS,
    );
}

/// Salvar, listar e carregar de dentro do script, que chama a engine fora do Tokio.
fn salva_e_carrega(arquivo: &str, texto: &str) {
    let j = Jogo::abrir(&[(arquivo, texto)]);
    j.evento("teste.salvar", 0);
    j.passos(1);
    assert_eq!(j.var("lista"), Some(Value::Int(1)), "{:?}", j.estado());
    assert_eq!(j.var("valor"), Some(Value::Int(2)));
    j.evento("teste.carregar", 0);
    j.passos(1);
    assert_eq!(j.var("valor"), Some(Value::Int(1)), "{:?}", j.estado());
}

#[test]
fn lua_salva_e_carrega() {
    salva_e_carrega(
        "a.lua",
        r#"
local script = {}
function script.onEvent(ctx, e)
  if e.type == "teste.salvar" then
    ctx.vars.set("valor", 1)
    evengia.Snapshots.Save { name = "t0" }
    ctx.vars.set("valor", 2)
    ctx.vars.set("lista", #evengia.Snapshots.List({}).snapshots)
  elseif e.type == "teste.carregar" then
    evengia.Snapshots.Load { name = "t0" }
  end
end
return script
"#,
    );
}

#[test]
fn typescript_salva_e_carrega() {
    salva_e_carrega(
        "a.ts",
        r#"
export default {
  onEvent(ctx, e) {
    if (e.type === "teste.salvar") {
      ctx.vars.set("valor", 1);
      evengia.Snapshots.Save({ name: "t0" });
      ctx.vars.set("valor", 2);
      ctx.vars.set("lista", evengia.Snapshots.List({}).snapshots.length);
    } else if (e.type === "teste.carregar") {
      evengia.Snapshots.Load({ name: "t0" });
    }
  },
} satisfies Script;
"#,
    );
}
