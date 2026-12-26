//! A fachada [`Motor`]: escolha de modelo por função, aceite antes de gerar e os métodos por mídia.

use crate::assets::{
    ArquivoGerado, Estimativa, PedidoAperfeicoar3d, PedidoAsset, PedidoEfeito, PedidoFala,
    PedidoImagem, PedidoModelo3d, PedidoMusica, PedidoTranscricao, Transcricao,
};
use crate::conexao::{Endereco, OpcoesConexao};
use crate::conversa::{
    Abertura, EventoConversa, Imagem, Mensagem, PedidoPergunta, RespostaConversa, Sessao,
    completar_custo, conferir_origem, modelo_da_conversa, previsto,
};
use crate::erro::{ErroMotor, MotivoAceite, PedidoAceite};
use crate::fiscal::{Acerto, Fiscal, Guarda, GuardaConversa, sem_livro};
use crate::tipos::{
    Aceite, AceitePessoa, Baixaveis, ConsentimentoOnline, Contexto, Custo, Escolha, Escolhas,
    EstadoMotor, Funcao, ModeloInfo, Origem, PedidoReserva, Recurso, Reserva, Residencia,
};
use crate::traducao::Grpc;
use crate::transporte::Transporte;
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};

/// Cliente do motor-llm. Clonar é barato e compartilha a conexão e as escolhas de modelo.
#[derive(Clone)]
pub struct Motor {
    transporte: Arc<dyn Transporte>,
    escolhas: Arc<RwLock<Escolhas>>,
    fiscal: Arc<RwLock<Option<Arc<dyn Fiscal>>>>,
}

impl std::fmt::Debug for Motor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Motor")
            .field("endereco", &self.transporte.endereco())
            .field("escolhas", &self.escolhas())
            .finish()
    }
}

impl Default for Motor {
    fn default() -> Self {
        Self::novo()
    }
}

impl Motor {
    /// Procura o motor em `MOTORLLM_ENDERECO`, no pipe padrão e no TCP padrão, no primeiro uso.
    pub fn novo() -> Self {
        Self::com_opcoes(None, OpcoesConexao::default())
    }

    /// Usa um endereço explícito.
    pub fn com_endereco(endereco: Endereco) -> Self {
        Self::com_opcoes(Some(endereco), OpcoesConexao::default())
    }

    /// Endereço (opcional) e prazos.
    pub fn com_opcoes(endereco: Option<Endereco>, opcoes: OpcoesConexao) -> Self {
        Self::com_transporte(Arc::new(Grpc::novo(endereco, opcoes)))
    }

    /// Usa outro transporte (motor simulado).
    pub fn com_transporte(transporte: Arc<dyn Transporte>) -> Self {
        Self {
            transporte,
            escolhas: Arc::default(),
            fiscal: Arc::default(),
        }
    }

    /// Instala (ou tira) quem autoriza as gerações. Vale para todos os clones.
    pub fn definir_fiscal(&self, fiscal: Option<Arc<dyn Fiscal>>) {
        *self.fiscal.write().unwrap_or_else(|e| e.into_inner()) = fiscal;
    }

