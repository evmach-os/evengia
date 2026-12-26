//! C# no processo, com o host já compilado (`dotnet build scripting/Evengia.Scripting.sln`).

mod apoio;

use apoio::Jogo;
use world::Value;

fn script(corpo: &str) -> String {
    format!(
        "using Evengia.Sdk;\n\n[Script(\"teste\")]\npublic sealed class Teste : GameScript\n{{\n{corpo}\n}}\n"
    )
}

#[test]
fn roda_no_passo_recarrega_e_o_replay_e_identico() {
    let corpo = |v: i32| {
        script(&format!(
            r#"    public override void OnStart(ScriptContext ctx) => ctx.Vars.Set("versao", {v});

    public override void OnTick(ScriptContext ctx, float dt)
    {{
        ctx.Vars.Set("ticks", ctx.Vars.Get("ticks", 0) + 1);
        ctx.Vars.Set("passo_visto", (long)ctx.Step);
    }}

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {{
        if (e.Type == "teste.oi")
        {{
            ctx.Vars.Set("ouvi", e.Get("numero", 0) * 2);
        }}
    }}

    public override void OnStop(ScriptContext ctx) => ctx.Vars.Set("parou", {v});"#
        ))
    };
    let j = Jogo::abrir(&[("Teste.cs", &corpo(1))]);
    assert_eq!(j.var("versao"), Some(Value::Int(1)), "{:?}", j.estado());
    j.handle
        .with_mut(|e| e.start_replay_recording("replays/teste.evreplay"))
        .expect("gravar");
    j.evento("teste.oi", 21);
    j.passos(30);
    assert_eq!(j.var("ticks"), Some(Value::Int(30)), "um tick por passo");
    assert_eq!(j.var("passo_visto"), Some(Value::Int(j.passo() as i64)));
    assert_eq!(j.var("ouvi"), Some(Value::Int(42)));
    j.handle
        .with_mut(|e| e.stop_replay_recording())
        .expect("parar");
    let r = j
        .handle
        .with_mut(|e| e.play_replay("replays/teste.evreplay"))
        .expect("replay");
    assert!(r.relatorio.ok(), "{:?}", r.relatorio);

    j.escrever("Teste.cs", &corpo(2));
    assert!(j.esperar(|j| j.var("versao") == Some(Value::Int(2))));
    assert_eq!(j.var("parou"), Some(Value::Int(1)));
    j.escrever("Teste.cs", "using Evengia.Sdk;\nint quebrado = ;\n");
    assert!(j.esperar(|j| j.estado().has_errors()));
    let d = &j.estado().diagnosticos[0];
    assert_eq!(
        (d.arquivo.as_str(), d.linha),
        ("scripts/Teste.cs", 2),
        "{d}"
    );
}

#[test]
fn laco_infinito_e_recursao_sem_fim_nao_derrubam_o_jogo() {
    let laco = script(
        "    public override void OnTick(ScriptContext ctx, float dt)\n    {\n        while (true) { }\n    }",
    );
    let recursao = script("    private static int F(int n) => F(n + 1) + 1;\n\n    public override void OnTick(ScriptContext ctx, float dt)\n    {\n        ctx.Vars.Set(\"antes\", true);\n        F(0);\n    }")
        .replace("Teste ", "Fundo ")
        .replace("\"teste\"", "\"fundo\"");
    let j = Jogo::abrir(&[("Teste.cs", &laco), ("Fundo.cs", &recursao)]);
    // os dois passam do orçamento, então se alternam: três estouros levam mais de três passos
    j.passos(12);
    assert_eq!(j.passo(), 12);
    assert_eq!(j.var("antes"), Some(Value::Bool(true)));
    let s = j.estado();
    assert!(
        s.diagnosticos.iter().any(|d| d.codigo == "EVS0021"),
        "{s:?}"
    );
}

