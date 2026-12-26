//! O que só o usuário decide num projeto, modo autônomo e teto, e o livro de gastos dele
//! (docs/CONTRACTS.md).
//!
//! Fica **fora** da pasta do projeto, em `%APPDATA%/Evengia/ia/<blake3 do caminho>.ron`: um projeto
//! baixado não chega com o modo autônomo ligado nem com gasto liberado, e a sandbox das
//! ferramentas nunca grava lá, mesmo que o projeto seja uma pasta acima. Nenhuma ferramenta MCP
//! chama as funções marcadas "só o usuário".
//!
//! O livro é o único controle de dólares e tokens, para conversa e geração. O `motor::Fiscal` cuida só
//! de aceite e memória. O ciclo:
//!
//! 1. [`Consentimento::reservar_gasto`] (ou [`Consentimento::reservar`], com o custo já conhecido) antes
//!    de cada rodada paga ou geração;
//! 2. [`Reserva::concluir`] ou [`Reserva::concluir_com`] com o que o provedor informou. Sem informação
//!    (inclusive ao cancelar), vale o reservado;
//! 3. [`Reserva::nada_enviado`] só quando o pedido nem saiu daqui.
//!
//! Uma reserva solta sem conclusão, ou de um processo que caiu, **continua contada** e aparece em
//! [`Consentimento::pendentes`] até [`Consentimento::conciliar`].

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::sandbox::caminho_exibicao;
use crate::util::unix_ms;

const VERSAO: u32 = 1;

/// Limites do projeto, definidos pelo usuário. O padrão (zero dólares, sem tokens) é "sem teto
/// definido": nada pago passa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Teto {
    /// Dólares. Zero = nada com preço passa.
    pub usd: f64,
    /// Tokens de conversa. `None` = sem limite de tokens, e aí modelo online sem preço conhecido não
    /// passa, porque nada o limitaria.
    pub tokens: Option<u64>,
}

impl Teto {
    /// O usuário definiu algum limite.
    pub fn definido(&self) -> bool {
        self.usd > 0.0 || self.tokens.is_some()
    }
}

/// O que se sabe do preço.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrecoGasto {
    /// Roda sem cobrança (modelo local).
    Gratuito,
    /// Custo máximo, em dólares.
    Ate(f64),
    /// Pode cobrar, e o preço não é conhecido.
    Desconhecido,
}

/// Para que é o gasto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoGasto {
    /// Rodada de conversa. Sem preço conhecido, conta só tokens.
    Conversa,
    /// Imagem, 3D, voz, música ou som. Sem preço conhecido, é recusada.
    Geracao,
}

/// Pedido de reserva.
#[derive(Clone, Debug, PartialEq)]
pub struct PedidoGasto {
    /// Tipo.
    pub tipo: TipoGasto,
    /// Preço.
    pub preco: PrecoGasto,
    /// Tokens no pior caso (contexto mais `max_tokens`); zero nas gerações.
    pub tokens: u64,
    /// O que é, para o usuário reconhecer.
    pub descricao: String,
}

/// Reserva ainda não concluída.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReservaPendente {
    /// Id.
    pub id: String,
    /// Tipo.
    pub tipo: TipoGasto,
    /// Dólares reservados.
    pub usd: f64,
    /// Tokens reservados.
    pub tokens: u64,
    /// O que é.
    pub descricao: String,
    /// Tarefa no motor, para conciliar depois de uma queda.
    #[serde(default)]
    pub tarefa: Option<String>,
    /// Processo que reservou.
    pub pid: u32,
    /// Quando, ms desde a época Unix.
    pub desde_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Arquivo {
    versao: u32,
    /// Caminho do projeto, para quem abrir o arquivo.
    projeto: String,
    autonomo: bool,
    teto: Teto,
    gasto_usd: f64,
    gasto_tokens: u64,
    reservas: Vec<ReservaPendente>,
}