    fn fiscal_atual(&self) -> Option<Arc<dyn Fiscal>> {
        self.fiscal
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Escolhas de modelo atuais.
    pub fn escolhas(&self) -> Escolhas {
        self.escolhas
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Troca todas as escolhas (ao abrir um projeto).
    pub fn definir_escolhas(&self, escolhas: Escolhas) {
        *self.escolhas.write().unwrap_or_else(|e| e.into_inner()) = escolhas;
    }

    /// Troca o modelo de uma função.
    pub fn escolher(&self, funcao: Funcao, escolha: Escolha) {
        self.escolhas
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .definir(funcao, escolha);
    }

    /// O modelo a enviar (`None` = o padrão do motor).
    pub fn modelo_de(&self, funcao: Funcao) -> Option<String> {
        self.escolhas().obter(funcao).id().map(str::to_string)
    }

    /// Endereço conectado.
    pub fn endereco(&self) -> Option<String> {
        self.transporte.endereco()
    }

    /// Retrato do motor. Conecta, se preciso.
    pub async fn estado(&self) -> Result<EstadoMotor, ErroMotor> {
        self.transporte.estado().await
    }

    /// Recursos do motor. Conecta, se preciso.
    pub async fn recursos(&self) -> Result<BTreeSet<Recurso>, ErroMotor> {
        self.conectar().await?;
        Ok(self.transporte.recursos())
    }

    /// Todos os modelos.
    pub async fn modelos(&self) -> Result<Vec<ModeloInfo>, ErroMotor> {
        self.transporte.modelos(None).await
    }

    /// Modelos de uma função.
    pub async fn modelos_de(&self, funcao: Funcao) -> Result<Vec<ModeloInfo>, ErroMotor> {
        let mut m = self.transporte.modelos(Some(funcao)).await?;
        m.retain(|m| m.funcoes.contains(&funcao));
        Ok(m)
    }

    /// Carrega um modelo na memória, com progresso.
    pub async fn carregar(
        &self,
        modelo: &str,
        onde: Residencia,
        ctx: &Contexto,
    ) -> Result<(), ErroMotor> {
        self.conectar().await?;
        self.transporte
            .carregar(modelo.into(), onde, ctx.clone())
            .await
    }

    /// Tira um modelo da memória.
    pub async fn descarregar(&self, modelo: &str) -> Result<(), ErroMotor> {
        self.conectar().await?;
        self.transporte.descarregar(modelo.into()).await
    }

    /// Consentimento dos modelos online, com o texto a mostrar.
    pub async fn consentimento_online(&self) -> Result<ConsentimentoOnline, ErroMotor> {
        self.exigir(Recurso::ConsentimentoOnline).await?;
        self.transporte.consentimento().await
    }

    /// Aceita (`Some`, no clique de uma pessoa) ou revoga o envio de dados a provedores online.
    pub async fn decidir_consentimento_online(
        &self,
        aceite: Option<AceitePessoa>,
    ) -> Result<ConsentimentoOnline, ErroMotor> {
        self.exigir(Recurso::ConsentimentoOnline).await?;
        self.transporte.decidir_consentimento(aceite).await
    }

    /// O que dá para baixar, com tamanho e licença.
    pub async fn baixaveis(&self, funcao: Option<Funcao>) -> Result<Baixaveis, ErroMotor> {
        self.exigir(Recurso::Baixar).await?;
        self.transporte.baixaveis(funcao).await
    }

    /// Baixa um modelo, com progresso. Licença que exige aceite precisa do [`AceitePessoa`] de quem
    /// leu o texto no editor. Soltar o futuro não para o download; cancelar pelo `ctx`, sim.
    pub async fn baixar(
        &self,
        funcao: Funcao,
        id: &str,
        aceite: Option<AceitePessoa>,
        ctx: &Contexto,
    ) -> Result<(), ErroMotor> {
        self.exigir(Recurso::Baixar).await?;
        self.transporte
            .baixar(funcao, id.into(), aceite, ctx.clone())
            .await
    }

    /// Pede que o motor deixe memória livre para o jogo. Guarde a [`Reserva`] enquanto o jogo roda.
    pub async fn reservar_placa(&self, pedido: PedidoReserva) -> Result<Reserva, ErroMotor> {
        self.exigir(Recurso::ReservaPlaca).await?;
        self.transporte.clone().reservar(pedido).await
    }

    /// Conversa nova. Sem modelo em `abertura`, vale a escolha da função conversa.
    pub fn conversar(&self, abertura: Abertura) -> Sessao {
        self.retomar(abertura, Vec::new())
    }

    /// Conversa a partir de um histórico salvo.
    pub fn retomar(&self, mut abertura: Abertura, historico: Vec<Mensagem>) -> Sessao {
        if abertura.modelo.is_none() {
            abertura.modelo = self.modelo_de(Funcao::Conversa);
        }
        Sessao::nova(
            self.transporte.clone(),
            abertura,
            historico,
            self.fiscal.clone(),
        )
    }

    /// Pergunta avulsa. Sem modelo em `pedido`, vale a escolha da função conversa.
    pub async fn perguntar(
        &self,
        mut pedido: PedidoPergunta,
        ctx: &Contexto,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) -> Result<RespostaConversa, ErroMotor> {
        if pedido.modelo.is_none() {
            pedido.modelo = self.modelo_de(Funcao::Conversa);
        }
        let modelo = modelo_da_conversa(&*self.transporte, pedido.modelo.as_deref()).await;
        // Sem sessão para confirmar quem atende, o modelo autorizado vai no pedido: assim o padrão
        // não troca para outro entre a autorização e a resposta.
        if let Some(m) = &modelo {
            pedido.modelo = Some(m.id.clone());
        }
        let uso = previsto(
            &pedido.sistema,
            0,
            pedido.mensagens.iter(),
            pedido.opcoes.max_tokens,
        );
        let guarda = GuardaConversa::abrir(self.fiscal_atual(), modelo.as_ref(), uso).await?;
        let mut r = self
            .transporte
            .perguntar(pedido, ctx.clone(), eventos)
            .await;
        if let Ok(r) = &mut r {
            completar_custo(r, modelo.as_ref());
        }
        if let Some(g) = guarda {
            g.acertar(r.as_ref().map(|r| (r.uso, r.custo)));
        }
        let r = r?;
        conferir_origem(&r, modelo.as_ref())?;
        Ok(r)
    }

    /// Modelo, custo, licença e memória de uma geração, antes de começar.
    pub async fn estimar(&self, pedido: &PedidoAsset) -> Result<Estimativa, ErroMotor> {
        pedido.validar()?;
        self.exigir(pedido.recurso()).await?;
        self.transporte
            .estimar(self.modelo_de(pedido.funcao()), pedido)
            .await
    }

    /// Gera um arquivo. Com um [`Fiscal`] instalado, ele autoriza; sem ele, só passa o que roda neste
    /// computador, com a licença aceita em `ctx.aceite`.
    /// Sem autorização, nada é gerado.
    pub async fn gerar(
        &self,
        pedido: PedidoAsset,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let funcao = pedido.funcao();
        let estimativa = self.estimar(&pedido).await?;
        let guarda = self.autorizar(funcao, &estimativa, ctx).await?;
        let r = self
            .transporte
            .gerar(self.modelo_de(funcao), pedido, ctx.clone())
            .await;
        acertar(guarda, r.as_ref().map(|g| (&g.origem, g.custo)));
        r
    }

    async fn autorizar(
        &self,
        funcao: Funcao,
        estimativa: &Estimativa,
        ctx: &Contexto,
    ) -> Result<Option<Guarda>, ErroMotor> {
        let guarda = match self.fiscal_atual() {
            Some(f) => {
                let reserva = f.reservar(funcao, estimativa, ctx).await?;
                Some(Guarda::nova(f, reserva))
            }
            None if estimativa.origem.online != Some(false) => {
                let m = &estimativa.origem.modelo;
                return Err(sem_livro((!m.is_empty()).then_some(m)));
            }
            None => match falta_aceitar(funcao, estimativa, &ctx.aceite) {
                Some(p) => return Err(ErroMotor::AceiteNecessario(Box::new(p))),
                None => None,
            },
        };
        if ctx.cancelar.cancelado() {
            // Nada começou: a reserva volta inteira.
            acertar(guarda, Err(&ErroMotor::PedidoInvalido(String::new())));
            return Err(ErroMotor::Cancelado);
        }
        Ok(guarda)
    }

    /// O que uma tarefa ([`crate::Progresso::tarefa`]) custou, para acertar uma reserva depois de uma queda.
    /// `None` = ainda não terminou.
    pub async fn custo_da_tarefa(&self, tarefa: &str) -> Result<Option<Custo>, ErroMotor> {
        self.conectar().await?;
        self.transporte.custo_da_tarefa(tarefa.into()).await
    }

    /// Gera uma imagem.
    pub async fn gerar_imagem(
        &self,
        pedido: PedidoImagem,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Imagem(pedido), ctx).await
    }

    /// Tira o fundo de uma imagem (PNG com transparência).
    pub async fn recortar_fundo(
        &self,
        imagem: Imagem,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Recorte(imagem), ctx).await
    }

