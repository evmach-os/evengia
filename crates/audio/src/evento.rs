//! Entradas do áudio: eventos sonoros e a conversão a partir de [`sim_core::SimEvent`].
//!
//! A ligação com os eventos do mundo é [`crate::SomDoQuadro`], que traduz o que acontece em
//! [`AudioEvent`]. Para eventos físicos há [`de_sim_event`] (um para
//! um) e [`ConversorEventos`] (agrega por região, recomendado quando milhares de partículas
//! colidem no mesmo passo).

use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::{MaterialId, SimEvent};
use std::collections::BTreeMap;

/// Nome em minúsculas, sem espaços nas pontas e sem acentos (comparação de nomes de dados).
pub(crate) fn normalizar(nome: &str) -> String {
    nome.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            outro => outro,
        })
        .collect()
}

/// Categoria sonora de um material: decide timbre de impacto, quebra e passo.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum CategoriaMaterial {
    /// Pedra, rocha, tijolo, concreto.
    Pedra,
    /// Madeira, galhos, tábuas.
    Madeira,
    /// Metais.
    Metal,
    /// Carne, pele, músculo (corpos).
    Carne,
    /// Água e outros líquidos.
    Agua,
    /// Terra, areia, lama, cascalho, neve.
    Terra,
    /// Vidro, cerâmica, cristal.
    Vidro,
    /// Tecido, couro, folhas.
    Tecido,
    /// Gelo.
    Gelo,
    /// Sem categoria conhecida (timbre neutro).
    #[default]
    Generico,
}

impl CategoriaMaterial {
    /// Todas as categorias, em ordem estável.
    pub const TODAS: [CategoriaMaterial; 10] = [
        CategoriaMaterial::Pedra,
        CategoriaMaterial::Madeira,
        CategoriaMaterial::Metal,
        CategoriaMaterial::Carne,
        CategoriaMaterial::Agua,
        CategoriaMaterial::Terra,
        CategoriaMaterial::Vidro,
        CategoriaMaterial::Tecido,
        CategoriaMaterial::Gelo,
        CategoriaMaterial::Generico,
    ];

    /// Nome estável (minúsculo, sem acento).
    pub fn nome(self) -> &'static str {
        match self {
            CategoriaMaterial::Pedra => "pedra",
            CategoriaMaterial::Madeira => "madeira",
            CategoriaMaterial::Metal => "metal",
            CategoriaMaterial::Carne => "carne",
            CategoriaMaterial::Agua => "agua",
            CategoriaMaterial::Terra => "terra",
            CategoriaMaterial::Vidro => "vidro",
            CategoriaMaterial::Tecido => "tecido",
            CategoriaMaterial::Gelo => "gelo",
            CategoriaMaterial::Generico => "generico",
        }
    }

    /// Deduz a categoria pelo nome do material (ex.: `"granito"` → pedra, `"aco"` → metal).
    /// Útil para montar o mapeamento `MaterialId → categoria` a partir da tabela de materiais.
    /// Aceita o prefixo `mb:` do Blender/MPFB e nomes com ou sem acento.
    pub fn de_nome(nome: &str) -> Self {
        let n = nome.trim().to_lowercase();
        let n = n.strip_prefix("mb:").unwrap_or(&n);
        const REGRAS: &[(&[&str], CategoriaMaterial)] = &[
            (&["gelo", "ice"], CategoriaMaterial::Gelo),
            (
                &[
                    "vidro",
                    "cristal",
                    "ceramica",
                    "cerâmica",
                    "porcelana",
                    "glass",
                ],
                CategoriaMaterial::Vidro,
            ),
            (
                &[
                    "ferro",
                    "aco",
                    "aço",
                    "metal",
                    "cobre",
                    "bronze",
                    "ouro",
                    "prata",
                    "chumbo",
                    "aluminio",
                    "alumínio",
                    "lataria",
                    "latao",
                    "latão",
                    "iron",
                    "steel",
                ],
                CategoriaMaterial::Metal,
            ),
            (
                &[
                    "agua", "água", "liquido", "líquido", "oleo", "óleo", "sangue", "water",
                ],
                CategoriaMaterial::Agua,
            ),
            (
                &[
                    "pedra", "rocha", "granito", "marmore", "mármore", "basalto", "tijolo",
                    "concreto", "cimento", "seixo", "stone", "rock",
                ],
                CategoriaMaterial::Pedra,
            ),
            (
                &[
                    "madeira", "tronco", "galho", "casca", "cerne", "tabua", "tábua", "brasa",
                    "carvao", "carvão", "osso", "wood",
                ],
                CategoriaMaterial::Madeira,
            ),
            (
                &[
                    "carne", "pele", "musculo", "músculo", "gordura", "orgao", "órgão", "flesh",
                    "skin", "muscle",
                ],
                CategoriaMaterial::Carne,
            ),
            (
                &[
                    "terra", "areia", "barro", "lama", "argila", "cascalho", "solo", "grama",
                    "neve", "poeira", "dirt", "sand", "mud", "snow",
                ],
                CategoriaMaterial::Terra,
            ),
            (
                &[
                    "tecido", "pano", "couro", "algodao", "algodão", "corda", "folha", "papel",
                    "cloth", "leather",
                ],
                CategoriaMaterial::Tecido,
            ),
        ];
        for (chaves, cat) in REGRAS {
            if chaves.iter().any(|c| n.contains(c)) {
                return *cat;
            }
        }
        if n == "la" || n == "lã" {
            return CategoriaMaterial::Tecido;
        }
        CategoriaMaterial::Generico
    }

    /// Dureza relativa (decide qual lado de um impacto define o timbre).
    pub fn dureza(self) -> u8 {
        match self {
            CategoriaMaterial::Metal => 9,
            CategoriaMaterial::Vidro => 8,
            CategoriaMaterial::Gelo => 7,
            CategoriaMaterial::Pedra => 6,
            CategoriaMaterial::Madeira => 5,
            CategoriaMaterial::Generico => 4,
            CategoriaMaterial::Terra => 3,
            CategoriaMaterial::Carne => 2,
            CategoriaMaterial::Tecido => 1,
            CategoriaMaterial::Agua => 0,
        }
    }
}

