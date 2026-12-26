//! Entidades comuns (não feitas de partículas): modelos com malha e textura, sprites 2D e
//! emissores de efeito, com corpo rígido, personagem ou veículo. Ver docs/CONTRACTS.md.
//!
//! Todo modelo com física declara `material`: massa, som e atrito saem dele, e é o que permitirá
//! trocar a malha por partículas no futuro sem mudar as cenas.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Ajustes da física rígida: da cena, ou de `configuracoes.rigidos` do manifesto do projeto. Sem
/// nenhum dos dois, o padrão.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RigidosConfig {
    /// Distância dos focos (câmera, jogador) além da qual um corpo fora das regiões ativas fica
    /// suspenso, m. 0 = nunca suspende.
    pub distancia_suspensao: f32,
}

impl Default for RigidosConfig {
    fn default() -> Self {
        Self {
            distancia_suspensao: 45.0,
        }
    }
}

/// Modelo com malha (`assets/caixa.glb`) ou forma pronta (`forma:caixa`, `forma:esfera`,
/// `forma:cilindro`, `forma:capsula`, `forma:plano`, `forma:cone`, todas com 1 m).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModeloDef {
    /// Arquivo relativo ao projeto, ou `forma:<nome>`.
    pub caminho: String,
    /// Troca de materiais visuais: nome no modelo (ou `*`) → arquivo `*.visual.ron`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub visuais: BTreeMap<String, String>,
    /// Cor que multiplica a do material, linear com alfa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cor: Option<[f32; 4]>,
    /// Material físico da biblioteca (massa, atrito, som). Vazio = `madeira`.
    pub material: String,
    /// Corpo rígido. `None` = só visual, sem colisão.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fisica: Option<FisicaDef>,
    /// Personagem com movimento próprio (exclui `veiculo`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personagem: Option<PersonagemDef>,
    /// Veículo com rodas (exclui `personagem`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub veiculo: Option<VeiculoDef>,
    /// Animação.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub animacao: Option<AnimacaoDef>,
    /// Juntas que prendem este corpo a outros.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub juntas: Vec<JuntaModeloDef>,
    /// Não projeta sombra.
    pub sem_sombra: bool,
    /// Amassa, suja e molha (docs/CONTRATO-SUPERFICIES.md).
    pub superficie: SuperficieModelo,
    /// Partes com resistência própria: para-choque, porta, espelho, vidro.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partes: Vec<ParteSoltaDef>,
    /// Desenha e colide só com este nó e os filhos dele. Vazio = o modelo todo. É como uma parte que se soltou
    /// existe por conta própria.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub apenas: String,
}

/// Se o modelo guarda amassados e sujeira.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SuperficieModelo {
    /// Guarda os dois.
    #[default]
    Ligada,
    /// Só suja e molha.
    SoSujeira,
    /// Nada fica marcado.
    Desligada,
}

/// Parte de um modelo com resistência própria.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParteSoltaDef {
    /// Nó do modelo.
    pub no: String,
    /// Energia que a arranca (ou quebra, se for vidro), J.
    pub resistencia: f32,
    /// Trinca a 40% da resistência e se quebra a 100%, em vez de se soltar.
    #[serde(default)]
    pub vidro: bool,
    /// Massa depois de solta, kg.
    #[serde(default = "massa_da_parte")]
    pub massa: f32,
}

fn massa_da_parte() -> f32 {
    8.0
}

/// O que a batida faz com um veículo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DanoVeiculoDef {
    /// Fração da força do motor perdida com dano total, 0..1.
    pub potencia: f32,
    /// Quanto as rodas desalinham com dano total, graus.
    pub alinhamento: f32,
    /// Fração da velocidade máxima perdida com dano total, 0..1.
    pub velocidade: f32,
    /// Batida abaixo desta velocidade de aproximação, m/s, amassa sem efeito na direção; acima, conta só o que
    /// passa dela.
    pub a_partir: f32,
}

impl Default for DanoVeiculoDef {
    fn default() -> Self {
        Self {
            potencia: 0.5,
            alinhamento: 4.0,
            velocidade: 0.0,
            a_partir: 0.0,
        }
    }
}

/// Junta com outro corpo rígido da cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JuntaModeloDef {
    /// Entidade ligada (dentro de um prefab, o id local serve). Vazio = o mundo.
    #[serde(default)]
    pub com: String,
    /// Tipo.
    pub tipo: TipoJuntaDef,
    /// Âncora no espaço desta entidade. A do outro lado é o mesmo ponto do mundo ao montar.
    #[serde(default)]
    pub ancora: Vec3,
    /// Os dois corpos continuam colidindo entre si.
    #[serde(default)]
    pub colidem: bool,
}

