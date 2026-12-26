//! Eras com genoma sobre a população agregada do mundo ("genoma, reprodução e seleção nas eras,
//! como processos do mundo agregado").
//!
//! [`PopulacaoGenetica`] guarda os genomas de uma espécie do agregado (ex.: `lagarto`) — um
//! conjunto de indivíduos representativos cujo tamanho acompanha a população agregada — e
//! implementa [`PopulationHost`]. A cada era ([`PopulacaoGenetica::avancar`]):
//!
//! 1. o mundo avança `anos` pelo caminho das eras (`World::fast_forward_years`: clima, biomassa
//!    e população agregada logística, sem física);
//! 2. lê o ambiente do agregado ([`AmbienteEra`]): indivíduos da espécie, biomassa (comida) e o
//!    clima onde ela vive;
//! 3. calcula a aptidão de cada genoma ([`ModeloAptidao`]): tolerância térmica (gordura e
//!    tamanho), comida por indivíduo contra a necessidade (massa × metabolismo, força para buscar)
//!    e a locomoção medida dos indivíduos amostrados no nível ativo;
//! 4. aplica [`era_step`]: morrem os menos aptos (a mortalidade sobe quando a população agregada
//!    encolhe), nascem filhos por cruzamento e mutação e alguns imitam um traço da
//!    [`CulturalMemory`].
//!
//! Aprendizado: o exemplo `eras_evolucao` sobe alguns indivíduos ao nível ativo (corpo gerado do
//! genoma com `bodies::generate_from_genome`), mede a distância que andam, refina a política
//! herdada com uma ES curta ([`crate::es::refine`]) e grava o ganho na cultura
//! ([`PopulacaoGenetica::registrar_aprendizado`]).
//!
//! Limite atual: o `world` só expõe o agregado para leitura, então os genes não voltam para os
//! parâmetros da espécie no agregado (`SpeciesParams`); o agregado dita o ambiente e o tamanho
//! da população, e a seleção acontece aqui.

use crate::culture::{CulturalMemory, CultureConfig};
use crate::eras::{Birth, EraConfig, EraReport, IndividualId, PopulationHost, era_step};
use crate::genome::{BodyGenes, Genome, species_base};
use crate::policy::{Mlp, MlpShape};
use bodies::def::{BodyParams, Species};
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, Vec3};
use std::collections::BTreeMap;
use world::World;

/// Ambiente lido do mundo agregado no fim de uma era.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AmbienteEra {
    /// Ano do mundo.
    pub ano: f64,
    /// Indivíduos da espécie no agregado.
    pub populacao: f64,
    /// Biomassa total do agregado, kg.
    pub biomassa_kg: f64,
    /// Temperatura do ar onde a espécie vive, °C.
    pub temperatura: f32,
    /// Umidade relativa do ar, 0..1.
    pub umidade: f32,
    /// De onde vieram população e biomassa (`agregado`, `corpos ativos`, `vegetação ativa`).
    pub fonte: String,
}

impl AmbienteEra {
    /// Lê o ambiente do mundo para a espécie (clima no ponto `onde`). População = a do agregado
    /// mais os corpos da espécie ainda no nível ativo; biomassa = a do agregado ou, se o agregado
    /// não tiver (regiões ainda não agregadas), a massa da vegetação presente nas partículas
    /// (materiais `madeira`, `folha`, `grama`...). O campo `fonte` diz o que foi usado.
    pub fn ler<G: world::SceneGame>(world: &World<G>, especie: &str, onde: Vec3) -> Self {
        let m = world.lod_metrics().unwrap_or_default();
        let c = world.climate_at(onde);
        let agregada = m.populacao.get(especie).copied().unwrap_or(0.0);
        let ativos = world.bodies_extension().map_or(0, |b| {
            b.entities()
                .iter()
                .filter(|id| {
                    b.body(id)
                        .is_some_and(|r| r.ativo && r.especie.as_deref() == Some(especie))
                })
                .count()
        });
        let mut fonte = Vec::new();
        if agregada > 0.0 {
            fonte.push("população do agregado");
        }
        if ativos > 0 {
            fonte.push("corpos ativos");
        }
        let biomassa_kg = if m.biomassa_kg > 0.0 {
            fonte.push("biomassa do agregado");
            m.biomassa_kg
        } else {
            fonte.push("vegetação ativa");
            let p = &world.sim.particles;
            let kg: f64 = p
                .alive()
                .filter(|&i| {
                    let n = world.materiais.name(p.material[i as usize]);
                    ["madeira", "folha", "grama", "planta", "casca", "cerne"]
                        .iter()
                        .any(|v| n.contains(v))
                })
                .map(|i| {
                    let w = p.inv_mass[i as usize];
                    if w > 0.0 { 1.0 / w as f64 } else { 0.0 }
                })
                .sum();
            // a soma vazia dá −0
            kg + 0.0
        };
        Self {
            ano: world.clock.world_years(),
            populacao: agregada + ativos as f64,
            biomassa_kg,
            temperatura: c.temperatura,
            umidade: c.umidade_relativa,
            fonte: fonte.join(" + "),
        }
    }
}

