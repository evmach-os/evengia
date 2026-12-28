//! Construções de peças reais ligadas por ligantes.
//!
//! Uma casa não é mais uma placa SDF de partículas: é feita de **peças** — tijolos em fiadas
//! desencontradas, blocos de pedra, tábuas, vigas, caibros, ripas, telhas, toras — e cada peça é
//! um grupo rígido de partículas (shape matching) com o formato e o material dela. Onde duas
//! peças se encostam, o **ligante** da montagem cria ligações de distância distribuídas pela
//! área de contato (argamassa, cimento, cola, barro) ou concentradas nos pontos de fixação
//! (prego, parafuso, cavilha, corda); sem ligante elas só se apoiam (atrito). As ligações são
//! restrições `DistanceKind::Ligante(material)` que quebram por tração (solver) e enfraquecem
//! ou soltam com fogo, queima da madeira, umidade e esmagamento (`materials::aplicar_ligantes`,
//! que roda dentro do `TransitionEngine::apply`).
//!
//! - [`peca`]: [`TipoPeca`], [`FormaPeca`], [`VisualPeca`] (forma visual de cada peça para o
//!   `render` desenhar malhas) e o preenchimento por partículas.
//! - [`montador`]: [`Montador`] (peças → [`ParticleAsset`], contatos, regras de ligante).
//! - [`ligacao`]: ligações de junta e de pontos a partir das propriedades do ligante.
//! - [`alvenaria`]: fiadas em amarração, cantos, vãos com verga, fundação, chaminé, arco.
//! - [`madeira`]: estrutura pregada, tábuas, toras encaixadas, piso, telhado, cerca, lona.
//! - [`ConstrucaoSpec`]: a montagem parametrizada (casa, ponte, parede, piso, telhado, chaminé,
//!   fundação, barraca, tenda, cerca, lenha) que o `world` constrói pelo gerador `construcao`.
//!
//! Escala e custo (padrões, medidos no exemplo `construcao_casa` com 4 threads e o solver
//! padrão de 8 subpassos × 1 iteração): tijolo com r = 2,75 cm (8 partículas por tijolo), bloco
//! de pedra com r = 5 cm (16), madeira da estrutura com r = 2,5 cm (seção 10 × 10 cm = 2 × 2),
//! tábuas e barrotes com r = 5 cm ([`madeira::Madeira::r_tabua`]), telha com r = 4 cm (15).
//! Casa de 4,4 × 4,0 × 2,6 m: de pedra com chaminé e telhas ≈ 18,7 mil partículas, 13 mil
//! ligações, ~45 ms/passo; de madeira (piso, tábuas, tabuado) ≈ 22,4 mil partículas, 5 mil
//! ligações, ~50 ms/passo; de tijolo (meia vez, 11 cm) ≈ 37,4 mil partículas, 64 mil ligações,
//! ~85 ms/passo. O parâmetro `raio` troca a escala da madeira.
//!
//! **Estabilidade — corpo rígido composto.** Com o solver padrão, uma pilha de peças soltas
//! (cada uma um grupo) ligada por restrições não converge numa iteração por subpasso: a correção
//! de um contato numa peça comprida é diluída pelo shape matching e o telhado e as paredes
//! altas cedem devagar (só ficam de pé com 16 subpassos × 3 iterações, ~3× mais caro). Por isso
//! as peças unidas por ligante formam um **corpo rígido composto** (um grupo de shape matching
//! fraturável com as partículas de todas elas): as ligações de ligante (`DistanceKind::Ligante`)
//! são as linhas de fratura do grupo. Quando uma rompe — impacto (fratura do grupo pela
//! deformação de impacto), tração no solver ou fogo/umidade/esmagamento
//! (`materials::aplicar_ligantes` → `Sim::break_distances`) —, o grupo se divide nos pedaços que
//! continuam ligados, até cada peça ficar sozinha. Na casa de alvenaria o anel das quatro paredes
//! (cantos amarrados) e o telhado (frechal aparafusado no alto das paredes) são um corpo só,
//! chumbado na fundação e travado por um meio-fio de pedra dos dois lados da primeira fiada: um
//! golpe se espalha pela massa da casa inteira e só racha ou solta tijolos onde bateu (com
//! argamassa de deformação de ruptura 0,15: 300 kg a 5 m/s fissura sem derrubar nada, a 8 m/s
//! solta uns tijolos). Na de madeira, paredes + telhado formam um corpo e o piso outro. Fogo:
//! pregos e cola enfraquecem com o calor e soltam quando a madeira em volta queima; a fibra da
//! madeira ([`madeira::Madeira`], seção `ligante` de madeira/pinho/carvalho) parte onde a peça
//! carbonizou, e o corpo composto se divide. `pecas_soltas` volta ao modelo de uma peça por
//! grupo (para solver com mais iterações); [`Montador::regra_separada`] faz corpos separados
//! ligados por ligante (painéis de parede avulsa, piso).
//!
//! As peças nascem encostadas (sem sobreposição: [`Montador::assentar`] e
//! [`Montador::encostar`] posicionam as inclinadas), em repouso e com as ligações no comprimento
//! de repouso; a fundação é presa (enterrada). Não há fase de "cura": a casa fica de pé desde o
//! primeiro passo.
//!
//! Limitações: o corpo composto não deforma — sobrecarga estática não rompe junta dentro dele
//! (só impacto, fogo, umidade e tração entre corpos), e quando o apoio de um corpo grande some
//! (piso queimado) ele cai inteiro e se parte na queda; no 2D a construção é a fatia em
//! `plano_z`.

pub mod alvenaria;
pub mod ligacao;
pub mod madeira;
pub mod montador;
pub mod peca;

pub use montador::{EstatisticasConstrucao, Montador, UsoLigante};
pub use peca::{FormaPeca, Peca, TipoPeca, VisualPeca};

use crate::asset::ParticleAsset;
use crate::error::GenError;
use alvenaria::{Reserva, Unidade, VaoParede, Verga};
use glam::{Mat3, Quat, Vec3};
use madeira::{ConjuntosMadeira, ConjuntosTelhado, Eixo, Madeira, VaoMadeira};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::f32::consts::FRAC_PI_2;

/// Rotação de 90° em Y que leva o eixo X local para +Z.
pub fn rot_y90() -> Quat {
    Quat::from_rotation_y(-FRAC_PI_2)
}

/// Referencial de uma montagem dentro da construção (origem + rotação).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quadro {
    /// Origem.
    pub o: Vec3,
    /// Rotação.
    pub q: Quat,
}

impl Quadro {
    /// Referencial na origem.
    pub fn new(o: Vec3) -> Self {
        Self {
            o,
            q: Quat::IDENTITY,
        }
    }

    /// Ponto local → construção.
    pub fn p(&self, l: Vec3) -> Vec3 {
        self.o + self.q * l
    }

    /// Rotação local → construção.
    pub fn r(&self, l: Quat) -> Quat {
        self.q * l
    }

    /// Referencial deslocado (no espaço local).
    pub fn mais(&self, d: Vec3) -> Self {
        Self {
            o: self.p(d),
            q: self.q,
        }
    }
}

/// Pose atual de uma peça a partir das partículas dela: `repouso` são as posições de repouso
/// (asset transformado pelo spawn) e `agora` as atuais, na mesma ordem. Devolve a translação e
/// a rotação (shape matching, mesmas iterações do solver) que levam o repouso ao atual: o
/// centro visual atual é `t + R × centro_repouso` e a orientação `R × rotacao_repouso`.
pub fn pose_da_peca(repouso: &[Vec3], agora: &[Vec3]) -> (Vec3, Quat) {
    let n = repouso.len().min(agora.len());
    if n == 0 {
        return (Vec3::ZERO, Quat::IDENTITY);
    }
    let c0: Vec3 = repouso[..n].iter().copied().sum::<Vec3>() / n as f32;
    let c1: Vec3 = agora[..n].iter().copied().sum::<Vec3>() / n as f32;
    let mut a = Mat3::ZERO;
    for k in 0..n {
        let p = agora[k] - c1;
        let q = repouso[k] - c0;
        a += Mat3::from_cols(p * q.x, p * q.y, p * q.z);
    }
    let mut r = Quat::IDENTITY;
    for _ in 0..24 {
        let m = Mat3::from_quat(r);
        let num = m.x_axis.cross(a.x_axis) + m.y_axis.cross(a.y_axis) + m.z_axis.cross(a.z_axis);
        let den =
            (m.x_axis.dot(a.x_axis) + m.y_axis.dot(a.y_axis) + m.z_axis.dot(a.z_axis)).abs() + 1e-9;
        let w = num / den;
        let wl = w.length();
        if wl < 1e-7 {
            break;
        }
        r = (Quat::from_axis_angle(w / wl, wl) * r).normalize();
    }
    (c1 - r * c0, r)
}

/// Ajusta a massa das partículas de cada peça rígida para a massa real dela (volume da forma
/// visual × densidade do material), repartida igualmente: a retícula física de peças finas
/// (telha de 1,5 cm numa camada de partículas de 8 cm) pesaria demais, e a de peças maciças
/// (tijolo, bloco) de menos (as esferas ocupam ~52% da célula); lona fica com a massa de 1 mm
/// de tecido na área dela. O combustível acompanha a massa.
/// No modo 2D (`plano = true`, retícula fatiada) as massas do spawn ficam. `escala` é a escala
/// média da transformação do spawn (volume × escala³). Devolve quantas partículas mudaram.
pub fn ajustar_massas(
    asset: &ParticleAsset,
    spawn: &crate::asset::SpawnedAsset,
    sim: &mut sim_core::Sim,
    plano: bool,
    escala: f32,
) -> usize {
    if plano {
        return 0;
    }
    let mut n = 0;
    for v in &asset.pecas {
        if v.fixa || v.particulas.is_empty() {
            continue;
        }
        let ids: Vec<u32> = v
            .particulas
            .iter()
            .filter_map(|&k| spawn.particles.get(k as usize).copied())
            .filter(|&i| sim.particles.is_alive(i))
            .collect();
        let Some(&primeira) = ids.first() else {
            continue;
        };
        let dens = sim
            .materials
            .get(sim.particles.material[primeira as usize])
            .density;
        let alvo = v.forma.volume() * escala.powi(3) * dens;
        if !(alvo > 0.0 && alvo.is_finite()) {
            continue;
        }
        let m = alvo / ids.len() as f32;
        for i in ids {
            let k = i as usize;
            let w = sim.particles.inv_mass[k];
            if w <= 0.0 {
                continue;
            }
            let antiga = 1.0 / w;
            sim.particles.inv_mass[k] = 1.0 / m;
            sim.particles.fuel[k] *= m / antiga;
            n += 1;
        }
    }
    n
}

