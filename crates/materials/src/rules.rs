//! Regras de transição de material em dados (`*.rules.ron`, `assets/rules/transicoes.ron`).
//!
//! Cada regra tem um filtro de materiais, condições (temperatura, umidade, combustível, dano,
//! fase, fogo, vizinhança) que precisam ficar verdadeiras por `hold_s` segundos acumulados
//! (histerese temporal) e ações: trocar material ou fase mantendo a massa (com calor latente),
//! acender, queimar, apagar, secar, evaporar, absorver água das vizinhas, emitir partículas,
//! irradiar calor e dissipar. Quem executa é o [`crate::TransitionEngine`].
//!
//! ```ron
//! RuleSet(
//!     version: 1,
//!     rules: [
//!         (
//!             name: "gelo_derrete",
//!             materials: ["gelo"],
//!             when: [TemperatureAbove(0.0)],
//!             then: [Become(material: "agua", latent_heat: 334000.0)],
//!         ),
//!     ],
//! )
//! ```
//!
//! Temperaturas relativas ao material (`AboveIgnition(0.0)`, `BelowMelting(-1.0)`) somam o
//! deslocamento ao ponto do material da partícula: `AboveIgnition(d)` = T > ignição + d.
//! Raios de vizinhança (`Near`, `NotNear`, `Absorb`, `Burn.share_radius`, `Radiate`) são
//! folgas medidas entre as superfícies das partículas (distância entre centros menos os dois
//! raios), então valem para partículas de qualquer tamanho.
//!
//! A combustão (`Burn`) aquece as vizinhas encostadas (`share_radius`) e, com `radiant_fraction`
//! e `plume_fraction`, também as de longe pela radiação da chama e pela coluna de gases quentes
//! que sobe e deita com o vento, até `flame_reach` ([`crate::chama`]).
//!
//! O calor latente (J/kg) de `Become`/`SetPhase` cria um patamar na temperatura da primeira
//! condição de temperatura da regra: positivo absorve (fusão, ebulição) e segura a temperatura
//! no limiar até a energia acumulada pagar `massa × calor latente`; negativo libera
//! (solidificação, condensação).

use crate::diag::{Diagnostic, Severity, from_ron_error, has_errors, locate_any, probe_version};
use crate::format::{Parsed, is_valid_name};
use crate::registry::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::Phase;
use std::collections::BTreeSet;
use std::path::Path;

/// Versão do formato dos arquivos de regras.
pub const RULES_FORMAT_VERSION: u32 = 1;

/// Calor latente de vaporização da água, J/kg.
pub const WATER_LATENT_VAPORIZATION: f32 = 2.26e6;

/// Conjunto de regras (um arquivo).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename = "RuleSet", deny_unknown_fields)]
pub struct RuleSet {
    /// Versão do formato.
    pub version: u32,
    /// Regras, avaliadas nesta ordem para cada partícula.
    #[serde(default)]
    pub rules: Vec<RuleDef>,
}

impl RuleSet {
    /// Conjunto vazio na versão atual.
    pub fn new() -> Self {
        Self {
            version: RULES_FORMAT_VERSION,
            rules: Vec::new(),
        }
    }

    /// Acrescenta as regras de `other`; regra com o mesmo nome substitui a anterior no lugar.
    pub fn merge(&mut self, other: RuleSet) {
        for r in other.rules {
            if let Some(slot) = self.rules.iter_mut().find(|x| x.name == r.name) {
                *slot = r;
            } else {
                self.rules.push(r);
            }
        }
    }

