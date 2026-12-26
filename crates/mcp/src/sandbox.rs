//! Sandbox de arquivos: tudo que as ferramentas leem ou escrevem fica dentro da pasta do projeto.
//!
//! Regras:
//! - caminhos relativos partem da raiz do projeto; absolutos só são aceitos se caírem dentro dela;
//! - `..` que sairia da raiz é recusado;
//! - links simbólicos e junções são resolvidos canonicalizando o ancestral existente mais
//!   profundo; se o destino real sair do projeto, o caminho é recusado;
//! - no Windows, nomes com caracteres proibidos, fluxos alternativos (`arquivo:fluxo`), nomes de
//!   dispositivo (`CON`, `NUL`...) e nomes terminados em ponto ou espaço são recusados;
//! - pastas protegidas (`.evengia/`, `.claude/`, `.git/`, `.mcp.json`) podem ser lidas, mas nunca
//!   alteradas pelo MCP (impede que o Claude mude as próprias permissões ou ganchos).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// Caminhos (relativos à raiz) que o MCP pode ler mas nunca alterar.
pub const CAMINHOS_PROTEGIDOS_PADRAO: &[&str] = &[".evengia", ".claude", ".git", ".mcp.json"];

/// Erros da sandbox. As mensagens vão direto para o Claude como erro de ferramenta.
#[derive(Debug, Error)]
pub enum SandboxError {
    /// O caminho sai da pasta do projeto.
    #[error(
        "acesso recusado: `{caminho}` fica fora da pasta do projeto ({raiz}); o MCP só lê e escreve dentro dela"
    )]
    ForaDoProjeto {
        /// Caminho pedido.
        caminho: String,
        /// Raiz do projeto, para a mensagem.
        raiz: String,
    },
    /// O caminho está numa área protegida contra escrita.
    #[error("acesso recusado: `{caminho}` é protegido ({motivo}); o MCP não altera esse local")]
    Protegido {
        /// Caminho relativo pedido.
        caminho: String,
        /// Motivo legível.
        motivo: String,
    },
    /// Nome ou formato de caminho inválido.
    #[error("caminho inválido `{caminho}`: {motivo}")]
    Invalido {
        /// Caminho pedido.
        caminho: String,
        /// Motivo legível.
        motivo: String,
    },
    /// A pasta do projeto não existe ou não é uma pasta.
    #[error("pasta do projeto inválida `{caminho}`: {motivo}")]
    RaizInvalida {
        /// Caminho informado.
        caminho: String,
        /// Motivo legível.
        motivo: String,
    },
    /// Falha de E/S ao resolver o caminho (link quebrado, permissão negada...).
    #[error("não foi possível resolver `{caminho}`: {fonte}")]
    Io {
        /// Caminho pedido.
        caminho: String,
        /// Erro de origem.
        #[source]
        fonte: io::Error,
    },
}

/// Raiz canônica do projeto e regras de acesso a arquivos.
#[derive(Debug, Clone)]
pub struct ProjectSandbox {
    raiz: PathBuf,
    raiz_exibicao: String,
    protegidos: Vec<Vec<String>>,
    /// Pastas absolutas onde nada é gravado, mesmo dentro da raiz (dados do usuário).
    fora_de_alcance: Vec<PathBuf>,
}

impl ProjectSandbox {
    /// Abre a sandbox na pasta do projeto, com os caminhos protegidos padrão.
    pub fn new(raiz: impl AsRef<Path>) -> Result<Self, SandboxError> {
        Self::com_protegidos(raiz, CAMINHOS_PROTEGIDOS_PADRAO.iter().copied())
    }

