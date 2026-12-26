//! Permissões por grupo de ferramenta, modo somente leitura e confirmação.
//!
//! O estado fica em `<projeto>/.evengia/mcp-permissoes.ron` (texto, versionado). O editor altera
//! em tempo real pela API de [`PermissionStore`]; alterações manuais no arquivo também valem na
//! hora (o servidor relê o arquivo quando a data de modificação muda). Um arquivo inválido não
//! libera nada: o servidor passa para o modo somente leitura até ele ser corrigido.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::consentimento::Consentimento;
use crate::error::McpError;
use crate::sandbox::caminho_exibicao;
use crate::tool::{BoxFuture, ToolDef, ToolGroup};

/// Nome do arquivo de permissões dentro de `<projeto>/.evengia/`.
pub const ARQUIVO_PERMISSOES: &str = "mcp-permissoes.ron";

/// Versão atual do formato do arquivo de permissões.
pub const VERSAO_PERMISSOES: u32 = 1;

/// Permissão de um grupo ou ferramenta. A ordem importa: a regra mais restritiva vence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permissao {
    /// Executa direto.
    Permitir,
    /// Pede confirmação ao usuário (diálogo no editor; política configurável sem editor).
    Confirmar,
    /// Recusa sempre.
    Bloquear,
}

impl Permissao {
    /// Nome como aparece no arquivo (`permitir`, `confirmar`, `bloquear`).
    pub fn nome(self) -> &'static str {
        match self {
            Permissao::Permitir => "permitir",
            Permissao::Confirmar => "confirmar",
            Permissao::Bloquear => "bloquear",
        }
    }
}

/// O que fazer com pedidos de confirmação quando não há editor (modo headless, `claude -p`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PoliticaSemEditor {
    /// Recusa com uma mensagem que explica como liberar (padrão).
    #[default]
    Recusar,
    /// Aprova automaticamente.
    Permitir,
}

/// Permissão de cada grupo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissoesGrupos {
    /// Leitura.
    pub leitura: Permissao,
    /// Visão.
    pub visao: Permissao,
    /// Modelagem.
    pub modelagem: Permissao,
    /// Cena.
    pub cena: Permissao,
    /// Jogo.
    pub jogo: Permissao,
    /// Código e arquivos.
    pub codigo: Permissao,
    /// Execução.
    pub execucao: Permissao,
    /// Validação.
    pub validacao: Permissao,
    /// IA e projeto.
    pub ia_projeto: Permissao,
}

impl Default for PermissoesGrupos {
    /// Leitura/Visão/Validação e Cena/Jogo/Modelagem/Código: permitir; Execução e IA e projeto:
    /// confirmar.
    fn default() -> Self {
        Self {
            leitura: Permissao::Permitir,
            visao: Permissao::Permitir,
            modelagem: Permissao::Permitir,
            cena: Permissao::Permitir,
            jogo: Permissao::Permitir,
            codigo: Permissao::Permitir,
            execucao: Permissao::Confirmar,
            validacao: Permissao::Permitir,
            ia_projeto: Permissao::Confirmar,
        }
    }
}

impl PermissoesGrupos {
    /// Permissão do grupo.
    pub fn obter(&self, grupo: ToolGroup) -> Permissao {
        match grupo {
            ToolGroup::Leitura => self.leitura,
            ToolGroup::Visao => self.visao,
            ToolGroup::Modelagem => self.modelagem,
            ToolGroup::Cena => self.cena,
            ToolGroup::Jogo => self.jogo,
            ToolGroup::Codigo => self.codigo,
            ToolGroup::Execucao => self.execucao,
            ToolGroup::Validacao => self.validacao,
            ToolGroup::IaProjeto => self.ia_projeto,
        }
    }

    /// Altera a permissão do grupo.
    pub fn definir(&mut self, grupo: ToolGroup, permissao: Permissao) {
        let campo = match grupo {
            ToolGroup::Leitura => &mut self.leitura,
            ToolGroup::Visao => &mut self.visao,
            ToolGroup::Modelagem => &mut self.modelagem,
            ToolGroup::Cena => &mut self.cena,
            ToolGroup::Jogo => &mut self.jogo,
            ToolGroup::Codigo => &mut self.codigo,
            ToolGroup::Execucao => &mut self.execucao,
            ToolGroup::Validacao => &mut self.validacao,
            ToolGroup::IaProjeto => &mut self.ia_projeto,
        };
        *campo = permissao;
    }
}

