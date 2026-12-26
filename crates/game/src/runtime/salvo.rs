//! Estado das regras no save: versões, conversão das antigas e conferência.
//!
//! O bloco é `(versão, EstadoJogo, Persistente, EstadoJog)` em postcard, que não guarda nomes nem tamanhos:
//! um campo a mais muda tudo o que vem depois. **Mudou qualquer tipo gravado, suba [`VERSAO_ESTADO`]**,
//! congele aqui a forma antiga e grave a descrição nova em `tests/dados/estado_v<N>.txt` (o teste
//! `formato_do_estado_so_muda_com_a_versao` cobra isso).
//!
//! A versão 2 saiu em três formas sem o número mudar (23/12/2026). Elas se distinguem lendo: vale a que
//! gasta o bloco até o último byte, dá os mesmos bytes ao ser regravada e só tem valores plausíveis.

use super::jog::{Deslize, EstadoCorrida, EstadoInimigo, EstadoSensor, Fabricando, ProjetilVivo};
use super::jog::{EstadoJog, EstadoLuta, Golpe, PedidoAtaque, Recarga};
use super::{CheckpointSalvo, EstadoJogo, Persistente, VERSAO_ESTADO};
use glam::Vec3;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

/// O que foi lido de um save.
pub(crate) struct Lido {
    pub estado: EstadoJogo,
    pub persistente: Persistente,
    pub jog: EstadoJog,
    /// De onde foi convertido (`None` = já era do formato atual).
    pub convertido: Option<&'static str>,
}

/// `Persistente` até a versão 3: sem o respiro da volta.
#[derive(Default, Serialize, Deserialize)]
struct PersistenteV3 {
    mortes: u32,
    respawns: u32,
    checkpoints: Vec<CheckpointSalvo>,
    ultimo_checkpoint: Option<String>,
    respawn_em: Option<f64>,
}

impl From<PersistenteV3> for Persistente {
    fn from(p: PersistenteV3) -> Self {
        Self {
            mortes: p.mortes,
            respawns: p.respawns,
            checkpoints: p.checkpoints,
            ultimo_checkpoint: p.ultimo_checkpoint,
            respawn_em: p.respawn_em,
            respiro_ate: None,
        }
    }
}

/// Começo de `EstadoLuta`, igual nas três formas da versão 2.
#[derive(Serialize, Deserialize)]
struct LutaBase {
    arma: Option<String>,
    ganhas: Vec<String>,
    pentes: BTreeMap<String, u32>,
    pronto_em: f64,
    recarga: Option<Recarga>,
    golpe: Option<Golpe>,
    invulneravel_ate: f64,
    ultimo_dano: Option<f64>,
    ultimo_autor: String,
    pedido: Option<PedidoAtaque>,
    sumir_em: Option<f64>,
}

impl From<LutaBase> for EstadoLuta {
    fn from(b: LutaBase) -> Self {
        Self {
            arma: b.arma,
            ganhas: b.ganhas,
            pentes: b.pentes,
            pronto_em: b.pronto_em,
            recarga: b.recarga,
            golpe: b.golpe,
            invulneravel_ate: b.invulneravel_ate,
            ultimo_dano: b.ultimo_dano,
            ultimo_autor: b.ultimo_autor,
            pedido: b.pedido,
            sumir_em: b.sumir_em,
            ..Self::default()
        }
    }
}

/// `EstadoLuta` da prévia: com defesa, esquiva e fôlego, sem o corpo no chão.
#[derive(Serialize, Deserialize)]
struct LutaPrevia {
    base: LutaBase,
    defende_desde: Option<f64>,
    esquiva_ate: f64,
    esquiva_dir: Vec3,
    esquiva_pronta: f64,
    cansou_em: Option<f64>,
}

impl From<LutaPrevia> for EstadoLuta {
    fn from(l: LutaPrevia) -> Self {
        Self {
            defende_desde: l.defende_desde,
            esquiva_ate: l.esquiva_ate,
            esquiva_dir: l.esquiva_dir,
            esquiva_pronta: l.esquiva_pronta,
            cansou_em: l.cansou_em,
            ..l.base.into()
        }
    }
}