    /// Gera um modelo 3D (GLB).
    pub async fn gerar_3d(
        &self,
        pedido: PedidoModelo3d,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Modelo3d(pedido), ctx).await
    }

    /// Melhora um GLB.
    pub async fn aperfeicoar_3d(
        &self,
        pedido: PedidoAperfeicoar3d,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Aperfeicoar3d(pedido), ctx).await
    }

    /// Fala um texto.
    pub async fn falar(
        &self,
        pedido: PedidoFala,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Fala(pedido), ctx).await
    }

    /// Compõe uma música.
    pub async fn musica(
        &self,
        pedido: PedidoMusica,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Musica(pedido), ctx).await
    }

    /// Gera um efeito sonoro.
    pub async fn efeito(
        &self,
        pedido: PedidoEfeito,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        self.gerar(PedidoAsset::Efeito(pedido), ctx).await
    }

    /// Transcreve um áudio.
    pub async fn transcrever(
        &self,
        pedido: PedidoTranscricao,
        ctx: &Contexto,
    ) -> Result<Transcricao, ErroMotor> {
        self.exigir(Recurso::Transcricao).await?;
        let modelo = self.modelo_de(Funcao::Transcricao);
        let estimativa = self.estimar_transcricao(modelo.as_deref()).await?;
        let guarda = self
            .autorizar(Funcao::Transcricao, &estimativa, ctx)
            .await?;
        let r = self
            .transporte
            .transcrever(modelo, pedido, ctx.clone())
            .await;
        acertar(guarda, r.as_ref().map(|t| (&t.origem, t.custo)));
        r
    }

    /// O contrato não estima transcrição: o que se sabe sai do cadastro do modelo.
    async fn estimar_transcricao(&self, modelo: Option<&str>) -> Result<Estimativa, ErroMotor> {
        let m = self
            .modelos_de(Funcao::Transcricao)
            .await?
            .into_iter()
            .find(|m| match modelo {
                Some(id) => m.id == id,
                None => m.padrao_em.contains(&Funcao::Transcricao),
            });
        Ok(m.map(|m| Estimativa {
            custo: m
                .preco
                .map_or(Custo::Desconhecido, |p| Custo::Dolares(p.por_geracao)),
            origem: Origem {
                modelo: m.id,
                provedor: m.provedor,
                online: m.online,
                dispositivo: None,
            },
            licenca: m.licenca,
            ..Default::default()
        })
        .unwrap_or_default())
    }

    /// Conecta e confere se o motor tem o recurso.
    async fn exigir(&self, recurso: Recurso) -> Result<(), ErroMotor> {
        self.conectar().await?;
        if self.transporte.recursos().contains(&recurso) {
            return Ok(());
        }
        Err(ErroMotor::RecursoAusente {
            recurso,
            protocolo: self.transporte.protocolo(),
        })
    }

    async fn conectar(&self) -> Result<(), ErroMotor> {
        if self.transporte.protocolo() == 0 {
            self.transporte.estado().await?;
        }
        Ok(())
    }
}