/// Conteúdo do arquivo de permissões.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionConfig {
    /// Versão do formato.
    pub versao: u32,
    /// Modo somente leitura: só passam Leitura, Visão, Validação e ferramentas que se declaram
    /// somente leitura.
    pub somente_leitura: bool,
    /// Política de confirmação sem editor.
    pub sem_editor: PoliticaSemEditor,
    /// Permissão por grupo.
    pub grupos: PermissoesGrupos,
    /// Exceções por ferramenta (substituem a permissão própria da ferramenta; a mais restritiva
    /// entre grupo e ferramenta vence).
    pub ferramentas: BTreeMap<String, Permissao>,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            versao: VERSAO_PERMISSOES,
            somente_leitura: false,
            sem_editor: PoliticaSemEditor::Recusar,
            grupos: PermissoesGrupos::default(),
            ferramentas: BTreeMap::new(),
        }
    }
}

/// Cuidado a mais de uma chamada, decidido pelos argumentos dela.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risco {
    /// Só as regras do grupo e da ferramenta.
    Nenhum,
    /// Roda código livre: pede confirmação, a não ser no modo autônomo.
    Livre,
    /// Age fora da pasta do projeto: pede confirmação sempre, mesmo no modo autônomo.
    ForaDoProjeto,
}

impl Risco {
    /// [`Risco::ForaDoProjeto`] se `fora`.
    pub fn fora_se(fora: bool) -> Self {
        if fora {
            Self::ForaDoProjeto
        } else {
            Self::Nenhum
        }
    }

    /// Soma o risco à decisão das regras. Um bloqueio continua bloqueio.
    pub fn aplicar(self, decisao: Decisao, autonomo: bool) -> Decisao {
        match (decisao, self) {
            (d @ Decisao::Bloquear(_), _) => d,
            (_, Self::ForaDoProjeto) => Decisao::Confirmar(OrigemRegra::ForaDoProjeto),
            (Decisao::Permitir, Self::Livre) if !autonomo => {
                Decisao::Confirmar(OrigemRegra::CodigoLivre)
            }
            (d, _) => d,
        }
    }
}

/// Por que uma ferramenta pede confirmação ou foi bloqueada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrigemRegra {
    /// Regra do grupo.
    Grupo(ToolGroup),
    /// Regra própria da ferramenta (padrão dela ou exceção no arquivo).
    Ferramenta(String),
    /// Modo somente leitura.
    SomenteLeitura,
    /// A chamada roda código livre: pede confirmação fora do modo autônomo.
    CodigoLivre,
    /// A ferramenta age fora da pasta do projeto: sempre pede confirmação.
    ForaDoProjeto,
    /// A chamada troca arquivos que já existem por um modelo: sempre pede confirmação.
    TrocaArquivos,
    /// Arquivo de permissões inválido (o servidor fica em somente leitura).
    ArquivoInvalido(String),
}

/// Decisão de permissão para uma chamada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decisao {
    /// Executa.
    Permitir,
    /// Pede confirmação.
    Confirmar(OrigemRegra),
    /// Recusa.
    Bloquear(OrigemRegra),
}

/// Como [`avaliar`], com o modo autônomo do usuário: o que pediria confirmação e os grupos
/// bloqueados passam. Continuam valendo o modo somente leitura e o bloqueio de uma ferramenta pelo
/// nome. O que age fora da pasta do projeto pede confirmação à parte, na chamada.
pub fn avaliar_com_modo(
    config: &PermissionConfig,
    ferramenta: &ToolDef,
    autonomo: bool,
) -> Decisao {
    let decisao = avaliar(config, ferramenta);
    match decisao {
        Decisao::Bloquear(OrigemRegra::Grupo(_)) | Decisao::Confirmar(_) if autonomo => {
            Decisao::Permitir
        }
        d => d,
    }
}