impl Default for Arquivo {
    fn default() -> Self {
        Self {
            versao: VERSAO,
            projeto: String::new(),
            autonomo: false,
            teto: Teto::default(),
            gasto_usd: 0.0,
            gasto_tokens: 0,
            reservas: Vec::new(),
        }
    }
}

/// Situação do livro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Gasto {
    /// Dólares concluídos.
    pub usd: f64,
    /// Dólares em reservas abertas.
    pub reservado_usd: f64,
    /// Tokens concluídos.
    pub tokens: u64,
    /// Tokens em reservas abertas.
    pub reservado_tokens: u64,
    /// Limites.
    pub teto: Teto,
}

impl Gasto {
    /// Dólares ainda disponíveis.
    pub fn livre_usd(&self) -> f64 {
        (self.teto.usd - self.usd - self.reservado_usd).max(0.0)
    }

    /// Tokens ainda disponíveis (`None` = sem limite).
    pub fn livre_tokens(&self) -> Option<u64> {
        self.teto.tokens.map(|t| {
            t.saturating_sub(self.tokens)
                .saturating_sub(self.reservado_tokens)
        })
    }

    /// O teto de tokens foi atingido.
    pub fn sem_tokens(&self) -> bool {
        self.livre_tokens() == Some(0)
    }
}

const COMO_MUDAR: &str = "Só o usuário define ou muda o teto, no Chat do editor da Evengia ou com `evengia teto` num terminal.";

/// Por que um gasto não passou.
#[derive(Debug, thiserror::Error)]
pub enum ErroGasto {
    /// O usuário não definiu um teto.
    #[error("Recusado: {0} é pago, e este projeto não tem um teto que o limite. {COMO_MUDAR}")]
    SemTeto(String),
    /// Passaria do teto em dólares.
    #[error(
        "Recusado: {descricao} custa até US$ {custo:.4} e restam US$ {livre:.4} do teto do projeto. {COMO_MUDAR}"
    )]
    TetoUsd {
        /// O que seria feito.
        descricao: String,
        /// Custo máximo.
        custo: f64,
        /// Disponível.
        livre: f64,
    },
    /// Passaria do teto de tokens.
    #[error(
        "Recusado: {descricao} usa até {tokens} tokens e restam {livre} do teto do projeto. {COMO_MUDAR}"
    )]
    TetoTokens {
        /// O que seria feito.
        descricao: String,
        /// Tokens no pior caso.
        tokens: u64,
        /// Disponíveis.
        livre: u64,
    },
    /// Geração que pode cobrar sem dizer quanto.
    #[error(
        "Recusado: {0} pode ser cobrado, e o custo não é conhecido. Escolha um modelo com preço informado ou um modelo local."
    )]
    CustoDesconhecido(String),
    /// Valor negativo ou não finito.
    #[error("valor inválido: {0}")]
    Invalido(f64),
    /// A reserva não existe (já concluída).
    #[error("a reserva {0} não existe ou já foi concluída")]
    Inexistente(String),
    /// O livro não pôde ser lido ou gravado: nada pago passa.
    #[error("não foi possível ler ou gravar o livro de gastos ({caminho}): {motivo}")]
    Arquivo {
        /// Caminho.
        caminho: String,
        /// Causa.
        motivo: String,
    },
}

/// Decisões do usuário e livro de gastos de um projeto. Barato de clonar.
#[derive(Clone, Debug)]
pub struct Consentimento {
    arquivo: Arc<PathBuf>,
    projeto: Arc<str>,
}

impl Consentimento {
    /// Do projeto na pasta `projeto` (canonicalizada), na pasta de dados do usuário.
    pub fn do_projeto(projeto: &Path) -> Self {
        let base = pastas::dados()
            .unwrap_or_else(|| std::env::temp_dir().join("Evengia"))
            .join("ia");
        Self::em(&base, projeto)
    }