/// Quanto as ligações de uma construção sofrem para segurar o peso dela, em 1/m: a soma, nos corpos
/// rígidos que ela forma (um se apoia no outro, e os erros se somam), de massa ÷ soma, nas ligações que saem do corpo, de (massa da partícula ligada ×
/// deformação de ruptura × comprimento). Poucos pregos segurando muita madeira dão um valor alto; argamassa
/// na face inteira, um baixo.
///
/// Num subpasso de duração `h` o peso desloca o corpo de `g·h²`, e cada ligação só devolve a parte da
/// partícula dela: a deformação que sobra, relativa à de ruptura, é `g·h²` vezes este valor.
pub fn exigencia(sim: &sim_core::Sim, corpo: sim_core::BodyId) -> f32 {
    let p = &sim.particles;
    let c = &sim.constraints;
    let mut grupo = vec![None::<u32>; p.len()];
    let mut massa: Vec<f32> = Vec::new();
    for x in c.shape.iter().filter(|x| x.body == corpo) {
        let g = massa.len() as u32;
        massa.push(0.0);
        for &i in &x.particles {
            let w = p.inv_mass[i as usize];
            if p.is_alive(i) && w > 0.0 {
                grupo[i as usize] = Some(g);
                massa[g as usize] += 1.0 / w;
            }
        }
    }
    let mut segura = vec![0.0f32; massa.len()];
    let mut pano = false;
    for d in &c.distance {
        if d.broken || p.body[d.a as usize] != corpo && p.body[d.b as usize] != corpo {
            continue;
        }
        let (a, b) = (grupo[d.a as usize], grupo[d.b as usize]);
        if a == b {
            continue;
        }
        // solta e sem grupo rígido: é pano (a estaca fincada também não tem grupo, mas não se move)
        pano |= [(a, d.a), (b, d.b)]
            .iter()
            .any(|(g, i)| g.is_none() && p.inv_mass[*i as usize] > 0.0);
        let folga = if d.break_strain.is_finite() {
            d.break_strain * d.rest
        } else {
            d.rest
        };
        for (g, i) in [(a, d.a), (b, d.b)] {
            if let Some(g) = g {
                segura[g as usize] += folga / p.inv_mass[i as usize].max(1e-9);
            }
        }
    }
    massa
        .iter()
        .zip(&segura)
        // sem ligação para fora, quem segura é o apoio
        .filter(|(_, s)| **s > 0.0)
        .map(|(m, s)| m / s)
        .sum::<f32>()
        .max(if pano { EXIGENCIA_DO_PANO } else { 0.0 })
}

/// Exigência mínima, em 1/m, de quem tem pano amarrado: 8 subpassos num passo de 1/60 s. Num subpasso mais longo, o
/// pano que bate no vento puxa a amarra além da ruptura antes de o solver a corrigir.
const EXIGENCIA_DO_PANO: f32 = 6_500.0;

/// Fração da deformação de ruptura que o peso pode ocupar entre dois subpassos: o que sobra é para
/// aquietar e para as cargas do jogo. Medida nas casas do gerador (`casa_de_pe`).
const CARGA: f32 = 0.28;

/// Subpassos que uma construção com esta [`exigencia`] pede num passo de `dt` segundos.
pub fn subpassos(exigencia: f32, gravidade: f32, dt: f32) -> u32 {
    (dt * (gravidade * exigencia / CARGA).max(0.0).sqrt())
        .ceil()
        .clamp(1.0, 32.0) as u32
}

/// Montagem de uma construção.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Montagem {
    /// Casa de um ou dois andares: de madeira (estrutura pregada, tábuas, piso, telhado de
    /// tábuas; `estilo: "toras"` = casa de toras) ou de alvenaria (`material` pedra/granito =
    /// blocos, tijolo = tijolos; argamassa, verga, telhado de telhas sobre tesouras e ripas).
    #[default]
    #[serde(alias = "casa")]
    Casa,
    /// Ponte: de madeira (longarinas, cavaletes, pranchas pregadas, corrimão) ou de pedra (arco
    /// com argamassa; `estilo: "lajes"` = lajes sobre pilares). `quebrada` = vão no meio.
    #[serde(alias = "ponte")]
    Ponte,
    /// Parede reta de alvenaria (tijolo ou bloco) sobre fundação, com porta e janela.
    #[serde(alias = "parede_alvenaria")]
    ParedeAlvenaria,
    /// Parede reta de madeira (estrutura + tábuas, ou toras com `estilo: "toras"`).
    #[serde(alias = "parede_madeira")]
    ParedeMadeira,
    /// Piso de barrotes e tábuas pregadas sobre fundação.
    #[serde(alias = "piso")]
    Piso,
    /// Telhado de duas águas sobre dois apoios presos.
    #[serde(alias = "telhado")]
    Telhado,
    /// Chaminé de alvenaria (coluna oca em catavento) sobre fundação.
    #[serde(alias = "chamine", alias = "chaminé")]
    Chamine,
    /// Fundação de pedra presa (retângulo).
    #[serde(alias = "fundacao", alias = "fundação")]
    Fundacao,
    /// Barraca de feira: pilares, travessas, bancada e lona amarrada.
    #[serde(alias = "barraca")]
    Barraca,
    /// Tenda: quatro esteios fincados, duas travessas e lona amarrada com corda caindo pelos
    /// lados.
    #[serde(alias = "tenda")]
    Tenda,
    /// Cerca de mourões e réguas pregadas.
    #[serde(alias = "cerca")]
    Cerca,
    /// Lenha empilhada (toras soltas).
    #[serde(alias = "lenha")]
    Lenha,
}

/// Construção parametrizada (gerador `construcao` do `world` e `GeneratorSpec::Construcao`).
///
/// Campos com valor 0 ou texto vazio usam o padrão da montagem.
///
/// ```text
/// Construcao((montagem: Casa, material: "pedra", andares: 2, com_chamine: true, seed: 7))
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConstrucaoSpec {
    /// Versão do formato.
    pub versao: u32,
    /// Montagem.
    pub montagem: Montagem,
    /// Material principal: `madeira`/`pinho`/`carvalho` (madeira), `pedra`/`granito` (blocos),
    /// `tijolo` (tijolos).
    pub material: String,
    /// Madeira das vigas, caibros, ripas e tábuas (padrão `pinho`).
    pub material_madeira: String,
    /// Cobertura: `barro`/`telha` (telhas), `madeira`/`tabuas` (tabuado), `pedra` (lajotas de
    /// pedra); vazio ou `auto` = telhas na alvenaria e tábuas na madeira.
    pub material_telhado: String,
    /// Ligante principal (vazio = argamassa na alvenaria, prego na madeira, cavilha nas toras).
    pub ligante: String,
    /// Comprimento (X), m.
    pub comprimento: f32,
    /// Largura (Z), m.
    pub largura: f32,
    /// Altura (por andar, na casa), m.
    pub altura: f32,
    /// Espessura da parede, m (alvenaria: arredonda para a retícula).
    pub espessura: f32,
    /// Andares (casa, 1 ou 2).
    pub andares: u32,
    /// Chaminé (casa).
    pub com_chamine: bool,
    /// Porta.
    pub porta: bool,
    /// Janelas.
    pub janelas: bool,
    /// Ponte quebrada: vão no meio, peças faltando, destroços no chão.
    pub quebrada: bool,
    /// Corrimão (ponte).
    pub corrimao: bool,
    /// Estilo: `toras` (madeira), `arco`/`lajes` (ponte de pedra), `irregular` (pedra lascada).
    pub estilo: String,
    /// Inclinação do telhado, graus.
    pub inclinacao_graus: f32,
    /// Raio das partículas da madeira, m (0 = 2,5 cm).
    pub raio: f32,
    /// Seed (variação: peças faltando, destroços, aparência). Aceita inteiro negativo (o `seed`
    /// dos prefabs é `i64`), tomado como os mesmos 64 bits.
    #[serde(deserialize_with = "seed_qualquer")]
    pub seed: u64,
    /// Cada peça com o próprio grupo rígido desde o início, em vez do corpo composto (veja o
    /// módulo); exige solver com 16 subpassos × 3 iterações para telhados e paredes altas.
    pub pecas_soltas: bool,
    /// Fatia 2D (o `world` preenche no modo 2D).
    pub plano_z: Option<f32>,
}

impl Default for ConstrucaoSpec {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            montagem: Montagem::Casa,
            material: String::new(),
            material_madeira: String::new(),
            material_telhado: String::new(),
            ligante: String::new(),
            comprimento: 0.0,
            largura: 0.0,
            altura: 0.0,
            espessura: 0.0,
            andares: 1,
            com_chamine: false,
            porta: true,
            janelas: true,
            quebrada: false,
            corrimao: true,
            estilo: String::new(),
            inclinacao_graus: 0.0,
            raio: 0.0,
            seed: 1,
            pecas_soltas: false,
            plano_z: None,
        }
    }
}

/// Seed `u64` vindo de `u64` ou de `i64` (mesmos bits).
fn seed_qualquer<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Seed {
        Sem(u64),
        Com(i64),
    }
    Ok(match Seed::deserialize(d)? {
        Seed::Sem(u) => u,
        Seed::Com(i) => i as u64,
    })
}

/// Classe de material principal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Classe {
    Madeira,
    Tijolo,
    Pedra,
}

fn classe(material: &str) -> Classe {
    let m = materials::strip_mb_prefix(material);
    match m {
        "madeira" | "pinho" | "carvalho" | "cerne" | "tronco" | "casca" => Classe::Madeira,
        "tijolo" | "adobe" | "argila" | "barro" => Classe::Tijolo,
        _ => Classe::Pedra,
    }
}

fn ou<'a>(s: &'a str, padrao: &'a str) -> &'a str {
    if s.is_empty() { padrao } else { s }
}

fn ou_f(v: f32, padrao: f32) -> f32 {
    if v > 0.0 && v.is_finite() { v } else { padrao }
}

impl ConstrucaoSpec {
    /// Construção com uma montagem e o resto padrão.
    pub fn nova(montagem: Montagem) -> Self {
        Self {
            montagem,
            ..Self::default()
        }
    }

    /// Gera o asset (ligantes da biblioteca embutida).
    pub fn build(&self) -> Result<ParticleAsset, GenError> {
        self.montar(None).map(|(a, _)| a)
    }