    /// Troca a fumaça das regras `Burn` pela que cada material diz ([`crate::ChamaDef::fumaca`]). A regra de vários
    /// materiais ganha uma cópia só para ele, chamada `regra:material`.
    pub fn fumaca_dos_materiais<'a>(
        &mut self,
        materiais: impl Iterator<Item = &'a crate::MaterialDef>,
    ) {
        for (d, f) in materiais.filter_map(|d| Some((d, d.chama.fumaca.as_ref()?))) {
            let mut k = 0;
            while k < self.rules.len() {
                let r = &mut self.rules[k];
                let queima = r.then.iter().any(|a| matches!(a, Action::Burn { .. }));
                k += 1;
                if !queima || !r.materials.contains(&d.name) {
                    continue;
                }
                let mut dele = r.clone();
                for a in &mut dele.then {
                    if let Action::Burn {
                        smoke,
                        smoke_fraction,
                        ..
                    } = a
                    {
                        *smoke = (f.quanta > 0.0).then(|| f.material.clone());
                        *smoke_fraction = f.quanta;
                    }
                }
                if r.materials.len() == 1 {
                    *r = dele;
                    continue;
                }
                r.materials.retain(|m| *m != d.name);
                dele.name = format!("{}:{}", r.name, d.name);
                dele.materials = vec![d.name.clone()];
                self.rules.insert(k, dele);
                k += 1;
            }
        }
    }

    /// Regra pelo nome.
    pub fn get(&self, name: &str) -> Option<&RuleDef> {
        self.rules.iter().find(|r| r.name == name)
    }

    /// Nomes de material citados (filtros, condições e ações), ordenados.
    pub fn referenced_materials(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for r in &self.rules {
            out.extend(r.referenced_materials());
        }
        out
    }
}

fn default_true() -> bool {
    true
}

/// Uma regra de transição.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleDef {
    /// Nome único (projetos substituem regras padrão pelo nome).
    pub name: String,
    /// Descrição livre.
    #[serde(default)]
    pub description: String,
    /// Materiais a que a regra se aplica (vazio = todos).
    #[serde(default)]
    pub materials: Vec<String>,
    /// Condições (todas precisam valer).
    #[serde(default)]
    pub when: Vec<Condition>,
    /// Tempo acumulado com as condições verdadeiras antes de disparar, s (histerese).
    #[serde(default)]
    pub hold_s: f32,
    /// Ações, na ordem.
    pub then: Vec<Action>,
    /// Regra ligada.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl RuleDef {
    /// Nomes de material citados pela regra.
    pub fn referenced_materials(&self) -> Vec<String> {
        let mut out: Vec<String> = self.materials.clone();
        for c in &self.when {
            if let Condition::Near { materials, .. } | Condition::NotNear { materials, .. } = c {
                out.extend(materials.iter().cloned());
            }
        }
        for a in &self.then {
            match a {
                Action::Become { material, .. } | Action::Emit { material, .. } => {
                    out.push(material.clone())
                }
                Action::Burn { smoke: Some(m), .. }
                | Action::DryByHeat { emit: Some(m), .. }
                | Action::Evaporate { emit: Some(m), .. } => out.push(m.clone()),
                Action::Absorb { from, .. } | Action::CoolWith { from, .. } => {
                    out.extend(from.iter().cloned())
                }
                _ => {}
            }
        }
        out
    }

    /// Primeira condição de temperatura (referência do patamar de calor latente).
    pub fn temperature_reference(&self) -> Option<&Condition> {
        self.when.iter().find(|c| c.is_temperature())
    }
}

/// Condição de uma regra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Condition {
    /// Temperatura > valor, °C.
    TemperatureAbove(f32),
    /// Temperatura < valor, °C.
    TemperatureBelow(f32),
    /// T > fusão do material + deslocamento.
    AboveMelting(f32),
    /// T < fusão do material + deslocamento.
    BelowMelting(f32),
    /// T > ebulição do material + deslocamento.
    AboveBoiling(f32),
    /// T < ebulição do material + deslocamento.
    BelowBoiling(f32),
    /// T > ignição do material + deslocamento.
    AboveIgnition(f32),
    /// T < ignição do material + deslocamento.
    BelowIgnition(f32),
    /// Umidade > valor (0 à absorção do material; água contida = umidade × 0,2 × massa).
    MoistureAbove(f32),
    /// Umidade < valor.
    MoistureBelow(f32),
    /// Combustível > valor, kg.
    FuelAbove(f32),
    /// Combustível < valor, kg.
    FuelBelow(f32),
    /// Dano > valor (0..1).
    DamageAbove(f32),
    /// Dano < valor.
    DamageBelow(f32),
    /// Está nesta fase.
    Phase(Phase),
    /// Está (true) ou não está (false) queimando.
    Burning(bool),
    /// O material tem ignição finita e poder calorífico > 0.
    Combustible,
    /// Ao menos `min_count` partículas dos materiais dados com folga de até `radius` m.
    Near {
        /// Materiais vizinhos.
        materials: Vec<String>,
        /// Folga máxima entre superfícies, m.
        radius: f32,
        /// Quantidade mínima.
        #[serde(default = "one")]
        min_count: u32,
    },
    /// Nenhuma partícula dos materiais dados com folga de até `radius` m.
    NotNear {
        /// Materiais vizinhos.
        materials: Vec<String>,
        /// Folga máxima entre superfícies, m.
        radius: f32,
    },
    // o save grava as regras pela posição da variante: condição nova entra sempre no fim
    /// Combustível < valor × massa da partícula (0..1): quanto ainda falta queimar, em qualquer tamanho de
    /// grão.
    FuelShareBelow(f32),
}