/// Identidade de uma fonte contínua (fogo, correnteza, vento local). Eventos com o mesmo id
/// atualizam o mesmo som em vez de criar outro.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct FonteId(pub u64);

/// De onde vem o vento.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum OrigemVento {
    /// Vento ambiente global, sem posição (estéreo largo, envolve o ouvinte).
    #[default]
    Global,
    /// Vento localizado (fresta, desfiladeiro), espacializado.
    Local {
        /// Fonte contínua.
        fonte: FonteId,
        /// Posição, m.
        pos: Vec3,
    },
}

/// Evento sonoro de entrada. Posições em metros, no mesmo referencial do [`crate::Listener`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AudioEvent {
    /// Impacto entre corpos (síntese modal). Intensidade pelo impulso.
    Impacto {
        /// Ponto do impacto.
        pos: Vec3,
        /// Impulso normal, N·s.
        impulso: f32,
        /// Categoria do material mais duro do contato.
        categoria: CategoriaMaterial,
    },
    /// Algo quebrou, rasgou ou trincou (estalo + ruído + detritos).
    Quebra {
        /// Ponto.
        pos: Vec3,
        /// Categoria do material.
        categoria: CategoriaMaterial,
    },
    /// Respingo de líquido.
    Respingo {
        /// Ponto.
        pos: Vec3,
        /// Velocidade do líquido, m/s.
        velocidade: f32,
    },
    /// Começo de um fogo (ou mais combustível no mesmo fogo, se o id já existe).
    FogoInicio {
        /// Fonte contínua.
        fonte: FonteId,
        /// Posição.
        pos: Vec3,
        /// Intensidade 0..1.
        intensidade: f32,
    },
    /// Nova intensidade/posição de um fogo (cria a fonte se ela não existir).
    FogoIntensidade {
        /// Fonte contínua.
        fonte: FonteId,
        /// Posição.
        pos: Vec3,
        /// Intensidade 0..1.
        intensidade: f32,
    },
    /// O fogo apagou (o som some em ~1 s).
    FogoFim {
        /// Fonte contínua.
        fonte: FonteId,
    },
    /// Vento: velocidade em m/s (0 desliga), rajadas 0..1 (variação), global ou localizado.
    Vento {
        /// Velocidade média, m/s.
        velocidade: f32,
        /// Quanto a intensidade varia em rajadas, 0..1.
        rajadas: f32,
        /// Global ou localizado.
        origem: OrigemVento,
    },
    /// Água corrente (rio, cachoeira, cano). Vazão em m³/s; 0 encerra a fonte.
    AguaCorrente {
        /// Fonte contínua.
        fonte: FonteId,
        /// Posição.
        pos: Vec3,
        /// Vazão, m³/s.
        vazao: f32,
    },
    /// Um corpo raspando noutro. Intensidade 0 encerra a fonte.
    Raspagem {
        /// Fonte contínua.
        fonte: FonteId,
        /// Ponto do contato.
        pos: Vec3,
        /// Categoria do material mais duro do par.
        categoria: CategoriaMaterial,
        /// Intensidade 0..1.
        intensidade: f32,
    },
    /// Passo de um personagem.
    Passo {
        /// Posição do pé.
        pos: Vec3,
        /// Categoria do chão.
        categoria: CategoriaMaterial,
        /// Força do passo 0..1 (0,5 = andar, 1 = correr/pular).
        intensidade: f32,
    },
    /// Som de interface pelo nome (registrado com `AudioEngine::registrar_som_interface`;
    /// sem registro, toca um bipe sintetizado: `clique`, `confirmar`, `cancelar`, `erro`...).
    Interface {
        /// Nome do som.
        nome: String,
    },
}

