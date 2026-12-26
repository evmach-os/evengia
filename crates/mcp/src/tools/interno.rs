//! Ferramentas sobre o próprio MCP: `guia`, `mcp_permissoes` e `mcp_historico` (grupo Leitura).

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::history::ResultadoAcao;
use crate::permissions::{Decisao, OrigemRegra};
use crate::server::ServidorFraco;
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput, ToolProvider};
use crate::tools::inteiro_opcional;

/// Provedor `mcp`: consulta de permissões e do histórico de ações.
pub(crate) struct ProvedorInterno {
    servidor: ServidorFraco,
}

impl ProvedorInterno {
    pub(crate) fn new(servidor: ServidorFraco) -> Self {
        Self { servidor }
    }
}

impl ToolProvider for ProvedorInterno {
    fn nome(&self) -> &str {
        "mcp"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        vec![
            crate::guia::ferramenta(),
            usar(),
            self.permissoes(),
            self.historico(),
        ]
    }
}

fn descrever_origem(origem: &OrigemRegra) -> String {
    match origem {
        OrigemRegra::Grupo(g) => format!("regra do grupo {}", g.nome_exibicao()),
        OrigemRegra::Ferramenta(_) => "regra própria da ferramenta".to_string(),
        OrigemRegra::SomenteLeitura => "modo somente leitura".to_string(),
        OrigemRegra::CodigoLivre => "roda código livre".to_string(),
        OrigemRegra::ForaDoProjeto => "age fora da pasta do projeto".to_string(),
        OrigemRegra::TrocaArquivos => "troca arquivos que já existem".to_string(),
        OrigemRegra::ArquivoInvalido(e) => format!("arquivo de permissões inválido: {e}"),
    }
}

/// `ferramenta_usar`: o servidor troca a chamada pela da ferramenta pedida antes de chegar aqui.
fn usar() -> ToolDef {
    ToolDef::new(
        crate::perfis::USAR,
        ToolGroup::Leitura,
        "Usar outra ferramenta",
        "Chama uma ferramenta que não está na sua lista, com as permissões dela. Quais há: `guia` com `topico: \"ferramentas\"`; os argumentos de uma: `ferramentas <nome>`.",
        json!({
            "type": "object",
            "properties": {
                "nome": { "type": "string" },
                "argumentos": { "type": "object" }
            },
            "required": ["nome"],
            "additionalProperties": false
        }),
        |_a, _ctx| async { Err(ToolError::new("`ferramenta_usar` não chama a si mesma")) },
    )
}