fn acertar(guarda: Option<Guarda>, r: Result<(&Origem, Custo), &ErroMotor>) {
    let Some(g) = guarda else { return };
    g.acertar(match r {
        Ok((o, c)) => Acerto::Concluida(o.clone(), c),
        Err(
            ErroMotor::Cancelado | ErroMotor::MotorIndisponivel(_) | ErroMotor::TempoEsgotado(_),
        ) => Acerto::Incerta,
        Err(_) => Acerto::Falhou,
    });
}

/// O que falta aceitar para gerar (`None` = pode seguir).
pub fn falta_aceitar(
    funcao: Funcao,
    estimativa: &Estimativa,
    aceite: &Aceite,
) -> Option<PedidoAceite> {
    let mut motivos = Vec::new();
    match estimativa.custo {
        Custo::Dolares(v) if v > aceite.custo_max => motivos.push(MotivoAceite::Custo),
        Custo::Desconhecido
            if estimativa.origem.online != Some(false) && !aceite.preco_desconhecido =>
        {
            motivos.push(MotivoAceite::PrecoDesconhecido);
        }
        _ => {}
    }
    if !aceite.licenca && estimativa.licenca.as_ref().is_some_and(|l| l.exige_aceite) {
        motivos.push(MotivoAceite::Licenca);
    }
    (!motivos.is_empty()).then(|| PedidoAceite {
        funcao,
        motivos,
        estimativa: estimativa.clone(),
    })
}