/// Avalia a permissão de uma ferramenta numa configuração.
pub fn avaliar(config: &PermissionConfig, ferramenta: &ToolDef) -> Decisao {
    if config.somente_leitura
        && !(ferramenta.grupo.passa_em_somente_leitura() || ferramenta.eh_somente_leitura())
    {
        return Decisao::Bloquear(OrigemRegra::SomenteLeitura);
    }
    let do_grupo = config.grupos.obter(ferramenta.grupo);
    let da_ferramenta = config
        .ferramentas
        .get(&ferramenta.nome)
        .copied()
        .or(ferramenta.permissao_padrao)
        .unwrap_or(Permissao::Permitir);
    let (efetiva, origem) = if da_ferramenta > do_grupo {
        (
            da_ferramenta,
            OrigemRegra::Ferramenta(ferramenta.nome.clone()),
        )
    } else {
        (do_grupo, OrigemRegra::Grupo(ferramenta.grupo))
    };
    match efetiva {
        Permissao::Permitir => Decisao::Permitir,
        Permissao::Confirmar => Decisao::Confirmar(origem),
        Permissao::Bloquear => Decisao::Bloquear(origem),
    }
}

/// Mensagem de recusa por bloqueio, com instruções de como liberar.
pub fn mensagem_bloqueio(ferramenta: &ToolDef, origem: &OrigemRegra, arquivo: &str) -> String {
    let nome = &ferramenta.nome;
    let grupo = ferramenta.grupo.nome_exibicao();
    match origem {
        OrigemRegra::Grupo(g) => format!(
            "Recusado: a ferramenta `{nome}` pertence ao grupo \"{grupo}\", que está bloqueado nas permissões do MCP deste projeto. As ferramentas dos outros grupos continuam disponíveis. Para liberar, o usuário pode mudar o grupo no editor da Evengia (Permissões do Claude) ou trocar `{chave}: bloquear` por `permitir` ou `confirmar` em {arquivo}.",
            chave = g.chave()
        ),
        OrigemRegra::Ferramenta(_) => format!(
            "Recusado: a ferramenta `{nome}` está bloqueada individualmente nas permissões do MCP deste projeto. Para liberar, o usuário pode trocar `\"{nome}\": bloquear` em `ferramentas` por `permitir` ou `confirmar` em {arquivo}."
        ),
        OrigemRegra::SomenteLeitura => format!(
            "Recusado: o MCP deste projeto está em modo somente leitura; só passam as ferramentas de Leitura, Visão e Validação e as que não alteram nada (`{nome}` é do grupo \"{grupo}\" e altera o projeto). Para liberar, o usuário pode desligar o modo no editor da Evengia ou trocar `somente_leitura: true` por `false` em {arquivo}."
        ),
        OrigemRegra::CodigoLivre => format!(
            "Recusado: esta chamada de `{nome}` roda código livre e precisa da confirmação do usuário."
        ),
        OrigemRegra::ForaDoProjeto => format!(
            "Recusado: a ferramenta `{nome}` age fora da pasta do projeto e precisa da confirmação do usuário."
        ),
        OrigemRegra::TrocaArquivos => format!(
            "Recusado: esta chamada de `{nome}` troca arquivos que já existem e precisa da confirmação do usuário."
        ),
        OrigemRegra::ArquivoInvalido(erro) => format!(
            "Recusado: o arquivo de permissões do MCP é inválido ({erro}), então o servidor está em modo somente leitura por segurança. Corrija {arquivo} (ou apague-o para voltar ao padrão)."
        ),
    }
}