/// Modelo de aptidão de um genoma no ambiente da era (valores críveis, não científicos).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModeloAptidao {
    /// Temperatura ótima de um indivíduo médio, °C.
    pub temperatura_otima: f32,
    /// Quanto a gordura relativa baixa a temperatura ótima, °C por unidade.
    pub gordura_frio: f32,
    /// Quanto o tamanho relativo baixa a temperatura ótima (Bergmann), °C por unidade.
    pub tamanho_frio: f32,
    /// Largura da tolerância térmica, °C.
    pub tolerancia: f32,
    /// Biomassa por indivíduo que sustenta um indivíduo médio, kg.
    pub biomassa_por_individuo: f64,
    /// Peso da locomoção medida (0..1) na aptidão.
    pub peso_locomocao: f32,
    /// Distância andada (m) que conta como locomoção plena.
    pub distancia_plena: f32,
}

impl Default for ModeloAptidao {
    fn default() -> Self {
        Self {
            temperatura_otima: 24.0,
            gordura_frio: 8.0,
            tamanho_frio: 5.0,
            tolerancia: 8.0,
            biomassa_por_individuo: 200.0,
            peso_locomocao: 0.3,
            distancia_plena: 2.0,
        }
    }
}

impl ModeloAptidao {
    /// Aptidão de um genoma (≥ 0): térmica × alimentação × locomoção.
    pub fn aptidao(&self, g: &Genome, amb: &AmbienteEra, locomocao: Option<f32>) -> f32 {
        let b = &g.body;
        let t_opt = self.temperatura_otima
            - self.gordura_frio * (b.fat - 1.0)
            - self.tamanho_frio * (b.height - 1.0);
        let z = (amb.temperatura - t_opt) / self.tolerancia.max(0.1);
        let termica = (-z * z).exp();
        let massa = b.height.powi(3) * (0.75 + 0.15 * b.muscle_strength + 0.10 * b.fat);
        let necessidade = (massa * b.metabolism).max(0.05);
        let oferta =
            (amb.biomassa_kg / amb.populacao.max(1.0) / self.biomassa_por_individuo) as f32;
        let busca = b.muscle_strength.sqrt() * b.metabolism.sqrt();
        let alimentacao = 1.0 - (-oferta * busca / necessidade).exp();
        let loc = locomocao
            .map(|d| (d / self.distancia_plena.max(1e-3)).clamp(0.0, 1.0))
            .unwrap_or(0.5);
        let w = self.peso_locomocao.clamp(0.0, 1.0);
        termica * alimentacao * (1.0 - w + w * loc)
    }
}

/// Um indivíduo representativo da população.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IndividuoGenetico {
    /// Genoma.
    pub genome: Genome,
    /// Corpo expresso.
    pub corpo: BodyParams,
    /// Política de partida (herdada + cultura); refinada se o indivíduo aprendeu.
    pub politica: Vec<f32>,
    /// Ano de nascimento.
    pub nascido: f64,
    /// Aptidão da última era.
    pub aptidao: f32,
    /// Distância andada quando foi amostrado no nível ativo, m.
    pub locomocao: Option<f32>,
    /// Ganho do aprendizado durante a vida.
    pub aprendizado: Option<f32>,
    /// Traço cultural imitado ao nascer.
    pub traco: Option<u64>,
}

/// Resumo de uma era.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegistroEra {
    /// Ambiente lido do agregado.
    pub ambiente: AmbienteEra,
    /// Indivíduos representativos depois da reprodução.
    pub representativos: usize,
    /// Mortes, nascimentos e imitações da era.
    pub mortes: usize,
    /// Nascimentos.
    pub nascimentos: usize,
    /// Nascimentos que imitaram cultura.
    pub imitacoes: usize,
    /// Aptidão média e melhor (antes da reprodução).
    pub aptidao_media: f32,
    /// Melhor aptidão.
    pub aptidao_melhor: f32,
    /// Genes médios: altura, força, gordura, metabolismo (relativos).
    pub genes: [f32; 4],
    /// Altura média expressa, m.
    pub altura_m: f32,
    /// Traços na memória cultural.
    pub tracos: usize,
}