    /// Gera o asset e as contagens; `registry` dá os ligantes do projeto (sem ele, ou sem o
    /// ligante nele, valem os da biblioteca embutida).
    pub fn montar(
        &self,
        registry: Option<&MaterialRegistry>,
    ) -> Result<(ParticleAsset, EstatisticasConstrucao), GenError> {
        let nome = format!("construcao_{:?}", self.montagem).to_lowercase();
        let mut m = Montador::new(&nome);
        m.plano_z = self.plano_z;
        m.pecas_soltas = self.pecas_soltas;
        let mut rng = DetRng::new(self.seed.max(1));
        match self.montagem {
            Montagem::Casa => self.casa(&mut m, &mut rng),
            Montagem::Ponte => self.ponte(&mut m, &mut rng),
            Montagem::ParedeAlvenaria => self.parede_alvenaria(&mut m),
            Montagem::ParedeMadeira => self.parede_madeira(&mut m),
            Montagem::Piso => self.piso(&mut m),
            Montagem::Telhado => self.telhado(&mut m),
            Montagem::Chamine => self.chamine(&mut m),
            Montagem::Fundacao => self.fundacao(&mut m),
            Montagem::Barraca => self.barraca(&mut m),
            Montagem::Tenda => self.tenda(&mut m),
            Montagem::Cerca => self.cerca(&mut m),
            Montagem::Lenha => self.lenha(&mut m),
        }
        let (asset, st) = m.montar(registry);
        if asset.particles.is_empty() {
            return Err(GenError::InvalidAsset(format!(
                "construção {:?} sem partículas (dimensões pequenas demais?)",
                self.montagem
            )));
        }
        asset.validate()?;
        Ok((asset, st))
    }

    fn madeira(&self) -> Madeira {
        let material = if classe(&self.material) == Classe::Madeira && !self.material.is_empty() {
            ou(&self.material_madeira, &self.material).to_string()
        } else {
            ou(&self.material_madeira, "pinho").to_string()
        };
        Madeira {
            material,
            r: ou_f(self.raio, 0.025).clamp(0.01, 0.1),
        }
    }

    fn unidade(&self, padrao: &str) -> Unidade {
        let mat = ou(&self.material, padrao);
        let mut un = match classe(mat) {
            Classe::Tijolo => Unidade::tijolo(if mat == "adobe" || mat == "argila" {
                "tijolo"
            } else {
                mat
            }),
            _ => Unidade::bloco(if classe(mat) == Classe::Madeira {
                "pedra"
            } else {
                mat
            }),
        };
        if self.espessura > 0.0 {
            let cols = peca::n_para(self.espessura, un.r).max(1);
            un = un.com_espessura(cols);
        }
        un.irregular = self.estilo == "irregular";
        un
    }

    fn ligante_alvenaria(&self) -> String {
        ou(&self.ligante, "argamassa").to_string()
    }

    fn ligante_madeira(&self) -> String {
        ou(&self.ligante, "prego").to_string()
    }

    fn inclinacao(&self) -> f32 {
        ou_f(self.inclinacao_graus, 30.0).to_radians()
    }

    /// Cobertura: `Some((material, r))` = telhas; `None` = tábuas.
    fn cobertura(&self, padrao_telhas: bool) -> Option<(String, f32)> {
        match self.material_telhado.as_str() {
            "" | "auto" => padrao_telhas.then(|| ("telha".to_string(), 0.04)),
            "barro" | "telha" | "ceramica" | "cerâmica" => Some(("telha".to_string(), 0.04)),
            "pedra" | "ardosia" | "ardósia" | "granito" => Some(("pedra".to_string(), 0.04)),
            _ => None,
        }
    }

    // ------------------------------------------------------------------------------- casa

    fn casa(&self, m: &mut Montador, rng: &mut DetRng) {
        match (classe(ou(&self.material, "madeira")), self.estilo.as_str()) {
            (Classe::Madeira, "toras") => self.casa_toras(m),
            (Classe::Madeira, _) => self.casa_madeira(m),
            _ => self.casa_alvenaria(m, rng),
        }
    }