/// Começo de `EstadoJog`, até `pedais`: tudo o que o primeiro programa gravava.
#[derive(Serialize, Deserialize)]
struct JogBase<L> {
    lutas: BTreeMap<String, L>,
    projeteis: Vec<ProjetilVivo>,
    serial: u64,
    olhares: BTreeMap<String, Vec3>,
    empurroes: BTreeMap<String, Vec3>,
    inimigos: BTreeMap<String, EstadoInimigo>,
    fabricando: BTreeMap<String, Fabricando>,
    estoques: BTreeMap<String, u32>,
    necessidades_zeradas: BTreeSet<String>,
    corridas: BTreeMap<String, EstadoCorrida>,
    sensores: BTreeMap<String, EstadoSensor>,
    deslizes: BTreeMap<String, Deslize>,
    de_dia: Option<bool>,
    passos: BTreeMap<String, (Vec3, f32)>,
    pedais: BTreeMap<String, f32>,
}

impl<L: Into<EstadoLuta>> From<JogBase<L>> for EstadoJog {
    fn from(b: JogBase<L>) -> Self {
        Self {
            lutas: b.lutas.into_iter().map(|(k, l)| (k, l.into())).collect(),
            projeteis: b.projeteis,
            serial: b.serial,
            olhares: b.olhares,
            empurroes: b.empurroes,
            inimigos: b.inimigos,
            fabricando: b.fabricando,
            estoques: b.estoques,
            necessidades_zeradas: b.necessidades_zeradas,
            corridas: b.corridas,
            sensores: b.sensores,
            deslizes: b.deslizes,
            de_dia: b.de_dia,
            passos: b.passos,
            pedais: b.pedais,
            ..Self::default()
        }
    }
}

/// `EstadoJog` da primeira prévia (478412c).
#[derive(Serialize, Deserialize)]
struct JogPrevia {
    base: JogBase<LutaPrevia>,
    estados: BTreeMap<String, BTreeMap<String, f64>>,
    turbos: BTreeMap<String, (f32, f64)>,
    interagiu: BTreeMap<String, (u64, String, String, bool)>,
    voltam: BTreeMap<String, f64>,
}

impl From<JogPrevia> for EstadoJog {
    fn from(p: JogPrevia) -> Self {
        Self {
            estados: p.estados,
            turbos: p.turbos,
            interagiu: p.interagiu,
            voltam: p.voltam,
            ..p.base.into()
        }
    }
}

/// Lê até o fim, com a volta idêntica e valores plausíveis; senão `None`.
fn tentar<T: Serialize + DeserializeOwned + Into<EstadoJog>>(b: &[u8]) -> Option<EstadoJog> {
    let (t, resto) = postcard::take_from_bytes::<T>(b).ok()?;
    if !resto.is_empty() || postcard::to_allocvec(&t).ok()? != b {
        return None;
    }
    let j: EstadoJog = t.into();
    plausivel(&j).then_some(j)
}

/// Lido no formato errado, um número vira lixo: minúsculo, gigante ou inválido.
fn plausivel(j: &EstadoJog) -> bool {
    let n = |x: f64| x == 0.0 || (x.is_finite() && (1e-12..1e9).contains(&x.abs()));
    let o = |x: Option<f64>| x.is_none_or(n);
    // direções e velocidades chegam perto de zero à vontade
    let v = |p: Vec3| p.is_finite() && p.abs().max_element() < 1e6;
    let id = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
    let livre = |s: &str| !s.chars().any(char::is_control);
    j.lutas.iter().all(|(k, l)| {
        id(k)
            && l.arma.as_deref().is_none_or(id)
            && l.ganhas.iter().all(|g| id(g))
            && l.pentes.keys().all(|p| id(p))
            && n(l.pronto_em)
            && n(l.invulneravel_ate)
            && o(l.ultimo_dano)
            && livre(&l.ultimo_autor)
            && o(l.sumir_em)
            && o(l.morto_em)
            && o(l.defende_desde)
            && n(l.esquiva_ate)
            && v(l.esquiva_dir)
            && n(l.esquiva_pronta)
            && o(l.cansou_em)
    }) && j.olhares.iter().all(|(k, d)| id(k) && v(*d))
        && j.empurroes.iter().all(|(k, d)| id(k) && v(*d))
        && j.inimigos.iter().all(|(k, i)| {
            id(k) && v(i.posto) && v(i.visto) && livre(&i.alvo) && n(i.desde) && n(i.ordem_em)
        })
        && j.estoques.keys().all(|k| id(k))
        && j.corridas
            .iter()
            .all(|(k, c)| id(k) && n(c.largada) && c.corredores.keys().all(|x| id(x)))
        && j.sensores.keys().all(|k| id(k))
        && j.passos.iter().all(|(k, (p, _))| id(k) && v(*p))
        && j.pedais.iter().all(|(k, x)| id(k) && x.is_finite())
        && j.estados
            .iter()
            .all(|(k, m)| id(k) && m.keys().all(|e| id(e)))
        && j.turbos.keys().all(|k| id(k))
        && j.interagiu.keys().all(|k| id(k))
        && j.cova.as_deref().is_none_or(id)
        && j.voltam.iter().all(|(k, t)| id(k) && n(*t))
}