impl AudioEvent {
    /// Posição do evento, se ele for espacial.
    pub fn posicao(&self) -> Option<Vec3> {
        match self {
            AudioEvent::Impacto { pos, .. }
            | AudioEvent::Quebra { pos, .. }
            | AudioEvent::Respingo { pos, .. }
            | AudioEvent::FogoInicio { pos, .. }
            | AudioEvent::FogoIntensidade { pos, .. }
            | AudioEvent::AguaCorrente { pos, .. }
            | AudioEvent::Raspagem { pos, .. }
            | AudioEvent::Passo { pos, .. } => Some(*pos),
            AudioEvent::Vento {
                origem: OrigemVento::Local { pos, .. },
                ..
            } => Some(*pos),
            AudioEvent::Vento { .. }
            | AudioEvent::FogoFim { .. }
            | AudioEvent::Interface { .. } => None,
        }
    }

    /// Fonte contínua a que o evento se refere, se houver.
    pub fn fonte(&self) -> Option<FonteId> {
        match self {
            AudioEvent::FogoInicio { fonte, .. }
            | AudioEvent::FogoIntensidade { fonte, .. }
            | AudioEvent::FogoFim { fonte }
            | AudioEvent::AguaCorrente { fonte, .. }
            | AudioEvent::Raspagem { fonte, .. } => Some(*fonte),
            AudioEvent::Vento {
                origem: OrigemVento::Local { fonte, .. },
                ..
            } => Some(*fonte),
            _ => None,
        }
    }

    /// Nome estável do tipo (ex.: `"audio.impacto"`), para logs e ferramentas.
    pub fn tipo(&self) -> &'static str {
        match self {
            AudioEvent::Impacto { .. } => "audio.impacto",
            AudioEvent::Quebra { .. } => "audio.quebra",
            AudioEvent::Respingo { .. } => "audio.respingo",
            AudioEvent::FogoInicio { .. } => "audio.fogo_inicio",
            AudioEvent::FogoIntensidade { .. } => "audio.fogo_intensidade",
            AudioEvent::FogoFim { .. } => "audio.fogo_fim",
            AudioEvent::Vento { .. } => "audio.vento",
            AudioEvent::AguaCorrente { .. } => "audio.agua_corrente",
            AudioEvent::Raspagem { .. } => "audio.raspagem",
            AudioEvent::Passo { .. } => "audio.passo",
            AudioEvent::Interface { .. } => "audio.interface",
        }
    }
}