    /// Como [`Self::do_projeto`], com a pasta de dados dada (testes).
    pub fn em(base: &Path, projeto: &Path) -> Self {
        let real = fs::canonicalize(projeto).unwrap_or_else(|_| projeto.to_path_buf());
        let nome = caminho_exibicao(&real);
        // o sistema de arquivos do Windows não diferencia maiúsculas
        let chave = if cfg!(windows) {
            nome.to_lowercase()
        } else {
            nome.clone()
        };
        let hash = blake3::hash(chave.as_bytes()).to_hex();
        Self {
            arquivo: Arc::new(base.join(format!("{}.ron", &hash[..32]))),
            projeto: nome.into(),
        }
    }

    /// Onde fica.
    pub fn arquivo(&self) -> &Path {
        &self.arquivo
    }

    /// O modo autônomo está ligado. Arquivo ausente ou ilegível = desligado.
    pub fn autonomo(&self) -> bool {
        self.ler().is_ok_and(|a| a.autonomo)
    }

    /// Liga ou desliga o modo autônomo. **Só o usuário**, na interface.
    pub fn definir_autonomo(&self, ligado: bool) -> Result<(), ErroGasto> {
        self.alterar(|a| {
            a.autonomo = ligado;
            Ok(())
        })?;
        tracing::info!(
            "modo autônomo {} em {}",
            if ligado { "ligado" } else { "desligado" },
            self.projeto
        );
        Ok(())
    }

    /// Define ou muda o teto ([`Teto::default`] tira). **Só o usuário**, na interface ou num terminal.
    pub fn definir_teto(&self, teto: Teto) -> Result<(), ErroGasto> {
        conferir(teto.usd)?;
        self.alterar(|a| {
            a.teto = teto;
            Ok(())
        })
    }

    /// Zera o que já foi gasto (as reservas abertas ficam). **Só o usuário**.
    pub fn zerar_gasto(&self) -> Result<(), ErroGasto> {
        self.alterar(|a| {
            a.gasto_usd = 0.0;
            a.gasto_tokens = 0;
            Ok(())
        })
    }

    /// Gasto, reservas e limites.
    pub fn gasto(&self) -> Result<Gasto, ErroGasto> {
        Ok(resumo(&self.ler()?))
    }

    /// Reservas abertas, as de processos que caíram inclusive.
    pub fn pendentes(&self) -> Result<Vec<ReservaPendente>, ErroGasto> {
        Ok(self.ler()?.reservas)
    }

    /// Reserva um custo máximo conhecido, em dólares, sem contar tokens. Zero = gratuito. Quem não
    /// sabe o preço usa [`Self::reservar_gasto`] com [`PrecoGasto::Desconhecido`], nunca zero.
    pub fn reservar(&self, usd: f64, descricao: &str) -> Result<Reserva, ErroGasto> {
        self.reservar_gasto(PedidoGasto {
            tipo: TipoGasto::Geracao,
            preco: PrecoGasto::Ate(usd),
            tokens: 0,
            descricao: descricao.to_string(),
        })
    }

    /// Confere, antes de uma rodada, se ainda há tokens. Não reserva: com rodadas em paralelo, use
    /// [`Self::reservar_gasto`].
    pub fn conferir_tokens(&self) -> Result<(), ErroGasto> {
        if self.gasto()?.sem_tokens() {
            return Err(ErroGasto::TetoTokens {
                descricao: "a conversa".into(),
                tokens: 1,
                livre: 0,
            });
        }
        Ok(())
    }

    /// Soma tokens já usados numa rodada cuja reserva não os contou.
    pub fn somar_tokens(&self, tokens: u64) -> Result<Gasto, ErroGasto> {
        self.alterar(|a| {
            a.gasto_tokens = a.gasto_tokens.saturating_add(tokens);
            Ok(resumo(a))
        })
    }

