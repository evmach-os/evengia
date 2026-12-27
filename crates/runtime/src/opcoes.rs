//! Opções do jogador (volumes por canal, qualidade gráfica e preferências como legendas,
//! eixo Y invertido e sensibilidade), salvas em `<dados do jogador>/opcoes.ron` (padrão
//! `%APPDATA%/Evengia/<projeto>/opcoes.ron`, ao lado dos controles remapeados).

use render::QualityPreset;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use world::Value;

/// Versão do formato do arquivo de opções.
pub const VERSAO_OPCOES: u32 = 1;

/// Nome do arquivo de opções.
pub const ARQUIVO_OPCOES: &str = "opcoes.ron";

/// Preferência: nível do painel de desempenho (um de [`NIVEIS_DO_PAINEL`]).
pub const PREF_STATS: &str = "stats_nivel";
/// Preferência: canto do painel de desempenho.
pub const PREF_STATS_CANTO: &str = "stats_canto";
/// Preferência: como as chamas aparecem ([`render::ModoChamas`]).
pub const PREF_CHAMAS: &str = "chamas";
/// Nomes dos níveis do painel no menu, do desligado ao completo.
pub const NIVEIS_DO_PAINEL: [&str; 4] = [
    "Desligado",
    "Quadros por segundo",
    "Processador, placa e memória",
    "Completo",
];

/// Nível do painel pelo nome no menu.
pub fn nivel_por_nome(n: &str) -> Option<u8> {
    NIVEIS_DO_PAINEL
        .iter()
        .position(|x| *x == n)
        .and_then(|i| u8::try_from(i).ok())
}

/// Opções do jogador.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opcoes {
    /// Versão do formato.
    pub version: u32,
    /// Volumes (geral e por canal), 0..1.
    pub volumes: audio::Volumes,
    /// Qualidade gráfica (`baixa`, `media`, `alta`, `ultra`, `auto`; os nomes antigos são
    /// trocados ao ler).
    pub qualidade: String,
    /// Preferências ligadas às variáveis da interface que o jogo não define (`legendas`,
    /// `inverter_y`, `sensibilidade`...), com as de vídeo nas chaves `ui::data::PREF_*`.
    pub preferencias: BTreeMap<String, Value>,
}

impl Default for Opcoes {
    fn default() -> Self {
        let mut preferencias = BTreeMap::new();
        preferencias.insert("legendas".into(), Value::Bool(true));
        preferencias.insert("inverter_y".into(), Value::Bool(false));
        preferencias.insert("sensibilidade".into(), Value::Float(1.0));
        let sangue = crate::combate::SANGUE_PADRAO;
        preferencias.insert(
            crate::combate::OPCAO_SANGUE.into(),
            Value::Text(sangue.into()),
        );
        preferencias.insert(
            crate::combate::OPCAO_RESPINGOS.into(),
            Value::Text(crate::combate::RESPINGOS_PADRAO.into()),
        );
        preferencias.insert(
            PREF_CHAMAS.into(),
            Value::Text(render::ModoChamas::default().nome().into()),
        );
        preferencias.insert(
            crate::combate::OPCAO_VEGETACAO.into(),
            Value::Text(crate::combate::VEGETACAO_PADRAO.into()),
        );
        preferencias.insert(PREF_STATS.into(), Value::Text(NIVEIS_DO_PAINEL[0].into()));
        let canto = runtime::stats::Canto::default().nome();
        preferencias.insert(PREF_STATS_CANTO.into(), Value::Text(canto.into()));
        Self {
            version: VERSAO_OPCOES,
            volumes: audio::Volumes::default(),
            qualidade: QualityPreset::default().nome().into(),
            preferencias,
        }
    }
}

impl Opcoes {
    /// Lê as opções do arquivo (sem arquivo ou com erro: as padrão, com o aviso).
    pub fn carregar(arquivo: Option<&Path>) -> (Self, Option<String>) {
        let Some(a) = arquivo else {
            return (Self::default(), None);
        };
        if !a.is_file() {
            return (Self::default(), None);
        }
        let texto = match std::fs::read_to_string(a) {
            Ok(t) => t,
            Err(e) => {
                return (
                    Self::default(),
                    Some(format!("opções {}: {e}; usando as padrão", a.display())),
                );
            }
        };
        match world::format::ron_options().from_str::<Opcoes>(&texto) {
            Ok(mut o) if o.version <= VERSAO_OPCOES => {
                o.version = VERSAO_OPCOES;
                o.qualidade = QualityPreset::por_nome(&o.qualidade)
                    .unwrap_or_default()
                    .nome()
                    .into();
                let padrao = Self::default();
                for (k, v) in padrao.preferencias {
                    o.preferencias.entry(k).or_insert(v);
                }
                (o, None)
            }
            Ok(o) => (
                Self::default(),
                Some(format!(
                    "opções {}: versão {} não suportada; usando as padrão",
                    a.display(),
                    o.version
                )),
            ),
            Err(e) => (
                Self::default(),
                Some(format!(
                    "opções {}: RON inválido ({e}); usando as padrão",
                    a.display()
                )),
            ),
        }
    }

