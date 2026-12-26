//! Ferramentas `jogo_*` sobre o `evengia-runtime` de verdade: abrir, jogar, ver, medir, rodar um
//! roteiro com condição de vitória e derrota, e exportar.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use runtime::controle::{
    AcaoMenu, DesempenhoJogo, EntradaJogo, ErroJogo, ErrosJogo, EstadoInterface, EstadoJogo,
    EstadoRoteiro, FaseRoteiro, LogJogo, MedidaForaDaTela, MundoJogo, Pedido, PrintJogo,
    RoteiroJogo,
};
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::jogo::{JogoAberto, OpcoesJogo};
use crate::permissions::Risco;
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput};

const CURTO: Duration = Duration::from_secs(20);
/// Medidas que param o jogo por uns segundos.
const LONGO: Duration = Duration::from_secs(120);

fn estado_texto(e: &EstadoJogo) -> String {
    let mut s = format!(
        "Jogo aberto · cena {} · quadro {} · {:.1} s · {}×{} · {}",
        e.cena, e.quadro, e.tempo, e.janela.0, e.janela.1, e.placa
    );
    if e.carregando {
        s.push_str(&format!(" · carregando {:.0}%", e.carga * 100.0));
    }
    if e.pausado {
        s.push_str(" · pausado");
    }
    if !e.resultado.is_empty() {
        s.push_str(&format!(" · {}", e.resultado));
    }
    if !e.telas.is_empty() {
        s.push_str(&format!(" · telas: {}", e.telas.join(" > ")));
    }
    if e.telas.last().is_some_and(|t| t.contains("menu")) {
        s.push_str(
            "\nO jogo está num menu: comece com `jogo_entrada` e `acionar` (com `menu: \"ver\"`, a lista dos botões).",
        );
    }
    s
}