/// População genética de uma espécie do agregado (ver o módulo).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PopulacaoGenetica {
    /// Espécie no agregado.
    pub especie: String,
    /// Indivíduos representativos, por id.
    pub individuos: BTreeMap<IndividualId, IndividuoGenetico>,
    /// Mínimo e máximo de representativos.
    pub limites: (usize, usize),
    /// Memória cultural da espécie.
    pub cultura: CulturalMemory,
    /// Reprodução e seleção.
    pub config: EraConfig,
    /// Aptidão.
    pub modelo: ModeloAptidao,
    /// Onde a espécie vive (clima lido aqui).
    pub onde: Vec3,
    /// Proporções que não mutam (ex.: `legs`, o número de pernas: mudar a forma do corpo mudaria
    /// o tamanho da observação e da ação da política).
    pub fixas: BTreeMap<String, f32>,
    /// Histórico, uma entrada por era.
    pub historico: Vec<RegistroEra>,
    capacidade: usize,
    proximo: IndividualId,
    ano: f64,
    populacao_anterior: f64,
    rng: DetRng,
}

impl PopulationHost for PopulacaoGenetica {
    fn living(&self) -> Vec<IndividualId> {
        self.individuos.keys().copied().collect()
    }

    fn genome(&self, id: IndividualId) -> Option<&Genome> {
        self.individuos.get(&id).map(|i| &i.genome)
    }

    fn fitness(&self, id: IndividualId) -> f32 {
        self.individuos
            .get(&id)
            .map_or(f32::NEG_INFINITY, |i| i.aptidao)
    }

    fn capacity(&self) -> usize {
        self.capacidade
    }

    fn spawn(&mut self, b: Birth) -> IndividualId {
        let id = self.proximo;
        self.proximo += 1;
        self.individuos.insert(
            id,
            IndividuoGenetico {
                politica: b.policy.params().to_vec(),
                genome: b.genome,
                corpo: b.body,
                nascido: self.ano,
                aptidao: 0.0,
                locomocao: None,
                aprendizado: None,
                traco: b.cultural_trait,
            },
        );
        id
    }

    fn remove(&mut self, id: IndividualId) {
        self.individuos.remove(&id);
    }
}