fn one() -> u32 {
    1
}

impl Condition {
    /// É uma condição de temperatura (absoluta ou relativa ao material).
    pub fn is_temperature(&self) -> bool {
        matches!(
            self,
            Condition::TemperatureAbove(_)
                | Condition::TemperatureBelow(_)
                | Condition::AboveMelting(_)
                | Condition::BelowMelting(_)
                | Condition::AboveBoiling(_)
                | Condition::BelowBoiling(_)
                | Condition::AboveIgnition(_)
                | Condition::BelowIgnition(_)
        )
    }

    /// Raio de vizinhança usado (0 se não usa vizinhas).
    pub fn radius(&self) -> f32 {
        match self {
            Condition::Near { radius, .. } | Condition::NotNear { radius, .. } => *radius,
            _ => 0.0,
        }
    }
}

fn d_fuel_fraction() -> f32 {
    0.8
}
fn d_max_temperature() -> f32 {
    850.0
}
fn d_flame_flux_max() -> f32 {
    crate::chama::FLUXO_MAX
}
fn d_one_f() -> f32 {
    1.0
}
fn d_particle_mass() -> f32 {
    0.002
}
fn d_emit_radius() -> f32 {
    0.03
}
fn d_wet_penalty() -> f32 {
    0.85
}
fn d_boiling() -> f32 {
    100.0
}
fn d_latent_vap() -> f32 {
    WATER_LATENT_VAPORIZATION
}
fn d_ref_temp() -> f32 {
    20.0
}
fn d_cooling() -> f32 {
    0.1
}
fn d_speed() -> f32 {
    0.6
}
fn d_emissivity() -> f32 {
    0.9
}