    /// Abre a sandbox com uma lista própria de caminhos protegidos (relativos à raiz, com `/`).
    pub fn com_protegidos<I, S>(raiz: impl AsRef<Path>, protegidos: I) -> Result<Self, SandboxError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let informado = raiz.as_ref();
        let canonica = fs::canonicalize(informado).map_err(|e| SandboxError::RaizInvalida {
            caminho: informado.display().to_string(),
            motivo: e.to_string(),
        })?;
        if !canonica.is_dir() {
            return Err(SandboxError::RaizInvalida {
                caminho: informado.display().to_string(),
                motivo: "não é uma pasta".into(),
            });
        }
        let protegidos = protegidos
            .into_iter()
            .map(|p| {
                p.as_ref()
                    .split(['/', '\\'])
                    .filter(|s| !s.is_empty() && *s != ".")
                    .map(normalizar_caixa)
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .collect();
        Ok(Self {
            raiz_exibicao: caminho_exibicao(&canonica),
            raiz: canonica,
            protegidos,
            fora_de_alcance: Vec::new(),
        })
    }

    /// Nunca grava nem apaga nesta pasta absoluta, mesmo que o projeto seja uma pasta acima dela.
    pub fn sem_gravar_em(mut self, pasta: &Path) -> Self {
        // a pasta pode ainda não existir: canoniza o ancestral que existe
        let real = pasta
            .ancestors()
            .find_map(|a| {
                let base = fs::canonicalize(a).ok()?;
                Some(match pasta.strip_prefix(a) {
                    Ok(resto) if !resto.as_os_str().is_empty() => base.join(resto),
                    _ => base,
                })
            })
            .unwrap_or_else(|| pasta.to_path_buf());
        self.fora_de_alcance.push(real);
        self
    }

    /// Raiz canônica do projeto (no Windows, no formato `\\?\D:\...`).
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    /// Raiz do projeto em formato legível (sem o prefixo `\\?\`).
    pub fn raiz_exibicao(&self) -> &str {
        &self.raiz_exibicao
    }

    /// Resolve um caminho (relativo ao projeto ou absoluto dentro dele) para o caminho real,
    /// seguindo links. Recusa tudo que cair fora do projeto.
    pub fn resolver(&self, caminho: &str) -> Result<PathBuf, SandboxError> {
        self.resolver_interno(caminho, true)
    }

    /// Como [`Self::resolver`], mas sem seguir um link no último componente (para remover o
    /// próprio link, e não o destino dele).
    pub fn resolver_sem_seguir_folha(&self, caminho: &str) -> Result<PathBuf, SandboxError> {
        self.resolver_interno(caminho, false)
    }

    /// Resolve um caminho para escrita: além de [`Self::resolver`], recusa áreas protegidas.
    pub fn resolver_escrita(&self, caminho: &str) -> Result<PathBuf, SandboxError> {
        let real = self.resolver(caminho)?;
        self.verificar_escrita(&real)?;
        Ok(real)
    }

    /// Recusa escrita em áreas protegidas. `real` deve ter vindo de um `resolver*`.
    pub fn verificar_escrita(&self, real: &Path) -> Result<(), SandboxError> {
        let relativo = real
            .strip_prefix(&self.raiz)
            .map_err(|_| SandboxError::ForaDoProjeto {
                caminho: caminho_exibicao(real),
                raiz: self.raiz_exibicao.clone(),
            })?;
        let baixa = |p: &Path| -> Vec<String> {
            p.components()
                .map(|c| normalizar_caixa(&c.as_os_str().to_string_lossy()))
                .collect()
        };
        for pasta in &self.fora_de_alcance {
            // a própria pasta, algo dentro dela, ou uma pasta que a contém
            let (alvo, pasta) = (baixa(real), baixa(pasta));
            if alvo.starts_with(&pasta) || pasta.starts_with(&alvo) {
                return Err(SandboxError::Protegido {
                    caminho: self.relativo(real),
                    motivo: "decisões do usuário e livro de gastos da Evengia".into(),
                });
            }
        }
        let partes: Vec<String> = relativo
            .components()
            .map(|c| normalizar_caixa(&c.as_os_str().to_string_lossy()))
            .collect();
        for protegido in &self.protegidos {
            if partes.len() >= protegido.len() && partes[..protegido.len()] == protegido[..] {
                let motivo = match protegido[0].as_str() {
                    ".evengia" => "dados internos da engine: permissões, histórico e caches",
                    ".claude" => "configuração do Claude Code",
                    ".git" => "repositório git",
                    ".mcp.json" => "registro dos servidores MCP",
                    _ => "caminho protegido na configuração do MCP",
                };
                return Err(SandboxError::Protegido {
                    caminho: self.relativo(real),
                    motivo: motivo.into(),
                });
            }
        }
        Ok(())
    }

    /// Caminho relativo à raiz, com `/` (ou `.` para a própria raiz). Caminhos fora do projeto
    /// aparecem por extenso.
    pub fn relativo(&self, real: &Path) -> String {
        match real.strip_prefix(&self.raiz) {
            Ok(rel) => {
                let partes: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                if partes.is_empty() {
                    ".".into()
                } else {
                    partes.join("/")
                }
            }
            Err(_) => caminho_exibicao(real),
        }
    }

    fn resolver_interno(&self, caminho: &str, seguir_folha: bool) -> Result<PathBuf, SandboxError> {
        let real = self.resolver_na_raiz(caminho, seguir_folha)?;
        // a chave da API e o canal do jogo dariam à IA um caminho por fora das permissões
        let partes: Vec<String> = real
            .strip_prefix(&self.raiz)
            .unwrap_or(&real)
            .components()
            .map(|c| normalizar_caixa(&c.as_os_str().to_string_lossy()))
            .collect();
        let segredo = match partes.as_slice() {
            [pasta, arquivo, ..] if pasta == ".evengia" => {
                arquivo == "controle" || (arquivo.starts_with("api") && arquivo.contains(".json"))
            }
            _ => false,
        };
        if segredo {
            return Err(SandboxError::Protegido {
                caminho: self.relativo(&real),
                motivo: "chave de acesso da engine aberta".into(),
            });
        }
        Ok(real)
    }

    fn resolver_na_raiz(&self, caminho: &str, seguir_folha: bool) -> Result<PathBuf, SandboxError> {
        let invalido = |motivo: &str| SandboxError::Invalido {
            caminho: caminho.to_string(),
            motivo: motivo.to_string(),
        };
        let fora = || SandboxError::ForaDoProjeto {
            caminho: caminho.to_string(),
            raiz: self.raiz_exibicao.clone(),
        };
        if caminho.contains('\0') {
            return Err(invalido("contém caractere nulo"));
        }
        let texto = caminho.trim();
        let entrada = Path::new(texto);
        let mut componentes = entrada.components().peekable();
        let absoluto =
            entrada.has_root() || matches!(componentes.peek(), Some(Component::Prefix(_)));

        // Normalização léxica: sem `.`, `..` resolvido, nomes validados.
        let mut candidato;

        let base = if absoluto {
            if !entrada.is_absolute() {
                return Err(invalido(
                    "caminho relativo a uma unidade (ex.: `C:pasta`) não é aceito; use um caminho relativo ao projeto",
                ));
            }
            candidato = PathBuf::new();
            while let Some(c @ (Component::Prefix(_) | Component::RootDir)) = componentes.peek() {
                candidato.push(c.as_os_str());
                componentes.next();
            }
            candidato.components().count()
        } else {
            candidato = self.raiz.clone();
            candidato.components().count()
        };
        for c in componentes {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    if candidato.components().count() <= base {
                        return Err(fora());
                    }
                    candidato.pop();
                }
                Component::Normal(nome) => {
                    validar_nome(nome).map_err(|m| invalido(&m))?;
                    candidato.push(nome);
                }
                Component::Prefix(_) | Component::RootDir => {
                    return Err(invalido("prefixo de unidade no meio do caminho"));
                }
            }
        }