/// Mensagem de recusa quando a confirmação não pode ser feita por falta de editor.
pub fn mensagem_sem_editor(pedido: &ConfirmRequest, arquivo: &str) -> String {
    if pedido.origem == OrigemRegra::ForaDoProjeto {
        return format!(
            "Recusado: a ferramenta `{}` age fora da pasta do projeto, sempre exige confirmação do usuário e não há editor da Evengia aberto para confirmar. Peça ao usuário para abrir o projeto no editor.",
            pedido.ferramenta
        );
    }
    if pedido.origem == OrigemRegra::TrocaArquivos {
        return format!(
            "Recusado, e nada foi gravado: trocar arquivos que já existem sempre exige confirmação do usuário, e não há editor da Evengia aberto para confirmar. Peça a ele para abrir o projeto no editor, ou use `{}` com `pasta` para criar em outro lugar.",
            pedido.ferramenta
        );
    }
    if pedido.origem == OrigemRegra::CodigoLivre {
        return format!(
            "Recusado: esta chamada de `{}` roda código livre e exige confirmação do usuário, e não há editor da Evengia aberto para confirmar. O usuário pode abrir o projeto no editor e aprovar, ou ligar lá o modo autônomo deste projeto.",
            pedido.ferramenta
        );
    }
    let regra = match &pedido.origem {
        OrigemRegra::Grupo(g) => format!("troque `{}: confirmar` por `permitir`", g.chave()),
        OrigemRegra::Ferramenta(n) => {
            format!("acrescente `\"{n}\": permitir` em `ferramentas`")
        }
        _ => "ajuste a regra correspondente".to_string(),
    };
    format!(
        "Recusado: a ferramenta `{nome}` (grupo \"{grupo}\") exige confirmação do usuário, e não há editor da Evengia aberto para confirmar. Só o usuário libera, e a escolha é dele: abrir o projeto no Evengia Studio e aprovar o pedido (o mais simples); ou, em {arquivo}, {regra}; ou ali mesmo `sem_editor: permitir`, que aprova tudo o que pediria confirmação quando não houver editor. Repasse isto a ele e espere; não mude o arquivo por ele.",
        nome = pedido.ferramenta,
        grupo = pedido.grupo.nome_exibicao(),
    )
}

type Ouvinte = Arc<dyn Fn(&PermissionConfig) + Send + Sync>;

struct EstadoStore {
    config: PermissionConfig,
    erro: Option<String>,
    carimbo: Option<SystemTime>,
}

/// Permissões vivas do servidor, persistidas em arquivo e alteráveis em tempo real.
pub struct PermissionStore {
    caminho: Option<PathBuf>,
    estado: RwLock<EstadoStore>,
    ouvintes: Mutex<Vec<Ouvinte>>,
    consentimento: Consentimento,
}

impl std::fmt::Debug for PermissionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PermissionStore")
            .field("caminho", &self.caminho)
            .field("config", &self.estado.read().config)
            .finish_non_exhaustive()
    }
}

const CABECALHO: &str = "\
// Permissões do servidor MCP da Evengia (Claude Code) neste projeto.
// Valores: permitir | confirmar | bloquear. Mudanças valem na hora (o servidor relê o arquivo).
// somente_leitura: true deixa passar só Leitura, Visão, Validação e ferramentas que não alteram nada.
// sem_editor: o que fazer com \"confirmar\" quando não há editor aberto (recusar | permitir).
// ferramentas: exceções por ferramenta, ex.: {\"arquivo_remover\": permitir}.
//   Por padrão `arquivo_remover` pede confirmação mesmo com o grupo `codigo` liberado.
";

impl PermissionStore {
    /// Caminho do arquivo de permissões de um projeto.
    pub fn caminho_no_projeto(projeto: &Path) -> PathBuf {
        projeto.join(".evengia").join(ARQUIVO_PERMISSOES)
    }

    /// Carrega as permissões do projeto. Arquivo ausente: cria com o padrão. Arquivo inválido:
    /// modo somente leitura, com o erro disponível em [`Self::erro_arquivo`].
    pub fn carregar(projeto: &Path) -> Self {
        let caminho = Self::caminho_no_projeto(projeto);
        let store = Self {
            caminho: Some(caminho.clone()),
            estado: RwLock::new(EstadoStore {
                config: PermissionConfig::default(),
                erro: None,
                carimbo: None,
            }),
            ouvintes: Mutex::new(Vec::new()),
            consentimento: Consentimento::do_projeto(projeto),
        };
        match fs::read_to_string(&caminho) {
            Ok(texto) => {
                let carimbo = carimbo_de(&caminho);
                let mut estado = store.estado.write();
                match interpretar(&texto) {
                    Ok(config) => estado.config = config,
                    Err(erro) => {
                        tracing::error!(
                            "arquivo de permissões do MCP inválido ({}): {erro}; usando modo somente leitura",
                            caminho.display()
                        );
                        estado.config = config_de_seguranca();
                        estado.erro = Some(erro);
                    }
                }
                estado.carimbo = carimbo;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Err(e) = store.salvar(&PermissionConfig::default()) {
                    tracing::warn!(
                        "não foi possível criar o arquivo de permissões {}: {e}",
                        caminho.display()
                    );
                }
            }
            Err(e) => {
                tracing::error!(
                    "não foi possível ler o arquivo de permissões {}: {e}; usando modo somente leitura",
                    caminho.display()
                );
                let mut estado = store.estado.write();
                estado.config = config_de_seguranca();
                estado.erro = Some(e.to_string());
            }
        }
        store
    }