/// Ação de uma regra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    /// Troca o material mantendo a massa (emite `SimEvent::PhaseChange`).
    Become {
        /// Material novo.
        material: String,
        /// Fase nova (`None` = fase padrão do material novo).
        #[serde(default)]
        phase: Option<Phase>,
        /// Calor latente, J/kg (> 0 absorve, < 0 libera). Com condição de temperatura cria
        /// patamar; sem ela é descontado de uma vez.
        #[serde(default)]
        latent_heat: f32,
        /// Redefine o combustível como fração da massa seca (ex.: brasa = carvão restante).
        #[serde(default)]
        fuel_fraction: Option<f32>,
        /// Continua queimando depois da troca (madeira → brasa).
        #[serde(default)]
        keep_burning: bool,
        /// Ajusta o raio para manter a massa com a densidade nova.
        #[serde(default)]
        resize: bool,
    },
    /// Troca só a fase (ferro derretido continua `ferro`).
    SetPhase {
        /// Fase nova.
        phase: Phase,
        /// Calor latente, J/kg (mesma regra de `Become`).
        #[serde(default)]
        latent_heat: f32,
    },
    /// Acende (marca `BURNING`, emite `SimEvent::Ignition`). Combustível zerado é inicializado
    /// como `fuel_fraction × massa seca`.
    Ignite {
        /// Fração da massa seca que é combustível.
        #[serde(default = "d_fuel_fraction")]
        fuel_fraction: f32,
        /// Limita também o combustível que a partícula já tinha a `fuel_fraction × massa seca`
        /// (partículas criadas com combustível = massa inteira): o resto vira cinza e a queima
        /// acaba num tempo finito.
        #[serde(default)]
        cap_fuel: bool,
        /// Fluxo máximo de calor de chama sobre a superfície (`4π r²`) das partículas dos
        /// materiais desta regra, W/m²: radiação e coluna das chamas a distância e calor repartido
        /// pelas vizinhas que queimam (`Burn.share_*`). O padrão é o de quem está dentro de uma
        /// chama ([`crate::chama::FLUXO_MAX`]), certo para madeira; `inf` tira o teto (capim e
        /// folha: uma partícula representa muitas lâminas finas, com muito mais superfície que a
        /// esfera). Vale a primeira regra com `Ignite` de cada material.
        #[serde(default = "d_flame_flux_max")]
        flame_flux_max: f32,
    },
    /// Apaga (emite `SimEvent::Extinguish`).
    Extinguish,
    /// Combustão: consome combustível, libera calor (poder calorífico × taxa), aquece a si e as
    /// vizinhas e solta fumaça. Molhada queima mais devagar.
    Burn {
        /// Fração da massa queimada por segundo (seca).
        rate: f32,
        /// Temperatura máxima da chama, °C (o excedente vai para o ar).
        #[serde(default = "d_max_temperature")]
        max_temperature: f32,
        /// Folga até as vizinhas que recebem calor, m (0 = só a própria partícula).
        #[serde(default)]
        share_radius: f32,
        /// Fração do calor liberado repartida com as vizinhas.
        #[serde(default)]
        share_fraction: f32,
        /// Material da fumaça emitida (`None` = gases somem no ar).
        #[serde(default)]
        smoke: Option<String>,
        /// Fração da massa queimada que vira partículas de fumaça (o resto vira gás invisível).
        #[serde(default = "d_one_f")]
        smoke_fraction: f32,
        /// Massa de cada partícula de fumaça, kg.
        #[serde(default = "d_particle_mass")]
        smoke_particle_mass: f32,
        /// Raio de cada partícula de fumaça, m.
        #[serde(default = "d_emit_radius")]
        smoke_radius: f32,
        /// Quanto a umidade freia a queima (0 = nada, 1 = encharcada não queima).
        #[serde(default = "d_wet_penalty")]
        wet_penalty: f32,
        /// Fração do calor liberado que a chama irradia até `flame_reach` (cai com o quadrado
        /// da distância; ver `materials::chama`).
        #[serde(default)]
        radiant_fraction: f32,
        /// Fração do calor liberado levada pela coluna de gases quentes, que sobe e deita com o
        /// vento, até `flame_reach`.
        #[serde(default)]
        plume_fraction: f32,
        /// Alcance da radiação e da coluna, m (0 = só as vizinhas de `share_radius`).
        #[serde(default)]
        flame_reach: f32,
    },
    /// Secagem por calor: acima da ebulição, o calor excedente evapora a água contida (calor
    /// latente) e a temperatura fica presa na ebulição até secar.
    DryByHeat {
        /// Temperatura de ebulição da água, °C.
        #[serde(default = "d_boiling")]
        boiling: f32,
        /// Calor latente de vaporização, J/kg.
        #[serde(default = "d_latent_vap")]
        latent_heat: f32,
        /// Soma ao calor latente, J/kg por unidade de umidade: a folha viva tem mais água que a guardada.
        #[serde(default)]
        latent_per_moisture: f32,
        /// Material emitido com a água evaporada (`None` = vira umidade do ar).
        #[serde(default)]
        emit: Option<String>,
        /// Massa de cada partícula emitida, kg.
        #[serde(default = "d_particle_mass")]
        particle_mass: f32,
    },
    /// Evaporação lenta da água contida (lama secando ao sol).
    Evaporate {
        /// Fração da água evaporada por segundo na temperatura de referência.
        rate: f32,
        /// Temperatura em que a taxa vale `rate`, °C (escala linear, 0 °C = parada, até 5×).
        #[serde(default = "d_ref_temp")]
        reference_temperature: f32,
        /// Calor latente, J/kg.
        #[serde(default = "d_latent_vap")]
        latent_heat: f32,
        /// Fração do calor latente tirada da própria partícula (o resto vem do ar e do sol).
        #[serde(default = "d_cooling")]
        cooling: f32,
        /// Material emitido (`None` = vira umidade do ar).
        #[serde(default)]
        emit: Option<String>,
    },
    /// Repõe a água contida até `target` (seiva de tecido vivo: folha e casca de árvore viva não
    /// secam no ar como o capim morto). Não muda a massa, como a evaporação lenta do `sim-core`
    /// que ela compensa.
    Replenish {
        /// Umidade alvo (limitada à absorção do material).
        target: f32,
        /// Fração da diferença até o alvo reposta por segundo, 1/s.
        rate: f32,
    },
    /// Absorve líquido de partículas vizinhas até a umidade máxima do material.
    Absorb {
        /// Materiais absorvidos (ex.: `["agua"]`).
        from: Vec<String>,
        /// Folga de contato entre superfícies, m.
        radius: f32,
        /// Massa absorvida por segundo como fração da própria massa.
        rate: f32,
    },
    /// Emite partículas de outro material a uma taxa (kg/s).
    Emit {
        /// Material emitido.
        material: String,
        /// Taxa, kg/s.
        rate: f32,
        /// Massa de cada partícula, kg.
        #[serde(default = "d_particle_mass")]
        particle_mass: f32,
        /// Raio de cada partícula, m.
        #[serde(default = "d_emit_radius")]
        radius: f32,
        /// Velocidade de saída para cima, m/s.
        #[serde(default = "d_speed")]
        speed: f32,
        /// Temperatura das emitidas (`None` = a da fonte).
        #[serde(default)]
        temperature: Option<f32>,
        /// Tira a massa emitida da fonte (conserva massa).
        #[serde(default = "default_true")]
        take_mass: bool,
    },
    /// Fonte (> 0) ou sumidouro (< 0) de calor, W/kg.
    Heat(f32),
    /// Radiação térmica para vizinhas mais frias (lei de Stefan-Boltzmann, troca conservativa).
    Radiate {
        /// Alcance (folga entre superfícies), m.
        radius: f32,
        /// Emissividade 0..1.
        #[serde(default = "d_emissivity")]
        emissivity: f32,
    },
    /// Remove a partícula (fumaça se dissipando no ar).
    Dissipate,
    // o save grava as regras pela posição da variante: ação nova entra sempre no fim
    /// Reparte o calor com as vizinhas dadas que a tocam, até igualar a temperatura com cada uma ou chegar ao
    /// piso. O calor não some: passa para elas.
    CoolWith {
        /// Materiais que esfriam (ex.: `["agua"]`).
        from: Vec<String>,
        /// Folga de contato entre superfícies, m.
        radius: f32,
        /// Temperatura abaixo da qual não esfria mais, °C.
        floor: f32,
    },
    /// Solta do corpo, sem mudar de material: perde ligações, pinos e forma rígida, e cai se nada a apoia.
    Release,
}