impl ProvedorInterno {
    fn permissoes(&self) -> ToolDef {
        let servidor = self.servidor.clone();
        ToolDef::new(
            "mcp_permissoes",
            ToolGroup::Leitura,
            "Permissões do MCP",
            "Permissão de cada grupo e as ferramentas que pedem confirmação ou estão bloqueadas. Explica uma recusa; só o usuário muda.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            move |_args, _ctx| {
                let servidor = servidor.obter();
                async move {
                    let servidor =
                        servidor.ok_or_else(|| ToolError::new("o servidor MCP está encerrando"))?;
                    let store = servidor.permissoes();
                    let config = store.config();
                    let erro = store.erro_arquivo();
                    let grupos: Vec<Value> = ToolGroup::TODOS
                        .iter()
                        .map(|g| {
                            json!({
                                "grupo": g.chave(),
                                "nome": g.nome_exibicao(),
                                "permissao": config.grupos.obter(*g).nome(),
                            })
                        })
                        .collect();
                    let mut ferramentas = Vec::new();
                    let mut texto = String::new();
                    let _ = writeln!(texto, "Arquivo: {}", store.descricao_arquivo());
                    if let Some(e) = &erro {
                        let _ = writeln!(
                            texto,
                            "ATENÇÃO: arquivo inválido ({e}); o servidor está em modo somente leitura."
                        );
                    }
                    let _ = writeln!(
                        texto,
                        "Modo somente leitura: {}",
                        if config.somente_leitura { "ligado" } else { "desligado" }
                    );
                    let autonomo = servidor.consentimento().autonomo();
                    let _ = writeln!(
                        texto,
                        "Modo autônomo (só o usuário liga): {}",
                        if autonomo { "ligado" } else { "desligado" }
                    );
                    let gasto = servidor.consentimento().gasto();
                    let _ = match &gasto {
                        Ok(g) => match g.teto.definido() {
                            true => writeln!(
                                texto,
                                "Gasto: US$ {:.2} de US$ {:.2} e {} de {} tokens, reservas incluídas",
                                g.usd + g.reservado_usd,
                                g.teto.usd,
                                g.tokens + g.reservado_tokens,
                                g.teto.tokens.map_or("∞".to_string(), |t| t.to_string())
                            ),
                            false => writeln!(texto, "Gasto: sem teto definido, nada pago passa"),
                        },
                        Err(e) => writeln!(texto, "Gasto: {e}"),
                    };
                    let _ = writeln!(
                        texto,
                        "Confirmação sem editor: {}",
                        match config.sem_editor {
                            crate::permissions::PoliticaSemEditor::Recusar => "recusar",
                            crate::permissions::PoliticaSemEditor::Permitir => "permitir",
                        }
                    );
                    let _ = writeln!(texto, "\nGrupos:");
                    for g in ToolGroup::TODOS {
                        let _ = writeln!(
                            texto,
                            "- {}: {}",
                            g.nome_exibicao(),
                            config.grupos.obter(g).nome()
                        );
                    }
                    let _ = writeln!(texto, "\nFerramentas que não passam direto:");
                    for resumo in servidor.ferramentas() {
                        let decisao = servidor.decisao(&resumo.nome);
                        let (nome_decisao, motivo) = match &decisao {
                            // o grupo já diz: a lista inteira passava de 13 KB
                            Some(Decisao::Permitir) | None => continue,
                            Some(Decisao::Confirmar(o)) => ("confirmar", Some(descrever_origem(o))),
                            Some(Decisao::Bloquear(o)) => ("bloquear", Some(descrever_origem(o))),
                        };
                        let _ = writeln!(
                            texto,
                            "- {} ({}): {}{}",
                            resumo.nome,
                            resumo.grupo.nome_exibicao(),
                            nome_decisao,
                            motivo
                                .as_ref()
                                .map(|m| format!(" — {m}"))
                                .unwrap_or_default()
                        );
                        ferramentas.push(json!({
                            "nome": resumo.nome,
                            "grupo": resumo.grupo.chave(),
                            "decisao": nome_decisao,
                            "motivo": motivo,
                        }));
                    }
                    if ferramentas.is_empty() {
                        let _ = writeln!(texto, "nenhuma");
                    }
                    Ok(ToolOutput::texto_e_json(
                        texto,
                        json!({
                            "arquivo": store.caminho().map(crate::sandbox::caminho_exibicao),
                            "erro_arquivo": erro,
                            "somente_leitura": config.somente_leitura,
                            "autonomo": autonomo,
                            "gasto": gasto.ok(),
                            "sem_editor": config.sem_editor,
                            "grupos": grupos,
                            "ferramentas": ferramentas,
                        }),
                    ))
                }
            },
        )
        .somente_leitura()
    }

    fn historico(&self) -> ToolDef {
        let servidor = self.servidor.clone();
        ToolDef::new(
            "mcp_historico",
            ToolGroup::Leitura,
            "Histórico de ações do Claude",
            "Lista as últimas ações feitas pelo Claude por este MCP (ferramenta, grupo, argumentos resumidos, \
resultado e duração), da mais antiga para a mais nova.",
            json!({
                "type": "object",
                "properties": {
                    "limite": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 200,
                        "description": "Quantas ações mostrar (padrão: 20)."
                    }
                },
                "additionalProperties": false
            }),
            move |args, _ctx| {
                let servidor = servidor.obter();
                async move {
                    let servidor =
                        servidor.ok_or_else(|| ToolError::new("o servidor MCP está encerrando"))?;
                    let limite = inteiro_opcional(&args, "limite").unwrap_or(20).clamp(1, 200);
                    let entradas = servidor.historico_recente(limite as usize);
                    let texto = if entradas.is_empty() {
                        "Nenhuma ação registrada nesta execução do servidor.".to_string()
                    } else {
                        entradas
                            .iter()
                            .map(|e| e.linha_legivel())
                            .collect::<Vec<_>>()
                            .join("\n")
                    };
                    let falhas = entradas
                        .iter()
                        .filter(|e| e.resultado != ResultadoAcao::Sucesso)
                        .count();
                    Ok(ToolOutput::texto_e_json(
                        texto,
                        json!({ "acoes": entradas, "falhas": falhas }),
                    ))
                }
            },
        )
        .somente_leitura()
    }
}