/// As três formas da versão 2, da mais nova para a mais antiga.
fn ler_v2(b: &[u8]) -> Result<(EstadoJog, &'static str), String> {
    let mut servem: Vec<(EstadoJog, &'static str)> = [
        (tentar::<EstadoJog>(b), "versão 2, com corpos no chão"),
        (tentar::<JogPrevia>(b), "versão 2, da primeira prévia"),
        (tentar::<JogBase<LutaBase>>(b), "versão 2, original"),
    ]
    .into_iter()
    .filter_map(|(j, nome)| Some((j?, nome)))
    .collect();
    if servem.len() > 1 && servem.windows(2).any(|p| p[0].0 != p[1].0) {
        // o cabeçalho do save não diz o commit nem a data: fica o mais novo
        let nomes: Vec<&str> = servem.iter().map(|s| s.1).collect();
        tracing::warn!(
            "o estado de jogo do save serve em mais de um formato ({}); lido como '{}'",
            nomes.join("; "),
            nomes[0]
        );
    }
    if servem.is_empty() {
        return Err(format!(
            "estado de jogo ilegível: versão 2 em formato desconhecido ({} bytes)",
            b.len()
        ));
    }
    Ok(servem.swap_remove(0))
}

/// Lê o bloco de um save de qualquer versão conhecida.
pub(crate) fn ler(bytes: &[u8]) -> Result<Lido, String> {
    let ilegivel = |e: postcard::Error| format!("estado de jogo ilegível: {e}");
    let (v, b): (u32, &[u8]) = postcard::take_from_bytes(bytes).map_err(ilegivel)?;
    if v == 0 || v > VERSAO_ESTADO {
        return Err(format!(
            "versão {v} do estado de jogo não suportada (esperada até {VERSAO_ESTADO})"
        ));
    }
    let (estado, b): (EstadoJogo, &[u8]) = postcard::take_from_bytes(b).map_err(ilegivel)?;
    let (persistente, b): (Persistente, &[u8]) = if v <= 3 {
        let (p, b) = postcard::take_from_bytes::<PersistenteV3>(b).map_err(ilegivel)?;
        (p.into(), b)
    } else {
        postcard::take_from_bytes(b).map_err(ilegivel)?
    };
    let (jog, convertido) = match v {
        // a versão 1 não tinha as regras de jogabilidade
        1 => (EstadoJog::default(), Some("versão 1")),
        2 => {
            let (j, nome) = ler_v2(b)?;
            (j, Some(nome))
        }
        _ => {
            let (j, resto) = postcard::take_from_bytes::<EstadoJog>(b).map_err(ilegivel)?;
            if !resto.is_empty() {
                return Err(format!(
                    "estado de jogo ilegível: sobraram {} bytes; o formato mudou sem mudar a versão?",
                    resto.len()
                ));
            }
            (j, (v == 3).then_some("versão 3"))
        }
    };
    Ok(Lido {
        estado,
        persistente,
        jog,
        convertido,
    })
}