/// Converte um evento da simulação em evento sonoro, um para um.
///
/// `categoria` mapeia `MaterialId → CategoriaMaterial` (por exemplo, a partir dos nomes da
/// tabela de materiais com [`CategoriaMaterial::de_nome`]). Fogo usa o índice da partícula como
/// [`FonteId`]. Mudanças de fase não geram som (retorna `None`).
pub fn de_sim_event<F>(evento: &SimEvent, categoria: F) -> Option<AudioEvent>
where
    F: Fn(MaterialId) -> CategoriaMaterial,
{
    match evento {
        SimEvent::Impact {
            pos,
            impulse,
            material,
            other,
        } => {
            let (a, b) = (categoria(*material), categoria(*other));
            if a == CategoriaMaterial::Agua && b == CategoriaMaterial::Agua {
                return Some(AudioEvent::Respingo {
                    pos: *pos,
                    velocidade: velocidade_de_impulso(*impulse),
                });
            }
            let cat = if a.dureza() >= b.dureza() { a } else { b };
            Some(AudioEvent::Impacto {
                pos: *pos,
                impulso: *impulse,
                categoria: cat,
            })
        }
        SimEvent::Break { pos, material, .. } => Some(AudioEvent::Quebra {
            pos: *pos,
            categoria: categoria(*material),
        }),
        SimEvent::Ignition { particle, pos, .. } => Some(AudioEvent::FogoInicio {
            fonte: FonteId(*particle as u64),
            pos: *pos,
            intensidade: 0.35,
        }),
        SimEvent::Extinguish { particle, .. } => Some(AudioEvent::FogoFim {
            fonte: FonteId(*particle as u64),
        }),
        SimEvent::Splash { pos, speed, .. } => Some(AudioEvent::Respingo {
            pos: *pos,
            velocidade: *speed,
        }),
        SimEvent::PhaseChange { .. } => None,
    }
}

/// Velocidade equivalente de respingo para um impulso de líquido (heurística).
pub(crate) fn velocidade_de_impulso(impulso: f32) -> f32 {
    (impulso.max(0.0) * 20.0).sqrt().min(15.0)
}

type Celula = (i32, i32, i32);

/// Conversor com estado que agrega eventos físicos por célula espacial.
///
/// Num mesmo lote (um passo da simulação), impactos da mesma célula e categoria viram um só
/// (impulsos somados, posição média ponderada), respingos viram o mais forte, quebras viram
/// uma por célula e categoria. Fogo vira uma fonte por célula, com intensidade crescente com o
/// número de partículas queimando; a fonte acaba quando a última partícula da célula apaga.
#[derive(Clone, Debug)]
pub struct ConversorEventos {
    /// Lado da célula de agregação, m.
    pub tamanho_celula: f32,
    /// Impulso mínimo para gerar som, N·s.
    pub impulso_minimo: f32,
    /// Velocidade mínima de respingo, m/s.
    pub velocidade_minima_respingo: f32,
    fogo_celulas: BTreeMap<Celula, u32>,
    fogo_particulas: BTreeMap<u32, Celula>,
}

impl Default for ConversorEventos {
    fn default() -> Self {
        Self::new()
    }
}

impl ConversorEventos {
    /// Conversor com células de 2 m e limiares padrão.
    pub fn new() -> Self {
        Self {
            tamanho_celula: 2.0,
            impulso_minimo: 0.002,
            velocidade_minima_respingo: 0.5,
            fogo_celulas: BTreeMap::new(),
            fogo_particulas: BTreeMap::new(),
        }
    }

    fn celula(&self, p: Vec3) -> Celula {
        let s = self.tamanho_celula.max(0.01);
        (
            (p.x / s).floor() as i32,
            (p.y / s).floor() as i32,
            (p.z / s).floor() as i32,
        )
    }

    fn centro(&self, c: Celula) -> Vec3 {
        let s = self.tamanho_celula.max(0.01);
        Vec3::new(c.0 as f32 + 0.5, c.1 as f32 + 0.5, c.2 as f32 + 0.5) * s
    }

    /// Id de fonte de fogo de uma célula (bit 63 ligado, para não colidir com ids diretos).
    fn fonte_celula(c: Celula) -> FonteId {
        let m = |v: i32| (v as u32 as u64) & 0x1F_FFFF;
        FonteId((1u64 << 63) | (m(c.0) << 42) | (m(c.1) << 21) | m(c.2))
    }

    fn intensidade_fogo(n: u32) -> f32 {
        1.0 - (-(n as f32) / 6.0).exp()
    }

    /// Número de células com fogo ativo.
    pub fn fogos_ativos(&self) -> usize {
        self.fogo_celulas.len()
    }