impl Action {
    /// Raio de vizinhança usado (0 se não usa vizinhas).
    pub fn radius(&self) -> f32 {
        match self {
            Action::Burn {
                share_radius,
                share_fraction,
                ..
            } if *share_fraction > 0.0 => *share_radius,
            Action::Absorb { radius, .. }
            | Action::CoolWith { radius, .. }
            | Action::Radiate { radius, .. } => *radius,
            _ => 0.0,
        }
    }

    /// Nome curto da ação (diagnósticos).
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Become { .. } => "Become",
            Action::SetPhase { .. } => "SetPhase",
            Action::Ignite { .. } => "Ignite",
            Action::Extinguish => "Extinguish",
            Action::CoolWith { .. } => "CoolWith",
            Action::Release => "Release",
            Action::Burn { .. } => "Burn",
            Action::DryByHeat { .. } => "DryByHeat",
            Action::Evaporate { .. } => "Evaporate",
            Action::Replenish { .. } => "Replenish",
            Action::Absorb { .. } => "Absorb",
            Action::Emit { .. } => "Emit",
            Action::Heat(_) => "Heat",
            Action::Radiate { .. } => "Radiate",
            Action::Dissipate => "Dissipate",
        }
    }
}

/// Posição da `k`-ésima regra no texto (campo `name` no nível das regras).
fn locate_rule(text: &str, k: usize) -> (usize, usize) {
    let fields = crate::diag::scan_fields(text);
    fields
        .iter()
        .filter(|f| f.0 == "name" && f.2 == 3)
        .nth(k)
        .map(|f| crate::diag::position_of(text, f.1))
        .unwrap_or_else(|| locate_any(text, &["rules"], None))
}