        // Sem seguir a folha: resolve o pai e acrescenta o último nome como está.
        if !seguir_folha
            && candidato != self.raiz
            && let (Some(nome), Some(pai)) = (candidato.file_name(), candidato.parent())
        {
            let nome = nome.to_os_string();
            let mut real = self.canonicalizar_existente(pai, caminho)?;
            real.push(nome);
            return if real.starts_with(&self.raiz) {
                Ok(real)
            } else {
                Err(fora())
            };
        }
        let real = self.canonicalizar_existente(&candidato, caminho)?;
        if real.starts_with(&self.raiz) {
            Ok(real)
        } else {
            Err(fora())
        }
    }

    /// Canonicaliza o ancestral existente mais profundo de `candidato` (resolvendo links e
    /// junções) e reacrescenta os componentes que ainda não existem.
    fn canonicalizar_existente(
        &self,
        candidato: &Path,
        original: &str,
    ) -> Result<PathBuf, SandboxError> {
        let mut atual = candidato.to_path_buf();
        let mut faltantes = Vec::new();
        loop {
            if fs::symlink_metadata(&atual).is_ok() {
                break;
            }
            match (atual.file_name(), atual.parent()) {
                (Some(nome), Some(pai)) => {
                    faltantes.push(nome.to_os_string());
                    atual = pai.to_path_buf();
                }
                _ => {
                    return Err(SandboxError::Io {
                        caminho: original.to_string(),
                        fonte: io::Error::new(
                            io::ErrorKind::NotFound,
                            "nenhum ancestral do caminho existe",
                        ),
                    });
                }
            }
        }
        let mut real = fs::canonicalize(&atual).map_err(|e| SandboxError::Io {
            caminho: original.to_string(),
            fonte: e,
        })?;
        for nome in faltantes.into_iter().rev() {
            real.push(nome);
        }
        Ok(real)
    }
}

/// Caminho legível: remove o prefixo `\\?\` do Windows.
pub fn caminho_exibicao(p: &Path) -> String {
    let s = p.display().to_string();
    if let Some(resto) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{resto}")
    } else if let Some(resto) = s.strip_prefix(r"\\?\") {
        resto.to_string()
    } else {
        s
    }
}

/// No Windows os nomes não diferenciam maiúsculas; em outros sistemas, sim.
fn normalizar_caixa(s: &str) -> String {
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

/// Valida um componente de caminho que pode vir a ser criado.
fn validar_nome(nome: &OsStr) -> Result<(), String> {
    let Some(texto) = nome.to_str() else {
        return Err("nome com codificação inválida".into());
    };
    if texto.chars().any(|c| (c as u32) < 0x20) {
        return Err(format!("o nome `{texto}` contém caracteres de controle"));
    }
    if cfg!(windows) {
        if let Some(c) = texto.chars().find(|c| "<>:\"|?*".contains(*c)) {
            return Err(format!(
                "o nome `{texto}` contém `{c}`, que o Windows não aceita (`:` também abriria um fluxo alternativo)"
            ));
        }
        if texto.ends_with('.') || texto.ends_with(' ') {
            return Err(format!(
                "o nome `{texto}` termina com ponto ou espaço, que o Windows descarta"
            ));
        }
        let raiz_nome = texto
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_uppercase();
        let reservado = matches!(
            raiz_nome.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((raiz_nome.starts_with("COM") || raiz_nome.starts_with("LPT"))
            && raiz_nome.chars().count() == 4
            && raiz_nome
                .chars()
                .nth(3)
                .is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)));
        if reservado {
            return Err(format!(
                "`{texto}` é um nome de dispositivo reservado do Windows"
            ));
        }
    }
    Ok(())
}