/// Tipo de junta. Eixos no espaço desta entidade; ângulos em graus.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum TipoJuntaDef {
    /// Solda.
    Fixa,
    /// Porta, roda, pêndulo (em 2D o eixo é sempre Z).
    Dobradica {
        /// Eixo.
        eixo: Vec3,
        /// Ângulos mínimo e máximo, graus.
        #[serde(default)]
        limites: Option<(f32, f32)>,
        /// Motor: velocidade (graus/s) e torque máximo (N·m).
        #[serde(default)]
        motor: Option<(f32, f32)>,
    },
    /// Gaveta, elevador, pistão.
    Trilho {
        /// Eixo.
        eixo: Vec3,
        /// Posições mínima e máxima, m.
        #[serde(default)]
        limites: Option<(f32, f32)>,
        /// Motor: velocidade (m/s) e força máxima (N).
        #[serde(default)]
        motor: Option<(f32, f32)>,
    },
    /// Distância máxima entre a âncora e a origem do outro corpo, m.
    Corda(f32),
}

/// Movimento de um corpo rígido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoCorpo {
    /// Parado para sempre (cenário).
    #[default]
    Estatico,
    /// Movido pela física.
    Dinamico,
    /// Movido por regras e scripts; empurra os outros (plataforma, porta).
    Cinematico,
}

/// Forma do colisor.
///
/// **Colisor feito no modelo:** nós com nome terminado em `_col` não são desenhados e valem como colisor. Com
/// `Decomposto`, ou `Auto` num corpo que se move, cada nó vira um casco convexo e os vãos entre eles ficam
/// abertos: um carro costuma ter dois, carroceria e cabine. A massa é [`FisicaDef::massa`] (sem ela, a soma dos
/// cascos × densidade) e o centro de massa é o do conjunto; [`FisicaDef::centro`] desloca os cascos todos.
/// `evengia validate` avisa quando o colisor difere mais de 10% do que se vê.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FormaColisor {
    /// Estático = malha exata; dinâmico ou cinemático = casco convexo; `forma:*` = a própria forma.
    #[default]
    Auto,
    /// Caixa (meias medidas).
    Caixa(Vec3),
    /// Esfera (raio).
    Esfera(f32),
    /// Cápsula em Y: meia altura do cilindro e raio.
    Capsula(f32, f32),
    /// Cilindro em Y: meia altura e raio.
    Cilindro(f32, f32),
    /// Casco convexo da malha.
    Convexo,
    /// Vários cascos convexos (objetos côncavos que se movem).
    Decomposto,
    /// Triângulos da malha (só estático).
    Malha,
}

/// Corpo rígido.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FisicaDef {
    /// Movimento.
    pub tipo: TipoCorpo,
    /// Colisor.
    pub forma: FormaColisor,
    /// Centro do colisor no espaço da entidade.
    pub centro: Vec3,
    /// Massa, kg. `None` = volume × densidade do material.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub massa: Option<f32>,
    /// Atrito. `None` = o do material.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atrito: Option<f32>,
    /// Restituição, 0..1.
    pub quique: f32,
    /// Amortecimento linear, 1/s.
    pub amortecimento: f32,
    /// Amortecimento angular, 1/s.
    pub amortecimento_angular: f32,
    /// Multiplica a gravidade.
    pub gravidade: f32,
    /// Trava a rotação.
    pub sem_rotacao: bool,
    /// Só detecta (gera eventos, não empurra).
    pub sensor: bool,
    /// Detecção contínua (projéteis).
    pub continua: bool,
    /// Colide e troca forças com as partículas do `Sim`.
    pub particulas: bool,
    /// Quanto o volume do colisor desloca de líquido, 0 (entra tudo) a 1 (vedado). Só muda o empuxo: água e
    /// lama freiam do mesmo jeito. `None` = 1, ou 0,2 num veículo; barco e anfíbio pedem 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vedacao: Option<f32>,
    /// Camadas em que está (bits): 1 objetos, 2 personagens, 4 projéteis, 8 sensores,
    /// 16 partículas; as demais são livres para o jogo.
    pub camadas: u32,
    /// Camadas com que colide (bits).
    pub colide_com: u32,
}

impl Default for FisicaDef {
    fn default() -> Self {
        Self {
            tipo: TipoCorpo::Estatico,
            forma: FormaColisor::Auto,
            centro: Vec3::ZERO,
            massa: None,
            atrito: None,
            quique: 0.0,
            amortecimento: 0.05,
            amortecimento_angular: 0.05,
            gravidade: 1.0,
            sem_rotacao: false,
            sensor: false,
            continua: false,
            particulas: true,
            vedacao: None,
            camadas: 1,
            colide_com: u32::MAX,
        }
    }
}

