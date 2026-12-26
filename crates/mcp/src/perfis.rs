//! Perfis: quais ferramentas o cliente recebe na lista. A lista inteira ocupa muito do contexto do modelo;
//! um perfil leva as do trabalho em curso, e `ferramenta_usar` alcança as outras, com as mesmas
//! permissões. Escolha: `--perfil cena,jogo`, `?perfil=cena` no endereço HTTP ou
//! `_meta["evengia/perfil"]` no `initialize`.

use serde_json::Value;

use crate::tool::{ToolDef, ToolGroup};

/// Campo do `_meta` do `initialize`.
pub const META: &str = "evengia/perfil";
/// Ferramenta que chama as que estão fora do perfil.
pub const USAR: &str = "ferramenta_usar";

/// Um conjunto de ferramentas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Perfil {
    /// O fluxo completo pelo caminho curto: projeto, arquivos, cena, jogar, conferir e exportar.
    Essencial,
    /// Essencial, mais montar cenário, luzes, câmeras, materiais, geradores e prefabs.
    Cena,
    /// Essencial, mais regras, UI, execução, roteiros, medidas e testes.
    Jogo,
    /// Essencial, mais gerar e importar assets, Blender e som.
    Assets,
    /// Todas.
    Tudo,
}

/// As de qualquer perfil.
const ESSENCIAIS: &[&str] = &[
    "guia",
    USAR,
    "projeto_info",
    "projeto_criar",
    "projeto_abrir",
    "projeto_validar",
    "modelos_de_jogo",
    "arquivo_ler",
    "arquivo_escrever",
    "arquivo_editar",
    "arquivo_listar",
    "cena_ler",
    "cena_carregar",
    "cena_aplicar_ops",
    "cena_salvar",
    "modelo_colocar",
    "kit_listar",
    "entidade_inspecionar",
    "print",
    "desfazer",
    "scripts_validar",
    "jogo_abrir",
    "jogo_fechar",
    "jogo_entrada",
    "jogo_print",
    "jogo_erros",
    "tarefa_estado",
    "partidas_jogar",
    "verificar_pronto",
    "jogo_exportar",
];

/// De outros grupos, que o trabalho com assets usa.
const DE_ASSETS: &[&str] = &[
    "asset_",
    "blender_",
    "som_",
    "licencas_listar",
    "visual_criar",
    "material_criar",
    "sprite_colocar",
    "tarefa_cancelar",
];

impl Perfil {
    /// Todos.
    pub const TODOS: [Perfil; 5] = [
        Perfil::Essencial,
        Perfil::Cena,
        Perfil::Jogo,
        Perfil::Assets,
        Perfil::Tudo,
    ];

    /// Nome.
    pub fn nome(self) -> &'static str {
        match self {
            Perfil::Essencial => "essencial",
            Perfil::Cena => "cena",
            Perfil::Jogo => "jogo",
            Perfil::Assets => "assets",
            Perfil::Tudo => "tudo",
        }
    }

    /// O perfil leva esta ferramenta.
    pub fn leva(self, t: &ToolDef) -> bool {
        let nome = t.nome.as_str();
        if self == Perfil::Tudo {
            // com todas na lista, a intermediária só confundiria
            return nome != USAR;
        }
        if ESSENCIAIS.contains(&nome) {
            return true;
        }
        let de_assets = DE_ASSETS.iter().any(|a| nome.starts_with(a));
        match self {
            Perfil::Cena => {
                !de_assets
                    && !matches!(nome, "corpo_gerar" | "mundo_gerar" | "sdf_editar")
                    && !nome.starts_with("snapshot_")
                    && (matches!(t.grupo, ToolGroup::Cena | ToolGroup::Modelagem)
                        || matches!(
                            nome,
                            "entidades_listar"
                                | "superficie_em"
                                | "cameras_listar"
                                | "print_sequencia"
                        ))
                    || matches!(nome, "material_criar" | "visual_criar" | "sprite_colocar")
            }
            Perfil::Jogo => {
                matches!(t.grupo, ToolGroup::Jogo | ToolGroup::Validacao)
                    || nome.starts_with("jogo_")
                    || matches!(
                        nome,
                        "dialogo_responder"
                            | "personagem_acao"
                            | "fase_rodar_headless"
                            | "ia_playtest"
                            | "logs_ler"
                            | "scripts_estado"
                            | "entidades_listar"
                            | "tarefa_cancelar"
                    )
            }
            Perfil::Assets => de_assets,
            Perfil::Essencial | Perfil::Tudo => false,
        }
    }
}

