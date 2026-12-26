//! Modo guiado: a engine conduz a criação do jogo e o modelo só toma decisões pequenas, em JSON.
//!
//! Parte de um modelo de jogo pronto e troca título, cores, textos, dificuldade e regra: um objetivo novo
//! de reunir objetos. Os objetos vão para lugares por onde a partida que vence já passa, então são
//! sempre alcançáveis e a mesma partida continua provando que o jogo se vence, sem afrouxar nada.
//!
//! Resposta inválida volta ao modelo com o erro em uma frase; depois de algumas, vale um padrão
//! seguro, anotado no registro. O que quebra as partidas é desfeito, da mudança mais arriscada para a
//! menos.

use crate::agente::{FimTurno, Partes};
use crate::citacoes::Citacoes;
use crate::internas::raizes;
use crate::plano::{EstadoEtapa, Etapa, Plano};
use crate::registro::Registro;
use crate::verificacao::{Relatorio, verificar};
use crate::visao::{Situacao, TipoItem};
use agents::partida::{Fim, Partida, jogar_trilha, partidas_do_projeto};
use game::rules::{Effect, Final, GameRules, Objetivo};
use glam::Vec3;
use motor::{
    Cancelamento, Contexto, Custo, ErroMotor, Mensagem, OpcoesConversa, PedidoPergunta, Uso,
};
use recolher::{CENARIOS, Escolhas};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use world::scene::{EntityKind, ModeloDef, SceneEntity};
use world::{Scene, Value as Valor};

mod recolher;

/// Tentativas de cada decisão.
const TENTATIVAS: u32 = 3;
/// Falas por pedido ao modelo.
const FALAS_POR_VEZ: usize = 5;
/// Distância entre os objetos a reunir, m.
const ENTRE_OBJETOS: f32 = 3.0;

const SISTEMA: &str = "Você cria jogos em português do Brasil. Responda só com o JSON pedido, curto, sem explicações.";