    /// Grava as opções.
    pub fn salvar(&self, arquivo: &Path) -> Result<(), String> {
        let texto = world::format::to_ron_pretty(self).map_err(|e| e.to_string())?;
        world::format::write_text(arquivo, &texto).map_err(|e| e.to_string())
    }

    /// Preferência booleana.
    pub fn bool(&self, nome: &str, padrao: bool) -> bool {
        self.preferencias
            .get(nome)
            .map_or(padrao, |v| v.as_bool().unwrap_or_else(|| v.truthy()))
    }

    /// Preferência de texto, se houver e não for vazia.
    pub fn texto(&self, nome: &str) -> Option<String> {
        self.preferencias
            .get(nome)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
            .map(str::to_string)
    }

    /// Preferência numérica.
    pub fn numero(&self, nome: &str, padrao: f32) -> f32 {
        self.preferencias
            .get(nome)
            .and_then(Value::as_f32)
            .filter(|v| v.is_finite())
            .unwrap_or(padrao)
    }
}

/// Arquivo de opções na pasta dos dados do jogador.
pub fn arquivo_opcoes(pasta_dados: Option<&Path>) -> Option<PathBuf> {
    pasta_dados.map(|p| p.join(ARQUIVO_OPCOES))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn ler(texto: &str) -> (Opcoes, Option<String>) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "evengia-opcoes-{}-{}.ron",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::write(&p, texto).unwrap();
        let r = Opcoes::carregar(Some(&p));
        let _ = std::fs::remove_file(&p);
        r
    }

    #[test]
    fn le_o_arquivo_da_versao_anterior() {
        let (o, aviso) =
            ler(r#"(version: 1, qualidade: "alto", preferencias: {"legendas": false})"#);
        assert_eq!(aviso, None);
        assert_eq!(o.qualidade, "alta");
        assert_eq!(o.texto(ui::data::PREF_PLACA), None);
        assert!(!o.bool("legendas", true));
        assert_eq!(o.numero("sensibilidade", 0.0), 1.0);
    }

    #[test]
    fn qualidade_desconhecida_vira_a_padrao() {
        let (o, _) = ler(r#"(version: 1, qualidade: "gelatina")"#);
        assert_eq!(o.qualidade, "media");
    }

    #[test]
    fn arquivo_quebrado_avisa_e_usa_o_padrao() {
        let (o, aviso) = ler("(version: 1,");
        assert_eq!(o, Opcoes::default());
        assert!(aviso.is_some());
    }

    #[test]
    fn os_menus_oferecem_os_modos_de_chama_que_existem() {
        use render::ModoChamas::{Completas, Desligadas, Simples};
        let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        let mut menus = vec![raiz.join("projeto/ui/opcoes.ui.ron")];
        for d in std::fs::read_dir(raiz.join("jogos")).expect("modelos") {
            menus.push(d.expect("pasta").path().join("ui/opcoes.ui.ron"));
        }
        menus.retain(|m| m.is_file());
        assert!(menus.len() >= 6, "só {} menus", menus.len());
        let nomes = [Completas, Simples, Desligadas].map(render::ModoChamas::nome);
        for m in [Completas, Simples, Desligadas] {
            assert_eq!(render::ModoChamas::por_nome(Some(m.nome())), m);
        }
        for m in menus {
            let texto = std::fs::read_to_string(&m).expect("menu");
            let linha = (texto.lines())
                .find(|l| l.contains(&format!("Opcao(\"{PREF_CHAMAS}\")")))
                .unwrap_or_else(|| panic!("{}: sem a opção", m.display()));
            let opcoes = format!("opcoes: {nomes:?}");
            assert!(linha.contains(&opcoes), "{}: {linha}", m.display());
        }
    }

    #[test]
    fn placa_sobrevive_a_gravacao() {
        let p = std::env::temp_dir().join(format!("evengia-placa-{}.ron", std::process::id()));
        let mut o = Opcoes::default();
        let nome = "NVIDIA GeForce RTX 3080 Ti";
        o.preferencias
            .insert(ui::data::PREF_PLACA.into(), Value::Text(nome.into()));
        o.salvar(&p).unwrap();
        let lida = Opcoes::carregar(Some(&p)).0;
        assert_eq!(lida, o);
        assert_eq!(lida.texto(ui::data::PREF_PLACA).as_deref(), Some(nome));
        let _ = std::fs::remove_file(&p);
    }
}