    fn casa_alvenaria(&self, m: &mut Montador, _rng: &mut DetRng) {
        let un = self.unidade("pedra");
        let s = un.passo();
        let lig = self.ligante_alvenaria();
        let (nl, nd) = (un.n[0], un.n[2]);
        let nx = peca::n_para(ou_f(self.comprimento, 4.4), un.r).max(3 * nl);
        let nz = peca::n_para(ou_f(self.largura, 4.0), un.r).max(3 * nl);
        let q = Quadro::new(Vec3::new(
            -(nx as f32) * s * 0.5,
            0.0,
            -(nz as f32) * s * 0.5,
        ));
        let (cf, ce, cj, cb, cch) = (
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
        );
        // as quatro paredes (cantos amarrados) formam um corpo composto só, chumbado na fundação:
        // um golpe se espalha pela massa do anel inteiro e só racha (fratura local) onde bateu.
        // Frechal (telhado), barrotes e chaminé são corpos separados: o frechal é aparafusado no
        // alto das paredes (chumbadores), para o telhado não ser arrastado por um pedaço de
        // parede que cai.
        let cw = [
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
        ];
        let junta = || UsoLigante::Junta(lig.clone());
        for (i, &a) in cw.iter().enumerate() {
            m.regra(a, a, junta());
            m.regra(a, cf, junta());
            m.regra(a, ce, UsoLigante::Pontos("parafuso".into(), 2));
            m.regra_separada(a, cj, junta());
            m.regra_separada(a, cch, junta());
            for &b in &cw[i + 1..] {
                m.regra(a, b, junta());
            }
        }
        m.regra(cj, cb, UsoLigante::Pontos("prego".into(), 2));
        m.regra(cch, cch, junta());
        m.regra(cch, cf, junta());
        // fundação de pedra presa (1 fiada visível acima do chão)
        let hf = un.altura().max(0.15);
        let pedra_fund = if classe(&un.material) == Classe::Pedra {
            un.material.clone()
        } else {
            "pedra".to_string()
        };
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, 0, hf, &un, &pedra_fund, cf);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, nz - nd, hf, &un, &pedra_fund, cf);
        alvenaria::fundacao_trecho(m, &q, true, nd, nz - nd, 0, hf, &un, &pedra_fund, cf);
        alvenaria::fundacao_trecho(m, &q, true, nd, nz - nd, nx - nd, hf, &un, &pedra_fund, cf);
        // meio-fio dos dois lados da primeira fiada (menos na porta): a parede fica embutida e
        // um golpe não a faz escorregar para fora da fundação
        let porta_cols: Vec<(u32, u32)> = if self.porta {
            let w = peca::n_para(1.0, un.r);
            let a = (nx.saturating_sub(w)) / 2;
            vec![(a, a + w)]
        } else {
            Vec::new()
        };
        let (nxi, nzi, ndi) = (nx as i64, nz as i64, nd as i64);
        // a chaminé fica encostada na empena x = 0: o meio-fio de fora não passa por baixo dela
        let chamine_cols: Vec<(u32, u32)> = if self.com_chamine {
            let lado = nl + nd;
            let a = (nz.saturating_sub(lado)) / 2;
            vec![(a, a + lado)]
        } else {
            Vec::new()
        };
        for (z_eixo, c0, c1, p, pular) in [
            (false, -1, nxi + 1, -1, porta_cols.as_slice()),
            (false, ndi, nxi - ndi, ndi, porta_cols.as_slice()),
            (false, -1, nxi + 1, nzi, &[][..]),
            (false, ndi, nxi - ndi, nzi - ndi - 1, &[][..]),
            (true, 0, nzi, -1, chamine_cols.as_slice()),
            (true, ndi + 1, nzi - ndi - 1, ndi, &[][..]),
            (true, 0, nzi, nxi, &[][..]),
            (true, ndi + 1, nzi - ndi - 1, nxi - ndi - 1, &[][..]),
        ] {
            alvenaria::meio_fio(m, &q, z_eixo, c0, c1, p, hf, &un, &pedra_fund, pular, cf);
        }
        let verga = Verga {
            material: if un.tipo == TipoPeca::Tijolo {
                self.madeira().material
            } else {
                un.material.clone()
            },
            tipo: if un.tipo == TipoPeca::Tijolo {
                TipoPeca::Viga
            } else {
                TipoPeca::BlocoPedra
            },
        };
        let hu = un.altura();
        let fiadas_andar = ((ou_f(self.altura, 2.6) / hu).round() as u32).max(6);
        let fiada = |h: f32| ((h / hu).round() as u32).max(1);
        let centro_vao = |n: u32, largura: u32| -> (u32, u32) {
            let a = (n.saturating_sub(largura)) / 2;
            (a, a + largura)
        };
        let andares = self.andares.clamp(1, 2);
        let mut y = hf;
        let mut f0 = 0u32;
        // vãos de cada parede em m ao longo dela (as divisas dos painéis não cortam vãos)
        let mut vaos_m: [Vec<(f32, f32)>; 4] = Default::default();
        for andar in 0..andares {
            let mut vaos: [Vec<VaoParede>; 4] = Default::default();
            let base = f0;
            if andar == 0 && self.porta {
                let (a, b) = centro_vao(nx, peca::n_para(1.0, un.r));
                vaos[0].push(VaoParede {
                    c0: a,
                    c1: b,
                    f0: base,
                    f1: base + fiada(2.0),
                    verga: true,
                });
            }
            if self.janelas {
                let (j0, j1) = (base + fiada(0.9), base + fiada(1.8));
                let lj = peca::n_para(0.8, un.r);
                for (k, n) in [(1usize, nx), (2, nz), (3, nz)] {
                    let (a, b) = centro_vao(n, lj);
                    vaos[k].push(VaoParede {
                        c0: a,
                        c1: b,
                        f0: j0,
                        f1: j1,
                        verga: true,
                    });
                }
                if andar > 0 {
                    let (a, b) = centro_vao(nx, lj);
                    vaos[0].push(VaoParede {
                        c0: a,
                        c1: b,
                        f0: j0,
                        f1: j1,
                        verga: true,
                    });
                }
            }
            for (k, vs) in vaos.iter().enumerate() {
                for v in vs {
                    vaos_m[k].push((v.c0 as f32 * s, v.c1 as f32 * s));
                }
            }
            let bolsoes: [Vec<Reserva>; 4] = Default::default();
            alvenaria::anel(
                m,
                &q,
                nx,
                nz,
                f0..f0 + fiadas_andar,
                y,
                &un,
                &vaos,
                &bolsoes,
                &verga,
                cw,
            );
            y += fiadas_andar as f32 * hu;
            f0 += fiadas_andar;
            if andar + 1 < andares {
                // barrotes embutidos (bolsões nas paredes de frente e fundo) + tabuado
                let jc = fiada(0.15).max(1);
                let jw = 2u32;
                let mut bolsoes: [Vec<Reserva>; 4] = Default::default();
                let mut xs = Vec::new();
                let qtd = (((nx - 2 * nd) as f32 * s / 0.6).round() as u32).max(2);
                for k in 0..qtd {
                    let c = nd + 1 + (nx - 2 * nd - 2 - jw) * k / (qtd - 1);
                    xs.push(c);
                    bolsoes[0].push(Reserva::Vao(c, c + jw));
                    bolsoes[1].push(Reserva::Vao(c, c + jw));
                }
                let vaos: [Vec<VaoParede>; 4] = Default::default();
                alvenaria::anel(
                    m,
                    &q,
                    nx,
                    nz,
                    f0..f0 + jc,
                    y,
                    &un,
                    &vaos,
                    &bolsoes,
                    &verga,
                    cw,
                );
                let mad = Madeira {
                    material: self.madeira().material,
                    r: un.r,
                };
                for c in xs {
                    madeira::linear(
                        m,
                        &q,
                        TipoPeca::Viga,
                        &mad.material,
                        un.r,
                        Vec3::new(
                            madeira::meio(c as i64, jw, s),
                            y + jc as f32 * hu * 0.5,
                            nz as f32 * s * 0.5,
                        ),
                        Eixo::Z,
                        nz,
                        [jc * un.n[1], jw],
                        [jc as f32 * hu - 0.01, 0.10],
                        cj,
                    );
                }
                let y_tab = y + jc as f32 * hu;
                tabuado(m, &q, nd, nx - nd, nd, nz - nd, y_tab, &mad, cb);
                y += jc as f32 * hu;
                f0 += jc;
            }
        }
        let _ = &vaos_m;
        // frechais de madeira no topo das paredes de frente e fundo
        let mad_estrutura = Madeira {
            material: self.madeira().material,
            r: un.r,
        };
        for p0 in [0, nz - nd] {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad_estrutura.material,
                un.r,
                Vec3::new(nx as f32 * s * 0.5, y + s, madeira::meio(p0 as i64, nd, s)),
                Eixo::X,
                nx,
                [2, nd],
                [2.0 * s - 0.01, nd as f32 * s - 0.01],
                ce,
            );
        }
        let y_apoio = y + 2.0 * s;
        let z_apoio = [nd as f32 * s * 0.5, (nz as f32 - nd as f32 * 0.5) * s];
        let ct = self.telhado_em(
            m,
            &q,
            nx as f32 * s,
            z_apoio,
            y_apoio,
            ce,
            self.cobertura(true),
            false,
        );
        if self.com_chamine {
            // chaminé encostada na empena x = 0, do chão até acima da cumeeira
            let lado = nl + nd;
            let meio_z = (nz.saturating_sub(lado)) / 2;
            let qc = q.mais(Vec3::new(-(lado as f32) * s, 0.0, 0.0));
            for k in 0..lado.div_ceil(nd) {
                let p0 = meio_z + (k * nd).min(lado - nd);
                alvenaria::fundacao_trecho(m, &qc, false, 0, lado, p0, hf, &un, &pedra_fund, cf);
            }
            let topo = ct + 0.6;
            let fiadas = (((topo - hf) / hu).ceil() as u32).max(4);
            alvenaria::chamine(m, &qc, 0, meio_z, fiadas, hf, &un, cch);
        }
    }

    /// Telhado sobre dois apoios (devolve a altura do topo). As tesouras ficam em múltiplos do
    /// passo da madeira, para as partículas das pernas caírem na retícula das ripas e tábuas.
    #[allow(clippy::too_many_arguments)]
    fn telhado_em(
        &self,
        m: &mut Montador,
        q: &Quadro,
        lx: f32,
        z_apoio: [f32; 2],
        y_apoio: f32,
        conj_apoio: u32,
        cobertura: Option<(String, f32)>,
        separar_apoio: bool,
    ) -> f32 {
        let mad = self.madeira();
        let cj = ConjuntosTelhado {
            estrutura: m.novo_conjunto(),
            ripas: m.novo_conjunto(),
            cobertura: m.novo_conjunto(),
        };
        let prego = |n| UsoLigante::Pontos("prego".into(), n);
        m.regra(cj.estrutura, cj.estrutura, prego(2));
        if separar_apoio {
            m.regra_separada(cj.estrutura, conj_apoio, prego(2));
        } else {
            m.regra(cj.estrutura, conj_apoio, prego(2));
        }
        m.regra(cj.ripas, cj.estrutura, prego(2));
        match &cobertura {
            // telha: duas garras/pregos em cada ripa em que apoia
            Some(_) => m.regra(cj.cobertura, cj.ripas, prego(2)),
            None => m.regra(cj.cobertura, cj.estrutura, prego(2)),
        }
        let th = self.inclinacao();
        // tesouras a cada ~1 m, nos centros da retícula do apoio, longe das pontas
        let n = ((lx / 1.0).ceil() as u32).max(1) + 1;
        let margem = 2.0 * mad.s();
        let mut xs: Vec<f32> = (0..n)
            .map(|k| {
                let x = margem + (lx - 2.0 * margem) * k as f32 / (n - 1) as f32;
                let sm = mad.s();
                ((x / sm).round() * sm).clamp(margem, lx - margem)
            })
            .collect();
        xs.dedup_by(|a, b| (*a - *b).abs() < 2.0 * mad.s());
        madeira::telhado(
            m,
            q,
            lx,
            z_apoio,
            y_apoio,
            0.3,
            th,
            &mad,
            cobertura.as_ref().map(|(n, r)| (n.as_str(), *r)),
            Some(xs),
            cj,
        )
    }

    fn casa_madeira(&self, m: &mut Montador) {
        let mad = self.madeira();
        let s = mad.s();
        let nx = peca::n_para(ou_f(self.comprimento, 4.4), mad.r).max(24);
        let nz = peca::n_para(ou_f(self.largura, 4.0), mad.r).max(24);
        let q = Quadro::new(Vec3::new(
            -(nx as f32) * s * 0.5,
            0.0,
            -(nz as f32) * s * 0.5,
        ));
        let prego = |n| UsoLigante::Pontos(self.ligante_madeira(), n);
        let (cf, cbar, cpiso) = (m.novo_conjunto(), m.novo_conjunto(), m.novo_conjunto());
        let cj = ConjuntosMadeira {
            estrutura: m.novo_conjunto(),
            tabuas: m.novo_conjunto(),
        };
        m.regra(cbar, cf, UsoLigante::Pontos("parafuso".into(), 2));
        m.regra(cpiso, cbar, prego(2));
        m.regra_separada(cj.estrutura, cpiso, prego(2));
        m.regra(cj.estrutura, cj.estrutura, prego(2));
        m.regra(cj.tabuas, cj.estrutura, prego(2));
        // fundação: faixas de pedra presas na frente e no fundo (apoio dos barrotes)
        let un_f = Unidade {
            r: mad.r,
            n: [8, 1, 4],
            ..Unidade::bloco("pedra")
        };
        let hf = 0.2;
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, 0, hf, &un_f, "pedra", cf);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, nz - 4, hf, &un_f, "pedra", cf);
        let sobre_a_fundacao = m.pecas().len();
        // piso: barrotes de frente a fundo + tabuado
        let y_piso = madeira::piso(
            m,
            &q,
            0.0,
            nx as f32 * s,
            nz as f32 * s,
            [0.0, nz as f32 * s],
            hf,
            &mad,
            cbar,
            cpiso,
        );
        let sobre_o_piso = m.pecas().len();
        let h = peca::n_para(ou_f(self.altura, 2.6), mad.r).max(24);
        let andares = self.andares.clamp(1, 2);
        let mut y0 = y_piso;
        let mut frechais = (0, 0);
        for andar in 0..andares {
            let mut vaos: [Vec<VaoMadeira>; 4] = Default::default();
            let centro = |n: u32, l: u32| {
                let a = (n.saturating_sub(l)) / 2;
                (a, a + l)
            };
            if andar == 0 && self.porta {
                let (a, b) = centro(nx, peca::n_para(0.9, mad.r));
                vaos[0].push(VaoMadeira {
                    c0: a,
                    c1: b,
                    y0: 0.0,
                    y1: 2.0,
                });
            }
            if self.janelas {
                let lj = peca::n_para(0.8, mad.r);
                for (k, n) in [(1usize, nx), (2, nz), (3, nz)] {
                    let (a, b) = centro(n, lj);
                    vaos[k].push(VaoMadeira {
                        c0: a,
                        c1: b,
                        y0: 0.9,
                        y1: 1.8,
                    });
                }
                if andar > 0 {
                    let (a, b) = centro(nx, lj);
                    vaos[0].push(VaoMadeira {
                        c0: a,
                        c1: b,
                        y0: 0.9,
                        y1: 1.8,
                    });
                }
            }
            frechais = madeira::anel_tabuas(m, &q, nx, nz, y0, h, &mad, &vaos, cj);
            y0 += h as f32 * s;
            if andar + 1 < andares {
                // vigamento pregado nos frechais; as paredes de cima pregam nele, na prumada das de
                // baixo, e as tábuas do piso só carregam o que anda em cima
                let (cb2, cp2) = (m.novo_conjunto(), m.novo_conjunto());
                m.regra(cb2, cj.estrutura, prego(2));
                m.regra(cb2, cb2, prego(2));
                m.regra(cp2, cb2, prego(2));
                y0 = madeira::vigamento(m, &q, nx, nz, y0, &mad, cb2, cp2);
            }
        }
        let _ = frechais;
        let z_apoio = [s, (nz as f32 - 1.0) * s];
        let ct = self.telhado_em(
            m,
            &q,
            nx as f32 * s,
            z_apoio,
            y0,
            cj.estrutura,
            self.cobertura(false),
            false,
        );
        // nasce apoiada: as paredes no piso, e tudo na fundação
        m.descer_ate_encostar(sobre_o_piso, mad.r);
        m.descer_ate_encostar(sobre_a_fundacao, mad.r);
        if self.com_chamine {
            self.chamine_solta(
                m,
                &q.mais(Vec3::new(-0.75, 0.0, nz as f32 * s * 0.5 - 0.3)),
                ct,
            );
        }
    }

    fn casa_toras(&self, m: &mut Montador) {
        let mad = Madeira {
            r: ou_f(self.raio, 0.05),
            ..self.madeira()
        };
        let lx = ou_f(self.comprimento, 4.4);
        let lz = ou_f(self.largura, 4.0);
        let d = 4.0 * mad.r;
        let q = Quadro::new(Vec3::new(-lx * 0.5, 0.0, -lz * 0.5));
        let (cf, ct) = (m.novo_conjunto(), m.novo_conjunto());
        let lig = ou(&self.ligante, "cavilha").to_string();
        m.regra(ct, ct, UsoLigante::Pontos(lig.clone(), 2));
        m.regra(ct, cf, UsoLigante::Pontos("parafuso".into(), 2));
        // soleiras de pedra presas sob as toras de frente e fundo
        let un_f = Unidade {
            r: mad.r,
            n: [8, 1, 2],
            ..Unidade::bloco("pedra")
        };
        let hf = 0.2;
        let nxf = peca::n_para(lx + 0.4, mad.r);
        for z in [0.0f32, lz] {
            let qf = q.mais(Vec3::new(-0.2, 0.0, z - mad.r * 2.0));
            alvenaria::fundacao_trecho(m, &qf, false, 0, nxf, 0, hf, &un_f, "pedra", cf);
        }
        let fiadas = ((ou_f(self.altura, 2.4) / d).round() as u32).max(4);
        let porta = self.porta.then_some((lx * 0.5 - 0.45, lx * 0.5 + 0.45));
        madeira::anel_toras(m, &q, lx, lz, d, fiadas, hf, &mad, porta, ct);
        let y_topo = hf + fiadas as f32 * d + d * 0.5;
        let _ = self.telhado_em(
            m,
            &q,
            lx,
            [0.0, lz],
            y_topo,
            ct,
            self.cobertura(false),
            false,
        );
    }

    fn chamine_solta(&self, m: &mut Montador, q: &Quadro, topo: f32) {
        let un = Unidade::bloco("pedra");
        let (cf, cc) = (m.novo_conjunto(), m.novo_conjunto());
        let lig = self.ligante_alvenaria();
        m.regra(cc, cc, UsoLigante::Junta(lig.clone()));
        m.regra(cc, cf, UsoLigante::Junta(lig));
        let lado = un.n[0] + un.n[2];
        let hf = un.altura();
        for k in 0..lado.div_ceil(un.n[2]) {
            let p0 = (k * un.n[2]).min(lado - un.n[2]);
            alvenaria::fundacao_trecho(m, q, false, 0, lado, p0, hf, &un, "pedra", cf);
        }
        let fiadas = (((topo - hf) / un.altura()).ceil() as u32).max(4);
        alvenaria::chamine(m, q, 0, 0, fiadas, hf, &un, cc);
    }

    // ------------------------------------------------------------------------------ ponte

    fn ponte(&self, m: &mut Montador, rng: &mut DetRng) {
        match (classe(ou(&self.material, "madeira")), self.estilo.as_str()) {
            (Classe::Madeira, _) => self.ponte_madeira(m, rng),
            (_, "lajes") => self.ponte_lajes(m, rng),
            _ => self.ponte_arco(m, rng),
        }
    }

    fn ponte_madeira(&self, m: &mut Montador, rng: &mut DetRng) {
        let vao = ou_f(self.comprimento, 8.0);
        let larg = ou_f(self.largura, 2.0);
        let altura = ou_f(self.altura, 2.1);
        let rb = 0.05; // longarinas e pranchas
        let sb = 2.0 * rb;
        let mad_b = Madeira {
            material: self.madeira().material,
            r: rb,
        };
        let mad = self.madeira();
        let (cenc, ccav, clong, cpr, ccor, cfix) = (
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
            m.novo_conjunto(),
        );
        let parafuso = |n| UsoLigante::Pontos("parafuso".into(), n);
        let prego = |n| UsoLigante::Pontos(self.ligante_madeira(), n);
        m.regra(clong, cenc, parafuso(2));
        m.regra(clong, ccav, parafuso(2));
        m.regra(ccav, ccav, prego(2));
        m.regra(ccav, cfix, UsoLigante::Junta("cimento".into()));
        m.regra(cpr, clong, prego(2));
        m.regra(ccor, cpr, prego(2));
        m.regra(ccor, ccor, prego(2));
        let q = Quadro::new(Vec3::ZERO);
        // topo das pranchas em `altura`; longarinas (20 cm) logo abaixo
        let y_prancha = altura - rb;
        let y_long = y_prancha - rb - 2.0 * rb;
        let y_apoio = y_long - 2.0 * rb;
        // encontros de pedra presos nas duas pontas (1 m de comprimento)
        let nzl = peca::n_para(larg, rb);
        for lado in [-1.0f32, 1.0] {
            let c = Vec3::new(lado * (vao * 0.5 + 0.5), y_apoio - rb, 0.0);
            let mut p = Peca::caixa(
                TipoPeca::BlocoPedra,
                "pedra",
                q.p(c),
                Quat::IDENTITY,
                Vec3::new(1.0, y_apoio, larg + 0.2),
                rb,
                [10, 1, nzl],
                cenc,
            );
            p.fixa = true;
            p.desloc_visual = Vec3::new(0.0, rb - y_apoio * 0.5, 0.0);
            m.add(p);
        }
        // cavaletes a cada terço (vãos > 5 m): dois esteios + travessa de cabeça
        let mut apoios_x = vec![-vao * 0.5, vao * 0.5];
        if vao > 5.0 {
            for k in [-1.0f32, 1.0] {
                apoios_x.push(k * vao / 6.0);
            }
        }
        apoios_x.sort_by(f32::total_cmp);
        for &xa in apoios_x.iter().filter(|x| x.abs() < vao * 0.5 - 0.01) {
            // esteio do pé da sapata até a cabeça (1 coluna abaixo do apoio)
            let n_est = (((y_apoio - sb) / sb).floor() as u32).max(2);
            let y_base = y_apoio - sb - n_est as f32 * sb;
            for zl in [-1.0f32, 0.0, 1.0] {
                let z = zl * (larg * 0.5 - 2.0 * rb);
                let mut sap = Peca::caixa(
                    TipoPeca::BlocoPedra,
                    "pedra",
                    q.p(Vec3::new(xa, y_base - rb, z)),
                    Quat::IDENTITY,
                    Vec3::new(0.4, 0.3, 0.4),
                    rb,
                    [2, 1, 2],
                    cfix,
                );
                sap.fixa = true;
                sap.desloc_visual = Vec3::new(0.0, rb - 0.5 * (y_base + 0.3), 0.0);
                if let FormaPeca::Caixa { meia } = &mut sap.forma {
                    meia.y = 0.5 * (y_base + 0.3);
                }
                m.add(sap);
                madeira::linear(
                    m,
                    &q,
                    TipoPeca::Pilar,
                    &mad_b.material,
                    rb,
                    Vec3::new(xa, y_base + n_est as f32 * sb * 0.5, z),
                    Eixo::Y,
                    n_est,
                    [2, 2],
                    [0.2, 0.2],
                    ccav,
                );
            }
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad_b.material,
                rb,
                Vec3::new(xa, y_apoio - rb, 0.0),
                Eixo::Z,
                nzl,
                [1, 2],
                [0.1, 0.2],
                ccav,
            );
        }
        // longarinas por trecho entre apoios
        let zs = [-(larg * 0.5 - 0.15), 0.0, larg * 0.5 - 0.15];
        let meio_quebrado = |x0: f32, x1: f32| self.quebrada && x0 < 0.0 && x1 > 0.0;
        for w in apoios_x.windows(2) {
            let (x0, x1) = (w[0], w[1]);
            if meio_quebrado(x0, x1) {
                continue;
            }
            // nas pontas passa 40 cm por cima do encontro; nos cavaletes, os trechos vizinhos se
            // encontram no meio da travessa (sem sobrepor)
            let ext0 = if x0 <= -vao * 0.5 + 0.01 { 0.4 } else { 0.0 };
            let ext1 = if x1 >= vao * 0.5 - 0.01 { 0.4 } else { 0.0 };
            let (a, b) = (x0 - ext0, x1 + ext1);
            let n = (((b - a) / sb).floor() as u32).max(2);
            for &z in &zs {
                madeira::linear(
                    m,
                    &q,
                    TipoPeca::Viga,
                    &mad_b.material,
                    rb,
                    Vec3::new((a + b) * 0.5, y_long, z),
                    Eixo::X,
                    n,
                    [2, 1],
                    [0.2, 0.1],
                    clong,
                );
            }
        }
        // pranchas atravessadas de 20 cm, pregadas nas longarinas
        let x_ini = -vao * 0.5 - 0.4;
        let x_fim = vao * 0.5 + 0.4;
        let n_pr = ((x_fim - x_ini) / (2.0 * sb)).floor() as u32;
        let corte = (-vao / 6.0, vao / 6.0);
        let faltando = |rng: &mut DetRng| self.quebrada && rng.next_f32() < 0.12;
        let mut destrocos = 0;
        for k in 0..n_pr {
            let x = x_ini + (k as f32 + 0.5) * 2.0 * sb;
            let no_vao = self.quebrada && x > corte.0 - 0.05 && x < corte.1 + 0.05;
            if no_vao || faltando(rng) {
                if destrocos < 3 && no_vao && rng.next_f32() < 0.5 {
                    // prancha caída no chão
                    destrocos += 1;
                    let ang = rng.range_f32(-0.8, 0.8);
                    let p = Peca::caixa(
                        TipoPeca::Prancha,
                        &mad_b.material,
                        Vec3::new(x + rng.range_f32(-0.5, 0.5), rb, rng.range_f32(-0.4, 0.4)),
                        Quat::from_rotation_y(ang),
                        Vec3::new(2.0 * sb - 0.01, 0.05, nzl as f32 * sb - 0.01),
                        rb,
                        [2, 1, nzl],
                        m.novo_conjunto(),
                    )
                    .assentar_visual_embaixo();
                    let i = m.add(p);
                    m.assentar(i, Vec3::Y, 0.25 * rb, 1.0);
                }
                continue;
            }
            let p = Peca::caixa(
                TipoPeca::Prancha,
                &mad_b.material,
                Vec3::new(x, y_prancha, 0.0),
                Quat::IDENTITY,
                Vec3::new(2.0 * sb - 0.01, 0.05, nzl as f32 * sb - 0.01),
                rb,
                [2, 1, nzl],
                cpr,
            )
            .assentar_visual_embaixo();
            m.add(p);
        }
        // corrimão: esteios em cima das pranchas das bordas + guarda-corpo
        if self.corrimao {
            let s = mad.s();
            let h = peca::n_para(1.0, mad.r);
            for zl in [-1.0f32, 1.0] {
                let z = zl * (nzl as f32 * sb * 0.5 - s);
                let trechos: Vec<(f32, f32)> = if self.quebrada {
                    vec![(x_ini + 0.2, corte.0 - 0.3), (corte.1 + 0.3, x_fim - 0.2)]
                } else {
                    vec![(x_ini + 0.2, x_fim - 0.2)]
                };
                for (a, b) in trechos {
                    if b - a < 0.6 {
                        continue;
                    }
                    let n_est = (((b - a) / 1.5).ceil() as u32).max(1) + 1;
                    for k in 0..n_est {
                        let x = a + (b - a) * k as f32 / (n_est - 1) as f32;
                        // esteio no centro de uma prancha
                        let kx = ((x - x_ini) / (2.0 * sb)).floor();
                        let x = x_ini + (kx + 0.5) * 2.0 * sb;
                        let i = madeira::linear(
                            m,
                            &q,
                            TipoPeca::Pilar,
                            &mad.material,
                            mad.r,
                            Vec3::new(x, altura + h as f32 * s * 0.5, z),
                            Eixo::Y,
                            h,
                            [2, 2],
                            [0.1, 0.1],
                            ccor,
                        );
                        m.assentar(i, Vec3::Y, 0.25 * mad.r, 0.3);
                    }
                    let n = peca::n_para(b - a + 0.2, mad.r);
                    let i = madeira::linear(
                        m,
                        &q,
                        TipoPeca::Viga,
                        &mad.material,
                        mad.r,
                        Vec3::new((a + b) * 0.5, altura + h as f32 * s, z),
                        Eixo::X,
                        n,
                        [1, 2],
                        [0.05, 0.1],
                        ccor,
                    );
                    m.assentar(i, Vec3::Y, 0.25 * mad.r, 0.5);
                }
            }
        }
    }

    fn ponte_arco(&self, m: &mut Montador, _rng: &mut DetRng) {
        let vao = ou_f(self.comprimento, 8.0);
        let larg = ou_f(self.largura, 2.0);
        let altura = ou_f(self.altura, 2.1);
        let un = self.unidade("pedra");
        let lig = self.ligante_alvenaria();
        let (ca, cp) = (m.novo_conjunto(), m.novo_conjunto());
        m.regra(ca, ca, UsoLigante::Junta(lig.clone()));
        m.regra(cp, ca, UsoLigante::Junta(lig.clone()));
        m.regra(cp, cp, UsoLigante::Junta(lig));
        let esp = un.altura();
        let flecha = (vao * 0.25).min(altura - esp - 0.2).max(0.3);
        let y0 = (altura - flecha - esp).max(0.0);
        let q = Quadro::new(Vec3::ZERO);
        let aduelas = alvenaria::arco(m, &q, vao, flecha, larg, y0, &un, ca);
        let n = aduelas.len();
        // nascentes presas (pedras de encontro); na quebrada, também as vizinhas
        let presas = if self.quebrada { 3 } else { 1 };
        for (k, &i) in aduelas.iter().enumerate() {
            if (k < presas || k + presas >= n)
                && let Some(p) = m.peca_mut(i)
            {
                p.fixa = true;
            }
        }
        // guarda-corpo: um bloco por aduela em cada borda
        let s = un.passo();
        let nzl = peca::n_para(larg, un.r).max(4);
        for &i in &aduelas.clone() {
            let (c, rot) = {
                let p = &m.pecas()[i];
                (p.centro, p.rotacao)
            };
            let nl = m.pecas()[i].n[0];
            let normal = rot * Vec3::Y;
            for zl in [-1.0f32, 1.0] {
                let z = zl * (nzl as f32 * s * 0.5 - s);
                let cc = c + normal * (0.5 * esp) + Vec3::new(0.0, 0.0, z);
                let j = alvenaria::bloco(
                    m,
                    TipoPeca::BlocoPedra,
                    &un.material,
                    cc,
                    rot,
                    [nl, 2, 2],
                    un.r,
                    un.junta,
                    cp,
                );
                m.assentar(j, normal, 0.2 * un.r, 0.4);
            }
        }
        if self.quebrada {
            // fecho caído: tira o terço do meio do arco e o guarda-corpo em cima
            let (a, b) = (n as f32 * 0.35, n as f32 * 0.65);
            let meio: Vec<usize> = aduelas
                .iter()
                .enumerate()
                .filter(|(k, _)| (*k as f32) >= a && (*k as f32) < b)
                .map(|(_, &i)| i)
                .collect();
            let xs: Vec<f32> = meio.iter().map(|&i| m.pecas()[i].centro.x).collect();
            let (xmin, xmax) = (
                xs.iter().copied().fold(f32::INFINITY, f32::min) - 0.15,
                xs.iter().copied().fold(f32::NEG_INFINITY, f32::max) + 0.15,
            );
            m.remover(|_, p| p.centro.x > xmin && p.centro.x < xmax && p.centro.y > y0);
        }
    }

    fn ponte_lajes(&self, m: &mut Montador, rng: &mut DetRng) {
        let vao = ou_f(self.comprimento, 8.0);
        let larg = ou_f(self.largura, 1.6);
        let altura = ou_f(self.altura, 1.2);
        let un = self.unidade("pedra");
        let s = un.passo();
        let (cpil, cf) = (m.novo_conjunto(), m.novo_conjunto());
        let lig = self.ligante_alvenaria();
        m.regra(cpil, cpil, UsoLigante::Junta(lig.clone()));
        m.regra(cpil, cf, UsoLigante::Junta(lig));
        let q = Quadro::new(Vec3::ZERO);
        let n_vaos = ((vao / 2.0).round() as u32).max(2);
        let passo = vao / n_vaos as f32;
        let nzl = peca::n_para(larg, un.r).max(4);
        let laje_n = [((passo / s).floor() as u32).max(2), 2, nzl];
        let y_laje = altura - un.r * 2.0;
        let nfi = (((y_laje - un.r * 2.0) / un.altura()).round() as u32).max(1);
        for k in 0..=n_vaos {
            let x = -vao * 0.5 + k as f32 * passo;
            // pilar: fundação presa + fiadas de blocos 40 × 40
            let mut f = Peca::caixa(
                TipoPeca::BlocoPedra,
                &un.material,
                q.p(Vec3::new(x, -un.r, 0.0)),
                Quat::IDENTITY,
                Vec3::new(0.5, 0.3, larg * 0.6),
                un.r,
                [4, 1, nzl / 2],
                cf,
            );
            f.fixa = true;
            f.desloc_visual = Vec3::new(0.0, un.r - 0.15, 0.0);
            m.add(f);
            for j in 0..nfi {
                let y = (j as f32 + 0.5) * un.altura();
                alvenaria::bloco(
                    m,
                    TipoPeca::BlocoPedra,
                    &un.material,
                    Vec3::new(x, y, 0.0),
                    if j % 2 == 0 {
                        Quat::IDENTITY
                    } else {
                        rot_y90()
                    },
                    [4, un.n[1], 4],
                    un.r,
                    un.junta,
                    cpil,
                );
            }
        }
        let y_topo_pilar = nfi as f32 * un.altura();
        for k in 0..n_vaos {
            let x = -vao * 0.5 + (k as f32 + 0.5) * passo;
            if self.quebrada && (k == n_vaos / 2 || rng.next_f32() < 0.1) {
                continue;
            }
            let solta = m.novo_conjunto();
            let i = alvenaria::bloco(
                m,
                TipoPeca::BlocoPedra,
                &un.material,
                Vec3::new(x, y_topo_pilar + laje_n[1] as f32 * s * 0.5, 0.0),
                Quat::IDENTITY,
                laje_n,
                un.r,
                un.junta,
                solta,
            );
            m.assentar(i, Vec3::Y, 0.25 * un.r, 0.3);
        }
    }

    // --------------------------------------------------------------- montagens avulsas

    fn parede_alvenaria(&self, m: &mut Montador) {
        let un = self.unidade("tijolo");
        let s = un.passo();
        let lig = self.ligante_alvenaria();
        let (cf, cw) = (m.novo_conjunto(), m.novo_conjunto());
        m.regra(cw, cw, UsoLigante::Junta(lig.clone()));
        m.regra(cw, cf, UsoLigante::Junta(lig));
        let nx = peca::n_para(ou_f(self.comprimento, 3.0), un.r).max(2 * un.n[0]);
        let nd = un.n[2];
        let q = Quadro::new(Vec3::new(
            -(nx as f32) * s * 0.5,
            0.0,
            -(nd as f32) * s * 0.5,
        ));
        let hf = un.altura().max(0.1);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, 0, hf, &un, "pedra", cf);
        let hu = un.altura();
        let fiadas = ((ou_f(self.altura, 2.4) / hu).round() as u32).max(2);
        let mut vaos = Vec::new();
        let fiada = |h: f32| ((h / hu).round() as u32).max(1);
        if self.porta && nx > peca::n_para(1.6, un.r) {
            let w = peca::n_para(0.9, un.r);
            let a = nx / 3 - w / 2;
            vaos.push(VaoParede {
                c0: a,
                c1: a + w,
                f0: 0,
                f1: fiada(2.0).min(fiadas.saturating_sub(2)),
                verga: true,
            });
        }
        if self.janelas && nx > peca::n_para(2.4, un.r) {
            let w = peca::n_para(0.8, un.r);
            let a = 2 * nx / 3 - w / 2;
            vaos.push(VaoParede {
                c0: a,
                c1: a + w,
                f0: fiada(0.9),
                f1: fiada(1.8).min(fiadas.saturating_sub(2)),
                verga: true,
            });
        }
        let verga = Verga {
            material: if un.tipo == TipoPeca::Tijolo {
                self.madeira().material
            } else {
                un.material.clone()
            },
            tipo: TipoPeca::Viga,
        };
        let meia = (un.n[0] / 2).max(1) as i64;
        for f in 0..fiadas {
            let y = hf + (f as f32 + 0.5) * hu;
            let res = alvenaria::reservas_da_fiada(&vaos, f, &un, nx);
            alvenaria::fiada(
                m,
                &q,
                false,
                0,
                nx,
                0,
                y,
                if f % 2 == 0 { 0 } else { meia },
                &un,
                &res,
                &verga,
                cw,
            );
        }
        let vaos_m: Vec<(f32, f32)> = vaos
            .iter()
            .map(|v| (v.c0 as f32 * s, v.c1 as f32 * s))
            .collect();
        paineis(
            m,
            &q,
            [cw, u32::MAX, u32::MAX, u32::MAX],
            1.2,
            &[vaos_m, Vec::new(), Vec::new(), Vec::new()],
            cf,
            &[],
            &self.ligante_alvenaria(),
        );
    }

    fn parede_madeira(&self, m: &mut Montador) {
        let mad = self.madeira();
        let s = mad.s();
        let comp = ou_f(self.comprimento, 3.0);
        let altura = ou_f(self.altura, 2.4);
        let cf = m.novo_conjunto();
        if self.estilo == "toras" {
            let mad = Madeira {
                r: ou_f(self.raio, 0.05),
                ..mad
            };
            let d = 4.0 * mad.r;
            let ct = m.novo_conjunto();
            m.regra(
                ct,
                ct,
                UsoLigante::Pontos(ou(&self.ligante, "cavilha").into(), 2),
            );
            m.regra(ct, cf, UsoLigante::Pontos("parafuso".into(), 3));
            let un_f = Unidade {
                r: mad.r,
                n: [8, 1, 2],
                ..Unidade::bloco("pedra")
            };
            let q = Quadro::new(Vec3::new(-comp * 0.5, 0.0, 0.0));
            let hf = 0.2;
            let nxf = peca::n_para(comp, mad.r);
            alvenaria::fundacao_trecho(
                m,
                &q.mais(Vec3::new(0.0, 0.0, -2.0 * mad.r)),
                false,
                0,
                nxf,
                0,
                hf,
                &un_f,
                "pedra",
                cf,
            );
            let fiadas = ((altura / d).round() as u32).max(2);
            for f in 0..fiadas {
                let n = peca::n_para(comp, mad.r);
                let mut p = Peca::caixa(
                    TipoPeca::Tora,
                    &mad.material,
                    q.p(Vec3::new(comp * 0.5, hf + d * 0.5 + f as f32 * d, 0.0)),
                    Quat::from_rotation_z(FRAC_PI_2),
                    Vec3::ZERO,
                    mad.r,
                    [1, n, 1],
                    ct,
                );
                p.forma = FormaPeca::Cilindro {
                    raio: d * 0.5,
                    meia_altura: n as f32 * mad.r,
                };
                m.add(p);
            }
            return;
        }
        let nx = peca::n_para(comp, mad.r).max(8);
        let h = peca::n_para(altura, mad.r).max(12);
        let q = Quadro::new(Vec3::new(-(nx as f32) * s * 0.5, 0.0, -s));
        let prego = |n| UsoLigante::Pontos(self.ligante_madeira(), n);
        let cj = ConjuntosMadeira {
            estrutura: m.novo_conjunto(),
            tabuas: m.novo_conjunto(),
        };
        m.regra(cj.estrutura, cj.estrutura, prego(2));
        m.regra(cj.tabuas, cj.estrutura, prego(2));
        // parede solta: soleira chumbada na fundação (cimento em toda a área de apoio)
        m.regra(cj.estrutura, cf, UsoLigante::Junta("cimento".into()));
        m.regra(cj.tabuas, cf, UsoLigante::Junta("cimento".into()));
        let un_f = Unidade {
            r: mad.r,
            n: [8, 1, 4],
            ..Unidade::bloco("pedra")
        };
        let hf = 0.15;
        alvenaria::fundacao_trecho(
            m,
            &q.mais(Vec3::new(0.0, 0.0, -s)),
            false,
            0,
            nx,
            0,
            hf,
            &un_f,
            "pedra",
            cf,
        );
        let mut vaos = Vec::new();
        if self.porta && nx > 30 {
            let w = peca::n_para(0.9, mad.r);
            vaos.push(VaoMadeira {
                c0: nx / 3 - w / 2,
                c1: nx / 3 - w / 2 + w,
                y0: 0.0,
                y1: 2.0f32.min(altura - 0.4),
            });
        }
        if self.janelas && nx > 50 {
            let w = peca::n_para(0.8, mad.r);
            vaos.push(VaoMadeira {
                c0: 2 * nx / 3 - w / 2,
                c1: 2 * nx / 3 - w / 2 + w,
                y0: 0.9,
                y1: 1.8f32.min(altura - 0.4),
            });
        }
        madeira::parede_reta(m, &q, nx, hf, h, &mad, &vaos, cj);
    }

    fn piso(&self, m: &mut Montador) {
        let mad = self.madeira();
        let s = mad.s();
        let lx = ou_f(self.comprimento, 3.0);
        let lz = ou_f(self.largura, 2.0);
        let nz = peca::n_para(lz, mad.r);
        let lz = nz as f32 * s;
        let q = Quadro::new(Vec3::new(-lx * 0.5, 0.0, -lz * 0.5));
        let (cf, cb, ct) = (m.novo_conjunto(), m.novo_conjunto(), m.novo_conjunto());
        m.regra(cb, cf, UsoLigante::Pontos("parafuso".into(), 1));
        m.regra(ct, cb, UsoLigante::Pontos(self.ligante_madeira(), 2));
        let un_f = Unidade {
            r: mad.r,
            n: [8, 1, 4],
            ..Unidade::bloco("pedra")
        };
        let hf = 0.15;
        let nx = peca::n_para(lx, mad.r);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, 0, hf, &un_f, "pedra", cf);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, nz - 4, hf, &un_f, "pedra", cf);
        madeira::piso(m, &q, 0.0, lx, lz, [0.0, lz], hf, &mad, cb, ct);
    }

    fn telhado(&self, m: &mut Montador) {
        let mad = self.madeira();
        let s = mad.s();
        let lx = ou_f(self.comprimento, 3.0);
        let lz = ou_f(self.largura, 3.0);
        let altura = ou_f(self.altura, 2.0);
        let q = Quadro::new(Vec3::new(-lx * 0.5, 0.0, -lz * 0.5));
        let (ca, cf) = (m.novo_conjunto(), m.novo_conjunto());
        m.regra(ca, cf, UsoLigante::Junta(self.ligante_alvenaria()));
        // dois frechais em z = s e z = lz - s, assentados em toda a extensão sobre soleiras de
        // pedra presas (o telhado se apoia numa faixa contínua, como no alto de uma parede)
        let nx = peca::n_para(lx, mad.r);
        let un_f = Unidade {
            r: mad.r,
            n: [8, 1, 2],
            ..Unidade::bloco("pedra")
        };
        for z0 in [0u32, peca::n_para(lz, mad.r).saturating_sub(2)] {
            alvenaria::fundacao_trecho(
                m,
                &q,
                false,
                0,
                nx,
                z0,
                altura - 2.0 * s,
                &un_f,
                "pedra",
                cf,
            );
        }
        for z in [s, lz - s] {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad.material,
                mad.r,
                Vec3::new(nx as f32 * s * 0.5, altura - s, z),
                Eixo::X,
                nx,
                [2, 2],
                [0.1, 0.1],
                ca,
            );
        }
        let _ = self.telhado_em(
            m,
            &q,
            lx,
            [s, lz - s],
            altura,
            ca,
            self.cobertura(true),
            false,
        );
    }

    fn chamine(&self, m: &mut Montador) {
        let un = self.unidade("tijolo");
        let lado = un.n[0] + un.n[2];
        let s = un.passo();
        let q = Quadro::new(Vec3::new(
            -(lado as f32) * s * 0.5,
            0.0,
            -(lado as f32) * s * 0.5,
        ));
        let (cf, cc) = (m.novo_conjunto(), m.novo_conjunto());
        let lig = self.ligante_alvenaria();
        m.regra(cc, cc, UsoLigante::Junta(lig.clone()));
        m.regra(cc, cf, UsoLigante::Junta(lig));
        let hf = un.altura().max(0.1);
        for k in 0..lado.div_ceil(un.n[2]) {
            let p0 = (k * un.n[2]).min(lado - un.n[2]);
            alvenaria::fundacao_trecho(m, &q, false, 0, lado, p0, hf, &un, "pedra", cf);
        }
        let fiadas = ((ou_f(self.altura, 3.0) / un.altura()).round() as u32).max(2);
        alvenaria::chamine(m, &q, 0, 0, fiadas, hf, &un, cc);
    }

    fn fundacao(&self, m: &mut Montador) {
        let un = self.unidade("pedra");
        let s = un.passo();
        let nd = un.n[2];
        let nx = peca::n_para(ou_f(self.comprimento, 4.0), un.r).max(3 * nd);
        let nz = peca::n_para(ou_f(self.largura, 4.0), un.r).max(3 * nd);
        let q = Quadro::new(Vec3::new(
            -(nx as f32) * s * 0.5,
            0.0,
            -(nz as f32) * s * 0.5,
        ));
        let cf = m.novo_conjunto();
        let hf = ou_f(self.altura, un.altura());
        let mat = un.material.clone();
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, 0, hf, &un, &mat, cf);
        alvenaria::fundacao_trecho(m, &q, false, 0, nx, nz - nd, hf, &un, &mat, cf);
        alvenaria::fundacao_trecho(m, &q, true, nd, nz - nd, 0, hf, &un, &mat, cf);
        alvenaria::fundacao_trecho(m, &q, true, nd, nz - nd, nx - nd, hf, &un, &mat, cf);
    }

    fn barraca(&self, m: &mut Montador) {
        let mad = self.madeira();
        let s = mad.s();
        let lx = ou_f(self.comprimento, 2.0);
        let lz = ou_f(self.largura, 1.0);
        let altura = ou_f(self.altura, 2.0);
        let q = Quadro::new(Vec3::new(-lx * 0.5, 0.0, -lz * 0.5));
        let (ce, cl) = (m.novo_conjunto(), m.novo_conjunto());
        m.regra(ce, ce, UsoLigante::Pontos(self.ligante_madeira(), 2));
        m.regra(cl, ce, UsoLigante::Pontos("corda".into(), 4));
        let h = peca::n_para(altura, mad.r);
        let xs = [s, lx - s];
        let zs = [s, lz - s];
        for &x in &xs {
            for &z in &zs {
                madeira::linear(
                    m,
                    &q,
                    TipoPeca::Pilar,
                    &mad.material,
                    mad.r,
                    Vec3::new(x, h as f32 * s * 0.5, z),
                    Eixo::Y,
                    h,
                    [2, 2],
                    [0.1, 0.1],
                    ce,
                );
            }
        }
        let y_topo = h as f32 * s;
        // travessas do topo (frente e fundo, em X, por cima dos pilares)
        let nx = peca::n_para(lx, mad.r);
        for &z in &zs {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad.material,
                mad.r,
                Vec3::new(lx * 0.5, y_topo + s, z),
                Eixo::X,
                nx,
                [2, 2],
                [0.1, 0.1],
                ce,
            );
        }
        // bancada: duas travessas em Z de frente a fundo, pregadas na face de dentro dos
        // pilares a 0,9 m, e uma prancha apoiada nelas
        let nzt = peca::n_para(lz, mad.r).max(2);
        for x in [3.0 * s, lx - 3.0 * s] {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad.material,
                mad.r,
                Vec3::new(x, 0.9, nzt as f32 * s * 0.5),
                Eixo::Z,
                nzt,
                [2, 2],
                [0.1, 0.1],
                ce,
            );
        }
        let nxp = peca::n_para(lx - 4.0 * s, mad.r).max(2);
        let nzp = peca::n_para(lz - 4.0 * s, mad.r).max(2);
        madeira::linear(
            m,
            &q,
            TipoPeca::Prancha,
            &mad.material,
            mad.r,
            Vec3::new(lx * 0.5, 0.9 + s + mad.r, lz * 0.5),
            Eixo::X,
            nxp,
            [1, nzp],
            [0.04, nzp as f32 * s],
            ce,
        );
        // lona por cima, presa com corda nas travessas
        // lona (partículas de 5 cm na grade de 10 cm) encostada em cima das travessas do topo
        let rl = 0.05;
        madeira::lona(
            m,
            &q,
            Vec3::new(lx * 0.5, y_topo + s + mad.r + mad.r + rl, lz * 0.5),
            Quat::IDENTITY,
            lx + 0.3,
            lz + 0.3,
            2.0 * rl,
            "tecido",
            rl,
            cl,
        );
    }

    fn tenda(&self, m: &mut Montador) {
        // tenda de lona sobre quatro esteios fincados (estacas presas) e duas travessas: a lona
        // cai pelos lados, amarrada com corda nas travessas
        let mad = self.madeira();
        let s = mad.s();
        let lx = ou_f(self.comprimento, 2.2);
        let lz = ou_f(self.largura, 1.8);
        let altura = ou_f(self.altura, 1.4);
        let q = Quadro::new(Vec3::new(-lx * 0.5, 0.0, -lz * 0.5));
        let (ce, cl, cx) = (m.novo_conjunto(), m.novo_conjunto(), m.novo_conjunto());
        m.regra(ce, ce, UsoLigante::Pontos(self.ligante_madeira(), 2));
        m.regra(cl, ce, UsoLigante::Pontos("corda".into(), 4));
        m.regra(ce, cx, UsoLigante::Pontos(self.ligante_madeira(), 2));
        let h = peca::n_para(altura - 2.0 * s, mad.r);
        let xs = [s, lx - s];
        let zs = [s, lz - s];
        for &x in &xs {
            for &z in &zs {
                let mut e = Peca::caixa(
                    TipoPeca::Pilar,
                    &mad.material,
                    q.p(Vec3::new(x, -mad.r, z)),
                    q.r(Quat::IDENTITY),
                    Vec3::new(0.06, 0.3, 0.06),
                    mad.r,
                    [2, 1, 2],
                    cx,
                );
                e.fixa = true;
                e.desloc_visual = Vec3::new(0.0, mad.r - 0.15, 0.0);
                m.add(e);
                madeira::linear(
                    m,
                    &q,
                    TipoPeca::Pilar,
                    &mad.material,
                    mad.r,
                    Vec3::new(x, h as f32 * s * 0.5, z),
                    Eixo::Y,
                    h,
                    [2, 2],
                    [0.06, 0.06],
                    ce,
                );
            }
        }
        let y_topo = h as f32 * s;
        let nx = peca::n_para(lx, mad.r);
        for &z in &zs {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad.material,
                mad.r,
                Vec3::new(lx * 0.5, y_topo + s, z),
                Eixo::X,
                nx,
                [2, 2],
                [0.06, 0.06],
                ce,
            );
        }
        // travessas em Z por cima, nas pontas: amarram as duas metades num quadro rígido
        let nz = peca::n_para(lz, mad.r);
        for &x in &xs {
            madeira::linear(
                m,
                &q,
                TipoPeca::Viga,
                &mad.material,
                mad.r,
                Vec3::new(x, y_topo + 3.0 * s, lz * 0.5),
                Eixo::Z,
                nz,
                [2, 2],
                [0.06, 0.06],
                ce,
            );
        }
        // lona (partículas de 5 cm na grade de 10 cm) encostada em cima das travessas
        let rl = 0.05;
        madeira::lona(
            m,
            &q,
            Vec3::new(lx * 0.5, y_topo + 3.0 * s + mad.r + mad.r + rl, lz * 0.5),
            Quat::IDENTITY,
            lx + 0.4,
            lz + 0.6,
            2.0 * rl,
            "tecido",
            rl,
            cl,
        );
    }

    fn cerca(&self, m: &mut Montador) {
        let mad = self.madeira();
        let comp = ou_f(self.comprimento, 4.0);
        let q = Quadro::new(Vec3::new(-comp * 0.5, 0.0, 0.0));
        let (cm, cr, cs) = (m.novo_conjunto(), m.novo_conjunto(), m.novo_conjunto());
        m.regra(cr, cm, UsoLigante::Pontos(self.ligante_madeira(), 2));
        m.regra(cm, cs, UsoLigante::Junta("cimento".into()));
        madeira::cerca(
            m,
            &q,
            comp,
            ou_f(self.altura, 1.1),
            2.0,
            2,
            &mad,
            cm,
            cr,
            cs,
        );
    }

    fn lenha(&self, m: &mut Montador) {
        let mad = self.madeira();
        let c = m.novo_conjunto();
        madeira::lenha(
            m,
            &Quadro::new(Vec3::ZERO),
            ou_f(self.comprimento, 0.8),
            4.0 * mad.r,
            &mad,
            c,
        );
    }
}