fn estruturado(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Destino de exportação escolhido na chamada (vazio = o padrão).
fn destino_pedido(a: &Value) -> Option<&str> {
    texto_opcional(a, "destino")
        .map(str::trim)
        .filter(|d| !d.is_empty())
}

/// Situação do jogo aberto, com `resultado` sempre preenchido.
pub(super) async fn situacao(jogo: &crate::JogoDoProjeto) -> Result<Value, ToolError> {
    let e: EstadoJogo = jogo.pedir(Pedido::Estado, CURTO).await?;
    let mut v = estruturado(&e);
    if e.resultado.is_empty() {
        v["resultado"] = json!("nenhum");
    }
    Ok(v)
}

/// Lê o mundo do jogo aberto, sem mudá-lo.
pub(super) async fn mundo(
    jogo: &crate::JogoDoProjeto,
    expressoes: Vec<String>,
    inventario_de: Option<String>,
) -> Result<MundoJogo, ToolError> {
    esperar_carga(jogo).await?;
    let p = Pedido::Avaliar {
        expressoes,
        inventario_de,
    };
    jogo.pedir(p, CURTO).await
}

fn linha_do_erro(x: &ErroJogo) -> String {
    let lugar = if x.arquivo.is_empty() {
        x.origem.clone()
    } else {
        format!("{}:{}:{}", x.arquivo, x.linha, x.coluna)
    };
    let codigo = if x.codigo.is_empty() {
        String::new()
    } else {
        format!(" {}", x.codigo)
    };
    format!("{lugar}: {}{codigo}: {}", x.severidade, x.mensagem)
}

/// Os erros em texto. Os de compilação são os da última; o resto é o registro desde que o jogo abriu, onde
/// o que já foi corrigido continua.
fn texto_dos_erros(e: &ErrosJogo) -> String {
    let scripts = if e.scripts.is_empty() {
        "sem resposta do host"
    } else {
        &e.scripts
    };
    if e.erros.is_empty() {
        return format!("Nenhum erro. Scripts: {scripts}.");
    }
    let (agora, registro): (Vec<&ErroJogo>, Vec<&ErroJogo>) =
        e.erros.iter().partition(|x| !x.arquivo.is_empty());
    let mut t = format!("Scripts, na última compilação: {scripts}.");
    for x in agora {
        t.push('\n');
        t.push_str(&linha_do_erro(x));
    }
    if !registro.is_empty() {
        t.push_str("\nRegistro desde que o jogo abriu (o que já foi corrigido continua aqui):");
        for x in registro {
            t.push('\n');
            t.push_str(&linha_do_erro(x));
        }
    }
    t
}

/// Espera a fase terminar de carregar.
async fn esperar_carga(jogo: &crate::JogoDoProjeto) -> Result<EstadoJogo, ToolError> {
    let fim = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let e: EstadoJogo = jogo.pedir(Pedido::Estado, CURTO).await?;
        if !e.erro.is_empty() && e.cena.is_empty() {
            return Err(ToolError::new(format!(
                "o jogo não abriu a fase: {}",
                e.erro
            )));
        }
        if !e.carregando {
            return Ok(e);
        }
        if std::time::Instant::now() >= fim {
            return Err(ToolError::new("a fase não terminou de carregar em 120 s"));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn png_de(p: &PrintJogo) -> Result<Vec<u8>, ToolError> {
    base64::engine::general_purpose::STANDARD
        .decode(&p.png)
        .map_err(|e| ToolError::new(format!("o jogo devolveu um print inválido: {e}")))
}

fn esquema_entrada() -> Value {
    let textos =
        |d: &str| json!({ "type": "array", "items": { "type": "string" }, "description": d });
    json!({
        "type": "object",
        "properties": {
            "teclas": textos("Teclas juntas: `w`, `espaco`, `enter`, `esc`, `shift_esq`, `seta_baixo`."),
            "mouse_botoes": textos("`esquerdo`, `direito`, `meio`."),
            "mouse": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "Movimento por quadro, px [x à direita, y para cima]." },
            "ponteiro": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "Posição na janela, de 0 a 1, a partir do canto superior esquerdo." },
            "roda": { "type": "number" },
            "botoes": textos("Controle: `sul`, `leste`, `dpad_baixo`, `start`."),
            "eixos": { "type": "object", "additionalProperties": { "type": "number" }, "description": "Controle: `lx`, `ly`, `rx`, `ry` (-1 a 1), `lt`, `rt` (0 a 1)." },
            "acoes": { "type": "object", "additionalProperties": { "type": "number" }, "description": "Ações nomeadas do jogo e o valor: {\"pular\": 1}." },
            "quadros": { "type": "integer", "minimum": 1, "maximum": 36000, "description": "Quadros apertado (padrão: 1)." },
            "pausa": { "type": "integer", "minimum": 0, "maximum": 36000, "description": "Quadros solto depois (padrão: 0)." }
        },
        "additionalProperties": false
    })
}

const ACOES_MENU: &[&str] = &[
    "ver",
    "cima",
    "baixo",
    "esquerda",
    "direita",
    "confirmar",
    "voltar",
];

fn acao_menu(nome: &str) -> Option<AcaoMenu> {
    Some(match nome {
        "ver" => AcaoMenu::Ver,
        "cima" => AcaoMenu::Cima,
        "baixo" => AcaoMenu::Baixo,
        "esquerda" => AcaoMenu::Esquerda,
        "direita" => AcaoMenu::Direita,
        "confirmar" => AcaoMenu::Confirmar,
        "voltar" => AcaoMenu::Voltar,
        _ => return None,
    })
}

fn passos_de_entrada(a: &Value) -> Result<Vec<EntradaJogo>, ToolError> {
    let v = a.get("passos").cloned().unwrap_or_else(|| json!([]));
    let passos: Vec<EntradaJogo> = crate::campos::ler(&v, "passos")?;
    for (i, p) in passos.iter().enumerate() {
        p.validar()
            .map_err(|e| ToolError::new(format!("passo {i}: {e}")))?;
    }
    Ok(passos)
}

/// Roteiro a partir dos argumentos da ferramenta.
fn roteiro_de(a: &Value) -> Result<RoteiroJogo, ToolError> {
    let r: RoteiroJogo = crate::campos::ler(
        &json!({
            "passos": a.get("passos").cloned().unwrap_or_else(|| json!([])),
            "vitoria": texto_opcional(a, "vitoria").unwrap_or(""),
            "derrota": texto_opcional(a, "derrota").unwrap_or(""),
            "limite_s": numero_ou(a, "limite_s", 120.0),
            "falhar_com_erros": booleano(a, "falhar_com_erros", true),
        }),
        "",
    )?;
    conferir_roteiro(r)
}

/// Roteiro num arquivo do projeto.
fn ler_roteiro(real: &std::path::Path) -> Result<RoteiroJogo, ToolError> {
    let t = std::fs::read_to_string(real).map_err(|e| ToolError::new(format!("roteiro: {e}")))?;
    let json = real
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    let v: Result<RoteiroJogo, String> = if json {
        serde_json::from_str(&t).map_err(|e| e.to_string())
    } else {
        world::format::ron_options()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&t)
            .map_err(|e| e.to_string())
    };
    let r = v.map_err(|e| ToolError::new(format!("roteiro inválido: {e}")))?;
    conferir_roteiro(r)
}