/// Personagem cinemático: cápsula com gravidade, pulo, rampa e degrau. A origem da entidade fica
/// nos pés. Movido pelas ações `mover`, `olhar`, `pular`, `correr`, `agachar` e `andar_ate`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PersonagemDef {
    /// Altura total, m.
    pub altura: f32,
    /// Raio, m.
    pub raio: f32,
    /// Massa, kg (empurrões).
    pub massa: f32,
    /// Velocidade andando, m/s.
    pub velocidade: f32,
    /// Velocidade correndo, m/s.
    pub corrida: f32,
    /// Velocidade agachado, m/s.
    pub agachado: f32,
    /// Aceleração no chão, m/s².
    pub aceleracao: f32,
    /// Fração da aceleração que vale no ar, 0..1.
    pub controle_no_ar: f32,
    /// Altura do pulo, m.
    pub pulo: f32,
    /// Pulos extras no ar.
    pub pulos_extras: u32,
    /// Tolerância para pular depois de sair do chão, s.
    pub tolerancia_pulo: f32,
    /// Tempo dobrando os joelhos antes de saltar, s (0 = salta na hora). Segue andando; pedido já no ar salta na hora.
    pub preparo_pulo: f32,
    /// Multiplica a gravidade.
    pub gravidade: f32,
    /// Maior rampa, graus.
    pub rampa_max: f32,
    /// Maior degrau, m.
    pub degrau: f32,
    /// Gira para onde anda (3ª pessoa); `false` = para onde olha (1ª pessoa).
    pub gira_ao_andar: bool,
    /// Nada quando a água passa desta fração da altura.
    pub nada_acima: f32,
    /// Medidas dos pés, para quem não tem as de uma pessoa da mesma altura.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pes: Option<PesDef>,
}

/// Pés de um personagem: o que toca o chão, a água rasa e a lama. O que falta sai da altura.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PesDef {
    /// Comprimento e largura da sola, m.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sola: Option<(f32, f32)>,
    /// Do meio do corpo até o pé, m.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abertura: Option<f32>,
    /// De quatro patas: metade da distância entre as da frente e as de trás, m (0 = dois pés).
    pub patas: f32,
    /// Distância entre duas pisadas, m. A de `passos.passada` da cena vale mais.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passada: Option<f32>,
}

impl Default for PersonagemDef {
    fn default() -> Self {
        Self {
            altura: 1.8,
            raio: 0.3,
            massa: 75.0,
            velocidade: 4.0,
            corrida: 7.0,
            agachado: 2.0,
            aceleracao: 40.0,
            controle_no_ar: 0.35,
            pulo: 1.1,
            pulos_extras: 0,
            tolerancia_pulo: 0.1,
            preparo_pulo: bodies::PREPARO_S,
            gravidade: 1.5,
            rampa_max: 48.0,
            degrau: 0.35,
            gira_ao_andar: true,
            nada_acima: 0.6,
            pes: None,
        }
    }
}

/// Roda de veículo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RodaDef {
    /// Nó do modelo que gira com a roda.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no: Option<String>,
    /// Ponto de fixação no espaço da entidade.
    pub posicao: Vec3,
    /// Raio, m.
    pub raio: f32,
    /// Recebe a direção.
    #[serde(default)]
    pub direcao: bool,
    /// Recebe a força do motor.
    #[serde(default)]
    pub tracao: bool,
}

/// Veículo por raios de suspensão. Ações: `acelerar` (-1..1), `virar` (-1..1), `frear` (0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VeiculoDef {
    /// Rodas.
    pub rodas: Vec<RodaDef>,
    /// Força do motor, N (total).
    pub forca_motor: f32,
    /// Força de freio, N (total).
    pub forca_freio: f32,
    /// Ângulo máximo da direção, graus.
    pub angulo_max: f32,
    /// Velocidade máxima, m/s.
    pub velocidade_max: f32,
    /// Curso da suspensão, m.
    pub suspensao: f32,
    /// Rigidez da suspensão.
    pub rigidez: f32,
    /// Amortecimento da suspensão, 0..1 do crítico.
    pub amortecimento: f32,
    /// Aderência dos pneus.
    pub aderencia: f32,
    /// Efeito dos amassados na direção e no motor. `None` = só aparência.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dano: Option<DanoVeiculoDef>,
}