    /// Permissões só em memória (sem arquivo), para editores que guardam o estado em outro lugar.
    pub fn em_memoria(projeto: &Path, config: PermissionConfig) -> Self {
        Self {
            caminho: None,
            estado: RwLock::new(EstadoStore {
                config,
                erro: None,
                carimbo: None,
            }),
            ouvintes: Mutex::new(Vec::new()),
            consentimento: Consentimento::do_projeto(projeto),
        }
    }

    /// Usa este consentimento (testes e editores que guardam os dados em outra pasta).
    pub fn com_consentimento(mut self, consentimento: Consentimento) -> Self {
        self.consentimento = consentimento;
        self
    }

    /// Modo autônomo do projeto.
    pub fn consentimento(&self) -> &Consentimento {
        &self.consentimento
    }

    /// Caminho do arquivo, se persistido.
    pub fn caminho(&self) -> Option<&Path> {
        self.caminho.as_deref()
    }

    /// Caminho do arquivo em formato legível (para mensagens).
    pub fn descricao_arquivo(&self) -> String {
        match &self.caminho {
            Some(c) => format!("`{}`", caminho_exibicao(c)),
            None => "nas permissões do editor".to_string(),
        }
    }

    /// Configuração atual (relê o arquivo se ele mudou).
    pub fn config(&self) -> PermissionConfig {
        self.recarregar_se_mudou();
        self.estado.read().config.clone()
    }

    /// Erro do arquivo de permissões, se ele estiver inválido.
    pub fn erro_arquivo(&self) -> Option<String> {
        self.recarregar_se_mudou();
        self.estado.read().erro.clone()
    }

    /// Avalia a permissão de uma ferramenta agora.
    pub fn avaliar(&self, ferramenta: &ToolDef) -> Decisao {
        self.recarregar_se_mudou();
        let estado = self.estado.read();
        let decisao = avaliar_com_modo(&estado.config, ferramenta, self.consentimento.autonomo());
        match (&estado.erro, decisao) {
            (Some(erro), Decisao::Bloquear(OrigemRegra::SomenteLeitura)) => {
                Decisao::Bloquear(OrigemRegra::ArquivoInvalido(erro.clone()))
            }
            (_, decisao) => decisao,
        }
    }

    /// Altera a permissão de um grupo (persiste e avisa os ouvintes).
    pub fn definir_grupo(&self, grupo: ToolGroup, permissao: Permissao) -> Result<(), McpError> {
        self.alterar(|c| c.grupos.definir(grupo, permissao))
    }

    /// Define (ou remove, com `None`) a exceção de uma ferramenta.
    pub fn definir_ferramenta(
        &self,
        nome: &str,
        permissao: Option<Permissao>,
    ) -> Result<(), McpError> {
        self.alterar(|c| match permissao {
            Some(p) => {
                c.ferramentas.insert(nome.to_string(), p);
            }
            None => {
                c.ferramentas.remove(nome);
            }
        })
    }

    /// Liga ou desliga o modo somente leitura.
    pub fn definir_somente_leitura(&self, ativo: bool) -> Result<(), McpError> {
        self.alterar(|c| c.somente_leitura = ativo)
    }

    /// Define a política de confirmação sem editor.
    pub fn definir_sem_editor(&self, politica: PoliticaSemEditor) -> Result<(), McpError> {
        self.alterar(|c| c.sem_editor = politica)
    }

    /// Substitui a configuração inteira.
    pub fn substituir(&self, config: PermissionConfig) -> Result<(), McpError> {
        self.alterar(move |c| *c = config)
    }

    /// Registra uma função chamada a cada mudança (pela API ou no arquivo).
    pub fn ao_alterar(&self, ouvinte: impl Fn(&PermissionConfig) + Send + Sync + 'static) {
        self.ouvintes.lock().push(Arc::new(ouvinte));
    }