fn pesado(nome: &str) -> String {
    format!(
        r#"using System.Diagnostics;

[Script("{nome}")]
public sealed class {nome} : GameScript
{{
    private long _ticks;
    private double _tempo;
    private string _eventos = "";

    private static void Gastar(int ms)
    {{
        var t = Stopwatch.StartNew();
        while (t.ElapsedMilliseconds < ms) {{ }}
    }}

    public override void OnTick(ScriptContext ctx, float dt)
    {{
        Gastar(30);
        ctx.Vars.Set("{nome}", ++_ticks);
        ctx.Vars.Set("{nome}_tempo", _tempo += dt);
    }}

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {{
        if (e.Type == "teste.oi")
        {{
            Gastar(10);
            ctx.Vars.Set("{nome}_eventos", _eventos += e.Get("numero", 0) + ";");
        }}
        else if (e.Type == "game.stop")
        {{
            ctx.Vars.Set("{nome}_parou", true);
        }}
    }}
}}
"#
    )
}

/// Com o menu aberto, os ticks adiados não podem rodar: seria um script agindo com o jogo parado.
#[test]
fn com_o_jogo_parado_nenhum_tick_roda_e_os_eventos_chegam() {
    let nomes = ["a", "b", "c"];
    // só em tempo real sobra tick adiado: cabe um pesado por passo, e os outros dois ficam devendo
    let j = Jogo::no_ritmo(
        api::engine::Ritmo::Adaptativo,
        &[
            ("A.cs", &pesado("a")),
            ("B.cs", &pesado("b")),
            ("C.cs", &pesado("c")),
        ],
    );
    j.tocar_ate(10);
    let antes = nomes.map(|n| j.inteiro(n));
    assert!(antes.iter().sum::<i64>() <= j.passo() as i64, "{antes:?}");
    // o aviso da própria pausa chega com o jogo já parado
    for n in nomes {
        let parou = format!("{n}_parou");
        assert!(
            j.esperar(|j| j.var(&parou) == Some(Value::Bool(true))),
            "{n}"
        );
    }
    // o que é disparado no mundo é entrada gravada: espera o passo seguinte
    j.evento("teste.oi", 7);
    // o laço da engine chama os scripts a cada 250 ms com o jogo parado
    std::thread::sleep(std::time::Duration::from_millis(800));
    let agora = nomes.map(|n| j.inteiro(n));
    assert_eq!(agora, antes, "tick com o jogo parado");
    assert_eq!(j.var("a_eventos"), None);
    j.passos(1);
    for (n, antes) in nomes.into_iter().zip(antes) {
        let v = j.var(&format!("{n}_eventos"));
        assert_eq!(v, Some(Value::Text("7;".into())), "{n}");
        assert_eq!(j.inteiro(n), antes + 1, "{n}");
    }
}

fn volante() -> String {
    script("    private long _ticks;\n\n    public override void OnTick(ScriptContext ctx, float dt) => ctx.Vars.Set(\"volante\", ++_ticks);")
        .replace("[Script(\"teste\")]", "[Script(\"volante\", Order = 9, Priority = ScriptPriority.Critical)]")
}

/// Em tempo real, o orçamento segura quem pesa. Os números dependem da máquina; o que não pode mudar é isto.
#[test]
fn em_tempo_real_o_pesado_e_adiado_e_o_critico_roda_em_todo_passo() {
    let j = Jogo::no_ritmo(
        api::engine::Ritmo::Adaptativo,
        &[
            ("Volante.cs", &volante()),
            ("A.cs", &pesado("a")),
            ("B.cs", &pesado("b")),
            ("C.cs", &pesado("c")),
        ],
    );
    for n in 1..=8 {
        j.evento("teste.oi", n);
    }
    j.tocar_ate(40);
    let passos = j.passo() as i64;
    assert_eq!(j.inteiro("volante"), passos, "o crítico nunca é adiado");
    let v = ["a", "b", "c"].map(|n| j.inteiro(n));
    let (menor, maior) = (*v.iter().min().expect("3"), *v.iter().max().expect("3"));
    // 30 ms já passam do orçamento: nunca cabem dois pesados no mesmo passo, e ninguém fica para trás
    assert!(v.iter().sum::<i64>() <= passos, "{v:?} em {passos} passos");
    assert!(menor > 0 && maior - menor <= 1, "rodízio: {v:?}");
    // um passo dado à mão não adia: entrega o que faltava, com o tempo todo somado
    j.passos(1);
    for (n, antes) in ["a", "b", "c"].into_iter().zip(v) {
        assert_eq!(j.inteiro(n), antes + 1, "{n}");
        let (tempo, total) = (j.numero(&format!("{n}_tempo")), j.tempo());
        assert!((tempo - total).abs() < 1e-3, "{n}: {tempo} de {total} s");
        let v = j.var(&format!("{n}_eventos"));
        assert_eq!(v, Some(Value::Text("1;2;3;4;5;6;7;8;".into())), "{n}");
    }
    assert!(!j.estado().has_errors(), "{:?}", j.estado());
}

