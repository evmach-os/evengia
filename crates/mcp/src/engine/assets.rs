//! Ferramentas `asset_*`: geração pelo motor-llm. O custo é reservado no livro do projeto
//! ([`crate::Consentimento`]) antes de começar; licença e memória são autorizadas pelo `Fiscal` dentro do
//! `Motor`. O modelo não recebe teto nem aceite como argumento.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use exportar::procedencia::{Origem, Procedencia};
use motor::{
    Aceite, ArquivoGerado, Contexto, ErroMotor, Estimativa, Imagem, Motor, PedidoAperfeicoar3d,
    PedidoAsset, PedidoEfeito, PedidoFala, PedidoImagem, PedidoModelo3d, PedidoMusica, Qualidade3d,
};
use serde_json::{Value, json};

use super::criacao::{conferir_modelo, gravar, nome_de_arquivo};
use super::util::*;
use super::{Ctx, ferramenta, tratar};
use crate::consentimento::{Consentimento, PedidoGasto, PrecoGasto, TipoGasto};
use crate::tarefas::Andamento;
use crate::tool::{Content, ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput, ToolResult};

const G: ToolGroup = ToolGroup::IaProjeto;
/// Maior imagem de referência.
const REFERENCIA_MAX: u64 = 20 * 1024 * 1024;
/// Maior imagem gerada que também volta no resultado.
const PREVIA_MAX: usize = 4 * 1024 * 1024;

fn erro(e: ErroMotor) -> ToolError {
    match e {
        ErroMotor::AceiteNecessario(_) => ToolError::recusa(format!(
            "{e}. Só o usuário aceita, no painel de IA do editor."
        )),
        e => ToolError::new(e.to_string()),
    }
}

fn motor_de(c: &Ctx) -> Result<Motor, ToolError> {
    c.motor
        .clone()
        .ok_or_else(|| ToolError::new("este servidor não tem ligação com o motor-llm"))
}

/// Imagens do projeto usadas como referência.
fn imagens(c: &Ctx, a: &Value, campo: &str) -> Result<Vec<Imagem>, ToolError> {
    let Some(l) = a.get(campo).and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    l.iter()
        .map(|p| {
            let p = p
                .as_str()
                .ok_or_else(|| ToolError::new(format!("`{campo}` é uma lista de caminhos")))?;
            let real = c.sandbox.resolver(p)?;
            let tamanho = std::fs::metadata(&real)
                .map_err(|e| ToolError::new(format!("`{p}`: {e}")))?
                .len();
            if tamanho > REFERENCIA_MAX {
                return Err(ToolError::new(format!("`{p}` passa de 20 MB")));
            }
            let dados = std::fs::read(&real).map_err(|e| ToolError::new(format!("`{p}`: {e}")))?;
            Imagem::nova(dados).map_err(|e| ToolError::new(format!("`{p}`: {e}")))
        })
        .collect()
}

fn qualidade(a: &Value) -> Qualidade3d {
    match texto_opcional(a, "qualidade") {
        Some("final") => Qualidade3d::Final,
        _ => Qualidade3d::Rascunho,
    }
}