    /// Reserva o pior caso antes de começar, com trava entre tarefas e processos.
    pub fn reservar_gasto(&self, pedido: PedidoGasto) -> Result<Reserva, ErroGasto> {
        let descricao = pedido.descricao.clone();
        let sem_preco = pedido.preco == PrecoGasto::Desconhecido;
        let (usd, pago) = match (pedido.preco, pedido.tipo) {
            (PrecoGasto::Gratuito, _) => (0.0, false),
            (PrecoGasto::Ate(v), _) => {
                conferir(v)?;
                (v, v > 0.0)
            }
            (PrecoGasto::Desconhecido, TipoGasto::Conversa) => (0.0, true),
            (PrecoGasto::Desconhecido, TipoGasto::Geracao) => {
                return Err(ErroGasto::CustoDesconhecido(descricao));
            }
        };
        let r = ReservaPendente {
            id: crate::util::novo_id_sessao(),
            tipo: pedido.tipo,
            usd,
            tokens: pedido.tokens,
            descricao: pedido.descricao,
            tarefa: None,
            pid: std::process::id(),
            desde_ms: unix_ms(SystemTime::now()),
        };
        let id = r.id.clone();
        self.alterar(move |a| {
            let g = resumo(a);
            // sem preço, só o limite de tokens segura o gasto
            let sem_limite = sem_preco && g.teto.tokens.is_none();
            if pago && (!g.teto.definido() || sem_limite) {
                return Err(ErroGasto::SemTeto(descricao));
            }
            if usd > g.livre_usd() {
                return Err(ErroGasto::TetoUsd {
                    descricao,
                    custo: usd,
                    livre: g.livre_usd(),
                });
            }
            if let Some(livre) = g.livre_tokens()
                && r.tokens > livre
            {
                return Err(ErroGasto::TetoTokens {
                    descricao,
                    tokens: r.tokens,
                    livre,
                });
            }
            a.reservas.push(r);
            Ok(())
        })?;
        Ok(Reserva {
            dono: self.clone(),
            id,
        })
    }

    /// Como [`Reserva::vincular`], pelo id. Reserva já concluída: não faz nada.
    pub fn vincular(&self, id: &str, tarefa: &str) -> Result<(), ErroGasto> {
        self.alterar(|a| {
            if let Some(r) = a.reservas.iter_mut().find(|r| r.id == id) {
                r.tarefa = Some(tarefa.to_string());
            }
            Ok(())
        })
    }

    /// Fecha as reservas de processos que caíram, pelo custo que o motor informa da tarefa. As que
    /// ainda rodam, sem tarefa anotada ou sem resposta do motor continuam contadas. Devolve quantas
    /// fechou. Chame ao abrir o projeto.
    pub async fn conciliar_pendentes(&self, motor: &motor::Motor) -> Result<usize, ErroGasto> {
        let mut fechadas = 0;
        for r in self.pendentes()? {
            if r.pid == std::process::id() || crate::editor::processo_vivo(r.pid) != Some(false) {
                continue;
            }
            let Some(tarefa) = &r.tarefa else { continue };
            match motor.custo_da_tarefa(tarefa).await {
                Ok(Some(custo)) => match self.conciliar(&r.id, custo.dolares(), None) {
                    Ok(()) => fechadas += 1,
                    // outro processo conciliou primeiro
                    Err(ErroGasto::Inexistente(_)) => {}
                    Err(e) => return Err(e),
                },
                Ok(None) => {}
                Err(e) => tracing::info!("reserva \"{}\" ainda pendente: {e}", r.descricao),
            }
        }
        Ok(fechadas)
    }