/// No ritmo fixo o relógio não decide nada: o mesmo resultado em qualquer máquina.
#[test]
fn no_ritmo_fixo_nada_e_adiado_e_every_conta_passos() {
    let cada = |nome: &str, resto: &str| {
        script(&format!(
            "    private long _ticks; private double _tempo; private string _passos = \"\";\n\n    public override void OnTick(ScriptContext ctx, float dt)\n    {{\n        ctx.Vars.Set(\"{nome}\", ++_ticks); ctx.Vars.Set(\"{nome}_tempo\", _tempo += dt); ctx.Vars.Set(\"{nome}_passos\", _passos += ctx.Step + \";\");\n    }}"
        ))
        .replace("[Script(\"teste\")]", &format!("[Script(\"{nome}\"{resto})]"))
        .replace("class Teste", &format!("class C{nome}"))
    };
    let j = Jogo::abrir(&[
        ("A.cs", &pesado("a")),
        ("B.cs", &pesado("b")),
        ("D.cs", &cada("d", ", Every = 2")),
        ("E.cs", &cada("e", ", Every = 2")),
        ("F.cs", &cada("f", ", Every = 3")),
        (
            "G.cs",
            &cada("g", ", Every = 5, Priority = ScriptPriority.Critical"),
        ),
    ]);
    j.passos(12);
    let n = ["a", "b", "d", "e", "f", "g"].map(|n| j.inteiro(n));
    assert_eq!(n, [12, 12, 6, 6, 4, 12]);
    let passos = |n: &str| match j.var(&format!("{n}_passos")) {
        Some(Value::Text(t)) => t,
        v => panic!("{n}: {v:?}"),
    };
    // os dois de 2 em 2 se alternam, pela ordem do nome
    assert_eq!(passos("d"), "2;4;6;8;10;12;");
    assert_eq!(passos("e"), "1;3;5;7;9;11;");
    assert_eq!(passos("f"), "3;6;9;12;");
    // quem roda menos recebe o tempo de todos os passos: não anda mais devagar
    for n in ["d", "f", "g"] {
        let (tempo, total) = (j.numero(&format!("{n}_tempo")), j.tempo());
        assert!((tempo - total).abs() < 1e-3, "{n}: {tempo} de {total} s");
    }
    let s = j.estado();
    assert!(
        s.diagnosticos.iter().any(|d| d.codigo == "EVS0023"),
        "{s:?}"
    );
    assert!(!s.has_errors(), "{s:?}");
    // com os dois pesados, a conta fecha e o painel recebe nome e ms
    j.passos(110);
    let s = j.estado();
    assert_eq!(s.pesados.len(), 2, "{s:?}");
    assert!(
        s.pesados
            .iter()
            .all(|(n, us)| (n == "a" || n == "b") && *us >= 30_000),
        "{s:?}"
    );
}