/// Lê e valida o texto de um arquivo de regras. Com `registry`, avisa sobre materiais sem tabela.
pub fn parse_rules(
    text: &str,
    path: &Path,
    registry: Option<&MaterialRegistry>,
) -> Parsed<RuleSet> {
    let mut diags = Vec::new();
    let version = probe_version(text).unwrap_or(RULES_FORMAT_VERSION);
    if version != RULES_FORMAT_VERSION {
        let (l, c) = locate_any(text, &["version"], None);
        diags.push(Diagnostic::new(
            path,
            l,
            c,
            Severity::Error,
            format!(
                "versão {version} do formato de regras não suportada (esperava \
                 {RULES_FORMAT_VERSION})"
            ),
        ));
        return Parsed {
            value: None,
            diagnostics: diags,
        };
    }
    let set = match ron::from_str::<RuleSet>(text) {
        Ok(s) => s,
        Err(e) => {
            diags.push(from_ron_error(path, &e));
            return Parsed {
                value: None,
                diagnostics: diags,
            };
        }
    };
    check_rules(&set, text, path, registry, &mut diags);
    let ok = !has_errors(&diags);
    Parsed {
        value: ok.then_some(set),
        diagnostics: diags,
    }
}

/// Checagens de faixa e coerência das regras.
pub fn check_rules(
    set: &RuleSet,
    text: &str,
    path: &Path,
    registry: Option<&MaterialRegistry>,
    out: &mut Vec<Diagnostic>,
) {
    let mut seen = BTreeSet::new();
    for (k, r) in set.rules.iter().enumerate() {
        let (l, c) = locate_rule(text, k);
        let mut push = |sev: Severity, msg: String| {
            out.push(Diagnostic::new(
                path,
                l,
                c,
                sev,
                format!("regra `{}`: {msg}", r.name),
            ));
        };
        if r.name.trim().is_empty() {
            push(Severity::Error, "nome vazio".to_string());
        }
        if !seen.insert(r.name.clone()) {
            push(
                Severity::Warning,
                "nome repetido no mesmo arquivo: a última substitui as anteriores".to_string(),
            );
        }
        if r.then.is_empty() {
            push(Severity::Error, "sem ações em `then`".to_string());
        }
        if !(r.hold_s >= 0.0 && r.hold_s.is_finite()) {
            push(
                Severity::Error,
                format!("`hold_s` deve ser >= 0, encontrou {}", r.hold_s),
            );
        }
        for m in &r.materials {
            if !is_valid_name(crate::strip_mb_prefix(m)) {
                push(Severity::Error, format!("nome de material `{m}` inválido"));
            }
        }
        for cond in &r.when {
            match cond {
                Condition::MoistureAbove(v)
                | Condition::MoistureBelow(v)
                | Condition::FuelShareBelow(v)
                | Condition::DamageAbove(v)
                | Condition::DamageBelow(v)
                    if !(0.0..=1.0).contains(v) =>
                {
                    push(
                        Severity::Error,
                        format!("limiar {v} fora de 0..1 em {cond:?}"),
                    );
                }
                Condition::FuelAbove(v) | Condition::FuelBelow(v) if *v < 0.0 => {
                    push(Severity::Error, format!("combustível negativo em {cond:?}"));
                }
                Condition::Near {
                    radius, materials, ..
                }
                | Condition::NotNear { radius, materials } => {
                    if !(*radius >= 0.0 && radius.is_finite()) {
                        push(
                            Severity::Error,
                            format!("folga de vizinhança deve ser >= 0, encontrou {radius}"),
                        );
                    } else if *radius > 2.0 {
                        push(
                            Severity::Warning,
                            format!("raio de vizinhança {radius} m é grande e deixa a regra lenta"),
                        );
                    }
                    if materials.is_empty() {
                        push(
                            Severity::Error,
                            "condição de vizinhança sem materiais".to_string(),
                        );
                    }
                }
                c if c.is_temperature() => {
                    let v = match c {
                        Condition::TemperatureAbove(v)
                        | Condition::TemperatureBelow(v)
                        | Condition::AboveMelting(v)
                        | Condition::BelowMelting(v)
                        | Condition::AboveBoiling(v)
                        | Condition::BelowBoiling(v)
                        | Condition::AboveIgnition(v)
                        | Condition::BelowIgnition(v) => *v,
                        _ => 0.0,
                    };
                    if v.is_nan() {
                        push(Severity::Error, "temperatura NaN".to_string());
                    }
                }
                _ => {}
            }
        }
        let becomes = r
            .then
            .iter()
            .filter(|a| matches!(a, Action::Become { .. }))
            .count();
        if becomes > 1 {
            push(
                Severity::Error,
                "mais de uma ação `Become`: uma regra troca o material uma vez só".to_string(),
            );
        }
        if becomes == 1
            && let Some(pos) = r
                .then
                .iter()
                .position(|a| matches!(a, Action::Become { .. }))
            && pos + 1 != r.then.len()
        {
            push(
                Severity::Warning,
                "ações depois de `Become` rodam já com o material novo".to_string(),
            );
        }
        for a in &r.then {
            let frac = |v: f32| (0.0..=1.0).contains(&v);
            match a {
                Action::Become {
                    latent_heat,
                    fuel_fraction,
                    ..
                } => {
                    if *latent_heat != 0.0 && r.temperature_reference().is_none() {
                        push(
                            Severity::Warning,
                            "calor latente sem condição de temperatura: será descontado de uma \
                             vez, sem patamar"
                                .to_string(),
                        );
                    }
                    if let Some(f) = fuel_fraction
                        && !frac(*f)
                    {
                        push(Severity::Error, format!("`fuel_fraction` {f} fora de 0..1"));
                    }
                }
                Action::SetPhase { latent_heat, .. } => {
                    if *latent_heat != 0.0 && r.temperature_reference().is_none() {
                        push(
                            Severity::Warning,
                            "calor latente sem condição de temperatura: será descontado de uma \
                             vez, sem patamar"
                                .to_string(),
                        );
                    }
                }
                Action::Ignite {
                    fuel_fraction,
                    flame_flux_max,
                    ..
                } => {
                    if !frac(*fuel_fraction) {
                        push(
                            Severity::Error,
                            format!("`fuel_fraction` {fuel_fraction} fora de 0..1"),
                        );
                    }
                    if flame_flux_max.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                        push(
                            Severity::Error,
                            format!(
                                "`flame_flux_max` deve ser > 0 (W/m²; `inf` = sem teto), \
                                 encontrou {flame_flux_max}"
                            ),
                        );
                    }
                }
                Action::Burn {
                    rate,
                    share_fraction,
                    share_radius,
                    smoke_fraction,
                    smoke_particle_mass,
                    smoke_radius,
                    wet_penalty,
                    max_temperature,
                    radiant_fraction,
                    plume_fraction,
                    flame_reach,
                    ..
                } => {
                    for (n, v) in [
                        ("radiant_fraction", *radiant_fraction),
                        ("plume_fraction", *plume_fraction),
                    ] {
                        if !frac(v) {
                            push(Severity::Error, format!("`{n}` {v} fora de 0..1"));
                        }
                    }
                    if share_fraction + radiant_fraction + plume_fraction > 1.0 + 1e-4 {
                        push(
                            Severity::Warning,
                            "`share_fraction` + `radiant_fraction` + `plume_fraction` passa de 1: \
                             as frações da chama são reduzidas para caber"
                                .to_string(),
                        );
                    }
                    if !(*flame_reach >= 0.0 && flame_reach.is_finite()) {
                        push(
                            Severity::Error,
                            format!("`flame_reach` deve ser >= 0, encontrou {flame_reach}"),
                        );
                    } else if *radiant_fraction + *plume_fraction > 0.0 && *flame_reach <= 0.0 {
                        push(
                            Severity::Warning,
                            "frações da chama sem `flame_reach` são ignoradas (o calor fica na \
                             partícula)"
                                .to_string(),
                        );
                    } else if *flame_reach > 6.0 {
                        push(
                            Severity::Warning,
                            format!(
                                "alcance da chama {flame_reach} m é grande e deixa a queima lenta"
                            ),
                        );
                    }
                    if !(*rate > 0.0 && rate.is_finite()) {
                        push(
                            Severity::Error,
                            format!("taxa de queima deve ser > 0, encontrou {rate}"),
                        );
                    }
                    for (n, v) in [
                        ("share_fraction", *share_fraction),
                        ("smoke_fraction", *smoke_fraction),
                        ("wet_penalty", *wet_penalty),
                    ] {
                        if !frac(v) {
                            push(Severity::Error, format!("`{n}` {v} fora de 0..1"));
                        }
                    }
                    if *share_fraction > 0.0 && *share_radius <= 0.0 {
                        push(
                            Severity::Error,
                            "`share_fraction` > 0 exige `share_radius` > 0".to_string(),
                        );
                    }
                    if *smoke_particle_mass <= 0.0 || *smoke_radius <= 0.0 {
                        push(
                            Severity::Error,
                            "massa e raio da fumaça devem ser > 0".to_string(),
                        );
                    }
                    if max_temperature.is_nan() {
                        push(Severity::Error, "`max_temperature` NaN".to_string());
                    }
                }
                Action::DryByHeat {
                    latent_heat,
                    latent_per_moisture,
                    particle_mass,
                    ..
                } => {
                    if *latent_heat <= 0.0
                        || *particle_mass <= 0.0
                        || !latent_per_moisture.is_finite()
                        || *latent_per_moisture < 0.0
                    {
                        push(
                            Severity::Error,
                            "calor latente e massa emitida devem ser > 0, e o por umidade, >= 0"
                                .to_string(),
                        );
                    }
                }
                Action::Evaporate {
                    rate,
                    cooling,
                    latent_heat,
                    ..
                } => {
                    if *rate < 0.0 || !frac(*cooling) || *latent_heat < 0.0 {
                        push(
                            Severity::Error,
                            "taxa >= 0, `cooling` em 0..1 e calor latente >= 0".to_string(),
                        );
                    }
                }
                Action::Replenish { target, rate } => {
                    if !frac(*target) || !(*rate >= 0.0 && rate.is_finite()) {
                        push(
                            Severity::Error,
                            "reposição precisa de alvo em 0..1 e taxa >= 0".to_string(),
                        );
                    }
                }
                Action::CoolWith {
                    from,
                    radius,
                    floor,
                } => {
                    if from.is_empty() || *radius < 0.0 || !floor.is_finite() {
                        push(
                            Severity::Error,
                            "esfriar precisa de materiais, folga >= 0 e piso finito".to_string(),
                        );
                    }
                }
                Action::Absorb { from, radius, rate } => {
                    if from.is_empty() || *radius < 0.0 || *rate < 0.0 {
                        push(
                            Severity::Error,
                            "absorção precisa de materiais, folga >= 0 e taxa >= 0".to_string(),
                        );
                    }
                }
                Action::Emit {
                    rate,
                    particle_mass,
                    radius,
                    ..
                } => {
                    if *rate < 0.0 || *particle_mass <= 0.0 || *radius <= 0.0 {
                        push(
                            Severity::Error,
                            "emissão precisa de taxa >= 0, massa > 0 e raio > 0".to_string(),
                        );
                    }
                }
                Action::Radiate { radius, emissivity } => {
                    if *radius <= 0.0 || !frac(*emissivity) {
                        push(
                            Severity::Error,
                            "radiação precisa de raio > 0 e emissividade em 0..1".to_string(),
                        );
                    }
                }
                Action::Heat(w) if !w.is_finite() => {
                    push(
                        Severity::Error,
                        "potência de `Heat` deve ser finita".to_string(),
                    );
                }
                _ => {}
            }
        }
        if let Some(reg) = registry {
            for m in r.referenced_materials() {
                if reg.try_id(&m).is_none() {
                    push(
                        Severity::Warning,
                        format!(
                            "material `{m}` não existe na tabela: a parte que o usa é ignorada"
                        ),
                    );
                }
            }
        }
    }
}