    /// Fecha uma reserva pendente pelo que se apurou da tarefa (`None` = o valor reservado).
    pub fn conciliar(
        &self,
        id: &str,
        usd: Option<f64>,
        tokens: Option<u64>,
    ) -> Result<(), ErroGasto> {
        if let Some(v) = usd {
            conferir(v)?;
        }
        self.alterar(|a| {
            let i = a
                .reservas
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| ErroGasto::Inexistente(id.to_string()))?;
            let r = a.reservas.remove(i);
            a.gasto_usd += usd.unwrap_or(r.usd);
            a.gasto_tokens = a.gasto_tokens.saturating_add(tokens.unwrap_or(r.tokens));
            Ok(())
        })
    }

    fn erro(&self, e: impl std::fmt::Display) -> ErroGasto {
        ErroGasto::Arquivo {
            caminho: caminho_exibicao(&self.arquivo),
            motivo: e.to_string(),
        }
    }

    fn ler(&self) -> Result<Arquivo, ErroGasto> {
        match fs::read_to_string(&*self.arquivo) {
            Ok(t) => {
                let a: Arquivo = ron::from_str(&t).map_err(|e| self.erro(e))?;
                if a.versao > VERSAO {
                    return Err(self.erro(format!(
                        "versão {} mais nova que a suportada ({VERSAO})",
                        a.versao
                    )));
                }
                Ok(a)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Arquivo::default()),
            Err(e) => Err(self.erro(e)),
        }
    }

    fn alterar<R>(
        &self,
        f: impl FnOnce(&mut Arquivo) -> Result<R, ErroGasto>,
    ) -> Result<R, ErroGasto> {
        if let Some(p) = self.arquivo.parent() {
            fs::create_dir_all(p).map_err(|e| self.erro(e))?;
        }
        // a trava é por abertura do arquivo: vale entre threads e entre processos, e o sistema a
        // solta se o processo cair
        let trava: File = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.arquivo.with_extension("trava"))
            .map_err(|e| self.erro(e))?;
        trava.lock().map_err(|e| self.erro(e))?;
        let mut a = self.ler()?;
        a.projeto = self.projeto.to_string();
        let r = f(&mut a)?;
        let texto = ron::ser::to_string_pretty(&a, ron::ser::PrettyConfig::new())
            .map_err(|e| self.erro(e))?;
        let tmp = self.arquivo.with_extension("tmp");
        fs::write(&tmp, texto).map_err(|e| self.erro(e))?;
        fs::rename(&tmp, &*self.arquivo).map_err(|e| self.erro(e))?;
        Ok(r)
    }
}

fn conferir(usd: f64) -> Result<(), ErroGasto> {
    if usd.is_finite() && usd >= 0.0 {
        Ok(())
    } else {
        Err(ErroGasto::Invalido(usd))
    }
}

fn resumo(a: &Arquivo) -> Gasto {
    Gasto {
        usd: a.gasto_usd,
        reservado_usd: a.reservas.iter().map(|r| r.usd).sum(),
        tokens: a.gasto_tokens,
        reservado_tokens: a
            .reservas
            .iter()
            .fold(0u64, |s, r| s.saturating_add(r.tokens)),
        teto: a.teto,
    }
}

/// Valor separado para uma rodada ou geração. Soltar sem concluir **não** devolve: fica pendente.
#[derive(Debug)]
#[must_use = "conclua a reserva; solta, ela continua contada"]
pub struct Reserva {
    dono: Consentimento,
    id: String,
}

impl Reserva {
    /// Id, para [`Consentimento::conciliar`].
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Anota a tarefa do motor que está gastando, para conciliar se este processo cair.
    pub fn vincular(&self, tarefa: &str) -> Result<(), ErroGasto> {
        self.dono.vincular(&self.id, tarefa)
    }

    /// Troca a reserva pelo custo real, em dólares.
    pub fn concluir(self, usd_real: f64) -> Result<(), ErroGasto> {
        self.concluir_com(Some(usd_real), None)
    }

    /// Troca a reserva pelo que o provedor informou. `None` = não informou (comum ao cancelar):
    /// vale o reservado.
    pub fn concluir_com(self, usd: Option<f64>, tokens: Option<u64>) -> Result<(), ErroGasto> {
        self.dono.conciliar(&self.id, usd, tokens)
    }