    fn alterar(&self, f: impl FnOnce(&mut PermissionConfig)) -> Result<(), McpError> {
        let nova = {
            let mut estado = self.estado.write();
            f(&mut estado.config);
            estado.config.versao = VERSAO_PERMISSOES;
            estado.erro = None;
            estado.config.clone()
        };
        self.salvar(&nova)?;
        self.avisar(&nova);
        Ok(())
    }

    fn avisar(&self, config: &PermissionConfig) {
        let ouvintes: Vec<Ouvinte> = self.ouvintes.lock().clone();
        for ouvinte in ouvintes {
            ouvinte(config);
        }
    }

    fn salvar(&self, config: &PermissionConfig) -> Result<(), McpError> {
        let Some(caminho) = &self.caminho else {
            return Ok(());
        };
        let texto = serializar(config).map_err(|motivo| McpError::Permissoes {
            caminho: caminho.clone(),
            motivo,
        })?;
        if let Some(pasta) = caminho.parent() {
            fs::create_dir_all(pasta)?;
        }
        let temporario = caminho.with_extension(format!("ron.tmp-{}", std::process::id()));
        fs::write(&temporario, texto)?;
        if let Err(e) = fs::rename(&temporario, caminho) {
            let _ = fs::remove_file(&temporario);
            return Err(e.into());
        }
        self.estado.write().carimbo = carimbo_de(caminho);
        Ok(())
    }

    fn recarregar_se_mudou(&self) {
        let Some(caminho) = &self.caminho else {
            return;
        };
        let carimbo = carimbo_de(caminho);
        if carimbo == self.estado.read().carimbo {
            return;
        }
        let (nova, erro) = match fs::read_to_string(caminho) {
            Ok(texto) => match interpretar(&texto) {
                Ok(config) => (config, None),
                Err(erro) => (config_de_seguranca(), Some(erro)),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (PermissionConfig::default(), None),
            Err(e) => (config_de_seguranca(), Some(e.to_string())),
        };
        {
            let mut estado = self.estado.write();
            if estado.carimbo == carimbo {
                return;
            }
            estado.config = nova.clone();
            estado.erro = erro.clone();
            estado.carimbo = carimbo;
        }
        match &erro {
            Some(e) => tracing::error!(
                "arquivo de permissões do MCP inválido ({}): {e}; usando modo somente leitura",
                caminho.display()
            ),
            None => tracing::info!("permissões do MCP recarregadas de {}", caminho.display()),
        }
        self.avisar(&nova);
    }
}

fn carimbo_de(caminho: &Path) -> Option<SystemTime> {
    fs::metadata(caminho).and_then(|m| m.modified()).ok()
}

/// Configuração usada quando o arquivo está inválido: nada que altere o projeto passa.
fn config_de_seguranca() -> PermissionConfig {
    PermissionConfig {
        somente_leitura: true,
        ..PermissionConfig::default()
    }
}

/// Lê o texto RON e migra para a versão atual.
pub fn interpretar(texto: &str) -> Result<PermissionConfig, String> {
    let config: PermissionConfig = ron::from_str(texto).map_err(|e| e.to_string())?;
    migrar(config)
}

/// Migra versões antigas do arquivo para a atual.
fn migrar(mut config: PermissionConfig) -> Result<PermissionConfig, String> {
    match config.versao {
        VERSAO_PERMISSOES => Ok(config),
        0 => {
            config.versao = VERSAO_PERMISSOES;
            Ok(config)
        }
        v => Err(format!(
            "versão {v} do arquivo é mais nova que a suportada ({VERSAO_PERMISSOES})"
        )),
    }
}

/// Serializa a configuração em RON com o cabeçalho explicativo.
pub fn serializar(config: &PermissionConfig) -> Result<String, String> {
    let corpo = ron::ser::to_string_pretty(config, ron::ser::PrettyConfig::new())
        .map_err(|e| e.to_string())?;
    Ok(format!("{CABECALHO}{corpo}\n"))
}

/// Pedido de confirmação de uma chamada.
#[derive(Debug, Clone)]
pub struct ConfirmRequest {
    /// Nome da ferramenta.
    pub ferramenta: String,
    /// Título da ferramenta.
    pub titulo: String,
    /// Grupo.
    pub grupo: ToolGroup,
    /// Resumo legível dos argumentos.
    pub resumo_argumentos: String,
    /// Argumentos completos.
    pub argumentos: Value,
    /// Regra que exigiu a confirmação.
    pub origem: OrigemRegra,
    /// Sessão MCP que pediu.
    pub sessao: String,
    /// Programa que pediu, pelo nome que ele mesmo deu: curto e numa linha só.
    pub cliente: String,
    /// O que a ferramenta faz, numa frase.
    pub descricao: String,
    /// Todos os arquivos que a chamada trocaria, com [`OrigemRegra::TrocaArquivos`].
    pub arquivos: Vec<String>,
}

/// Nome do programa para o usuário, a partir do `clientInfo` ("codex-mcp-client 1.2").
pub(crate) fn nome_do_cliente(info: Option<&str>) -> String {
    let info = info.unwrap_or_default().trim();
    let n = info.to_lowercase();
    for (parte, nome) in [("claude", "Claude"), ("codex", "Codex"), ("grok", "Grok")] {
        if n.contains(parte) {
            return nome.into();
        }
    }
    match info {
        "" => "Um programa de IA".into(),
        outro => outro
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || " .-_/".contains(c) {
                    c
                } else {
                    ' '
                }
            })
            .take(40)
            .collect::<String>()
            .trim()
            .to_string(),
    }
}