    /// Converte um lote de eventos (normalmente os de um passo) e acrescenta em `saida`.
    pub fn converter<F>(&mut self, eventos: &[SimEvent], categoria: F, saida: &mut Vec<AudioEvent>)
    where
        F: Fn(MaterialId) -> CategoriaMaterial,
    {
        // (célula, categoria) → (soma de pos·impulso, soma de impulso)
        let mut impactos: BTreeMap<(Celula, CategoriaMaterial), (Vec3, f32)> = BTreeMap::new();
        let mut respingos: BTreeMap<Celula, (Vec3, f32)> = BTreeMap::new();
        let mut quebras: BTreeMap<(Celula, CategoriaMaterial), Vec3> = BTreeMap::new();
        let mut fogo_mudou: BTreeMap<Celula, ()> = BTreeMap::new();

        for ev in eventos {
            match ev {
                SimEvent::Impact {
                    pos,
                    impulse,
                    material,
                    other,
                } => {
                    if *impulse < self.impulso_minimo {
                        continue;
                    }
                    let (a, b) = (categoria(*material), categoria(*other));
                    let c = self.celula(*pos);
                    if a == CategoriaMaterial::Agua && b == CategoriaMaterial::Agua {
                        let v = velocidade_de_impulso(*impulse);
                        let e = respingos.entry(c).or_insert((*pos, 0.0));
                        if v > e.1 {
                            *e = (*pos, v);
                        }
                        continue;
                    }
                    let cat = if a.dureza() >= b.dureza() { a } else { b };
                    let e = impactos.entry((c, cat)).or_insert((Vec3::ZERO, 0.0));
                    e.0 += *pos * *impulse;
                    e.1 += *impulse;
                }
                SimEvent::Break { pos, material, .. } => {
                    let c = self.celula(*pos);
                    quebras.entry((c, categoria(*material))).or_insert(*pos);
                }
                SimEvent::Splash { pos, speed, .. } => {
                    if *speed < self.velocidade_minima_respingo {
                        continue;
                    }
                    let c = self.celula(*pos);
                    let e = respingos.entry(c).or_insert((*pos, 0.0));
                    if *speed > e.1 {
                        *e = (*pos, *speed);
                    }
                }
                SimEvent::Ignition { particle, pos, .. } => {
                    if self.fogo_particulas.contains_key(particle) {
                        continue;
                    }
                    let c = self.celula(*pos);
                    self.fogo_particulas.insert(*particle, c);
                    *self.fogo_celulas.entry(c).or_insert(0) += 1;
                    fogo_mudou.insert(c, ());
                }
                SimEvent::Extinguish { particle, .. } => {
                    if let Some(c) = self.fogo_particulas.remove(particle) {
                        if let Some(n) = self.fogo_celulas.get_mut(&c) {
                            *n = n.saturating_sub(1);
                        }
                        fogo_mudou.insert(c, ());
                    }
                }
                SimEvent::PhaseChange { .. } => {}
            }
        }

        for ((_, cat), (soma_pos, soma_imp)) in impactos {
            if soma_imp <= 0.0 {
                continue;
            }
            saida.push(AudioEvent::Impacto {
                pos: soma_pos / soma_imp,
                impulso: soma_imp,
                categoria: cat,
            });
        }
        for ((_, cat), pos) in quebras {
            saida.push(AudioEvent::Quebra {
                pos,
                categoria: cat,
            });
        }
        for (_, (pos, v)) in respingos {
            saida.push(AudioEvent::Respingo { pos, velocidade: v });
        }
        for (c, ()) in fogo_mudou {
            let n = self.fogo_celulas.get(&c).copied().unwrap_or(0);
            let fonte = Self::fonte_celula(c);
            if n == 0 {
                self.fogo_celulas.remove(&c);
                saida.push(AudioEvent::FogoFim { fonte });
            } else {
                saida.push(AudioEvent::FogoIntensidade {
                    fonte,
                    pos: self.centro(c),
                    intensidade: Self::intensidade_fogo(n),
                });
            }
        }
    }

    /// Emite de novo a intensidade de todos os fogos ativos (depois de o mixer ter parado os
    /// efeitos, por exemplo numa pausa).
    pub fn reemitir(&self, saida: &mut Vec<AudioEvent>) {
        for (c, n) in &self.fogo_celulas {
            saida.push(AudioEvent::FogoIntensidade {
                fonte: Self::fonte_celula(*c),
                pos: self.centro(*c),
                intensidade: Self::intensidade_fogo(*n),
            });
        }
    }

    /// Encerra todos os fogos acompanhados (ex.: troca de cena) e emite os `FogoFim`.
    pub fn encerrar(&mut self, saida: &mut Vec<AudioEvent>) {
        for (c, _) in std::mem::take(&mut self.fogo_celulas) {
            saida.push(AudioEvent::FogoFim {
                fonte: Self::fonte_celula(c),
            });
        }
        self.fogo_particulas.clear();
    }
}