#[derive(Clone, Debug, Deserialize)]
struct Ideia {
    modelo: String,
    titulo: String,
    subtitulo: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Objetos {
    singular: String,
    plural: String,
    quantidade: u32,
    descricao_em_ingles: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Cores {
    destaque: String,
    chao: String,
    paredes: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Ajustes {
    dificuldade: String,
    hora_do_dia: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct Lugar {
    cenario: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Frases {
    abertura: String,
    vitoria: String,
    derrota: String,
}

/// Um jogo sendo guiado.
pub(crate) struct Guiado<'a> {
    p: &'a Partes,
    registro: &'a Registro,
    cancelar: &'a Cancelamento,
    plano: Plano,
    pedido: String,
    uso: Uso,
}

/// Parou: cancelado ou sem saída.
type Passo<T> = Result<T, FimTurno>;

const ETAPAS: [(&str, &str); 7] = [
    ("ideia", "Escolher o gênero, o nome e o tema"),
    ("base", "Montar a base do jogo"),
    ("arte", "Cores e objetos próprios"),
    ("textos", "Escrever as falas e os objetivos"),
    ("regras", "Objetivo novo e partidas de teste"),
    ("medir", "Jogar e medir o jogo de verdade"),
    ("exportar", "Exportar para Windows"),
];

impl<'a> Guiado<'a> {
    pub(crate) fn novo(
        p: &'a Partes,
        registro: &'a Registro,
        cancelar: &'a Cancelamento,
        pedido: &str,
    ) -> Self {
        let mut plano = Plano::default();
        let _ = plano.definir(
            ETAPAS
                .iter()
                .map(|(id, titulo)| Etapa {
                    id: (*id).into(),
                    titulo: (*titulo).into(),
                    ..Default::default()
                })
                .collect(),
        );
        Self {
            p,
            registro,
            cancelar,
            plano,
            pedido: pedido.into(),
            uso: Uso::default(),
        }
    }

    fn etapa(&mut self, id: &str, estado: EstadoEtapa) {
        let _ = self.plano.marcar(id, estado, "");
        let plano = self.plano.clone();
        self.registro.evento("plano", json!(plano));
        self.p.tela.mudar(|v| v.plano = plano);
    }

    fn dizer(&self, texto: impl Into<String>) {
        self.p.tela.acrescentar(
            self.registro,
            TipoItem::Assistente {
                texto: texto.into(),
                pensamento: String::new(),
                origem: None,
                custo: Custo::Dolares(0.0),
                uso: Uso::default(),
            },
            &[],
        );
    }

    /// Uma decisão do modelo. Só erro de dinheiro, cancelamento ou motor fora param o jogo.
    async fn decidir<T: DeserializeOwned>(
        &mut self,
        nome: &str,
        pergunta: &str,
        esquema: Value,
        conferir: impl Fn(&T) -> Result<(), String>,
        padrao: T,
    ) -> Passo<T> {
        let base = format!("Pedido do usuário: {}\n\n{pergunta}", self.pedido);
        let mut prompt = base.clone();
        for tentativa in 1..=TENTATIVAS {
            self.p.tela.situacao(Situacao::Pensando);
            let pedido = PedidoPergunta {
                sistema: SISTEMA.into(),
                mensagens: vec![Mensagem::usuario(&prompt)],
                esquema: Some(esquema.clone()),
                opcoes: OpcoesConversa {
                    max_tokens: 700,
                    temperatura: Some(0.7),
                    pensar: Some(false),
                    ..Default::default()
                },
                ..Default::default()
            };
            let ctx = Contexto::com_cancelamento(self.cancelar.clone());
            let r = match self.p.motor.perguntar(pedido, &ctx, &|_| {}).await {
                Ok(r) => r,
                Err(ErroMotor::Cancelado) => return Err(FimTurno::Cancelado),
                Err(
                    e @ (ErroMotor::ForaDoOrcamento(_)
                    | ErroMotor::MotorIndisponivel(_)
                    | ErroMotor::RecursoAusente { .. }),
                ) => return Err(FimTurno::Parado(e.to_string())),
                Err(e) => {
                    self.registro.evento(
                        "decisao_falhou",
                        json!({ "nome": nome, "erro": e.to_string() }),
                    );
                    continue;
                }
            };
            self.uso.entrada += r.uso.entrada;
            self.uso.saida += r.uso.saida;
            let lido = motor::extrair_json(&r.texto)
                .ok_or_else(|| "a resposta não tem JSON".to_string())
                .and_then(|v| motor::validar_esquema(&v, &esquema, "resposta").map(|()| v))
                .and_then(|v| serde_json::from_value::<T>(v).map_err(|e| e.to_string()))
                .and_then(|t| conferir(&t).map(|()| t));
            self.registro.evento(
                "decisao",
                json!({ "nome": nome, "tentativa": tentativa, "resposta": r.texto, "uso": r.uso,
                        "erro": lido.as_ref().err() }),
            );
            match lido {
                Ok(t) => return Ok(t),
                Err(e) => {
                    prompt =
                        format!("{base}\n\nSua resposta anterior não serve: {e}. Corrija só isso.")
                }
            }
        }
        self.registro.evento("padrao_seguro", json!(nome));
        Ok(padrao)
    }

    /// Chama uma ferramenta e espera a tarefa dela, se criar uma.
    async fn usar(&self, nome: &str, args: Value) -> Passo<Result<Value, String>> {
        let r = self.usar_uma_vez(nome, args.clone()).await?;
        match r {
            // As contas do motor podem dizer que cabe e faltar no meio: solta a conversa e tenta outra vez.
            Err(e) if crate::memoria::gera(nome) && crate::memoria::faltou(&e) => {
                self.registro
                    .evento("sem_memoria", json!({ "nome": nome, "erro": e }));
                crate::memoria::soltar_conversa(&self.p.motor).await;
                self.usar_uma_vez(nome, args).await
            }
            r => Ok(r),
        }
    }

    async fn usar_uma_vez(&self, nome: &str, args: Value) -> Passo<Result<Value, String>> {
        self.p.tela.situacao(Situacao::Usando(nome.into()));
        if crate::memoria::gera(nome) {
            // Quem escreve não é preciso enquanto se gera; volta sozinho na próxima decisão.
            crate::memoria::soltar_conversa(&self.p.motor).await;
        }
        if let Err(e) = crate::memoria::abrir_espaco(&self.p.motor, nome).await {
            return Ok(Err(e));
        }
        let ignorar = |_| {};
        let s = tokio::select! {
            s = self.p.ferramentas.chamar(nome, args, &ignorar) => s,
            _ = self.cancelar.esperar() => return Err(FimTurno::Cancelado),
        };
        self.registro.evento(
            "ferramenta",
            json!({ "nome": nome, "erro": s.erro, "texto": s.texto }),
        );
        if s.recusada {
            return Err(FimTurno::Parado(format!(
                "`{nome}` não foi autorizada. Ligue o modo autônomo ou aprove a ação: {}",
                s.texto
            )));
        }
        if s.erro {
            return Ok(Err(s.texto));
        }
        let Some(id) = s.dados["tarefa"].as_str().map(str::to_string) else {
            return Ok(Ok(s.dados));
        };
        loop {
            let Some(e) = self.p.ferramentas.tarefa(&id) else {
                return Ok(Err("a tarefa sumiu".into()));
            };
            if e.fase.terminou() {
                return Ok(match self.p.ferramentas.resultado(&id) {
                    Some(r) => Ok(r.dados),
                    None => Err(e.mensagem),
                });
            }
            self.p
                .tela
                .situacao(Situacao::Carregando(e.titulo, e.progresso));
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(400)) => {}
                _ = self.cancelar.esperar() => {
                    self.p.ferramentas.cancelar_tarefa(&id);
                    return Err(FimTurno::Cancelado);
                }
            }
        }
    }

    async fn gravar(&self, caminho: &str, texto: &str) -> Passo<Result<(), String>> {
        let args = json!({ "caminho": caminho, "conteudo": texto });
        Ok(self.usar("arquivo_escrever", args).await?.map(|_| ()))
    }

    /// Do pedido à exportação.
    pub(crate) async fn criar(&mut self) -> FimTurno {
        match self.conduzir().await {
            Ok(()) => FimTurno::Concluido,
            Err(f) => f,
        }
    }

    async fn conduzir(&mut self) -> Passo<()> {
        let ideia = self.ideia().await?;
        let resumo = if ideia.modelo == RECOLHER {
            self.recolher(&ideia).await?
        } else {
            self.base(&ideia.modelo, &ideia.titulo).await?;
            self.regras(&ideia).await?
        };
        self.dizer(resumo);
        if self.p.config.so_regras {
            return Err(FimTurno::Parado(
                "Parei nas regras validadas, como pedido: o jogo não foi medido nem exportado."
                    .into(),
            ));
        }

        self.etapa("medir", EstadoEtapa::Fazendo);
        let r = self.medir().await?;
        if !r.aprovado() {
            return Err(FimTurno::Parado(format!(
                "O jogo \"{}\" foi montado e as regras passaram, mas não está pronto:\n{}",
                ideia.titulo,
                r.texto()
            )));
        }
        self.etapa("medir", EstadoEtapa::Feita);

        self.etapa("exportar", EstadoEtapa::Fazendo);
        let e = self
            .usar("jogo_exportar", json!({ "nome": ideia.titulo }))
            .await?
            .map_err(|e| FimTurno::Parado(format!("O jogo está pronto, mas não exportou: {e}")))?;
        self.etapa("exportar", EstadoEtapa::Feita);
        self.dizer(format!(
            "Pronto: \"{}\" vence, perde, roda sem erro e foi exportado em {}. O modelo usou {} tokens.",
            ideia.titulo,
            e["pasta"].as_str().unwrap_or("uma pasta ao lado do projeto"),
            self.uso.cobraveis()
        ));
        Ok(())
    }

    async fn medir(&self) -> Passo<Relatorio> {
        let tela = self.p.tela.clone();
        let etapa = move |t: &str| tela.situacao(Situacao::Verificando(t.into()));
        let (r, imagens) =
            verificar(&*self.p.ferramentas, &self.p.projeto, self.cancelar, &etapa).await;
        self.p
            .tela
            .acrescentar(self.registro, TipoItem::Verificacao(r.clone()), &imagens);
        if self.cancelar.cancelado() {
            return Err(FimTurno::Cancelado);
        }
        Ok(r)
    }

    async fn ideia(&mut self) -> Passo<Ideia> {
        self.etapa("ideia", EstadoEtapa::Fazendo);
        // Fase vencida em 45 a 110 s em todos, menos na aventura (três noites, 9 minutos).
        let curto = pede_jogo_curto(&self.pedido);
        let mut generos: Vec<&str> = crate::generos().filter(|g| !curto || *g != LONGO).collect();
        generos.insert(0, RECOLHER);
        let opcoes: Vec<&str> = SOBRE_GENEROS
            .iter()
            .filter(|(g, _)| generos.contains(g))
            .map(|(_, t)| *t)
            .collect();
        let pergunta = format!(
            "Escolha o modelo de jogo que mais combina com o pedido e dê nome ao jogo.\n\
             modelo: {}.\ntitulo: até 4 palavras. subtitulo: uma frase curta.",
            opcoes.join(", ")
        );
        let ideia = self
            .decidir(
                "ideia",
                &pergunta,
                json!({
                    "type": "object",
                    "properties": {
                        "modelo": { "type": "string", "enum": generos },
                        "titulo": { "type": "string", "minLength": 3, "maxLength": 40 },
                        "subtitulo": { "type": "string", "minLength": 5, "maxLength": 90 }
                    },
                    "required": ["modelo", "titulo", "subtitulo"],
                    "additionalProperties": false
                }),
                |i: &Ideia| limpo(&i.titulo).and_then(|()| limpo(&i.subtitulo)),
                Ideia {
                    modelo: if curto { RECOLHER } else { LONGO }.into(),
                    titulo: "Nova Aventura".into(),
                    subtitulo: "Uma história para você escrever".into(),
                },
            )
            .await?;
        self.etapa("ideia", EstadoEtapa::Feita);
        self.dizer(format!(
            "Vou fazer \"{}\": {}. Base: {}.",
            ideia.titulo, ideia.subtitulo, ideia.modelo
        ));
        Ok(ideia)
    }

    async fn base(&mut self, modelo: &str, titulo: &str) -> Passo<()> {
        self.etapa("base", EstadoEtapa::Fazendo);
        let args = json!({ "modelo": modelo, "nome": titulo, "sobrescrever": true });
        self.usar("projeto_criar", args)
            .await?
            .map_err(|e| FimTurno::Parado(format!("Não montei a base do jogo: {e}")))?;
        // O manifesto vem com o nome do modelo de origem: por ele o jogo guarda opções e saves.
        let manifesto = "projeto.evengia.ron";
        if let Ok(t) = std::fs::read_to_string(self.p.projeto.join(manifesto))
            && let Some(novo) = trocar_nome(&t, titulo)
            && let Err(e) = self.gravar(manifesto, &novo).await?
        {
            self.registro.evento("nome_falhou", json!(e));
        }
        self.etapa("base", EstadoEtapa::Feita);
        Ok(())
    }

    /// Joguinho de recolher: o modelo escolhe o cenário, o objeto, as cores e as frases; o resto é da
    /// engine, e as partidas provam que se vence e se perde.
    async fn recolher(&mut self, ideia: &Ideia) -> Passo<String> {
        self.etapa("arte", EstadoEtapa::Fazendo);
        let lista: Vec<String> = CENARIOS
            .iter()
            .map(|c| format!("{} ({})", c.id, c.sobre))
            .collect();
        let ids: Vec<&str> = CENARIOS.iter().map(|c| c.id).collect();
        let lugar: Lugar = self
            .decidir(
                "cenario",
                &format!(
                    "Escolha o cenário que mais combina com o pedido: {}.",
                    lista.join("; ")
                ),
                json!({
                    "type": "object",
                    "properties": { "cenario": { "type": "string", "enum": ids } },
                    "required": ["cenario"], "additionalProperties": false
                }),
                |_: &Lugar| Ok(()),
                Lugar {
                    cenario: CENARIOS[0].id.into(),
                },
            )
            .await?;
        let c = CENARIOS
            .iter()
            .find(|c| c.id == lugar.cenario)
            .unwrap_or(&CENARIOS[0]);
        self.etapa("arte", EstadoEtapa::Feita);
        self.base(c.genero, &ideia.titulo).await?;
        self.etapa("arte", EstadoEtapa::Fazendo);
        let cores = self.cores().await?;
        let mut objetos = self.objetos().await?;
        // Poucos objetos acabam em segundos: o jogo aproveita o cenário inteiro.
        objetos.quantidade = c.quantos(objetos.quantidade);
        self.tema(ideia, &cores).await?;
        let modelo = self.objeto_proprio(&objetos).await?;
        self.etapa("arte", EstadoEtapa::Feita);

        self.etapa("textos", EstadoEtapa::Fazendo);
        let frase = json!({ "type": "string", "minLength": 6, "maxLength": 120 });
        let frases: Frases = self
            .decidir(
                "frases",
                &format!(
                    "Jogo \"{}\": o jogador procura {} {} num lugar assim: {}. Só existe isso no jogo.\n\
                     abertura: o que o personagem diz ao começar, em primeira pessoa, falando dos {}, até 80 letras.\n\
                     vitoria: frase curta ao achar todos. derrota: frase curta quando o tempo acaba.\n\
                     Não cite outras pessoas, itens nem lugares.",
                    ideia.titulo, objetos.quantidade, objetos.plural, c.sobre, objetos.plural
                ),
                json!({
                    "type": "object",
                    "properties": { "abertura": frase, "vitoria": frase, "derrota": frase },
                    "required": ["abertura", "vitoria", "derrota"], "additionalProperties": false
                }),
                |f: &Frases| {
                    [&f.abertura, &f.vitoria, &f.derrota]
                        .into_iter()
                        .try_for_each(|t| {
                            // Parou no limite de letras: apareceria cortada no jogo.
                            if t.ends_with(['…', ',']) || t.ends_with("...") {
                                return Err(format!("a frase \"{t}\" ficou incompleta; faça uma mais curta"));
                            }
                            limpo(t)
                        })
                },
                Frases {
                    abertura: format!("Preciso achar {} antes que o tempo acabe.", objetos.plural),
                    vitoria: format!("Você achou todos os {}", objetos.plural),
                    derrota: "O tempo acabou".into(),
                },
            )
            .await?;
        self.etapa("textos", EstadoEtapa::Feita);

        self.etapa("regras", EstadoEtapa::Fazendo);
        let ron = std::fs::read_to_string(self.p.projeto.join(c.cena))
            .map_err(|e| FimTurno::Parado(format!("Não li `{}`: {e}", c.cena)))?;
        self.tirar_o_resto(c.cena).await?;
        let mut erro = String::new();
        // Se algo do modelo de linguagem atrapalhar, a segunda volta usa forma e frases da engine.
        for seguro in [false, true] {
            let abertura = format!("Preciso achar {}.", objetos.plural);
            let e = Escolhas {
                cores: &cores,
                objetos: &objetos,
                modelo: if seguro { "forma:cone" } else { &modelo },
                abertura: if seguro { &abertura } else { &frases.abertura },
                vitoria: if seguro {
                    "Você conseguiu"
                } else {
                    &frases.vitoria
                },
                derrota: if seguro {
                    "O tempo acabou"
                } else {
                    &frases.derrota
                },
            };
            let m = match recolher::montar(c, &ron, &e) {
                Ok(m) => m,
                Err(x) => {
                    erro = x;
                    continue;
                }
            };
            let vitoria = std::fs::read_to_string(self.p.projeto.join("ui/vitoria.ui.ron"));
            let vitoria = vitoria.ok().map(|t| {
                (
                    "ui/vitoria.ui.ron".to_string(),
                    recolher::sem_proxima_fase(&t),
                )
            });
            for (caminho, texto) in m.arquivos.iter().chain(&vitoria) {
                if let Err(x) = self.gravar(caminho, texto).await? {
                    return Err(FimTurno::Parado(format!("Não gravei `{caminho}`: {x}")));
                }
            }
            // A fala de abertura também só pode citar o que existe.
            if let Err(x) = crate::citacoes::conferir(&self.p.projeto) {
                erro = x;
                continue;
            }
            match self.partidas().await? {
                Ok(()) => {
                    self.etapa("regras", EstadoEtapa::Feita);
                    return Ok(format!(
                        "O jogo é seu de verdade: achar {} {} antes que o tempo acabe, com painel e regras próprios. As partidas de teste provam que dá para vencer e para perder.",
                        objetos.quantidade, objetos.plural
                    ));
                }
                Err(x) => erro = x,
            }
        }
        Err(FimTurno::Parado(format!(
            "O jogo montado não passou nas partidas de teste: {erro}"
        )))
    }

    /// Tira do projeto recém-criado o que era do modelo de origem: outras fases, partidas, scripts e telas
    /// de sistemas que este jogo não tem.
    async fn tirar_o_resto(&self, cena: &str) -> Passo<()> {
        let mut fora = Vec::new();
        for (pasta, fica) in [
            ("cenas", vec![cena, "cenas/menu.scene.ron"]),
            ("testes", vec![]),
            ("scripts", vec![]),
        ] {
            let l = std::fs::read_dir(self.p.projeto.join(pasta));
            for e in l.into_iter().flatten().flatten() {
                let rel = format!("{pasta}/{}", e.file_name().to_string_lossy());
                if e.path().is_file() && !fica.contains(&rel.as_str()) {
                    fora.push(rel);
                }
            }
        }
        for tela in ["cronometro", "relogio", "fabricacao", "loja", "placar"] {
            let rel = format!("ui/{tela}.ui.ron");
            if self.p.projeto.join(&rel).is_file() {
                fora.push(rel);
            }
        }
        for rel in fora {
            if let Err(e) = self
                .usar("arquivo_remover", json!({ "caminho": rel }))
                .await?
            {
                return Err(FimTurno::Parado(format!("Não tirei `{rel}`: {e}")));
            }
        }
        Ok(())
    }

    /// Arte, textos e regra própria na primeira fase, até as partidas passarem.
    async fn regras(&mut self, ideia: &Ideia) -> Passo<String> {
        self.etapa("arte", EstadoEtapa::Fazendo);
        let cores = self.cores().await?;
        let objetos = self.objetos().await?;
        let ajustes = self.ajustes().await?;
        self.tema(ideia, &cores).await?;
        let modelo = self.objeto_proprio(&objetos).await?;
        self.etapa("arte", EstadoEtapa::Feita);

        // A primeira partida que vence dá a fase e o caminho.
        let Some((cena, partida)) = primeira_vitoria(&self.p.projeto) else {
            return Err(FimTurno::Parado(
                "O modelo de jogo não tem partida que vence.".into(),
            ));
        };
        let original = std::fs::read_to_string(self.p.projeto.join(&cena))
            .map_err(|e| FimTurno::Parado(format!("Não li `{cena}`: {e}")))?;
        self.etapa("textos", EstadoEtapa::Fazendo);
        let com_falas = self.falas(&original).await?;
        self.etapa("textos", EstadoEtapa::Feita);

        self.etapa("regras", EstadoEtapa::Fazendo);
        let trilha = self.trilha(&partida).await?;
        // Da versão completa para a mais segura; a última só tem tema e textos.
        let n = objetos.quantidade as usize;
        let versoes = [(n, true), (n, false), (1, false), (0, false)];
        let mut erro = String::new();
        for (i, (quantos, dificuldade)) in versoes.into_iter().enumerate() {
            let pontos = espalhar(&trilha, quantos);
            let texto = match montar(
                &com_falas,
                &cena,
                &cores,
                &objetos,
                &modelo,
                &pontos,
                dificuldade.then_some(&ajustes),
            ) {
                Ok(t) => t,
                Err(e) => {
                    erro = e;
                    continue;
                }
            };
            if let Err(e) = self.gravar(&cena, &texto).await? {
                erro = e;
                continue;
            }
            let valido = self.usar("projeto_validar", json!({})).await?;
            if let Ok(v) = &valido
                && v["ok"] == false
            {
                erro = "a cena montada não passou na validação".into();
                continue;
            }
            match self.partidas().await? {
                Ok(()) => {
                    if i > 0 {
                        self.registro
                            .evento("versao_mais_segura", json!({ "versao": i, "motivo": erro }));
                    }
                    self.etapa("regras", EstadoEtapa::Feita);
                    let regra = if pontos.is_empty() {
                        "Mantive as regras do modelo: a regra nova não passou nas partidas.".into()
                    } else {
                        format!(
                            "Regra nova: reunir {} {} para vencer.",
                            pontos.len(),
                            if pontos.len() == 1 {
                                &objetos.singular
                            } else {
                                &objetos.plural
                            }
                        )
                    };
                    return Ok(format!(
                        "{regra} Todas as partidas de teste terminam como deviam: uma vence e uma perde em cada fase."
                    ));
                }
                Err(e) => erro = e,
            }
        }
        Err(FimTurno::Parado(format!(
            "Nem a versão mais simples passou nas partidas de teste: {erro}"
        )))
    }

    async fn partidas(&self) -> Passo<Result<(), String>> {
        let d = match self.usar(crate::partidas::JOGAR, json!({})).await? {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        let vazia = Vec::new();
        let v = d["partidas"].as_array().unwrap_or(&vazia);
        Ok(match v.iter().find(|p| p["ok"] != true) {
            _ if v.is_empty() => Err("nenhuma partida".into()),
            None => Ok(()),
            Some(p) => Err(format!("{}: {}", p["arquivo"], p["detalhe"])),
        })
    }

    async fn trilha(&self, partida: &Partida) -> Passo<Vec<Vec3>> {
        self.p
            .tela
            .situacao(Situacao::Verificando("achando lugares alcançáveis".into()));
        let (raiz, partida) = (self.p.projeto.clone(), partida.clone());
        let r = tokio::task::spawn_blocking(move || jogar_trilha(&raiz, &partida)).await;
        match r {
            Ok(Ok(t)) => Ok(t),
            r => {
                // Sem trilha não há objeto a espalhar: a versão mais segura ainda serve.
                self.registro.evento(
                    "sem_trilha",
                    json!(format!("{:?}", r.err().map(|e| e.to_string()))),
                );
                Ok(Vec::new())
            }
        }
    }

    async fn cores(&mut self) -> Passo<Cores> {
        let cor = json!({ "type": "string", "minLength": 7, "maxLength": 7 });
        self.decidir(
            "cores",
            "Escolha as cores do jogo em hexadecimal (#RRGGBB), combinando com o tema. \
             destaque: viva, para botões e objetos. chao e paredes: menos vivas e diferentes entre si.",
            json!({
                "type": "object",
                "properties": { "destaque": cor, "chao": cor, "paredes": cor },
                "required": ["destaque", "chao", "paredes"], "additionalProperties": false
            }),
            |c: &Cores| {
                for (n, h) in [("destaque", &c.destaque), ("chao", &c.chao), ("paredes", &c.paredes)] {
                    rgb(h).ok_or_else(|| format!("`{n}` não é uma cor como #A1B2C3"))?;
                }
                let brilho = rgb(&c.destaque).map_or(0.0, luz);
                if brilho < 0.12 {
                    return Err("`destaque` está escura demais para ler sobre o fundo".into());
                }
                Ok(())
            },
            Cores {
                destaque: "#E0A030".into(),
                chao: "#6B705C".into(),
                paredes: "#A5A58D".into(),
            },
        )
        .await
    }

    async fn objetos(&mut self) -> Passo<Objetos> {
        self.decidir(
            "objetos",
            "Invente um objeto pequeno do tema que o jogador precisa reunir para vencer.\n\
             singular e plural: o nome dele, minúsculo, até 3 palavras. quantidade: de 2 a 5.\n\
             descricao_em_ingles: como ele é, em inglês, uma frase, para gerar a imagem.",
            json!({
                "type": "object",
                "properties": {
                    "singular": { "type": "string", "minLength": 3, "maxLength": 30 },
                    "plural": { "type": "string", "minLength": 3, "maxLength": 32 },
                    "quantidade": { "type": "integer", "minimum": 2, "maximum": 5 },
                    "descricao_em_ingles": { "type": "string", "minLength": 8, "maxLength": 160 }
                },
                "required": ["singular", "plural", "quantidade", "descricao_em_ingles"],
                "additionalProperties": false
            }),
            |o: &Objetos| limpo(&o.singular).and_then(|()| limpo(&o.plural)),
            Objetos {
                singular: "relíquia".into(),
                plural: "relíquias".into(),
                quantidade: 3,
                descricao_em_ingles: "a small ancient golden relic with carved symbols".into(),
            },
        )
        .await
    }

    async fn ajustes(&mut self) -> Passo<Ajustes> {
        self.decidir(
            "ajustes",
            "Escolha a dificuldade e a hora do dia em que o jogo começa (de 7 a 17).",
            json!({
                "type": "object",
                "properties": {
                    "dificuldade": { "type": "string", "enum": ["facil", "normal", "dificil"] },
                    "hora_do_dia": { "type": "number", "minimum": 7, "maximum": 17 }
                },
                "required": ["dificuldade", "hora_do_dia"], "additionalProperties": false
            }),
            |_: &Ajustes| Ok(()),
            Ajustes {
                dificuldade: "normal".into(),
                hora_do_dia: 10.0,
            },
        )
        .await
    }

    /// Título, subtítulo e cor dos menus.
    async fn tema(&self, ideia: &Ideia, cores: &Cores) -> Passo<()> {
        let caminho = "ui/tema.ui.ron";
        let Ok(mut t) = std::fs::read_to_string(self.p.projeto.join(caminho)) else {
            return Ok(());
        };
        for (chave, valor) in [
            ("titulo", &ideia.titulo),
            ("subtitulo", &ideia.subtitulo),
            ("primaria", &cores.destaque),
        ] {
            t = trocar_valor(&t, chave, valor);
        }
        if let Err(e) = self.gravar(caminho, &t).await? {
            self.registro.evento("tema_falhou", json!(e));
        }
        Ok(())
    }

    /// Imagem e modelo 3D do objeto, se o motor tiver os geradores; senão, uma forma simples.
    async fn objeto_proprio(&self, o: &Objetos) -> Passo<String> {
        let forma = "forma:cone".to_string();
        let imagem = json!({
            "descricao": format!("{}, single object centered, plain white background, studio light", o.descricao_em_ingles),
            "transparente": true, "nome": "objeto"
        });
        let foto = match self.usar("asset_imagem", imagem).await? {
            Ok(d) => d["arquivo"].as_str().map(str::to_string),
            Err(e) => {
                self.registro.evento("sem_imagem", json!(e));
                None
            }
        };
        let Some(foto) = foto else {
            return Ok(forma);
        };
        let modelo = json!({ "descricao": o.singular, "imagens": [foto], "nome": "objeto", "triangulos_max": 20000 });
        Ok(match self.usar("asset_3d", modelo).await? {
            Ok(d) => {
                let Some(arquivo) = d["arquivo"].as_str() else {
                    return Ok(forma);
                };
                // Um pouco de luz própria, neutra: a cor continua a do modelo gerado.
                let caminho = self.p.projeto.join(arquivo);
                if let Some(aceso) = std::fs::read(&caminho)
                    .ok()
                    .and_then(|b| crate::brilho::acender(&b, [0.22; 3]))
                    && let Err(e) = std::fs::write(&caminho, aceso)
                {
                    tracing::warn!("não acendi `{arquivo}`: {e}");
                }
                arquivo.to_string()
            }
            Err(e) => {
                self.registro.evento("sem_modelo_3d", json!(e));
                forma
            }
        })
    }

    /// Reescreve as falas no tema, aos poucos. Fala que perde um item, um lugar ou um número do jogo fica
    /// como estava: o jogador seguiria uma instrução impossível. Os objetivos não mudam pelo mesmo motivo.
    async fn falas(&mut self, ron: &str) -> Passo<String> {
        let mut t = ron.to_string();
        let todas = textos(ron);
        let nomes = nomes_do_jogo(ron);
        // O que as falas podem citar: o que há na cena, mais o tema que o modelo deu ao jogo.
        let cena = Scene::<GameRules>::from_ron_str(ron, "cena")
            .map_err(|e| FimTurno::Parado(format!("A cena do modelo não abriu: {e}")))?;
        let existe = Citacoes::da_cena("cena", &cena);
        for grupo in todas.chunks(FALAS_POR_VEZ) {
            let lista: Vec<String> = grupo
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let v = fixas(f, &nomes);
                    let fixo = if v.is_empty() {
                        String::new()
                    } else {
                        format!(" [mantenha: {}]", v.join(", "))
                    };
                    format!("{}: {f}{fixo}", i + 1)
                })
                .collect();
            let propriedades: serde_json::Map<String, Value> = (1..=grupo.len())
                .map(|i| (i.to_string(), json!({ "type": "string", "minLength": 2 })))
                .collect();
            let chaves: Vec<String> = propriedades.keys().cloned().collect();
            let r: BTreeMap<String, String> = self
                .decidir(
                    "falas",
                    &format!(
                        "Reescreva cada texto do jogo no tema do pedido, com o mesmo sentido, a mesma instrução ao jogador e tamanho parecido. Repita as palavras pedidas em [mantenha], sem os colchetes. Não invente itens, lugares nem pessoas.\n{}",
                        lista.join("\n")
                    ),
                    json!({
                        "type": "object", "properties": propriedades,
                        "required": chaves, "additionalProperties": false
                    }),
                    |_: &BTreeMap<String, String>| Ok(()),
                    grupo
                        .iter()
                        .enumerate()
                        .map(|(i, f)| ((i + 1).to_string(), f.clone()))
                        .collect(),
                )
                .await?;
            for (i, antigo) in grupo.iter().enumerate() {
                if let Some(novo) = r.get(&(i + 1).to_string())
                    && serve(antigo, novo, &nomes)
                    && existe
                        .inventadas(novo)
                        .iter()
                        .all(|p| antigo.contains(p.as_str()))
                {
                    t = t.replace(&format!("\"{antigo}\""), &format!("\"{novo}\""));
                }
            }
        }
        Ok(t)
    }
}

/// O único modelo de jogo que não se vence em poucos minutos.
const LONGO: &str = "aventura-sobrevivencia";
/// Joguinho com regras próprias num cenário pronto ([`recolher`]).
const RECOLHER: &str = "recolher-objetos";
const SOBRE_GENEROS: [(&str, &str); 6] = [
    (
        RECOLHER,
        "recolher-objetos (procurar e juntar coisas num lugar, contra o tempo)",
    ),
    ("acao-primeira-pessoa", "acao-primeira-pessoa (tiro)"),
    (
        "acao-terceira-pessoa",
        "acao-terceira-pessoa (espada, explorar, missões)",
    ),
    (
        LONGO,
        "aventura-sobrevivencia (coletar, construir, sobreviver)",
    ),
    ("corrida", "corrida (carros)"),
    (
        "quebra-cabeca-particulas",
        "quebra-cabeca-particulas (água, areia, gelo)",
    ),
];

/// "Um joguinho simples" se vence em poucos minutos.
fn pede_jogo_curto(pedido: &str) -> bool {
    let t = crate::internas::sem_acento(pedido);
    [
        "joguinho", "simples", "rapid", "curt", "pequen", "mini", "facil",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Texto que cabe num RON entre aspas e numa tela.
fn limpo(t: &str) -> Result<(), String> {
    if t.trim().is_empty() {
        return Err("está vazio".into());
    }
    if t.contains(['"', '\\', '\n', '{', '}', '$']) {
        return Err("não use aspas, barras, chaves nem quebras de linha".into());
    }
    Ok(())
}

fn rgb(hex: &str) -> Option<[f32; 3]> {
    let h = hex
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.is_ascii())?;
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    // De sRGB para linear, como as cores da cena.
    let l = |v: u8| (f32::from(v) / 255.0).powf(2.2);
    Some([l(c(0)?), l(c(2)?), l(c(4)?)])
}

fn luz(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Troca o valor de `"chave": "..."` num mapa RON.
fn trocar_valor(ron: &str, chave: &str, valor: &str) -> String {
    let marca = format!("\"{chave}\": \"");
    let Some(i) = ron.find(&marca).map(|i| i + marca.len()) else {
        return ron.into();
    };
    let Some(f) = ron[i..].find('"') else {
        return ron.into();
    };
    format!("{}{valor}{}", &ron[..i], &ron[i + f..])
}

/// O primeiro `nome: "..."` de um RON com o valor novo.
fn trocar_nome(ron: &str, nome: &str) -> Option<String> {
    let i = ron.find("nome: \"")? + "nome: \"".len();
    let f = i + ron[i..].find('"')?;
    Some(format!("{}{nome}{}", &ron[..i], &ron[f..]))
}

/// Falas e títulos das regras do jogo, sem repetir, na ordem. Texto com modelo (`${...}`) fica fora.
fn textos(ron: &str) -> Vec<String> {
    let jogo = ron.find("game:").map_or("", |i| &ron[i..]);
    let mut v: Vec<String> = Vec::new();
    let marca = "texto: \"";
    for (i, _) in jogo.match_indices(marca) {
        let resto = &jogo[i + marca.len()..];
        let t = resto.split('"').next().unwrap_or_default();
        if t.chars().count() > 3 && limpo(t).is_ok() && !v.iter().any(|x| x == t) {
            v.push(t.to_string());
        }
    }
    v
}

/// Começos das palavras dos nomes que o jogador vê: itens, construções, pessoas e lugares.
fn nomes_do_jogo(ron: &str) -> BTreeSet<String> {
    let mut v = BTreeSet::new();
    for marca in ["nome: \"", "falante: \""] {
        for (i, _) in ron.match_indices(marca) {
            let t = ron[i + marca.len()..].split('"').next().unwrap_or_default();
            // Com maiúscula ou espaço é nome de tela; o resto são ids.
            if t.contains(' ') || t.starts_with(char::is_uppercase) {
                v.extend(raizes(t));
            }
        }
    }
    v
}

/// Números e direções, que são instrução e não enfeite.
const EXATAS: &str = "um uma dois duas tres quatro cinco seis sete oito nove dez doze \
    primeira segunda terceira norte sul leste oeste nordeste noroeste sudeste sudoeste";

/// Palavras da fala que a versão nova tem de repetir.
fn fixas(fala: &str, nomes: &BTreeSet<String>) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut comeco = true;
    for bruta in fala.split_whitespace() {
        let p = bruta.trim_matches(|c: char| !c.is_alphanumeric());
        let simples = crate::internas::sem_acento(p);
        let nome = raizes(p).iter().any(|r| nomes.contains(r));
        let propria = !comeco && p.starts_with(char::is_uppercase);
        let exata = p.chars().any(|c| c.is_ascii_digit())
            || (!matches!(simples.as_str(), "um" | "uma")
                && EXATAS.split_whitespace().any(|x| x == simples));
        if (nome || propria || exata) && !v.iter().any(|x| x == p) {
            v.push(p.to_string());
        }
        comeco = bruta.ends_with(['.', '!', '?', ':']);
    }
    v
}

/// A fala nova cabe na tela e não perdeu nada do que o jogador precisa saber.
fn serve(antiga: &str, nova: &str, nomes: &BTreeSet<String>) -> bool {
    let ditas = crate::internas::sem_acento(nova);
    let ditas: Vec<&str> = ditas.split(|c: char| !c.is_alphanumeric()).collect();
    limpo(nova).is_ok()
        && !nova.contains(['[', ']'])
        && nova.chars().count() <= antiga.chars().count() * 3 / 2 + 15
        && fixas(antiga, nomes).iter().all(|p| {
            let p: String = crate::internas::sem_acento(p).chars().take(4).collect();
            ditas.iter().any(|d| d.starts_with(&p))
        })
}

fn primeira_vitoria(projeto: &Path) -> Option<(String, Partida)> {
    partidas_do_projeto(projeto).iter().find_map(|a| {
        let p = Partida::carregar(a).ok()?;
        (p.espera == Fim::Vitoria).then_some(())?;
        Some((p.cena.clone()?, p))
    })
}

/// `n` pontos do caminho, espaçados pelo percurso e longe do começo e uns dos outros.
fn espalhar(trilha: &[Vec3], n: usize) -> Vec<Vec3> {
    let Some(&inicio) = trilha.first() else {
        return Vec::new();
    };
    let mut percurso = vec![0.0_f32];
    for p in trilha.windows(2) {
        percurso.push(percurso.last().copied().unwrap_or(0.0) + p[0].distance(p[1]));
    }
    let total = percurso.last().copied().unwrap_or(0.0);
    let mut v: Vec<Vec3> = Vec::new();
    for k in 0..n {
        let alvo = total * (0.15 + 0.7 * (k as f32 + 0.5) / n as f32);
        let livre = |p: &Vec3, v: &[Vec3]| {
            p.distance(inicio) >= ENTRE_OBJETOS && v.iter().all(|x| x.distance(*p) >= ENTRE_OBJETOS)
        };
        let achado = trilha
            .iter()
            .zip(&percurso)
            .filter(|(p, _)| livre(p, &v))
            .min_by(|a, b| (a.1 - alvo).abs().total_cmp(&(b.1 - alvo).abs()));
        if let Some((p, _)) = achado {
            v.push(*p);
        }
    }
    v
}

fn montar(
    ron: &str,
    arquivo: &str,
    cores: &Cores,
    objetos: &Objetos,
    modelo: &str,
    pontos: &[Vec3],
    ajustes: Option<&Ajustes>,
) -> Result<String, String> {
    let mut c = Scene::<GameRules>::from_ron_str(ron, arquivo).map_err(|e| e.to_string())?;
    pintar(&mut c, cores);
    if let Some(a) = ajustes {
        c.ambiente.hora_inicial = a.hora_do_dia as _;
        let fator = match a.dificuldade.as_str() {
            "facil" => 1.25,
            "dificil" => 0.85,
            _ => 1.0,
        };
        for x in c
            .game
            .combatentes
            .iter_mut()
            .filter(|x| x.entidade.as_deref() == Some("@jogador"))
        {
            x.vida *= fator;
        }
    }
    if !pontos.is_empty() {
        reunir(&mut c, cores, objetos, modelo, pontos)?;
    }
    c.to_ron_string().map_err(|e| e.to_string())
}

/// Tinge as formas da cena com a paleta, guardando o claro e o escuro de cada uma.
fn pintar(c: &mut Scene<GameRules>, cores: &Cores) {
    let (Some(chao), Some(paredes)) = (rgb(&cores.chao), rgb(&cores.paredes)) else {
        return;
    };
    for e in &mut c.entidades {
        let EntityKind::Modelo(m) = &mut e.kind else {
            continue;
        };
        let Some(cor) = &mut m.cor else { continue };
        if !matches!(m.material.as_str(), "pedra" | "terra" | "areia" | "madeira") {
            continue;
        }
        let largo = e.transform.scale.x.min(e.transform.scale.z) > 3.0 * e.transform.scale.y;
        let alvo = if largo { chao } else { paredes };
        let antes = luz([cor[0], cor[1], cor[2]]).max(0.02);
        let fator = antes / luz(alvo).max(0.02);
        for i in 0..3 {
            // Metade da cor original: a cena continua legível com qualquer paleta.
            cor[i] = (0.5 * cor[i] + 0.5 * alvo[i] * fator).clamp(0.0, 1.0);
        }
    }
}

/// O objetivo de reunir os objetos, exigido para vencer.
fn reunir(
    c: &mut Scene<GameRules>,
    cores: &Cores,
    o: &Objetos,
    modelo: &str,
    pontos: &[Vec3],
) -> Result<(), String> {
    let n = pontos.len();
    let cor = rgb(&cores.destaque).map(|c| [c[0], c[1], c[2], 1.0]);
    for (i, p) in pontos.iter().enumerate() {
        let id = format!("objeto_{}", i + 1);
        let marca = format!("tem_{id}");
        c.entidades.push(SceneEntity {
            id: id.clone(),
            nome: o.singular.clone(),
            transform: sim_core::Transform {
                translation: *p + Vec3::Y * 0.7,
                scale: Vec3::splat(0.6),
                ..sim_core::Transform::IDENTITY
            },
            tags: vec!["objeto_do_jogo".into()],
            kind: EntityKind::Modelo(Box::new(ModeloDef {
                caminho: modelo.into(),
                cor: if modelo.starts_with("forma:") {
                    cor
                } else {
                    None
                },
                ..Default::default()
            })),
            quando: None,
            chance: None,
        });
        c.game.variaveis.insert(marca.clone(), Valor::Bool(false));
        c.game.gatilhos.push(regra(json!({
            "id": format!("pegar_{id}"),
            "nome": o.singular,
            "volume": { "Caixa": {
                "centro": *p + Vec3::Y, "meia": Vec3::new(1.1, 1.6, 1.1)
            }},
            "se": format!("var('{marca}') != true"),
        }))?);
        if let Some(g) = c.game.gatilhos.last_mut() {
            g.ao_entrar = vec![
                Effect::DefinirVar {
                    nome: marca,
                    valor: Valor::Bool(true),
                },
                Effect::SomarVar {
                    nome: "objetos".into(),
                    delta: 1.0,
                },
                Effect::Esconder { entidade: id },
                Effect::TocarSom {
                    som: "coleta".into(),
                    entidade: String::new(),
                    ponto: None,
                    volume: 1.0,
                    tom: 1.0,
                },
            ];
            // Quem joga precisa saber que pegou e quantos faltam.
            g.ao_entrar.extend((1..=n).map(|k| {
                let faltam = n - k;
                let texto = match faltam {
                    0 => format!("Todos os {n}! Não falta nenhum."),
                    1 => "Mais um! Só falta 1.".to_string(),
                    _ => format!("Achei! Faltam {faltam}."),
                };
                Effect::Se {
                    condicao: format!("var('objetos') == {k}"),
                    entao: vec![Effect::Falar {
                        falante: "@jogador".into(),
                        texto,
                        ouvinte: String::new(),
                        duracao_s: 2.5,
                        audio: None,
                    }],
                    senao: Vec::new(),
                }
            }));
        }
    }
    c.game.variaveis.insert("objetos".into(), Valor::Int(0));
    let pronto = format!("var('objetos') >= {n}");
    let nome = if n == 1 { &o.singular } else { &o.plural };
    c.game.objetivos.push(regra::<Objetivo>(json!({
        "id": "reunir_objetos",
        "titulo": format!("Reúna {n} {nome}"),
        "concluir": pronto,
    }))?);
    for f in &mut c.game.vitoria {
        if !f.qualquer {
            f.condicoes.push(pronto.clone());
        }
    }
    // Corrida termina na chegada: chegar sem todos é derrota, não um jogo parado.
    let chegada: Option<String> = c
        .game
        .vitoria
        .iter()
        .flat_map(|f| &f.condicoes)
        .find(|x| x.starts_with("race_finished("))
        .cloned();
    if let Some(chegada) = chegada {
        let saida = c
            .game
            .derrota
            .first()
            .map(|d| d.saida.clone())
            .unwrap_or_default();
        c.game.derrota.push(Final {
            id: "faltaram_objetos".into(),
            titulo: format!("Faltaram {nome}"),
            condicoes: vec![chegada, format!("var('objetos') < {n}")],
            qualquer: false,
            saida,
        });
    }
    Ok(())
}

/// Regra do jogo com os demais campos no padrão do formato.
fn regra<T: DeserializeOwned>(v: Value) -> Result<T, String> {
    serde_json::from_value(v).map_err(|e| e.to_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn cores() -> Cores {
        Cores {
            destaque: "#E0A030".into(),
            chao: "#336633".into(),
            paredes: "#884422".into(),
        }
    }

    fn objetos() -> Objetos {
        Objetos {
            singular: "moeda".into(),
            plural: "moedas".into(),
            quantidade: 3,
            descricao_em_ingles: "a coin".into(),
        }
    }

    #[test]
    fn pontos_ficam_no_caminho_e_separados() {
        let t: Vec<Vec3> = (0..100)
            .map(|i| Vec3::new(i as f32 * 0.5, 0.0, 0.0))
            .collect();
        let v = espalhar(&t, 4);
        assert_eq!(v.len(), 4);
        for (i, p) in v.iter().enumerate() {
            assert!(t.contains(p) && p.x >= ENTRE_OBJETOS);
            assert!(v[..i].iter().all(|q| q.distance(*p) >= ENTRE_OBJETOS));
        }
        assert!(espalhar(&[], 3).is_empty());
        assert!(
            espalhar(&[Vec3::ZERO, Vec3::X], 3).is_empty(),
            "curto demais"
        );
    }

    #[test]
    fn todo_genero_tem_descricao_e_joguinho_e_curto() {
        assert!(crate::generos().eq(SOBRE_GENEROS.iter().skip(1).map(|g| g.0)));
        assert!(pede_jogo_curto("Quero um joguinho de carros"));
        assert!(!pede_jogo_curto("um jogo de sobrevivência na ilha"));
    }

    #[test]
    fn textos_e_valores_do_ron() {
        let r = "(texto: \"fora\", game: (titulo: \"Ache a ponte\", texto: \"Olá, você\", x: (texto: \"${var.a} de 3\"), titulo: \"Ache a ponte\"))";
        assert_eq!(textos(r), ["Olá, você"], "objetivo não é reescrito");
        let t = trocar_valor(
            "{\"titulo\": \"A\", \"subtitulo\": \"B\"}",
            "titulo",
            "Novo",
        );
        assert_eq!(t, "{\"titulo\": \"Novo\", \"subtitulo\": \"B\"}");
        assert!(limpo("diga \"oi\"").is_err() && limpo("ok!").is_ok());
        assert!(rgb("#12345").is_none() && rgb("#FFFFFF") == Some([1.0; 3]));
    }

    /// Casos de uma rodada com modelo de verdade.
    #[test]
    fn fala_nova_nao_perde_a_instrucao() {
        let nomes = nomes_do_jogo(
            "(id: \"lanca\", nome: \"Lança\") (nome: \"Madeira\") (nome: \"falou_tome\")",
        );
        let antiga = "Junte madeira. Depois faça a lança, ao norte.";
        assert_eq!(fixas(antiga, &nomes), ["madeira", "lança", "norte"]);
        assert!(!serve(
            antiga,
            "Reúna seixos. Depois faça o arpão, ao norte.",
            &nomes
        ));
        assert!(serve(
            antiga,
            "Traga madeiras da represa e faça a lança, ao norte.",
            &nomes
        ));
        assert!(!serve(
            "O navio passa às nove.",
            "O barco passa à noite.",
            &nomes
        ));
        assert!(!serve("Oi!", "Madeira [mantenha: Oi]", &nomes));
    }

    /// Nos cinco modelos, a cena montada volta a abrir e exige os objetos para vencer.
    #[test]
    fn regra_nova_entra_nos_cinco_modelos() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos");
        for g in crate::generos() {
            let raiz = base.join(g);
            let (cena, _) = primeira_vitoria(&raiz).unwrap_or_else(|| panic!("{g}"));
            let ron = std::fs::read_to_string(raiz.join(&cena)).unwrap();
            let pontos = [Vec3::X, Vec3::Y, Vec3::Z];
            let t = montar(
                &ron,
                &cena,
                &cores(),
                &objetos(),
                "forma:cone",
                &pontos,
                None,
            )
            .unwrap_or_else(|e| panic!("{g}: {e}"));
            let c = Scene::<GameRules>::from_ron_str(&t, &cena).unwrap();
            assert_eq!(
                c.game
                    .gatilhos
                    .iter()
                    .filter(|x| x.id.starts_with("pegar_objeto"))
                    .count(),
                3
            );
            for f in c.game.vitoria.iter().filter(|f| !f.qualquer) {
                assert!(f.condicoes.iter().any(|x| x.contains("objetos")), "{g}");
            }
        }
    }
}