/// O `SaveAsync` guarda o mundo do instante do pedido e não segura o passo; quem lista ou carrega logo depois acha o
/// arquivo, e fechar o jogo em seguida não o perde.
#[test]
fn script_salva_lista_e_carrega() {
    let j = Jogo::abrir(&[(
        "Teste.cs",
        &script(
            r#"    private Task<SnapshotInfo>? _salvando;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        if (_salvando is { IsCompleted: true } t)
        {
            _salvando = null;
            ctx.Vars.Set("gravou", t.IsFaulted ? t.Exception!.InnerException!.Message : t.Result.SizeBytes > 0 ? t.Result.Name : "vazio");
        }
    }

    public override void OnEvent(ScriptContext ctx, GameEvent e)
    {
        switch (e.Type)
        {
            case "teste.salvar":
                ctx.Vars.Set("valor", 1);
                _salvando = ctx.Save.SaveAsync("t0");
                ctx.Vars.Set("valor", 2);
                ctx.Vars.Set("sincrono", ctx.Save.Save("t1").Name);
                break;
            case "teste.carregar":
                ctx.Save.Load("t0");
                ctx.Vars.Set("lista", ctx.Save.List().Count);
                break;
            case "teste.sair":
                _ = ctx.Save.SaveAsync("saida");
                break;
        }
    }"#,
        ),
    )]);
    let texto = |j: &Jogo, v: &str| j.var(v).and_then(|v| v.as_str().map(str::to_string));
    j.evento("teste.salvar", 0);
    j.passos(1);
    assert_eq!(
        texto(&j, "sincrono").as_deref(),
        Some("t1"),
        "{:?}",
        j.estado()
    );
    assert!(j.esperar(|j| {
        j.passos(1);
        j.var("gravou").is_some()
    }));
    assert_eq!(texto(&j, "gravou").as_deref(), Some("t0"));
    assert_eq!(j.var("valor"), Some(Value::Int(2)));
    j.evento("teste.carregar", 0);
    j.passos(1);
    assert_eq!(j.var("lista"), Some(Value::Int(2)), "{:?}", j.estado());
    assert_eq!(j.var("valor"), Some(Value::Int(1)), "o mundo do pedido");
    j.evento("teste.sair", 0);
    j.passos(1);
    j.handle.with_mut(|e| e.parar_scripts());
    let nomes: Vec<String> = j
        .handle
        .with(|e| e.snapshots())
        .expect("lista")
        .into_iter()
        .map(|s| s.nome)
        .collect();
    assert!(nomes.iter().any(|n| n == "saida"), "{nomes:?}");
}

/// Os ticks 3 e 4 são cortados pela mesma exceção que o vigia lança, sem depender do relógio da máquina: o tempo deles
/// não volta no `dt` do 5, aparece no contexto dele e some no 6.
#[test]
fn tempo_cortado_aparece_no_contexto() {
    let corpo = r#"    private int _n;
    private int _inteiros;

    public override void OnTick(ScriptContext ctx, float dt)
    {
        ctx.Vars.Set("comecados", ++_n);
        if (_n is 3 or 4)
        {
            throw new ScriptTimeoutException(System.TimeSpan.FromMilliseconds(50));
        }

        ctx.Vars.Set("inteiros", ++_inteiros);
        ctx.Vars.Set("dt", dt);
        ctx.Vars.Set("perdido", ctx.LostTime);
    }"#;
    let j = Jogo::abrir(&[("Teste.cs", &script(corpo))]);
    let dt = 1.0 / 60.0;
    j.passos(5);
    assert!(!j.estado().has_errors(), "{:?}", j.estado());
    assert_eq!(j.inteiro("comecados"), 5);
    assert_eq!(j.inteiro("inteiros"), 3, "dois foram cortados");
    assert!(
        (j.numero("dt") - dt).abs() < 1e-6,
        "dt = {}",
        j.numero("dt")
    );
    let perdido = j.numero("perdido");
    assert!((perdido - 2.0 * dt).abs() < 1e-6, "perdido = {perdido}");
    j.passos(1);
    assert_eq!(j.numero("perdido"), 0.0, "só o primeiro tick completo o vê");
}