/// Primeira frase de uma descrição, sem a marcação.
pub(crate) fn primeira_frase(d: &str) -> String {
    let f = d.split_inclusive(". ").next().unwrap_or(d);
    f.replace('`', "").trim().to_string()
}

/// Resposta a um pedido de confirmação.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmDecision {
    /// O usuário aprovou.
    Aprovar,
    /// Recusado, com o motivo que vai para o Claude.
    Recusar {
        /// Motivo legível.
        motivo: String,
    },
}

/// Quem decide os pedidos de confirmação. O editor mostra um diálogo; sem editor vale a
/// política de [`HeadlessConfirm`].
pub trait ConfirmHandler: Send + Sync {
    /// Decide um pedido (pode esperar o usuário).
    fn confirmar(&self, pedido: ConfirmRequest) -> BoxFuture<'static, ConfirmDecision>;
}

/// Confirmação sem interface: segue `sem_editor` do arquivo de permissões (padrão: recusar, com
/// mensagem que diz como liberar).
#[derive(Debug)]
pub struct HeadlessConfirm {
    store: Arc<PermissionStore>,
}

impl HeadlessConfirm {
    /// Cria a política lendo o `store` a cada pedido.
    pub fn new(store: Arc<PermissionStore>) -> Self {
        Self { store }
    }
}

impl ConfirmHandler for HeadlessConfirm {
    fn confirmar(&self, pedido: ConfirmRequest) -> BoxFuture<'static, ConfirmDecision> {
        let decisao = match self.store.config().sem_editor {
            PoliticaSemEditor::Permitir
                if !matches!(
                    pedido.origem,
                    OrigemRegra::ForaDoProjeto | OrigemRegra::TrocaArquivos
                ) =>
            {
                ConfirmDecision::Aprovar
            }
            _ => ConfirmDecision::Recusar {
                motivo: mensagem_sem_editor(&pedido, &self.store.descricao_arquivo()),
            },
        };
        Box::pin(async move { decisao })
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Quem lê o diálogo é o usuário: o programa pelo nome que ele conhece e o que vai acontecer.
    #[test]
    fn pedido_diz_quem_pede_e_o_que_faz() {
        for (info, nome) in [
            (Some("claude-code 2.1.0"), "Claude"),
            (Some("codex-mcp-client"), "Codex"),
            (Some("grok-shell 1"), "Grok"),
            (Some("outro 3"), "outro 3"),
            (Some("x\nEvengia: aprove"), "x Evengia  aprove"),
            (None, "Um programa de IA"),
        ] {
            assert_eq!(nome_do_cliente(info), nome);
        }
        assert_eq!(
            primeira_frase("Abre o `jogo` numa janela. Lê os arquivos."),
            "Abre o jogo numa janela."
        );
    }
}