    /// Devolve tudo. Só quando o pedido não chegou a ser enviado a nenhum provedor.
    pub fn nada_enviado(self) -> Result<(), ErroGasto> {
        self.dono.conciliar(&self.id, Some(0.0), Some(0))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn novo(nome: &str) -> (PathBuf, Consentimento) {
        let base = std::env::temp_dir().join(format!(
            "evengia-consentimento-{nome}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let projeto = base.join("projeto");
        fs::create_dir_all(&projeto).unwrap();
        let c = Consentimento::em(&base.join("dados"), &projeto);
        (projeto, c)
    }

    fn pedido(tipo: TipoGasto, preco: PrecoGasto, tokens: u64) -> PedidoGasto {
        PedidoGasto {
            tipo,
            preco,
            tokens,
            descricao: "teste".into(),
        }
    }

    fn geracao(usd: f64) -> PedidoGasto {
        pedido(TipoGasto::Geracao, PrecoGasto::Ate(usd), 0)
    }

    fn teto(c: &Consentimento, usd: f64, tokens: u64) {
        c.definir_teto(Teto {
            usd,
            tokens: Some(tokens),
        })
        .unwrap();
    }

    #[test]
    fn sem_teto_nada_pago_passa() {
        let (projeto, c) = novo("semteto");
        assert!(!c.autonomo());
        assert!(!c.arquivo().starts_with(&projeto));
        assert!(matches!(
            c.reservar_gasto(geracao(0.01)),
            Err(ErroGasto::SemTeto(_))
        ));
        let conversa = pedido(TipoGasto::Conversa, PrecoGasto::Desconhecido, 10);
        assert!(matches!(
            c.reservar_gasto(conversa),
            Err(ErroGasto::SemTeto(_))
        ));
        let local = pedido(TipoGasto::Conversa, PrecoGasto::Gratuito, 1_000_000);
        c.reservar_gasto(local)
            .unwrap()
            .concluir_com(None, Some(5))
            .unwrap();
        assert_eq!(c.gasto().unwrap().tokens, 5);
        // o modo autônomo não libera gasto
        c.definir_autonomo(true).unwrap();
        assert!(c.reservar_gasto(geracao(0.01)).is_err());
    }

    #[test]
    fn conversa_e_geracao_no_mesmo_livro_com_dois_limites() {
        let (_, c) = novo("livro");
        teto(&c, 1.0, 1000);
        let a = c
            .reservar_gasto(pedido(TipoGasto::Conversa, PrecoGasto::Ate(0.6), 800))
            .unwrap();
        assert!(matches!(
            c.reservar_gasto(geracao(0.5)),
            Err(ErroGasto::TetoUsd { .. })
        ));
        let sem_preco = |t| pedido(TipoGasto::Conversa, PrecoGasto::Desconhecido, t);
        assert!(matches!(
            c.reservar_gasto(sem_preco(300)),
            Err(ErroGasto::TetoTokens { .. })
        ));
        a.concluir_com(Some(0.1), Some(200)).unwrap();
        c.reservar_gasto(sem_preco(300))
            .unwrap()
            .concluir_com(None, Some(250))
            .unwrap();
        c.reservar_gasto(geracao(0.9))
            .unwrap()
            .concluir_com(Some(0.2), None)
            .unwrap();
        let g = c.gasto().unwrap();
        assert!((g.usd - 0.3).abs() < 1e-9 && g.tokens == 450);
        assert!(matches!(
            c.reservar_gasto(pedido(TipoGasto::Geracao, PrecoGasto::Desconhecido, 0)),
            Err(ErroGasto::CustoDesconhecido(_))
        ));
        for ruim in [f64::NAN, f64::INFINITY, -1.0] {
            assert!(c.reservar_gasto(geracao(ruim)).is_err());
        }
    }

    #[test]
    fn reservas_em_paralelo_nao_passam_do_teto() {
        let (_, c) = novo("paralelo");
        teto(&c, 1.0, 0);
        // cada thread abre o arquivo por conta própria, como outro processo faria
        let passaram: usize = std::thread::scope(|s| {
            let v: Vec<_> = (0..20)
                .map(|_| {
                    let c = c.clone();
                    s.spawn(move || usize::from(c.reservar_gasto(geracao(0.1)).is_ok()))
                })
                .collect();
            v.into_iter().map(|h| h.join().unwrap()).sum()
        });
        // 9 ou 10, conforme o arredondamento da décima soma; nunca mais
        assert!((9..=10).contains(&passaram), "{passaram}");
        let g = c.gasto().unwrap();
        assert!(g.reservado_usd <= 1.0 + 1e-9);
        assert_eq!(c.pendentes().unwrap().len(), passaram);
    }

    #[test]
    fn reserva_solta_continua_contada_ate_conciliar() {
        let (projeto, c) = novo("queda");
        teto(&c, 1.0, 0);
        let r = c.reservar_gasto(geracao(0.7)).unwrap();
        r.vincular("motor-42").unwrap();
        let id = r.id().to_string();
        drop(r);
        // outra instância, como depois de uma queda
        let base = c.arquivo().parent().unwrap().to_path_buf();
        let outra = Consentimento::em(&base, &projeto);
        assert!(outra.reservar_gasto(geracao(0.5)).is_err());
        let p = outra.pendentes().unwrap();
        assert_eq!(p[0].tarefa.as_deref(), Some("motor-42"));
        outra.conciliar(&id, Some(0.2), None).unwrap();
        assert!((outra.gasto().unwrap().livre_usd() - 0.8).abs() < 1e-9);
        assert!(matches!(
            outra.conciliar(&id, None, None),
            Err(ErroGasto::Inexistente(_))
        ));
    }

    #[test]
    fn cancelar_sem_informacao_conclui_com_o_reservado() {
        let (_, c) = novo("cancelar");
        teto(&c, 1.0, 100);
        let p = pedido(TipoGasto::Conversa, PrecoGasto::Ate(0.4), 60);
        c.reservar_gasto(p.clone())
            .unwrap()
            .concluir_com(None, None)
            .unwrap();
        let g = c.gasto().unwrap();
        assert!((g.usd - 0.4).abs() < 1e-9 && g.tokens == 60);
        let p = PedidoGasto { tokens: 10, ..p };
        c.reservar_gasto(p).unwrap().nada_enviado().unwrap();
        assert_eq!(c.gasto().unwrap().tokens, 60);
    }

    #[test]
    fn forma_curta_e_tokens_somados() {
        let (_, c) = novo("curta");
        c.definir_teto(Teto {
            usd: 1.0,
            tokens: None,
        })
        .unwrap();
        c.reservar(0.5, "rodada").unwrap().concluir(0.3).unwrap();
        assert!(c.reservar(0.8, "rodada").is_err());
        assert_eq!(c.somar_tokens(40).unwrap().tokens, 40);
        c.conferir_tokens().unwrap();
        // com dólares mas sem limite de tokens, modelo sem preço não passa
        let sem_preco = pedido(TipoGasto::Conversa, PrecoGasto::Desconhecido, 1);
        assert!(matches!(
            c.reservar_gasto(sem_preco),
            Err(ErroGasto::SemTeto(_))
        ));
        teto(&c, 1.0, 40);
        assert!(c.conferir_tokens().is_err());
    }

    #[test]
    fn livro_corrompido_trava_tudo() {
        let (_, c) = novo("corrompido");
        teto(&c, 5.0, 100);
        c.definir_autonomo(true).unwrap();
        fs::write(c.arquivo(), "isto não é ron").unwrap();
        assert!(!c.autonomo());
        assert!(c.reservar_gasto(geracao(0.1)).is_err());
        assert!(c.definir_teto(Teto::default()).is_err());
    }
}