impl Default for VeiculoDef {
    fn default() -> Self {
        Self {
            rodas: Vec::new(),
            forca_motor: 6000.0,
            forca_freio: 9000.0,
            angulo_max: 32.0,
            velocidade_max: 45.0,
            suspensao: 0.25,
            rigidez: 30.0,
            amortecimento: 0.6,
            aderencia: 1.6,
            dano: None,
        }
    }
}

/// Animação do modelo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AnimacaoDef {
    /// Clipe tocado ao nascer.
    pub inicial: String,
    /// Papel → clipe do modelo. Papéis automáticos do personagem: `parado`, `andar`, `correr`,
    /// `pular`, `cair`, `agachar`, `nadar`, `atacar`, `ferido`, `morrer`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub clipes: BTreeMap<String, String>,
    /// Arquivos com clipes extras para o mesmo esqueleto.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fontes: Vec<String>,
    /// Marcas: clipe → instantes (s) e nomes, que viram o evento `animacao.marca` (passo, golpe).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub marcas: BTreeMap<String, Vec<(f32, String)>>,
    /// Transição entre clipes, s.
    pub transicao: f32,
    /// Velocidade.
    pub velocidade: f32,
}

impl Default for AnimacaoDef {
    fn default() -> Self {
        Self {
            inicial: String::new(),
            clipes: BTreeMap::new(),
            fontes: Vec::new(),
            marcas: BTreeMap::new(),
            transicao: 0.2,
            velocidade: 1.0,
        }
    }
}

/// Sprite: imagem num plano, inteira ou em folha de quadros.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpriteDef {
    /// Imagem PNG relativa ao projeto.
    pub imagem: String,
    /// Tamanho no mundo, m.
    pub tamanho: Vec2,
    /// Colunas e linhas da folha.
    pub folha: (u32, u32),
    /// Animações: nome → (primeiro quadro, quantidade, quadros por segundo).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub animacoes: BTreeMap<String, (u32, u32, f32)>,
    /// Animação ao nascer.
    pub inicial: String,
    /// Cor que multiplica a imagem.
    pub cor: [f32; 4],
    /// Ordem de desenho (maior = na frente).
    pub camada: i32,
    /// Sempre virado para a câmera (cenas 3D).
    pub voltado: bool,
    /// Corpo rígido (colisores no plano da cena).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fisica: Option<FisicaDef>,
    /// Personagem.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personagem: Option<PersonagemDef>,
}

impl Default for SpriteDef {
    fn default() -> Self {
        Self {
            imagem: String::new(),
            tamanho: Vec2::ONE,
            folha: (1, 1),
            animacoes: BTreeMap::new(),
            inicial: String::new(),
            cor: [1.0; 4],
            camada: 0,
            voltado: false,
            fisica: None,
            personagem: None,
        }
    }
}

/// Emissor de efeito só visual: não entra no `Sim` nem no hash do mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EmissorDef {
    /// Imagem PNG; vazio = disco suave.
    pub imagem: String,
    /// Partículas por segundo.
    pub taxa: f32,
    /// Partículas soltas de uma vez ao nascer ou disparar.
    pub rajada: u32,
    /// Duração da emissão, s (0 = contínua).
    pub duracao: f32,
    /// Vida mínima e máxima, s.
    pub vida: (f32, f32),
    /// Velocidade mínima e máxima, m/s.
    pub velocidade: (f32, f32),
    /// Abertura do cone em volta de +Y, graus (180 = todas as direções).
    pub cone: f32,
    /// Raio da região de nascimento, m.
    pub raio: f32,
    /// Tamanho no começo e no fim, m.
    pub tamanho: (f32, f32),
    /// Cor no começo.
    pub cor_inicio: [f32; 4],
    /// Cor no fim.
    pub cor_fim: [f32; 4],
    /// Multiplica a gravidade (negativo sobe).
    pub gravidade: f32,
    /// Arrasto, 1/s.
    pub arrasto: f32,
    /// Soma a cor (fogo, faísca, magia) em vez de misturar.
    pub aditivo: bool,
    /// Começa desligado; o efeito `emitir` ou um script dispara.
    pub desligado: bool,
}

impl Default for EmissorDef {
    fn default() -> Self {
        Self {
            imagem: String::new(),
            taxa: 20.0,
            rajada: 0,
            duracao: 0.0,
            vida: (0.6, 1.2),
            velocidade: (0.5, 1.5),
            cone: 25.0,
            raio: 0.1,
            tamanho: (0.15, 0.02),
            cor_inicio: [1.0; 4],
            cor_fim: [1.0, 1.0, 1.0, 0.0],
            gravidade: 0.0,
            arrasto: 0.0,
            aditivo: false,
            desligado: false,
        }
    }
}