fn opcional(a: &Value, campo: &str) -> Option<String> {
    texto_opcional(a, campo)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Caminho livre em `pasta` para um arquivo gerado: `nome.ext`, `nome_2.ext`...
fn caminho_livre(raiz: &Path, pasta: &str, nome: &str, ext: &str) -> String {
    (1..)
        .map(|i| match i {
            1 => format!("{pasta}/{nome}.{ext}"),
            i => format!("{pasta}/{nome}_{i}.{ext}"),
        })
        .find(|c| !raiz.join(c).exists())
        .unwrap_or_default()
}

/// Extensão segura do arquivo gerado.
fn extensao(g: &ArquivoGerado) -> Result<String, ToolError> {
    let e = g.extensao.trim().to_lowercase();
    if (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(e)
    } else {
        Err(ToolError::new(format!(
            "o motor devolveu uma extensão inválida: `{}`",
            g.extensao
        )))
    }
}

/// Onde o arquivo vai parar.
enum Destino {
    /// Nome novo, sem trocar nada.
    Novo(String),
    /// Este arquivo do projeto (entra no desfazer).
    Trocar(String),
}

/// Começa a geração como tarefa. Motor desligado ou sem o recurso falha já aqui.
async fn gerar(
    c: &Ctx,
    ctx: ToolContext,
    titulo: &str,
    pedido: PedidoAsset,
    destino: Destino,
    descricao: String,
) -> ToolResult {
    pedido.validar().map_err(erro)?;
    let motor = motor_de(c)?;
    let recurso = pedido.recurso();
    let estado = motor.estado().await.map_err(erro)?;
    if !estado.recursos.contains(&recurso) {
        return Err(erro(ErroMotor::RecursoAusente {
            recurso,
            protocolo: estado.versao_protocolo,
        }));
    }
    let estimativa = motor.estimar(&pedido).await.map_err(erro)?;
    let preco = preco(&estimativa);
    let reserva = ctx
        .consentimento()
        .reservar_gasto(PedidoGasto {
            tipo: TipoGasto::Geracao,
            preco,
            tokens: 0,
            descricao: format!("{titulo} com {}", estimativa.origem),
        })
        .map_err(|e| ToolError::recusa(e.to_string()))?;
    let custo_max = match preco {
        PrecoGasto::Ate(v) => v,
        _ => 0.0,
    };
    let tarefas = ctx.tarefas().clone();
    let tipo = ctx.ferramenta().to_string();
    let tipo2 = tipo.clone();
    let id = tarefas.iniciar(&tipo, titulo, move |and| async move {
        let livro = ctx.consentimento().clone();
        let r = pedir(
            &motor,
            pedido,
            custo_max,
            &and,
            (livro, reserva.id().to_string()),
        )
        .await;
        let fechada = match &r {
            Ok(g) => reserva.concluir_com(g.custo.dolares(), None),
            Err(e) if nao_enviado(e) => reserva.nada_enviado(),
            // cancelada, prazo ou queda: pode ter sido cobrada
            Err(_) => reserva.concluir_com(None, None),
        };
        if let Err(e) = fechada {
            tracing::error!("gasto de `{tipo2}` não registrado: {e}");
        }
        let g = r.map_err(erro)?;
        guardar(&ctx, g, destino, descricao).await
    });
    Ok(super::tarefas::iniciada(
        &id,
        &format!("{titulo}: geração na fila"),
    ))
}

/// Preço para o livro: o que roda nesta máquina não cobra; o que não diz onde roda pode cobrar.
fn preco(e: &Estimativa) -> PrecoGasto {
    match (e.custo.dolares(), e.origem.online) {
        (Some(v), _) => PrecoGasto::Ate(v),
        (None, Some(false)) => PrecoGasto::Gratuito,
        (None, _) => PrecoGasto::Desconhecido,
    }
}

/// O pedido foi recusado antes de chegar a um provedor: não pode ter custado nada.
fn nao_enviado(e: &ErroMotor) -> bool {
    use motor::CodigoMotor as C;
    matches!(
        e,
        ErroMotor::RecursoAusente { .. }
            | ErroMotor::AceiteNecessario(_)
            | ErroMotor::PedidoInvalido(_)
            | ErroMotor::EnderecoInvalido(_)
            | ErroMotor::Motor {
                codigo: C::PedidoInvalido
                    | C::ModeloInexistente
                    | C::ModeloAusente
                    | C::ConsentimentoOnline
                    | C::LicencaNaoAceita,
                ..
            }
    )
}

/// Chama o motor ligando o progresso e o cancelamento da tarefa aos dele.
async fn pedir(
    motor: &Motor,
    pedido: PedidoAsset,
    custo_max: f64,
    and: &Andamento,
    (livro, reserva): (Consentimento, String),
) -> Result<ArquivoGerado, ErroMotor> {
    let a2 = and.clone();
    let vinculada = AtomicBool::new(false);
    let contexto = Contexto {
        progresso: Some(Arc::new(move |p: motor::Progresso| {
            // com o id da tarefa no livro, dá para conciliar a reserva se este processo cair
            if let Some(t) = p.tarefa
                && !vinculada.swap(true, Ordering::Relaxed)
            {
                let (livro, reserva) = (livro.clone(), reserva.clone());
                tokio::task::spawn_blocking(move || {
                    if let Err(e) = livro.vincular(&reserva, &t) {
                        tracing::warn!("reserva sem a tarefa do motor: {e}");
                    }
                });
            }
            let etapa = match p.posicao_fila {
                Some(n) => format!("na fila ({n})"),
                None => p.etapa,
            };
            a2.progresso(p.fracao.unwrap_or(0.0), etapa);
        })),
        aceite: Aceite {
            custo_max,
            ..Aceite::default()
        },
        ..Contexto::default()
    };
    let sinal = contexto.cancelar.clone();
    let geracao = motor.gerar(pedido, &contexto);
    tokio::pin!(geracao);
    tokio::select! {
        r = &mut geracao => return r,
        () = and.aguardar_cancelamento() => sinal.cancelar(),
    }
    // espera o motor confirmar que parou (e informar o que gastou)
    geracao.await
}

/// Grava o arquivo com desfazer, registra a procedência e monta o resultado.
async fn guardar(
    ctx: &ToolContext,
    mut g: ArquivoGerado,
    destino: Destino,
    descricao: String,
) -> ToolResult {
    if g.dados.is_empty() {
        return Err(ToolError::new("o motor devolveu um arquivo vazio"));
    }
    let ext = extensao(&g)?;
    let raiz = ctx.projeto().to_path_buf();
    let caminho = match destino {
        Destino::Trocar(c) => {
            if !c.to_lowercase().ends_with(&format!(".{ext}")) {
                return Err(ToolError::new(format!(
                    "o motor devolveu `.{ext}` para trocar `{c}`"
                )));
            }
            c
        }
        Destino::Novo(nome) => {
            let pasta = if g.mime.starts_with("audio/") {
                "audio"
            } else {
                "assets"
            };
            caminho_livre(&raiz, pasta, &nome, &ext)
        }
    };
    let mut acerto = String::new();
    if g.mime.starts_with("audio/") {
        acerto = no_volume(&raiz, &caminho, &mut g.dados).await;
    } else if ext == "glb" {
        let bruto = std::mem::take(&mut g.dados);
        let (dados, nota) =
            tokio::task::spawn_blocking(move || match tratar::aprumar_glb(&bruto) {
                Some((d, a)) => {
                    let mut n = " Origem no meio da base.".to_string();
                    if a.graus > 0.0 {
                        n.push_str(&format!(" Aprumado em {:.1} graus.", a.graus));
                    }
                    if a.soltos > 0 {
                        n.push_str(&format!(" {} pedaço(s) solto(s) retirado(s).", a.soltos));
                    }
                    (d, n)
                }
                None => (bruto, String::new()),
            })
            .await
            .map_err(|e| ToolError::new(e.to_string()))?;
        (g.dados, acerto) = (dados, nota);
    }
    let rel = gravar(ctx, &caminho, &g.dados, &format!("gerar {caminho}"))?;
    let licenca = g.licenca.clone().unwrap_or_default();
    let origem = Origem {
        origem: "gerado".into(),
        modelo: g.origem.modelo.clone(),
        online: g.origem.online.unwrap_or(false),
        licenca: licenca.nome.clone(),
        restricao: licenca.restricao.clone().unwrap_or_default(),
        pedido: descricao,
        custo_usd: g.custo.dolares(),
        data: crate::history::horario_iso(SystemTime::now()),
    };
    let mut t = format!(
        "`{rel}` gerado por {} ({}; {:.1} s).",
        g.origem,
        g.custo,
        g.ms / 1000.0
    );
    t.push_str(&acerto);
    if let Some(r) = &licenca.restricao {
        t.push_str(&format!(" Atenção, licença {}: {r}.", licenca.nome));
    }
    if let Err(e) = Procedencia::registrar(&raiz, &rel, origem) {
        t.push_str(&format!(" Procedência não registrada: {e}."));
    }
    let modelo_3d = conferir_modelo(&raiz, &rel).await;
    if let Some((texto, _)) = &modelo_3d {
        t.push_str(texto);
    }
    let imagem = g.mime.starts_with("image/");
    let mut saida = ToolOutput::texto_e_json(
        t,
        json!({
            "arquivo": rel,
            "previa": imagem.then_some(&rel),
            "custo_usd": g.custo.dolares(),
            "modelo": (!g.origem.modelo.is_empty()).then_some(&g.origem.modelo),
            "online": g.origem.online,
            "licenca": g.licenca.as_ref().map(|l| &l.nome),
            "restricao": licenca.restricao,
            "semente": g.semente,
            "tarefa_motor": g.tarefa,
            "pode_aperfeicoar": g.pode_aperfeicoar,
            "bytes": g.dados.len(),
            "modelo_3d": modelo_3d.map(|(_, j)| j),
        }),
    );
    if imagem && g.dados.len() <= PREVIA_MAX {
        saida
            .conteudo
            .push(Content::imagem(&g.dados, g.mime.clone()));
    }
    Ok(saida)
}

/// Põe um WAV no volume padrão do projeto, guardando o original em `.evengia/originais/`. Devolve o que
/// dizer no resultado.
pub(super) async fn no_volume(raiz: &Path, rel: &str, dados: &mut Vec<u8>) -> String {
    let bruto = dados.clone();
    let r = tokio::task::spawn_blocking(move || tratar::volume_padrao(&bruto)).await;
    let (novo, antes, depois) = match r {
        Ok(Ok(Some(x))) => x,
        Ok(Ok(None)) => return String::new(),
        Ok(Err(e)) => return format!(" Volume não ajustado: {e}."),
        Err(e) => return format!(" Volume não ajustado: {e}."),
    };
    let copia = format!("{}/originais/{rel}", world::project::STATE_DIR);
    let real = raiz.join(&copia);
    let gravado = match real.parent() {
        Some(p) => std::fs::create_dir_all(p).and_then(|()| std::fs::write(&real, &*dados)),
        None => Ok(()),
    };
    // Sem a cópia do original, o volume não muda.
    if let Err(e) = gravado {
        return format!(" Volume não ajustado: não guardei o original ({e}).");
    }
    *dados = novo;
    format!(" Volume de {antes:.1} para {depois:.1} LUFS; original em `{copia}`.")
}

/// Nome pedido ou, sem ele, o começo da descrição.
fn destino_novo(a: &Value, descricao: &str) -> Result<Destino, ToolError> {
    let curto: String = descricao
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join(" ");
    nome_de_arquivo(texto_opcional(a, "nome").unwrap_or(&curto)).map(Destino::Novo)
}

fn esquema(mut propriedades: Value, obrigatorios: &[&str]) -> Value {
    propriedades["nome"] = json!({ "type": "string", "description": "Nome do arquivo, sem extensão (padrão: da descrição)." });
    objeto(propriedades, obrigatorios, false)
}

const SOBRE: &str = "Usa o modelo escolhido pelo usuário no motor-llm. O custo sai do teto que o usuário definiu para o projeto; sem teto, só passa o que é gratuito. Devolve na hora uma tarefa: acompanhe com `tarefa_estado`.";

fn descrever(o_que: &str) -> String {
    format!("{o_que} {SOBRE}")
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    let caminhos = |d: &str| json!({ "type": "array", "items": { "type": "string" }, "maxItems": 8, "description": d });
    let semente = json!({ "type": "integer", "minimum": 0 });
    let qualidades = json!({ "type": "string", "enum": ["rascunho", "final"], "description": "Padrão: rascunho." });
    vec![
        ferramenta(
            c,
            "asset_imagem",
            G,
            "Gerar imagem",
            &descrever("Gera uma imagem em `assets/` (textura, sprite, ícone, referência para 3D)."),
            esquema(
                json!({
                    "descricao": { "type": "string" },
                    "evitar": { "type": "string" },
                    "largura": { "type": "integer", "minimum": 64, "maximum": 4096, "description": "Padrão: 1024." },
                    "altura": { "type": "integer", "minimum": 64, "maximum": 4096, "description": "Padrão: 1024." },
                    "transparente": { "type": "boolean", "description": "Fundo transparente, com o objeto centrado (sprites e ícones)." },
                    "referencias": caminhos("Imagens do projeto para seguir ou editar."),
                    "semente": semente
                }),
                &["descricao"],
            ),
            |c, a, ctx| async move {
                let descricao = texto(&a, "descricao")?.to_string();
                let lado = |n: &str| inteiro_opcional(&a, n).unwrap_or(1024) as u32;
                let p = PedidoImagem {
                    descricao: descricao.clone(),
                    evitar: opcional(&a, "evitar"),
                    tamanho: [lado("largura"), lado("altura")],
                    transparente: booleano(&a, "transparente", false),
                    semente: inteiro_opcional(&a, "semente"),
                    referencias: imagens(&c, &a, "referencias")?,
                };
                let d = destino_novo(&a, &descricao)?;
                gerar(&c, ctx, "Gerar imagem", PedidoAsset::Imagem(p), d, descricao).await
            },
        )
        .aditiva()
        .mundo_aberto(),
        ferramenta(
            c,
            "asset_3d",
            G,
            "Gerar modelo 3D",
            &descrever("Gera um GLB em `assets/`. O gerador local parte de imagem: gere antes, com `asset_imagem`, o objeto inteiro e passe em `imagens`; o fundo é recortado sozinho. Um rascunho leva de um a dois minutos; o final, cerca de dez."),
            esquema(
                json!({
                    "descricao": { "type": "string" },
                    "imagens": caminhos("Imagens do objeto; a primeira é a principal."),
                    "lados": { "type": "array", "maxItems": 8, "items": { "type": "string", "enum": ["livre", "frente", "costas", "esquerda", "direita"] }, "description": "O lado de cada imagem, na mesma ordem." },
                    "qualidade": qualidades,
                    "triangulos_max": { "type": "integer", "minimum": 100, "maximum": 2000000 },
                    "semente": semente
                }),
                &["descricao"],
            ),
            |c, a, ctx| async move {
                let descricao = texto(&a, "descricao")?.to_string();
                let p = PedidoModelo3d {
                    descricao: descricao.clone(),
                    imagens: imagens(&c, &a, "imagens")?,
                    lados: serde_json::from_value(a.get("lados").cloned().unwrap_or_else(|| json!([])))
                        .map_err(|e| ToolError::new(format!("`lados` inválido: {e}")))?,
                    qualidade: qualidade(&a),
                    triangulos_max: inteiro_opcional(&a, "triangulos_max").map(|n| n as u32),
                    semente: inteiro_opcional(&a, "semente"),
                };
                let d = destino_novo(&a, &descricao)?;
                gerar(&c, ctx, "Gerar modelo 3D", PedidoAsset::Modelo3d(p), d, descricao).await
            },
        )
        .aditiva()
        .mundo_aberto(),
        ferramenta(
            c,
            "asset_aperfeicoar",
            G,
            "Aperfeiçoar modelo 3D",
            &descrever("Melhora um GLB do projeto seguindo uma instrução. Com `nome`, grava outro arquivo; sem ele, troca o original (dá para desfazer)."),
            objeto(
                json!({
                    "arquivo": { "type": "string" },
                    "instrucao": { "type": "string" },
                    "tarefa": { "type": "string", "description": "`tarefa_motor` do resultado que gerou a peça, se `pode_aperfeicoar`: refaz superfície e textura com as mesmas fotos." },
                    "imagens": caminhos("Referências."),
                    "qualidade": qualidades,
                    "nome": { "type": "string" }
                }),
                &["arquivo", "instrucao"],
                false,
            ),
            |c, a, ctx| async move {
                let arquivo = texto(&a, "arquivo")?;
                let instrucao = texto(&a, "instrucao")?.to_string();
                let real = c.sandbox.resolver_escrita(arquivo)?;
                let glb = tokio::fs::read(&real)
                    .await
                    .map_err(|e| ToolError::new(format!("`{arquivo}`: {e}")))?;
                let d = match texto_opcional(&a, "nome") {
                    Some(n) => Destino::Novo(nome_de_arquivo(n)?),
                    None => Destino::Trocar(c.sandbox.relativo(&real)),
                };
                let p = PedidoAperfeicoar3d {
                    tarefa: opcional(&a, "tarefa"),
                    glb,
                    instrucao: instrucao.clone(),
                    imagens: imagens(&c, &a, "imagens")?,
                    qualidade: qualidade(&a),
                };
                gerar(&c, ctx, "Aperfeiçoar modelo 3D", PedidoAsset::Aperfeicoar3d(p), d, instrucao).await
            },
        )
        .destrutiva()
        .mundo_aberto(),
        ferramenta(
            c,
            "asset_voz",
            G,
            "Gerar voz",
            &descrever("Fala um texto e grava em `audio/` (diálogos, narração)."),
            esquema(
                json!({
                    "texto": { "type": "string" },
                    "voz": { "type": "string" },
                    "idioma": { "type": "string", "description": "Ex.: pt-BR." },
                    "instrucao": { "type": "string", "enum": motor::EMOCOES, "description": "Emoção." }
                }),
                &["texto"],
            ),
            |c, a, ctx| async move {
                let fala = texto(&a, "texto")?.to_string();
                let p = PedidoFala {
                    texto: fala.clone(),
                    voz: opcional(&a, "voz"),
                    idioma: opcional(&a, "idioma"),
                    instrucao: opcional(&a, "instrucao"),
                };
                let d = destino_novo(&a, &fala)?;
                gerar(&c, ctx, "Gerar voz", PedidoAsset::Fala(p), d, fala).await
            },
        )
        .aditiva()
        .mundo_aberto(),
        ferramenta(
            c,
            "asset_musica",
            G,
            "Gerar música",
            &descrever("Compõe uma música em `audio/`. Em laço, ponha o andamento na descrição (`120 bpm`; sem ele, 100)."),
            esquema(
                json!({
                    "descricao": { "type": "string", "description": "Estilo, clima e instrumentos." },
                    "duracao_s": { "type": "number", "exclusiveMinimum": 0, "maximum": 600, "description": "Padrão: 60." },
                    "laco": { "type": "boolean", "description": "Emenda o fim no começo (padrão: true)." },
                    "letra": { "type": "string" },
                    "semente": semente
                }),
                &["descricao"],
            ),
            |c, a, ctx| async move {
                let descricao = texto(&a, "descricao")?.to_string();
                let p = PedidoMusica {
                    descricao: descricao.clone(),
                    duracao_s: numero_ou(&a, "duracao_s", 60.0) as f32,
                    laco: booleano(&a, "laco", true),
                    letra: opcional(&a, "letra"),
                    semente: inteiro_opcional(&a, "semente"),
                };
                let d = destino_novo(&a, &descricao)?;
                gerar(&c, ctx, "Gerar música", PedidoAsset::Musica(p), d, descricao).await
            },
        )
        .aditiva()
        .mundo_aberto(),
        ferramenta(
            c,
            "asset_som",
            G,
            "Gerar efeito sonoro",
            &descrever("Gera um efeito sonoro em `audio/`."),
            esquema(
                json!({
                    "descricao": { "type": "string", "description": "O som, em inglês: o modelo local só entende inglês e chinês, e o motor não traduz." },
                    "duracao_s": { "type": "number", "exclusiveMinimum": 0, "maximum": 60, "description": "Padrão: 2." },
                    "semente": semente
                }),
                &["descricao"],
            ),
            |c, a, ctx| async move {
                let descricao = texto(&a, "descricao")?.to_string();
                let p = PedidoEfeito {
                    descricao: descricao.clone(),
                    duracao_s: numero_ou(&a, "duracao_s", 2.0) as f32,
                    semente: inteiro_opcional(&a, "semente"),
                };
                let d = destino_novo(&a, &descricao)?;
                gerar(&c, ctx, "Gerar efeito sonoro", PedidoAsset::Efeito(p), d, descricao).await
            },
        )
        .aditiva()
        .mundo_aberto(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn extensao_do_motor_nao_vira_caminho() {
        let g = |e: &str| ArquivoGerado {
            extensao: e.into(),
            ..ArquivoGerado::default()
        };
        assert_eq!(extensao(&g("PNG")).unwrap(), "png");
        for ruim in ["", "../x", "png/..", "exe.png", "a b"] {
            assert!(extensao(&g(ruim)).is_err(), "{ruim}");
        }
    }

    #[test]
    fn preco_desconhecido_so_e_gratuito_nesta_maquina() {
        let e = |online, custo| Estimativa {
            custo,
            origem: motor::Origem {
                online,
                ..motor::Origem::default()
            },
            ..Estimativa::default()
        };
        let nada = motor::Custo::Desconhecido;
        assert_eq!(preco(&e(Some(false), nada)), PrecoGasto::Gratuito);
        assert_eq!(preco(&e(Some(true), nada)), PrecoGasto::Desconhecido);
        assert_eq!(preco(&e(None, nada)), PrecoGasto::Desconhecido);
        let v = motor::Custo::Dolares(0.2);
        assert_eq!(preco(&e(Some(true), v)), PrecoGasto::Ate(0.2));
    }

    #[test]
    fn cancelar_e_prazo_podem_ter_custado() {
        assert!(!nao_enviado(&ErroMotor::Cancelado));
        assert!(!nao_enviado(&ErroMotor::MotorIndisponivel("caiu".into())));
        assert!(nao_enviado(&ErroMotor::PedidoInvalido("x".into())));
    }

    #[test]
    fn nao_troca_arquivo_existente() {
        let raiz = std::env::temp_dir().join(format!("evengia-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("assets")).unwrap();
        assert_eq!(caminho_livre(&raiz, "assets", "a", "png"), "assets/a.png");
        std::fs::write(raiz.join("assets/a.png"), "x").unwrap();
        assert_eq!(caminho_livre(&raiz, "assets", "a", "png"), "assets/a_2.png");
    }

    #[test]
    fn falta_de_aceite_e_recusa_nao_erro_comum() {
        let e = erro(ErroMotor::AceiteNecessario(Box::new(motor::PedidoAceite {
            funcao: motor::Funcao::Imagem,
            motivos: vec![motor::MotivoAceite::Custo],
            estimativa: motor::Estimativa::default(),
        })));
        assert!(e.recusa);
        let e = erro(ErroMotor::RecursoAusente {
            recurso: motor::Recurso::Musica,
            protocolo: 2,
        });
        assert!(!e.recusa && e.mensagem.contains("atualize o motor-llm"));
    }
}