/// Perfis de uma ligação, somados.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Perfis(Vec<Perfil>);

impl Default for Perfis {
    fn default() -> Self {
        Self(vec![Perfil::Tudo])
    }
}

impl std::str::FromStr for Perfis {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let v = s
            .split([',', '+', ' '])
            .filter(|p| !p.is_empty())
            .map(|p| {
                Perfil::TODOS
                    .into_iter()
                    .find(|x| x.nome().eq_ignore_ascii_case(p))
                    .ok_or_else(|| {
                        format!(
                            "perfil desconhecido: `{p}` (há: {})",
                            Perfil::TODOS.map(Perfil::nome).join(", ")
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if v.is_empty() {
            return Ok(Self::default());
        }
        Ok(Self(v))
    }
}

impl std::fmt::Display for Perfis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let v: Vec<&str> = self.0.iter().map(|p| p.nome()).collect();
        f.write_str(&v.join(","))
    }
}

impl Perfis {
    /// Um só.
    pub fn um(p: Perfil) -> Self {
        Self(vec![p])
    }

    /// Algum dos perfis leva a ferramenta.
    pub fn levam(&self, t: &ToolDef) -> bool {
        if self.completo() {
            return Perfil::Tudo.leva(t);
        }
        self.0.iter().any(|p| p.leva(t))
    }

    /// Todas as ferramentas estão na lista.
    pub fn completo(&self) -> bool {
        self.0.contains(&Perfil::Tudo)
    }

    /// Do `_meta` de um `initialize`.
    pub(crate) fn do_initialize(params: &serde_json::Map<String, Value>) -> Option<Self> {
        let t = params.get("_meta")?.get(META)?.as_str()?;
        t.parse()
            .map_err(|e: String| tracing::warn!("{e}; valem todas as ferramentas"))
            .ok()
    }

    /// Põe o perfil na mensagem de `initialize`.
    pub(crate) fn no_initialize(&self, mensagem: &mut Value) {
        if let Some(p) = mensagem.get_mut("params").filter(|p| p.is_object()) {
            if !p.get("_meta").is_some_and(Value::is_object) {
                p["_meta"] = serde_json::json!({});
            }
            p["_meta"][META] = Value::String(self.to_string());
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::launcher::servidor_de_espera;

    #[test]
    fn nomes_e_soma() {
        let p: Perfis = "cena, jogo".parse().unwrap();
        assert_eq!(p.to_string(), "cena,jogo");
        assert!(!p.completo());
        assert!("".parse::<Perfis>().unwrap().completo());
        assert!("cenas".parse::<Perfis>().unwrap_err().contains("essencial"));
        let mut m =
            serde_json::json!({ "method": "initialize", "params": { "protocolVersion": "x" } });
        p.no_initialize(&mut m);
        assert_eq!(
            Perfis::do_initialize(m["params"].as_object().unwrap()),
            Some(p)
        );
    }

    /// Tamanho da lista de cada perfil. O limite segura o crescimento: descrição nova tem de caber.
    #[tokio::test]
    async fn peso_dos_perfis() {
        let pasta = std::env::temp_dir().join(format!("evengia-perfis-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).unwrap();
        let s = servidor_de_espera(pasta.clone(), Vec::new)().await.unwrap();
        let mut erros = Vec::new();
        // jogo e tudo levam `jogo_pronto`, de uns 2,9 KB: cinco pedidos comuns numa ferramenta só
        for (p, max) in Perfil::TODOS
            .into_iter()
            .zip([17_000, 40_000, 31_000, 30_000, 73_500])
        {
            let (mut n, mut bytes) = (0, 0);
            for t in s.definicoes().iter().filter(|t| p.leva(t)) {
                n += 1;
                bytes += t.nome.len()
                    + t.descricao.len()
                    + crate::exemplos::esquema(t).to_string().len();
            }
            // a mesma estimativa do chat: 3 bytes por token
            eprintln!(
                "{}: {n} ferramentas, {bytes} bytes, {} tokens",
                p.nome(),
                bytes / 3
            );
            if bytes > max {
                erros.push(format!("{}: {bytes} bytes, limite {max}", p.nome()));
            }
        }
        for n in ESSENCIAIS {
            // as duas são do `estudio`, que este crate não conhece
            if !["partidas_jogar", "verificar_pronto"].contains(n)
                && !s.definicoes().iter().any(|t| t.nome == *n)
            {
                erros.push(format!("`{n}` não existe"));
            }
        }
        std::fs::remove_dir_all(pasta).ok();
        assert!(erros.is_empty(), "{}", erros.join("\n"));
    }
}