/// Confere o bloco `jogo` de um save sem o aplicar. `Ok(Some)` = de versão antiga, convertido ao abrir;
/// quem gravar por cima perde a volta ao programa que o fez.
pub fn conferir_estado_salvo(bytes: &[u8]) -> Result<Option<&'static str>, String> {
    ler(bytes).map(|l| l.convertido)
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Um bloco da versão 2 com um pouco de cada coisa, na forma `T`.
    fn bloco<T: Serialize>(jog: &T) -> Vec<u8> {
        let e = EstadoJogo::novo(7);
        postcard::to_allocvec(&(2_u32, &e, &PersistenteV3::default(), jog)).expect("postcard")
    }

    fn luta() -> LutaBase {
        LutaBase {
            arma: Some("espada".into()),
            ganhas: vec!["arco".into()],
            pentes: [("arco".to_string(), 3)].into(),
            pronto_em: 12.5,
            recarga: None,
            golpe: None,
            invulneravel_ate: 0.0,
            ultimo_dano: Some(11.0),
            ultimo_autor: "bandido_1".into(),
            pedido: None,
            sumir_em: None,
        }
    }

    fn base<L>(l: L) -> JogBase<L> {
        JogBase {
            lutas: [("caio".to_string(), l)].into(),
            projeteis: Vec::new(),
            serial: 9,
            olhares: [("caio".to_string(), Vec3::NEG_Z)].into(),
            empurroes: BTreeMap::new(),
            inimigos: [("bandido_1".to_string(), EstadoInimigo::default())].into(),
            fabricando: BTreeMap::new(),
            estoques: [("venda|corda".to_string(), 2)].into(),
            necessidades_zeradas: BTreeSet::new(),
            corridas: BTreeMap::new(),
            sensores: BTreeMap::new(),
            deslizes: BTreeMap::new(),
            de_dia: Some(true),
            passos: BTreeMap::new(),
            pedais: [("carro".to_string(), 1.0)].into(),
        }
    }

    fn comum(j: &EstadoJog) {
        let l = &j.lutas["caio"];
        assert_eq!((l.arma.as_deref(), l.pentes["arco"]), (Some("espada"), 3));
        assert_eq!((l.pronto_em, l.ultimo_dano), (12.5, Some(11.0)));
        assert_eq!(j.serial, 9);
        assert!(j.inimigos.contains_key("bandido_1"));
        assert_eq!(j.estoques["venda|corda"], 2);
        assert_eq!((j.de_dia, j.pedais["carro"]), (Some(true), 1.0));
    }

    #[test]
    fn as_tres_formas_da_versao_2_abrem_com_tudo() {
        let original = ler(&bloco(&base(luta()))).expect("original");
        assert_eq!(original.convertido, Some("versão 2, original"));
        comum(&original.jog);

        let previa = JogPrevia {
            base: base(LutaPrevia {
                base: luta(),
                defende_desde: Some(12.0),
                esquiva_ate: 3.0,
                esquiva_dir: Vec3::X,
                esquiva_pronta: 4.0,
                cansou_em: None,
            }),
            estados: [("caio".to_string(), [("lento".to_string(), 20.0)].into())].into(),
            turbos: BTreeMap::new(),
            interagiu: [(
                "caio".to_string(),
                (700, "falar".into(), "tome".into(), false),
            )]
            .into(),
            voltam: [("moeda_1".to_string(), 30.0)].into(),
        };
        let previa = ler(&bloco(&previa)).expect("prévia");
        assert_eq!(previa.convertido, Some("versão 2, da primeira prévia"));
        comum(&previa.jog);
        assert_eq!(previa.jog.lutas["caio"].defende_desde, Some(12.0));
        assert_eq!(previa.jog.estados["caio"]["lento"], 20.0);
        assert_eq!(previa.jog.voltam["moeda_1"], 30.0);

        let mut nova: EstadoJog = base(luta()).into();
        nova.cova = Some("corpos_no_chao".into());
        nova.lutas.get_mut("caio").expect("caio").morto_em = Some(12.0);
        let lida = ler(&bloco(&nova)).expect("nova");
        assert_eq!(lida.convertido, Some("versão 2, com corpos no chão"));
        assert_eq!(lida.jog, nova);
    }

    /// Save real da ilha, do primeiro programa: a Iara vendeu um dos dois óleos e o único facão.
    #[test]
    fn estoque_da_loja_volta_de_um_save_real() {
        let arq = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/dados/loja_original.evsnap");
        let s = world::Snapshot::load(&arq).expect("save");
        let l = ler(&s.dados.extensoes[super::super::NOME_EXTENSAO]).expect("ler");
        assert_eq!(l.convertido, Some("versão 2, original"));
        let estoque = |i: &str| l.jog.estoques.get(&format!("loja_iara|{i}")).copied();
        assert_eq!((estoque("oleo"), estoque("facao")), (Some(1), Some(0)));
        let tem = |i: &str| -> u32 {
            let m = &l.estado.inventarios["jogador"];
            m.iter().filter(|p| p.item == i).map(|p| p.quantidade).sum()
        };
        assert_eq!((tem("moeda"), tem("oleo"), tem("facao")), (32, 1, 1));
    }

    /// A versão 3 não tinha o respiro da volta: abre sem ele e com o resto igual.
    #[test]
    fn versao_3_abre_sem_respiro() {
        let jog: EstadoJog = base(luta()).into();
        let p = PersistenteV3 {
            mortes: 2,
            respawns: 1,
            respawn_em: Some(41.5),
            ultimo_checkpoint: Some("cp_abrigo".into()),
            ..PersistenteV3::default()
        };
        let b = postcard::to_allocvec(&(3_u32, &EstadoJogo::novo(7), &p, &jog)).expect("postcard");
        let l = ler(&b).expect("ler");
        assert_eq!(l.convertido, Some("versão 3"));
        assert_eq!(l.jog, jog);
        assert_eq!(l.persistente, Persistente::from(p));
        assert_eq!((l.persistente.mortes, l.persistente.respiro_ate), (2, None));
        assert!(ler(&b[..b.len() - 1]).is_err());
    }

    #[test]
    fn bloco_estragado_ou_do_futuro_e_erro() {
        let b = bloco(&base(luta()));
        assert!(conferir_estado_salvo(&b[..b.len() - 1]).is_err());
        let mut sobra = b.clone();
        sobra.push(1);
        assert!(conferir_estado_salvo(&sobra).is_err());
        let futuro = postcard::to_allocvec(&(VERSAO_ESTADO + 1, 0_u8)).expect("postcard");
        assert!(conferir_estado_salvo(&futuro).is_err_and(|e| e.contains("não suportada")));
    }

    /// Blocos `jogo` tirados de saves reais (`EVENGIA_SAVES` = pasta com arquivos `.evsnap`): todos abrem, e o
    /// que era da versão 2 volta byte a byte (conferido em [`tentar`]).
    #[test]
    #[ignore = "precisa de uma pasta de saves reais em EVENGIA_SAVES"]
    fn saves_reais_abrem() {
        let pasta = std::env::var("EVENGIA_SAVES").expect("EVENGIA_SAVES");
        let mut arquivos: Vec<_> = std::fs::read_dir(pasta)
            .expect("pasta")
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "evsnap"))
            .collect();
        arquivos.sort();
        assert!(!arquivos.is_empty());
        let mut ruins = 0;
        for a in arquivos {
            let nome = a
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let s = match world::Snapshot::load(&a) {
                Ok(s) => s,
                Err(e) => {
                    println!("{nome} | não é deste formato de snapshot: {e}");
                    continue;
                }
            };
            let Some(b) = s.dados.extensoes.get(super::super::NOME_EXTENSAO) else {
                println!("{nome} | {} | sem estado de jogo", s.cabecalho.cena);
                continue;
            };
            match ler(b) {
                Ok(l) => println!(
                    "{nome} | {} | {:.0} s | {} | lutas {} inimigos {} estoques {} corridas {} | \
                     objetivos {} inventarios {} mortes {}",
                    s.cabecalho.cena,
                    s.cabecalho.tempo_s,
                    l.convertido.unwrap_or("atual"),
                    l.jog.lutas.len(),
                    l.jog.inimigos.len(),
                    l.jog.estoques.len(),
                    l.jog.corridas.len(),
                    l.estado.objetivos.len(),
                    l.estado.inventarios.len(),
                    l.persistente.mortes,
                ),
                Err(e) => {
                    ruins += 1;
                    println!("{nome} | {} | FALHOU: {e}", s.cabecalho.cena);
                }
            }
        }
        assert_eq!(ruins, 0);
    }
}