fn conferir_roteiro(r: RoteiroJogo) -> Result<RoteiroJogo, ToolError> {
    for (i, p) in r.passos.iter().enumerate() {
        if let runtime::controle::PassoRoteiro::Entrada(e) = p {
            e.validar()
                .map_err(|e| ToolError::new(format!("passo {i}: {e}")))?;
        }
    }
    Ok(r)
}

struct CancelarAoSoltar(crate::Tarefas, String);

impl Drop for CancelarAoSoltar {
    fn drop(&mut self) {
        self.0.cancelar(&self.1);
    }
}

fn saida_roteiro(e: EstadoRoteiro) -> Result<ToolOutput, ToolError> {
    let ok = e.fase == FaseRoteiro::Vitoria;
    let resultado = if e.resultado.is_empty() {
        "nenhum"
    } else {
        &e.resultado
    };
    let texto = format!(
        "Roteiro {}: {:?} em {:.1} s, passo {} de {}. {}",
        if ok { "aprovado" } else { "reprovado" },
        e.fase,
        e.segundos,
        e.passo,
        e.passos,
        e.motivo
    );
    let mut saida = ToolOutput::texto(texto);
    for (nome, p) in &e.prints {
        saida
            .conteudo
            .push(Content::texto(format!("Print `{nome}`:")));
        saida.conteudo.push(Content::png(&png_de(p)?));
    }
    saida.estruturado = Some(json!({
        "ok": ok, "resultado": resultado, "erros": e.erros,
        "passo_que_falhou": (!ok).then(|| format!("{}: {}", e.passo, e.motivo)),
        "fase": e.fase, "passo": e.passo, "passos": e.passos,
        "segundos": e.segundos, "motivo": e.motivo,
        "prints": e.prints.iter().map(|(n, _)| n).collect::<Vec<_>>(),
    }));
    Ok(saida)
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "jogo_abrir",
            ToolGroup::Execucao,
            "Abrir o jogo",
            "Abre o jogo de verdade numa janela, com C#, HUD, menus e som, e espera a fase carregar. Ele lê os arquivos do projeto: a cena aberta é salva antes.",
            objeto(
                json!({
                    "cena": { "type": "string", "description": "Cena inicial (padrão: a do manifesto)." },
                    "janela": { "type": "string", "pattern": "^([0-9]+x[0-9]+|tela-cheia)$", "description": "Padrão: 1280x720." },
                    "qualidade": { "type": "string", "enum": ["baixa", "media", "alta", "ultra", "auto"] },
                    "passo_fixo": { "type": "boolean", "description": "Um passo da simulação por quadro: roteiros iguais em qualquer máquina, mas o tempo não segue o relógio." },
                    "sem_vsync": { "type": "boolean", "description": "Desliga a sincronia vertical. Use para medir desempenho: com ela, a taxa fica presa à do monitor." },
                    "salvar_cena": { "type": "boolean", "description": "Salva a cena aberta antes (padrão: true)." }
                }),
                &[],
                false,
            ),
            |c, a, ctx| async move {
                let cena = match texto_opcional(&a, "cena").filter(|s| !s.trim().is_empty()) {
                    Some(p) => {
                        let real = c.sandbox.resolver(p)?;
                        if !real.is_file() {
                            return Err(ToolError::new(format!("`{p}` não existe no projeto")));
                        }
                        Some(c.sandbox.relativo(&real))
                    }
                    None => None,
                };
                if booleano(&a, "salvar_cena", true) {
                    let atual = c.ler(|e| Ok(e.scene_path().to_string())).await?;
                    if !atual.is_empty() {
                        let real = c.sandbox.resolver_escrita(&atual)?;
                        c.salvar_cena(&ctx, atual, &real).await?;
                    }
                }
                let op = OpcoesJogo {
                    cena,
                    janela: texto_opcional(&a, "janela").map(str::to_string),
                    qualidade: texto_opcional(&a, "qualidade").map(str::to_string),
                    passo_fixo: booleano(&a, "passo_fixo", false),
                    sem_vsync: booleano(&a, "sem_vsync", false),
                    discreto: false,
                };
                let jogo = ctx.jogo().clone();
                let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
                let nunca = std::sync::atomic::AtomicBool::new(false);
                let estado = tokio::task::spawn_blocking(move || {
                    if let Some(velho) = jogo.trocar(None) {
                        velho.fechar();
                    }
                    let novo = Arc::new(JogoAberto::abrir(&raiz, &op, &nunca)?);
                    jogo.trocar(Some(novo.clone()));
                    // espera a fase carregar, para a próxima chamada já encontrar o jogo pronto
                    let fim = std::time::Instant::now() + Duration::from_secs(120);
                    loop {
                        let e: EstadoJogo = novo
                            .pedir(Pedido::Estado, CURTO)
                            .map_err(|e| e.to_string())?;
                        if !e.carregando || std::time::Instant::now() >= fim {
                            return Ok(e);
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })
                .await
                .map_err(|e| ToolError::new(format!("abertura interrompida: {e}")))?
                .map_err(|e: String| ToolError::new(e))?;
                let mut dados = estruturado(&estado);
                dados["aberto"] = json!(true);
                Ok(ToolOutput::texto_e_json(estado_texto(&estado), dados))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_fechar",
            ToolGroup::Execucao,
            "Fechar o jogo",
            "Fecha o jogo aberto por `jogo_abrir`.",
            sem_argumentos(),
            |_c, _a, ctx| async move {
                let Some(j) = ctx.jogo().trocar(None) else {
                    return Ok(ToolOutput::texto("O jogo já estava fechado."));
                };
                tokio::task::spawn_blocking(move || j.fechar())
                    .await
                    .map_err(|e| ToolError::new(e.to_string()))?;
                Ok(ToolOutput::texto("Jogo fechado."))
            },
        )
        .idempotente(),
        ferramenta(
            c,
            "jogo_entrada",
            ToolGroup::Execucao,
            "Jogar: teclado, mouse, controle e menus",
            "Aperta entradas no jogo aberto. Use um só: `passos` (em ordem, cada um por `quadros`), `menu` (navega; `ver` lista os botões), `acionar` (id ou texto do botão) ou `acao` nomeada com `valor` e `segundos`.",
            objeto(
                json!({
                    "passos": { "type": "array", "minItems": 1, "maxItems": 500, "items": esquema_entrada() },
                    "menu": { "type": "string", "enum": ACOES_MENU },
                    "acionar": { "type": "string", "description": "Id ou texto do elemento." },
                    "acao": { "type": "string", "description": "Ação nomeada: `pular`, `atacar`, `interagir`..." },
                    "valor": { "type": "number", "description": "Valor da ação (padrão: 1)." },
                    "segundos": { "type": "number", "exclusiveMinimum": 0, "maximum": 60, "description": "Duração da ação, a 60 quadros por segundo (padrão: um toque)." }
                }),
                &[],
                false,
            ),
            |_c, a, ctx| async move {
                let menu = match (texto_opcional(&a, "menu"), texto_opcional(&a, "acionar")) {
                    (Some(_), Some(_)) => {
                        return Err(ToolError::new("use `menu` ou `acionar`, não os dois"));
                    }
                    (Some(m), None) => acao_menu(m),
                    (None, Some(x)) => Some(AcaoMenu::Acionar(x.to_string())),
                    (None, None) => None,
                };
                let mut passos = passos_de_entrada(&a)?;
                let acao = texto_opcional(&a, "acao");
                let quantos = [menu.is_some(), !passos.is_empty(), acao.is_some()];
                if quantos.iter().filter(|x| **x).count() != 1 {
                    return Err(ToolError::new("informe `passos`, `menu`, `acionar` ou `acao`, um só"));
                }
                if let Some(nome) = acao {
                    let e = EntradaJogo {
                        acoes: [(nome.to_string(), numero_ou(&a, "valor", 1.0) as f32)].into(),
                        quadros: numero(&a, "segundos").map_or(1, |s| (s * 60.0).round().clamp(1.0, 3600.0) as u32),
                        ..EntradaJogo::default()
                    };
                    e.validar().map_err(ToolError::new)?;
                    passos.push(e);
                }
                if let Some(acao) = menu {
                    let i: EstadoInterface = ctx.jogo().pedir(Pedido::Menu { acao }, CURTO).await?;
                    let mut t = format!("Telas: {}", i.telas.join(" > "));
                    for e in &i.elementos {
                        t.push_str(&format!(
                            "\n{} {} `{}` \"{}\"",
                            if e.foco { ">" } else { "-" },
                            e.tipo,
                            e.id,
                            e.texto
                        ));
                    }
                    return Ok(ToolOutput::texto_e_json(t, estruturado(&i)));
                }
                // o jogo pode rodar a 20 quadros por segundo numa máquina lenta
                let quadros: u64 = passos.iter().map(|p| u64::from(p.quadros) + u64::from(p.pausa)).sum();
                let limite = CURTO + Duration::from_millis(quadros * 50);
                let e: EstadoJogo = ctx.jogo().pedir(Pedido::Entrada { passos }, limite).await?;
                Ok(ToolOutput::texto_e_json(estado_texto(&e), estruturado(&e)))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_print",
            ToolGroup::Visao,
            "Print do jogo",
            "O quadro final da janela do jogo aberto, com HUD, menus e avisos. A imagem vem reduzida a 1568 px no maior lado; `recorte` mostra uma parte com todo o detalhe.",
            objeto(json!({ "recorte": super::visao::esquema_recorte() }), &[], false),
            |_c, a, ctx| async move {
                let p: PrintJogo = ctx.jogo().pedir(Pedido::Print, CURTO).await?;
                Ok(ToolOutput::png(
                    &super::visao::recorte_pedido(&a, png_de(&p)?)?,
                    Some(format!("Jogo, quadro {}, {}×{}.", p.quadro, p.largura, p.altura)),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_erros",
            ToolGroup::Leitura,
            "Erros e log do jogo",
            "Erros de compilação e de execução dos scripts C# (com arquivo e linha), da engine e do runtime no jogo aberto; com `log`, também as últimas linhas do log a partir do nível dado.",
            objeto(
                json!({
                    "log": { "type": "string", "enum": ["trace", "debug", "info", "warn", "error"] },
                    "desde": { "type": "integer", "minimum": 0, "description": "Só linhas depois desta sequência (o `ultimo` da resposta anterior)." },
                    "limite": { "type": "integer", "minimum": 1, "maximum": 2000 }
                }),
                &[],
                false,
            ),
            |_c, a, ctx| async move {
                let e: ErrosJogo = ctx.jogo().pedir(Pedido::Erros, CURTO).await?;
                let mut t = texto_dos_erros(&e);
                let textos: Vec<String> = e.erros.iter().map(linha_do_erro).collect();
                let mut dados = json!({ "erros": textos, "scripts": e.scripts, "detalhes": e.erros });
                if let Some(nivel) = texto_opcional(&a, "log") {
                    let l: LogJogo = ctx
                        .jogo()
                        .pedir(
                            Pedido::Log {
                                desde: inteiro_opcional(&a, "desde").unwrap_or(0),
                                nivel: nivel.to_string(),
                                limite: inteiro_opcional(&a, "limite").unwrap_or(200) as u32,
                            },
                            CURTO,
                        )
                        .await?;
                    t.push_str("\n\nLog:");
                    for x in &l.linhas {
                        t.push_str(&format!("\n[{}] {} {}", x.nivel, x.alvo, x.texto));
                    }
                    dados["log"] = estruturado(&l);
                }
                Ok(ToolOutput::texto_e_json(t, dados))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_desempenho",
            ToolGroup::Leitura,
            "Desempenho do jogo",
            "Mede o jogo aberto pelos segundos pedidos: quadros por segundo, p99, pior quadro, simulação e etapas, com a resolução, a qualidade e a placa. Meta: p99 até 16,7 ms em 1920×1080, aberto com `sem_vsync`.",
            objeto(
                json!({
                    "segundos": { "type": "number", "minimum": 0.5, "maximum": 60, "description": "Padrão: 3." },
                    "fora_da_tela": { "type": "boolean", "description": "Mede também 300 quadros sem apresentar: o tempo real quando a tela prende a taxa. A janela para uns segundos." }
                }),
                &[],
                false,
            ),
            |_c, a, ctx| async move {
                let s = numero_ou(&a, "segundos", 3.0).clamp(0.5, 60.0);
                let mut tentativas = 0;
                let (d, depois) = loop {
                    let antes = esperar_carga(ctx.jogo()).await?;
                    let _: DesempenhoJogo = ctx.jogo().pedir(Pedido::Desempenho { reiniciar: true }, CURTO).await?;
                    tokio::time::sleep(Duration::from_secs_f64(s)).await;
                    let d: DesempenhoJogo = ctx.jogo().pedir(Pedido::Desempenho { reiniciar: false }, CURTO).await?;
                    let depois: EstadoJogo = ctx.jogo().pedir(Pedido::Estado, CURTO).await?;
                    if !depois.carregando && depois.cena == antes.cena {
                        break (d, depois);
                    }
                    // trocou de fase no meio: a carga não conta, mede de novo
                    tentativas += 1;
                    if tentativas == 3 {
                        return Err(ToolError::new(
                            "não deu para medir: o jogo trocou de fase nas três tentativas",
                        ));
                    }
                };
                let mut t = format!(
                    "{:.0} fps · quadro médio {:.1} ms, p99 {:.1} ms, pior {:.1} ms ({} quadros) · passo {:.1} ms de {:.1} ms (p99 {:.1}) · {} partículas",
                    d.fps, d.quadro_ms, d.p99_ms, d.pior_ms, d.quadros, d.passo_p50_ms, d.dt_ms, d.passo_p99_ms, d.particulas
                );
                t.push_str(&format!(
                    "\nIntervalo entre quadros: desvio {:.2} ms, {:.1}% irregulares; a tela é composta a {:.0} Hz.",
                    d.desvio_ms, d.irregulares_pct, d.tela_hz
                ));
                let low = |v: Option<f32>| v.map_or_else(|| "—".to_string(), |v| format!("{v:.0}"));
                t.push_str(&format!(
                    "\n1% low {} fps, 0,1% low {} fps (média do 1% e do 0,1% de quadros mais lentos).",
                    low(d.low_1_fps),
                    low(d.low_01_fps)
                ));
                if d.desenvolvimento {
                    t.push_str("\nMedido num runtime de DESENVOLVIMENTO: o jogo exportado roda bem mais rápido. Para um número que valha, use a instalação do Studio.");
                }
                t.push_str(&format!(
                    "\n{}×{}, qualidade {}, {}",
                    depois.janela.0, depois.janela.1, depois.qualidade, depois.placa
                ));
                for e in &d.etapas {
                    let gpu = e.gpu_ms.map_or_else(|| "não medida".to_string(), |g| format!("{g:.2} ms"));
                    t.push_str(&format!("\n- {}: CPU {:.2} ms, GPU {gpu}", e.nome, e.cpu_ms));
                }
                if depois.pausado {
                    t.push_str("\nAtenção: o jogo está pausado ou num menu; isto não mede a partida.");
                }
                let mut dados = estruturado(&d);
                if booleano(&a, "fora_da_tela", false) {
                    let m: MedidaForaDaTela = ctx
                        .jogo()
                        .pedir(Pedido::ForaDaTela { quadros: 300 }, LONGO)
                        .await?;
                    t.push_str(&format!(
                        "\nSem apresentar: quadro médio {:.2} ms, mediana {:.2}, p99 {:.2}, pior {:.2} (CPU {:.2}; mais {:.2} de interface).",
                        m.media_ms, m.p50_ms, m.p99_ms, m.pior_ms, m.cpu_ms, m.interface_ms
                    ));
                    dados["fora_da_tela"] = estruturado(&m);
                }
                dados["fps_medio"] = json!(d.fps);
                dados["fps_p1"] = json!(if d.p99_ms > 0.0 { 1000.0 / d.p99_ms } else { 0.0 });
                dados["ms_p99"] = json!(d.p99_ms);
                dados["janela"] = json!(depois.janela);
                dados["qualidade"] = json!(depois.qualidade);
                dados["placa"] = json!(depois.placa);
                dados["cena"] = json!(depois.cena);
                Ok(ToolOutput::texto_e_json(t, dados))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_roteiro",
            ToolGroup::Execucao,
            "Jogar um roteiro",
            "Joga um roteiro no jogo aberto e diz se passou. Cada passo tem um só campo: `entrada` (como em `jogo_entrada`), `menu` (\"confirmar\" ou {\"acionar\": id}), `esperar`, `conferir` ou `print`. `vitoria` e `derrota`: condições (vazias = as da fase). `arquivo` lê o roteiro do projeto. Com `esperar: false`, vira tarefa.",
            objeto(
                json!({
                    "arquivo": { "type": "string" },
                    "esperar": { "type": "boolean", "description": "Padrão: true." },
                    "passos": { "type": "array", "maxItems": 2000, "items": { "type": "object" } },
                    "vitoria": { "type": "string", "description": "Ex.: objective(\"sair\") == \"done\"." },
                    "derrota": { "type": "string" },
                    "limite_s": { "type": "number", "exclusiveMinimum": 0, "maximum": 3600, "description": "Padrão: 120." },
                    "falhar_com_erros": { "type": "boolean", "description": "Reprova se aparecer erro de C# ou da engine (padrão: true)." }
                }),
                &[],
                false,
            ),
            |c, a, ctx| async move {
                let roteiro = match texto_opcional(&a, "arquivo") {
                    Some(p) => ler_roteiro(&c.sandbox.resolver(p)?)?,
                    None => roteiro_de(&a)?,
                };
                let jogo = ctx.jogo().clone();
                let _: EstadoRoteiro = jogo.pedir(Pedido::RoteiroIniciar { roteiro }, CURTO).await?;
                let id = ctx.tarefas().iniciar("jogo_roteiro", "Roteiro de jogo", move |and| async move {
                    loop {
                        tokio::select! {
                            () = tokio::time::sleep(Duration::from_millis(250)) => {}
                            () = and.aguardar_cancelamento() => {
                                let _: EstadoRoteiro = jogo.pedir(Pedido::RoteiroCancelar, CURTO).await?;
                                return Err(ToolError::new("roteiro cancelado"));
                            }
                        }
                        let e: EstadoRoteiro = jogo.pedir(Pedido::RoteiroEstado, CURTO).await?;
                        if e.fase != FaseRoteiro::Rodando {
                            return saida_roteiro(e);
                        }
                        and.progresso(
                            e.passo as f32 / e.passos.max(1) as f32,
                            format!("passo {} de {}", e.passo + 1, e.passos),
                        );
                    }
                });
                if !booleano(&a, "esperar", true) {
                    return Ok(super::tarefas::iniciada(&id, "Roteiro começou"));
                }
                // soltar a chamada (o cliente cancelou) interrompe o roteiro
                let guarda = CancelarAoSoltar(ctx.tarefas().clone(), id);
                loop {
                    let e = ctx
                        .tarefas()
                        .esperar(&guarda.1, Duration::from_secs(1))
                        .await
                        .ok_or_else(|| ToolError::new("o roteiro sumiu do registro de tarefas"))?;
                    ctx.progresso(f64::from(e.progresso), Some(1.0), Some(&e.mensagem));
                    if e.fase.terminou() {
                        return ctx.tarefas().resultado(&guarda.1).ok_or_else(|| ToolError::new(e.mensagem));
                    }
                }
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_exportar",
            ToolGroup::IaProjeto,
            "Exportar o jogo",
            "Gera o jogo para Windows (pasta e zip), com executável, nome, ícone, scripts, dados e licenças. Salve a cena antes. Devolve uma tarefa.",
            objeto(
                json!({
                    "nome": { "type": "string", "description": "Padrão: o do projeto." },
                    "versao": { "type": "string", "description": "Padrão: 1.0.0." },
                    "empresa": { "type": "string" },
                    "icone": { "type": "string", "description": "`.png` ou `.ico` do projeto." },
                    "destino": { "type": "string", "description": "Pasta fora do projeto (padrão: `<projeto>-exportado`, ao lado dele). Escolher outra pede confirmação do usuário." },
                    "zip": { "type": "boolean", "description": "Padrão: true." }
                }),
                &[],
                false,
            ),
            |c, a, ctx| async move {
                let icone = match texto_opcional(&a, "icone") {
                    Some(p) => Some(c.sandbox.resolver(p)?),
                    None => None,
                };
                // o padrão é um lugar fixo, que a chamada não escolhe; outro destino só chega aqui
                // depois da confirmação do usuário
                let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
                let destino = match destino_pedido(&a) {
                    Some(p) => raiz.parent().unwrap_or(&raiz).join(p),
                    None => exportar::destino_padrao(&raiz),
                };
                let op = exportar::Opcoes {
                    projeto: raiz,
                    destino,
                    nome: texto_opcional(&a, "nome").unwrap_or("").to_string(),
                    versao: texto_opcional(&a, "versao").unwrap_or("1.0.0").to_string(),
                    empresa: texto_opcional(&a, "empresa").unwrap_or("").to_string(),
                    icone,
                    zip: booleano(&a, "zip", true),
                    substituir: true,
                    dados_na_pasta: false,
                    instalacao: exportar::Instalacao::localizar()
                        .map_err(|e| ToolError::new(e.to_string()))?,
                };
                let sandbox = c.sandbox.clone();
                let id = ctx.tarefas().iniciar("jogo_exportar", "Exportar o jogo", move |and| async move {
                    let r = tokio::task::spawn_blocking(move || {
                        let sinal = and.sinal();
                        let progresso = |p: exportar::Progresso| and.progresso(p.fracao, p.etapa);
                        exportar::exportar(
                            &op,
                            &exportar::Acompanhar { progresso: &progresso, cancelar: &sinal },
                        )
                    })
                    .await
                    .map_err(|e| ToolError::new(format!("exportação interrompida: {e}")))?
                    .map_err(|e| ToolError::new(e.to_string()))?;
                    let mut t = format!(
                        "Jogo exportado em `{}` ({} arquivos, {:.1} MB).",
                        sandbox.relativo(&r.pasta), r.arquivos, r.bytes as f64 / 1e6
                    );
                    if let Some(z) = &r.zip {
                        t.push_str(&format!(" Zip: `{}`.", sandbox.relativo(z)));
                    }
                    if !r.avisos.is_empty() {
                        t.push_str(&format!("\nAvisos:\n- {}", r.avisos.join("\n- ")));
                    }
                    Ok(ToolOutput::texto_e_json(t, json!({
                        "pasta": sandbox.relativo(&r.pasta),
                        "executavel": sandbox.relativo(&r.executavel),
                        "zip": r.zip.as_ref().map(|z| sandbox.relativo(z)),
                        "arquivos": r.arquivos, "bytes": r.bytes, "avisos": r.avisos,
                    })))
                });
                Ok(super::tarefas::iniciada(&id, "Exportação começou"))
            },
        )
        .aditiva()
        .com_risco(|a| Risco::fora_se(destino_pedido(a).is_some())),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn roteiro_da_ferramenta_vira_o_do_protocolo() {
        let r = roteiro_de(&json!({
            "passos": [
                { "menu": { "acionar": "Jogar" } },
                { "menu": "confirmar" },
                { "entrada": { "teclas": ["w"], "quadros": 30 } },
                { "esperar": { "condicao": "time() > 1", "limite_s": 5 } },
                { "print": "fim" }
            ],
            "vitoria": "alive(\"jogador\")"
        }))
        .unwrap();
        assert_eq!(r.passos.len(), 5);
        assert!(r.falhar_com_erros && r.limite_s == 120.0);
        assert!(roteiro_de(&json!({ "passos": [{ "voar": 1 }] })).is_err());
        assert!(roteiro_de(&json!({ "passos": [{ "entrada": { "quadros": 0 } }] })).is_err());
    }

    #[test]
    fn todas_as_acoes_do_esquema_existem() {
        for a in ACOES_MENU {
            assert!(acao_menu(a).is_some(), "{a}");
        }
    }
}

#[cfg(test)]
mod testes_dos_erros {
    use super::*;

    #[test]
    fn erro_corrigido_nao_parece_atual() {
        let velho = ErroJogo {
            origem: "script".into(),
            severidade: "error".into(),
            mensagem: "a compilação falhou".into(),
            ..ErroJogo::default()
        };
        let mut e = ErrosJogo {
            scripts: "ok".into(),
            erros: vec![velho],
        };
        let t = texto_dos_erros(&e);
        assert!(t.starts_with("Scripts, na última compilação: ok."), "{t}");
        assert!(t.contains("já foi corrigido"), "{t}");
        e.scripts = "error".into();
        e.erros.insert(
            0,
            ErroJogo {
                arquivo: "scripts/A.cs".into(),
                linha: 3,
                coluna: 5,
                severidade: "error".into(),
                codigo: "CS0103".into(),
                mensagem: "não existe".into(),
                ..ErroJogo::default()
            },
        );
        let t = texto_dos_erros(&e);
        let (agora, registro) = t.split_once("Registro").unwrap();
        assert!(
            agora.contains("scripts/A.cs:3:5: error CS0103: não existe"),
            "{t}"
        );
        assert!(registro.contains("a compilação falhou"), "{t}");
        assert!(texto_dos_erros(&ErrosJogo::default()).starts_with("Nenhum erro"));
    }
}