/// Divide as peças dos conjuntos de parede `cw` (0 e 1 ao longo de X, 2 e 3 ao longo de Z no
/// quadro `q`; `u32::MAX` = sem parede) em **painéis** de altura inteira com ~`largura` m, cada
/// um num conjunto novo — um corpo rígido composto apoiado na fundação — ligado aos vizinhos, à
/// fundação `cf` (no mesmo corpo) e aos conjuntos `outros` (frechal, barrotes, chaminé: corpos
/// separados) pelo ligante `lig`. A peça vai para o painel do centro dela (as divisas seguem as
/// juntas desencontradas) e nenhuma divisa passa a menos de 0,3 m de um vão (`vaos[k]`, em m ao
/// longo da parede): a verga e o que está em cima dela ficam no corpo que tem os apoios.
///
/// Por que painéis e não um corpo por tijolo: com o solver padrão (8 subpassos, 1 iteração) uma
/// pilha de corpos pequenos ligados não converge e cede; cada painel se apoia em toda a base na
/// fundação presa. Um impacto empurra o painel atingido (as juntas com os vizinhos rompem).
#[allow(clippy::too_many_arguments)]
fn paineis(
    m: &mut Montador,
    q: &Quadro,
    cw: [u32; 4],
    largura: f32,
    vaos: &[Vec<(f32, f32)>; 4],
    cf: u32,
    outros: &[u32],
    lig: &str,
) {
    let inv = q.q.inverse();
    let lado = |c: u32| cw.iter().position(|&w| w != u32::MAX && w == c);
    let mut comprimento = [0.0f32; 4];
    for p in m.pecas() {
        if let Some(k) = lado(p.conjunto) {
            let l = inv * (p.centro - q.o);
            let ao_longo = if k < 2 { l.x } else { l.z };
            comprimento[k] = comprimento[k].max(ao_longo + 0.3);
        }
    }
    let divisas: Vec<Vec<f32>> = (0..4)
        .map(|k| {
            let n = ((comprimento[k] / largura).round() as i32).max(1);
            let passo = comprimento[k] / n as f32;
            (1..n)
                .map(|i| i as f32 * passo)
                .filter(|&d| vaos[k].iter().all(|&(a, b)| d < a - 0.3 || d > b + 0.3))
                .collect()
        })
        .collect();
    let mut mapa: std::collections::BTreeMap<(usize, usize), u32> = Default::default();
    let mut novos = Vec::new();
    for i in 0..m.pecas().len() {
        let p = &m.pecas()[i];
        let Some(k) = lado(p.conjunto) else {
            continue;
        };
        let l = inv * (p.centro - q.o);
        let ao_longo = if k < 2 { l.x } else { l.z };
        let painel = divisas[k].iter().filter(|&&d| ao_longo > d).count();
        let c = match mapa.get(&(k, painel)) {
            Some(&c) => c,
            None => {
                let c = m.novo_conjunto();
                mapa.insert((k, painel), c);
                novos.push(c);
                c
            }
        };
        if let Some(p) = m.peca_mut(i) {
            p.conjunto = c;
        }
    }
    let junta = || UsoLigante::Junta(lig.to_string());
    for (i, &a) in novos.iter().enumerate() {
        m.regra(a, a, junta());
        m.regra(a, cf, junta());
        for &o in outros {
            m.regra_separada(a, o, junta());
        }
        for &b in &novos[i + 1..] {
            m.regra_separada(a, b, junta());
        }
    }
}

/// Tabuado (tábuas de 4 colunas em X) cobrindo `[x0, x1) × [z0, z1)` colunas do quadro, em
/// cima de `y` (m), com o `r` da madeira `mad`.
#[allow(clippy::too_many_arguments)]
fn tabuado(
    m: &mut Montador,
    q: &Quadro,
    x0: u32,
    x1: u32,
    z0: u32,
    z1: u32,
    y: f32,
    mad: &Madeira,
    conjunto: u32,
) {
    let s = mad.s();
    let n = x1.saturating_sub(x0);
    let mut z = z0;
    while z < z1 {
        let w = 4.min(z1 - z);
        let w = if z1 - (z + w) < 2 { z1 - z } else { w };
        let t = Peca::caixa(
            TipoPeca::Tabua,
            &mad.material,
            q.p(Vec3::new(
                madeira::meio(x0 as i64, n, s),
                y + mad.r,
                madeira::meio(z as i64, w, s),
            )),
            q.r(Quat::IDENTITY),
            Vec3::new(n as f32 * s - 0.004, 0.025, w as f32 * s - 0.004),
            mad.r,
            [n, 1, w],
            conjunto,
        )
        .assentar_visual_embaixo();
        m.add(t);
        z += w;
    }
}