impl PopulacaoGenetica {
    /// População inicial de `n` genomas aleatórios em torno de `corpo` (espécie, proporções), com
    /// a política inicial `politica` (forma e pesos de partida, ex.: a política treinada da
    /// criatura) levemente mutada em cada um. As proporções em `fixas` ficam fora do genoma.
    pub fn new(
        especie: &str,
        corpo: &BodyParams,
        fixas: &[&str],
        politica: &Mlp,
        n: usize,
        config: EraConfig,
        seed: u64,
    ) -> Self {
        let mut rng = DetRng::new(seed);
        let (h0, _, _) = species_base(corpo.species);
        let fixas: BTreeMap<String, f32> = corpo
            .proportions
            .iter()
            .filter(|(k, _)| fixas.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let base = BodyGenes {
            species: corpo.species,
            height: corpo.height / h0,
            muscle_strength: corpo.muscle_strength,
            fat: corpo.fat,
            metabolism: corpo.metabolism,
            proportions: corpo
                .proportions
                .iter()
                .filter(|(k, _)| !fixas.contains_key(*k))
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
        };
        let mut individuos = BTreeMap::new();
        for id in 0..n as u64 {
            let mut g = Genome::new(base.clone(), politica);
            g.mutation_rate = 0.3;
            g.mutate(&mut rng, &config.limits);
            let (body, mlp) = g
                .express()
                .unwrap_or_else(|_| (corpo.clone(), politica.clone()));
            individuos.insert(
                id,
                IndividuoGenetico {
                    politica: mlp.params().to_vec(),
                    genome: g,
                    corpo: body,
                    nascido: 0.0,
                    aptidao: 0.0,
                    locomocao: None,
                    aprendizado: None,
                    traco: None,
                },
            );
        }
        Self {
            especie: especie.into(),
            individuos,
            limites: (8, 64),
            cultura: CulturalMemory::new(CultureConfig {
                capacity: 32,
                fidelity: 0.8,
                noise: 0.05,
                ..CultureConfig::default()
            }),
            config,
            modelo: ModeloAptidao::default(),
            onde: Vec3::ZERO,
            fixas,
            historico: Vec::new(),
            capacidade: n,
            proximo: n as u64,
            ano: 0.0,
            populacao_anterior: -1.0,
            rng,
        }
    }

    /// Forma da política dos genomas.
    pub fn policy_shape(&self) -> Option<&MlpShape> {
        self.individuos
            .values()
            .next()
            .map(|i| &i.genome.policy_shape)
    }

    /// Os `k` indivíduos mais aptos (para subir ao nível ativo), do mais apto ao menos.
    pub fn amostra(&self, k: usize) -> Vec<IndividualId> {
        let mut v: Vec<(IndividualId, f32)> = self
            .individuos
            .iter()
            .map(|(id, i)| (*id, i.aptidao))
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter().take(k).map(|x| x.0).collect()
    }

    /// Registra o que um indivíduo amostrado fez no nível ativo: a distância andada (entra na
    /// aptidão) e, se aprendeu, a política refinada (vai para a cultura com o ganho).
    pub fn registrar_aprendizado(
        &mut self,
        id: IndividualId,
        distancia: f32,
        aprendida: Option<(&Mlp, f32)>,
    ) {
        let era = self.historico.len() as u32;
        let tarefa = self.config.task.clone();
        let Some(ind) = self.individuos.get_mut(&id) else {
            return;
        };
        ind.locomocao = Some(distancia);
        if let Some((m, ganho)) = aprendida {
            ind.aprendizado = Some(ganho);
            if let Ok(herdada) =
                Mlp::from_params(ind.genome.policy_shape.clone(), ind.politica.clone())
            {
                self.cultura.record(id, era, &tarefa, &herdada, m, ganho);
            }
            ind.politica = m.params().to_vec();
        }
    }

    /// Uma era: avança o mundo `anos`, lê o ambiente, calcula a aptidão e reproduz.
    pub fn avancar<G: world::SceneGame>(&mut self, world: &mut World<G>, anos: f64) -> RegistroEra {
        world.fast_forward_years(anos);
        let amb = AmbienteEra::ler(world, &self.especie, self.onde);
        self.aplicar(amb)
    }

    /// Uma era a partir de um ambiente já lido (sem mundo: testes, ferramentas).
    pub fn aplicar(&mut self, amb: AmbienteEra) -> RegistroEra {
        self.ano = amb.ano;
        let (lo, hi) = self.limites;
        self.capacidade = (amb.populacao.round() as usize).clamp(lo, hi);
        let modelo = self.modelo.clone();
        for i in self.individuos.values_mut() {
            i.aptidao = modelo.aptidao(&i.genome, &amb, i.locomocao);
        }
        let antes = self.populacao_anterior;
        self.populacao_anterior = amb.populacao;
        // a mortalidade acompanha o agregado: população encolhendo → mais mortes
        let mut cfg = self.config.clone();
        if antes > 0.0 && amb.populacao < antes {
            let queda = (1.0 - amb.populacao / antes) as f32;
            cfg.mortality = (cfg.mortality + queda).min(0.9);
        }
        let mut rng = self.rng.clone();
        let mut cultura = std::mem::take(&mut self.cultura);
        let r: EraReport = era_step(self, &cfg, Some(&mut cultura), &mut rng);
        self.cultura = cultura;
        self.rng = rng;
        let n = self.individuos.len().max(1) as f32;
        let mut genes = [0.0f32; 4];
        let mut altura = 0.0;
        for i in self.individuos.values() {
            let b = &i.genome.body;
            genes[0] += b.height / n;
            genes[1] += b.muscle_strength / n;
            genes[2] += b.fat / n;
            genes[3] += b.metabolism / n;
            altura += i.corpo.height / n;
        }
        let reg = RegistroEra {
            ambiente: amb,
            representativos: self.individuos.len(),
            mortes: r.deaths,
            nascimentos: r.births,
            imitacoes: r.imitations,
            aptidao_media: r.mean_fitness,
            aptidao_melhor: r.best_fitness,
            genes,
            altura_m: altura,
            tracos: self.cultura.traits().len(),
        };
        self.historico.push(reg.clone());
        reg
    }
}

impl PopulacaoGenetica {
    /// Parâmetros de corpo de um indivíduo prontos para o gerador
    /// (`bodies::generate_from_genome`), com as proporções fixas de volta.
    pub fn corpo(&self, id: IndividualId) -> Option<BodyParams> {
        let i = self.individuos.get(&id)?;
        let mut b = i
            .genome
            .express()
            .map(|(b, _)| b)
            .unwrap_or_else(|_| BodyParams {
                species: Species::Critter,
                ..BodyParams::default()
            });
        b.proportions.extend(self.fixas.clone());
        Some(b)
    }

    /// Política de partida de um indivíduo (herdada + cultura, ou a refinada).
    pub fn politica(&self, id: IndividualId) -> Option<Mlp> {
        let i = self.individuos.get(&id)?;
        Mlp::from_params(i.genome.policy_shape.clone(), i.politica.clone()).ok()
    }
}
