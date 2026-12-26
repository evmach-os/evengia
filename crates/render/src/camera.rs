//! Avaliação das câmeras de cena (`world::camera`) em poses por quadro, e troca entre câmeras
//! com corte seco ou transição suave.
//!
//! O renderer não conhece o `World`: as câmeras consultam entidades pela trait
//! [`CameraWorld`], implementada por quem monta o quadro (editor, runtime, exemplos).

use crate::pose::{CameraPose, Projection, look_rotation};
use glam::{Quat, Vec2, Vec3};
use std::collections::BTreeMap;
use world::camera::{CameraDef, CameraMode, CameraTransition, OrbitCenter, RailLook};

/// Consulta ao mundo feita pelas câmeras.
pub trait CameraWorld {
    /// Pose (posição, rotação) da entidade `id`, se existir. A rotação leva `-Z` local para a
    /// frente da entidade.
    fn entity_pose(&self, id: &str) -> Option<(Vec3, Quat)>;
    /// Pose dos olhos (osso da cabeça) da entidade `id`, se ela tiver cabeça.
    fn head_eye_pose(&self, id: &str) -> Option<(Vec3, Quat)>;
    /// Distância até o primeiro obstáculo do cenário no raio `origem + direção · t`, com
    /// `t` em `0..max` e `direção` unitária.
    fn raycast(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<f32>;
    /// O que a câmera de terceira pessoa segue (decide a volta automática para trás do alvo).
    fn camera_target(&self, _id: &str) -> CameraTarget {
        CameraTarget::Outro
    }
    /// Altura do peito acima da posição da entidade, m: o que não chega nele não encurta o braço da câmera.
    fn chest_height(&self, _id: &str) -> Option<f32> {
        None
    }
}

/// Tipo de alvo da câmera de terceira pessoa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraTarget {
    /// Personagem que anda.
    Personagem,
    /// Veículo.
    Veiculo,
    /// Qualquer outra entidade.
    #[default]
    Outro,
}

/// Volta suave da câmera de terceira pessoa para trás do alvo quando ninguém a gira.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum CameraReturn {
    /// Só atrás de veículos.
    #[default]
    Automatica,
    /// Atrás de qualquer alvo que se move.
    Sempre,
    /// Nunca: só a entrada gira a câmera.
    Nunca,
}

/// Segundos sem entrada até a volta começar.
const ESPERA_VOLTA: f32 = 1.2;

/// Rapidez da volta, 1/s.
const RAPIDEZ_VOLTA: f32 = 2.5;

/// Velocidade a partir da qual o alvo conta como em movimento, m/s.
const ALVO_ANDANDO: f32 = 0.5;

/// Mundo vazio (nenhuma entidade, nenhum obstáculo).
#[derive(Clone, Copy, Debug, Default)]
pub struct EmptyWorld;

impl CameraWorld for EmptyWorld {
    fn entity_pose(&self, _id: &str) -> Option<(Vec3, Quat)> {
        None
    }
    fn head_eye_pose(&self, _id: &str) -> Option<(Vec3, Quat)> {
        None
    }
    fn raycast(&self, _origin: Vec3, _direction: Vec3, _max: f32) -> Option<f32> {
        None
    }
}

/// Entrada de voo da câmera livre (e de órbita manual nas câmeras que seguem alvo).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlyInput {
    /// Movimento local, -1..1 por eixo: x = direita, y = cima (do mundo), z = frente.
    pub movement: Vec3,
    /// Giro do olhar, graus: x = para a direita, y = para cima.
    pub look: Vec2,
    /// Velocidade de voo, m/s.
    pub speed: f32,
    /// Acelera 4×.
    pub boost: bool,
}

impl Default for FlyInput {
    fn default() -> Self {
        Self {
            movement: Vec3::ZERO,
            look: Vec2::ZERO,
            speed: 8.0,
            boost: false,
        }
    }
}

/// Estado interno de uma câmera de terceira pessoa.
#[derive(Clone, Copy, Debug)]
struct TerceiraPessoa {
    pivot: Vec3,
    distance: f32,
    /// Quanto está acima do braço, para não entrar no chão nem no que passa por baixo dela, m.
    sobe: f32,
    /// Giro próprio da câmera, rad. Nasce atrás do alvo e só muda pela entrada ou pela volta: a
    /// rotação do corpo não entra na conta.
    yaw: f32,
    pitch: f32,
    /// Tempo desde a última entrada de giro, s.
    parada: f32,
    ultimo_alvo: Vec3,
    zoom: f32,
    /// Já se pôs junto do alvo. Só acontece quando ele existe no mundo.
    nasceu: bool,
    /// O giro veio de [`CameraRig::set_turn`]: nasce com ele, e não atrás do alvo.
    retomada: bool,
}

/// Giro que o jogador deu à câmera, para guardar e pôr de volta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraTurn {
    /// Guinada no mundo (terceira pessoa, como em [`CameraRig::orbit`]) ou ângulo da órbita, rad.
    pub yaw: f32,
    /// Arfagem, rad (0 na órbita).
    pub pitch: f32,
    /// Escala da distância (1 = a da definição).
    pub zoom: f32,
}

/// Trilho pré-calculado (Catmull-Rom reparametrizado pelo comprimento de arco).
#[derive(Clone, Debug)]
struct Trilho {
    points: Vec<Vec3>,
    looped: bool,
    /// Amostras (comprimento acumulado, ponto).
    samples: Vec<(f32, Vec3)>,
    time: f32,
}

impl Trilho {
    const AMOSTRAS_POR_SEGMENTO: usize = 48;

    fn new(points: &[Vec3], looped: bool) -> Self {
        let mut t = Self {
            points: points.to_vec(),
            looped,
            samples: Vec::new(),
            time: 0.0,
        };
        t.rebuild();
        t
    }

    fn ponto(&self, i: isize) -> Vec3 {
        let n = self.points.len() as isize;
        if self.looped {
            self.points[i.rem_euclid(n) as usize]
        } else {
            self.points[i.clamp(0, n - 1) as usize]
        }
    }

    fn segmentos(&self) -> usize {
        let n = self.points.len();
        if n < 2 {
            0
        } else if self.looped {
            n
        } else {
            n - 1
        }
    }

    /// Catmull-Rom uniforme no segmento `seg`, parâmetro `u` em 0..1.
    fn catmull(&self, seg: usize, u: f32) -> Vec3 {
        let i = seg as isize;
        let p0 = self.ponto(i - 1);
        let p1 = self.ponto(i);
        let p2 = self.ponto(i + 1);
        let p3 = self.ponto(i + 2);
        let u2 = u * u;
        let u3 = u2 * u;
        0.5 * ((2.0 * p1)
            + (-p0 + p2) * u
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
    }

    fn rebuild(&mut self) {
        self.samples.clear();
        let segs = self.segmentos();
        if segs == 0 {
            if let Some(&p) = self.points.first() {
                self.samples.push((0.0, p));
            }
            return;
        }
        let mut acc = 0.0;
        let mut prev = self.catmull(0, 0.0);
        self.samples.push((0.0, prev));
        for s in 0..segs {
            for k in 1..=Self::AMOSTRAS_POR_SEGMENTO {
                let u = k as f32 / Self::AMOSTRAS_POR_SEGMENTO as f32;
                let p = self.catmull(s, u);
                acc += p.distance(prev);
                self.samples.push((acc, p));
                prev = p;
            }
        }
    }

    fn comprimento(&self) -> f32 {
        self.samples.last().map(|s| s.0).unwrap_or(0.0)
    }

    /// Ponto na fração `f` (0..1) do comprimento.
    fn em(&self, f: f32) -> Vec3 {
        let total = self.comprimento();
        if self.samples.len() < 2 || total <= 0.0 {
            return self.samples.first().map(|s| s.1).unwrap_or(Vec3::ZERO);
        }
        let alvo = f.clamp(0.0, 1.0) * total;
        let k = self
            .samples
            .partition_point(|s| s.0 < alvo)
            .clamp(1, self.samples.len() - 1);
        let (l0, p0) = self.samples[k - 1];
        let (l1, p1) = self.samples[k];
        let t = if l1 > l0 {
            (alvo - l0) / (l1 - l0)
        } else {
            0.0
        };
        p0.lerp(p1, t)
    }

    /// Tangente na fração `f`.
    fn tangente(&self, f: f32) -> Vec3 {
        let total = self.comprimento().max(1e-4);
        let df = (0.05 / total).clamp(1e-4, 0.05);
        let (a, b) = if self.looped {
            ((f - df).rem_euclid(1.0), (f + df).rem_euclid(1.0))
        } else {
            ((f - df).max(0.0), (f + df).min(1.0))
        };
        // no laço a curva é fechada (em(0) == em(1)), então a diferença vale mesmo na emenda
        (self.em(b) - self.em(a)).normalize_or(Vec3::NEG_Z)
    }
}

/// Estado interno por modo.
#[derive(Clone, Debug)]
enum EstadoModo {
    Nenhum,
    TerceiraPessoa(TerceiraPessoa),
    Orbita {
        angle: f32,
        radius_scale: f32,
    },
    Trilho(Box<Trilho>),
    Livre {
        position: Vec3,
        yaw: f32,
        pitch: f32,
    },
    Seguir2D {
        center: Vec2,
    },
}

#[derive(Clone, Debug)]
struct EstadoCamera {
    /// Discriminante do modo quando o estado foi criado (troca de modo reinicia o estado).
    modo: std::mem::Discriminant<CameraMode>,
    estado: EstadoModo,
    ultima: Option<CameraPose>,
}

/// Avalia as câmeras de cena a cada quadro, guardando o estado de cada uma (mola da terceira
/// pessoa, ângulo da órbita, tempo do trilho, posição da câmera livre, centro das 2D).
#[derive(Clone, Debug, Default)]
pub struct CameraRig {
    estados: BTreeMap<String, EstadoCamera>,
    retorno: CameraReturn,
}

fn perspectiva(def: &CameraDef) -> Projection {
    Projection::Perspectiva {
        fov: def.fov_deg.clamp(1.0, 170.0).to_radians(),
        near: def.near.max(1e-4),
        far: def.far.max(def.near.max(1e-4) + 0.01),
    }
}

fn ortografica(def: &CameraDef, meia_altura: f32) -> Projection {
    Projection::Ortografica {
        meia_altura: meia_altura.max(1e-3),
        near: def.near.max(1e-4),
        far: def.far.max(def.near.max(1e-4) + 0.01),
    }
}

/// Rotação de guinada (em torno de Y) seguida de arfagem (em torno de X local), em radianos.
/// Guinada 0 e arfagem 0 olham para `-Z`; arfagem positiva olha para cima.
pub fn yaw_pitch_rotation(yaw: f32, pitch: f32) -> Quat {
    (Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch)).normalize()
}

/// Direção do olhar para guinada e arfagem em radianos.
pub fn yaw_pitch_dir(yaw: f32, pitch: f32) -> Vec3 {
    yaw_pitch_rotation(yaw, pitch) * Vec3::NEG_Z
}

/// Guinada (rad) da frente de uma rotação (`-Z` local projetado no plano XZ).
fn yaw_de(rot: Quat) -> f32 {
    let f = rot * Vec3::NEG_Z;
    if f.x.abs() + f.z.abs() < 1e-6 {
        0.0
    } else {
        (-f.x).atan2(-f.z)
    }
}

/// Distância da câmera ortográfica 2D ao alvo, m (fora do plano de desenho).
const RECUO_2D: f32 = 30.0;

/// Recuo da câmera 2D: [`RECUO_2D`] se o plano do alvo couber entre `near` e `far`; senão o
/// meio do intervalo (permite cortar uma fatia do mundo 3D com `near`/`far`).
fn recuo_2d(def: &CameraDef) -> f32 {
    if def.near <= RECUO_2D && RECUO_2D <= def.far {
        RECUO_2D
    } else {
        (def.near.max(0.0) + def.far.max(def.near)) * 0.5
    }
}

/// Maior arfagem da câmera de terceira pessoa, rad.
const LIMITE_TP: f32 = 80.0 * std::f32::consts::PI / 180.0;

/// Ângulo em −π..π.
fn girar(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

/// Folga entre a câmera e o que a segura, m.
const SONDA: f32 = 0.25;

/// Quanto a câmera sobe, no máximo, para passar por cima de algo baixo, m. Daí em diante ela chega perto.
const SOBE_MAX: f32 = 0.5;

/// Distância entre os raios que medem a largura de um obstáculo, m.
const PASSO_LARGURA: f32 = 0.12;

/// Raios vizinhos que precisam acertar, além do central, em cada eixo: 0,36 m tapam a visão; poste, galho e caco, não.
const TAPA: usize = 3;

/// Rapidez com que a câmera chega perto e com que sobe, 1/s.
const RAPIDEZ_CHEGAR: f32 = 16.0;

/// Rapidez da volta da câmera à distância e à altura dela, 1/s.
const RAPIDEZ_AFASTAR: f32 = 2.0;

/// O braço da câmera de terceira pessoa contra o cenário.
struct Braco<'a> {
    world: &'a dyn CameraWorld,
    pivot: Vec3,
    dir: Vec3,
    /// Altura do peito do alvo no mundo, m.
    peito: f32,
}

/// Até onde o braço vai.
struct Alcance {
    /// Distância desejada, com folga.
    livre: f32,
    /// Distância que não pode ser passada nem por um quadro, sem ficar abaixo da mínima.
    limite: f32,
    /// A parede no eixo da câmera, mesmo mais perto que a distância mínima.
    parede: f32,
}

impl Braco<'_> {
    fn ponto(&self, d: f32) -> Vec3 {
        self.pivot - self.dir * d
    }

    /// O obstáculo se estende o bastante em volta de `p` neste eixo. `recuo` = quanto dá para recuar o raio.
    fn largo(&self, p: Vec3, raio: Vec3, eixo: Vec3, recuo: f32) -> bool {
        let mut n = 0;
        for lado in [1.0f32, -1.0] {
            let mut antes = recuo;
            for k in 1..=TAPA {
                let o = p - raio * recuo + eixo * (lado * k as f32 * PASSO_LARGURA);
                // parede de raspão muda de fundo a cada raio; o que está muito atrás é outra coisa
                match self.world.raycast(o, raio, recuo + 1.5) {
                    Some(t) if (t - antes).abs() <= 4.0 * PASSO_LARGURA => antes = t,
                    _ => break,
                }
                n += 1;
                if n == TAPA {
                    return true;
                }
            }
        }
        false
    }

    /// O que o raio acertou em `p` encurta o braço: passa da altura do peito e tem tamanho para tapar a visão.
    fn conta(&self, p: Vec3, raio: Vec3, t: f32) -> bool {
        if p.y < self.peito {
            // o topo do obstáculo, de cima para baixo um pouco para dentro dele. Vir de dentro (nada, ou um topo
            // abaixo do próprio acerto) quer dizer que ele passa do peito
            let dentro = p + Vec3::new(raio.x, 0.0, raio.z).normalize_or_zero() * 0.05;
            let de = Vec3::new(dentro.x, self.peito, dentro.z);
            let queda = self.world.raycast(de, Vec3::NEG_Y, self.peito - p.y + 0.1);
            if queda.is_some_and(|q| q > 1e-3 && self.peito - q >= p.y - 0.05) {
                return false;
            }
        }
        let rot = look_rotation(raio, Vec3::Y);
        let recuo = t.min(1.5);
        self.largo(p, raio, rot * Vec3::X, recuo) && self.largo(p, raio, rot * Vec3::Y, recuo)
    }

    /// Cinco raios, o do meio e os que passam pelos cantos da imagem, para a parede não cortar a borda. Cada um segue
    /// adiante do que não conta.
    fn alcance(&self, desejada: f32, minima: f32) -> Alcance {
        const LADO: f32 = 0.18;
        /// Quanto o raio pula ao atravessar um obstáculo, m.
        const PULO: f32 = 0.4;
        let rot = look_rotation(self.dir, Vec3::Y);
        let (x, y) = (rot * Vec3::X * LADO, rot * Vec3::Y * LADO);
        let total = desejada + SONDA;
        let (mut livre, mut limite) = (desejada, f32::INFINITY);
        // o mesmo obstáculo visto pelos outros raios não é medido de novo
        let mut medidos: Vec<(f32, bool)> = Vec::new();
        let mut miudos: Vec<f32> = Vec::new();
        for (i, canto) in [Vec3::ZERO, x + y, x - y, y - x, -x - y]
            .into_iter()
            .enumerate()
        {
            // todos saem do pivô: um canto já dentro da parede não trava a câmera
            let ate = -self.dir * total + canto;
            let comp = ate.length();
            let raio = ate / comp;
            let mut t = 0.0;
            while t < comp {
                let Some(h) = self.world.raycast(self.pivot + raio * t, raio, comp - t) else {
                    break;
                };
                let onde = t + h;
                let eixo = onde * total / comp;
                let conta = match medidos.iter().find(|m| (m.0 - eixo).abs() < 0.1) {
                    Some(m) => m.1,
                    None => {
                        let c = self.conta(self.pivot + raio * onde, raio, onde);
                        medidos.push((eixo, c));
                        c
                    }
                };
                if conta {
                    livre = livre.min(eixo - SONDA);
                    if i == 0 {
                        limite = eixo - 0.05;
                    }
                    break;
                }
                miudos.push(eixo);
                t = onde + PULO;
            }
        }
        // o que não conta também não pode ficar em cima da lente
        miudos.sort_by(f32::total_cmp);
        for t in miudos.into_iter().rev() {
            if livre > t - SONDA && livre < t + PULO && self.ponto(livre).y >= self.peito {
                livre = t - SONDA;
            }
        }
        // perto do chão ela sobe só um pouco; o resto do caminho é chegar mais perto
        for _ in 0..4 {
            let sobra = self.subida(self.ponto(livre), 0.0) - SOBE_MAX;
            if sobra <= 1e-3 || livre <= minima {
                break;
            }
            livre -= sobra / self.dir.y.max(0.15);
        }
        Alcance {
            livre: livre.max(minima).min(desejada),
            limite: limite.max(minima),
            parede: limite.max(0.02),
        }
    }

    /// Quanto subir para não ficar a menos de `minima` de `alvo`, até o teto, m. É o que resta quando a parede
    /// não deixa recuar.
    fn encurralada(&self, p: Vec3, alvo: Vec3, minima: f32) -> f32 {
        let q = p - alvo;
        if q.length() >= minima {
            return 0.0;
        }
        let falta = (minima * minima - q.x * q.x - q.z * q.z).max(0.0).sqrt() - q.y;
        let teto = self.world.raycast(p, Vec3::Y, falta + SONDA);
        teto.map_or(falta, |t| (t - SONDA).clamp(0.0, falta))
    }

    /// Quanto subir para ficar com folga sobre o que há embaixo de `p`, olhando também `raio` em volta, m.
    fn subida(&self, p: Vec3, raio: f32) -> f32 {
        let alto = p.y.max(self.pivot.y);
        let mut sobe = 0.0f32;
        for (x, z) in [(0.0, 0.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            let o = Vec3::new(p.x + x * raio, alto, p.z + z * raio);
            // de dentro de algo não se mede o topo: é parede, e dela cuida o braço
            if let Some(q) = self.world.raycast(o, Vec3::NEG_Y, alto - p.y + SONDA)
                && q > 1e-3
            {
                sobe = sobe.max(alto - q + SONDA - p.y);
            }
            if raio == 0.0 {
                break;
            }
        }
        sobe
    }
}

fn alpha(rate: f32, dt: f32) -> f32 {
    1.0 - (-rate.max(0.0) * dt.max(0.0)).exp()
}

fn clamp_bounds(c: Vec2, bounds: &Option<(Vec2, Vec2)>) -> Vec2 {
    match bounds {
        Some((lo, hi)) => Vec2::new(
            c.x.clamp(lo.x.min(hi.x), hi.x.max(lo.x)),
            c.y.clamp(lo.y.min(hi.y), hi.y.max(lo.y)),
        ),
        None => c,
    }
}

impl CameraRig {
    /// Rig sem estado.
    pub fn new() -> Self {
        Self::default()
    }

    /// Esquece o estado da câmera `id` (ela recomeça da definição).
    pub fn reset(&mut self, id: &str) {
        self.estados.remove(id);
    }

    /// Quando a câmera de terceira pessoa volta sozinha para trás do alvo.
    pub fn set_return(&mut self, r: CameraReturn) {
        self.retorno = r;
    }

    /// Giro próprio da câmera de terceira pessoa `id`: guinada e arfagem, rad (0 olha para `-Z`,
    /// arfagem positiva para cima). É estado de apresentação, fora do snapshot: a simulação só
    /// recebe a entrada já em eixos do mundo.
    pub fn orbit(&self, id: &str) -> Option<(f32, f32)> {
        match &self.estados.get(id)?.estado {
            EstadoModo::TerceiraPessoa(tp) => Some((tp.yaw, tp.pitch)),
            _ => None,
        }
    }

    /// O giro da câmera `id`. `None` = ainda não avaliada, ou de um modo que o jogador não gira em volta de um alvo.
    pub fn turn(&self, id: &str) -> Option<CameraTurn> {
        match &self.estados.get(id)?.estado {
            EstadoModo::TerceiraPessoa(tp) if tp.nasceu => Some(CameraTurn {
                yaw: tp.yaw,
                pitch: tp.pitch,
                zoom: tp.zoom,
            }),
            EstadoModo::Orbita {
                angle,
                radius_scale,
            } => Some(CameraTurn {
                yaw: *angle,
                pitch: 0.0,
                zoom: *radius_scale,
            }),
            _ => None,
        }
    }

    /// Recomeça a câmera com este giro: ela salta para o alvo assim que ele existir, sem ir para trás dele. Não faz
    /// nada numa câmera que não gira em volta de um alvo, nem com número inválido.
    pub fn set_turn(&mut self, def: &CameraDef, t: CameraTurn) {
        if ![t.yaw, t.pitch, t.zoom].iter().all(|x| x.is_finite()) {
            return;
        }
        let mut estado = estado_inicial(def);
        match &mut estado {
            EstadoModo::TerceiraPessoa(tp) => {
                tp.yaw = girar(t.yaw);
                tp.pitch = t.pitch.clamp(-LIMITE_TP, LIMITE_TP);
                tp.zoom = t.zoom.clamp(0.2, 4.0);
                tp.retomada = true;
            }
            EstadoModo::Orbita {
                angle,
                radius_scale,
            } => {
                *angle = girar(t.yaw);
                *radius_scale = t.zoom.clamp(0.1, 10.0);
            }
            _ => return,
        }
        self.estados.insert(
            def.id.clone(),
            EstadoCamera {
                modo: std::mem::discriminant(&def.mode),
                estado,
                ultima: None,
            },
        );
    }

    /// Última pose calculada para a câmera `id`.
    pub fn last_pose(&self, id: &str) -> Option<CameraPose> {
        self.estados.get(id).and_then(|e| e.ultima)
    }

    fn estado(&mut self, def: &CameraDef) -> &mut EstadoCamera {
        let modo = std::mem::discriminant(&def.mode);
        let novo = |def: &CameraDef| EstadoCamera {
            modo,
            estado: estado_inicial(def),
            ultima: None,
        };
        let e = self
            .estados
            .entry(def.id.clone())
            .or_insert_with(|| novo(def));
        if e.modo != modo {
            *e = novo(def);
        }
        e
    }

    /// Aplica entrada de voo: move e gira a câmera livre; nas de terceira pessoa e órbita, o
    /// olhar orbita em torno do alvo e o movimento para frente aproxima.
    pub fn fly(&mut self, def: &CameraDef, input: &FlyInput, dt: f32) {
        let e = self.estado(def);
        let mult = if input.boost { 4.0 } else { 1.0 };
        match &mut e.estado {
            EstadoModo::Livre {
                position,
                yaw,
                pitch,
            } => {
                *yaw -= input.look.x.to_radians();
                *pitch = (*pitch + input.look.y.to_radians())
                    .clamp(-89f32.to_radians(), 89f32.to_radians());
                let rot = yaw_pitch_rotation(*yaw, *pitch);
                let fwd = rot * Vec3::NEG_Z;
                let right = rot * Vec3::X;
                let m = input.movement.clamp(Vec3::splat(-1.0), Vec3::ONE);
                *position += (right * m.x + Vec3::Y * m.y + fwd * m.z) * input.speed * mult * dt;
            }
            EstadoModo::TerceiraPessoa(tp) => {
                if input.look != Vec2::ZERO {
                    tp.parada = 0.0;
                }
                tp.yaw = girar(tp.yaw - input.look.x.to_radians());
                tp.pitch = (tp.pitch + input.look.y.to_radians()).clamp(-LIMITE_TP, LIMITE_TP);
                tp.zoom = (tp.zoom * (1.0 - input.movement.z * dt * mult)).clamp(0.2, 4.0);
            }
            EstadoModo::Orbita {
                angle,
                radius_scale,
            } => {
                *angle -= input.look.x.to_radians();
                *radius_scale =
                    (*radius_scale * (1.0 - input.movement.z * dt * mult)).clamp(0.1, 10.0);
            }
            _ => {}
        }
    }

    /// Calcula a pose da câmera neste quadro, avançando `dt` segundos do seu estado.
    pub fn evaluate(&mut self, def: &CameraDef, world: &dyn CameraWorld, dt: f32) -> CameraPose {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let retorno = self.retorno;
        let e = self.estado(def);
        let ultima = e.ultima;
        let fallback = ultima.unwrap_or_default();
        let pose = match (&def.mode, &mut e.estado) {
            (CameraMode::Head { entity }, _) => {
                if let Some((p, r)) = world.head_eye_pose(entity) {
                    CameraPose {
                        position: p,
                        rotation: r.normalize(),
                        projection: perspectiva(def),
                    }
                } else if let Some((p, r)) = world.entity_pose(entity) {
                    CameraPose {
                        position: p + Vec3::Y * 1.7,
                        rotation: r.normalize(),
                        projection: perspectiva(def),
                    }
                } else {
                    CameraPose {
                        projection: perspectiva(def),
                        ..fallback
                    }
                }
            }
            (
                CameraMode::ThirdPerson {
                    target,
                    distance,
                    height,
                    min_distance,
                    spring,
                    yaw,
                    ..
                },
                EstadoModo::TerceiraPessoa(tp),
            ) => {
                let alvo = world.entity_pose(target);
                let tpos = alvo.map(|a| a.0).unwrap_or(tp.pivot - Vec3::Y * *height);
                let pivot_alvo = tpos + Vec3::Y * *height;
                let primeira = !tp.nasceu;
                if primeira {
                    tp.pivot = pivot_alvo;
                } else {
                    tp.pivot = tp.pivot.lerp(pivot_alvo, alpha(*spring, dt));
                }
                if let Some((p, r)) = alvo {
                    let atras = yaw_de(r) + yaw.to_radians();
                    if primeira {
                        // nasce atrás do alvo; o que a entrada já girou fica
                        if !tp.retomada {
                            tp.yaw = girar(tp.yaw + yaw_de(r));
                        }
                        tp.ultimo_alvo = p;
                        tp.nasceu = true;
                    }
                    let anda = Vec3::new(p.x - tp.ultimo_alvo.x, 0.0, p.z - tp.ultimo_alvo.z);
                    tp.ultimo_alvo = p;
                    tp.parada += dt;
                    let tipo = world.camera_target(target);
                    let volta = match retorno {
                        CameraReturn::Automatica => tipo == CameraTarget::Veiculo,
                        CameraReturn::Sempre => true,
                        CameraReturn::Nunca => false,
                    };
                    if volta && tp.parada > ESPERA_VOLTA && anda.length() > ALVO_ANDANDO * dt {
                        let falta = girar(atras - tp.yaw);
                        // quem se vira para onde anda e vai de lado fugiria da câmera para
                        // sempre: a volta some a 90 graus
                        let peso = if tipo == CameraTarget::Veiculo {
                            1.0
                        } else {
                            falta.cos().max(0.0)
                        };
                        tp.yaw = girar(tp.yaw + falta * alpha(RAPIDEZ_VOLTA * peso, dt));
                    }
                }
                let dir = yaw_pitch_dir(tp.yaw, tp.pitch);
                let desejada = (*distance * tp.zoom).max(*min_distance);
                let peito = world
                    .chest_height(target)
                    .map_or(tp.pivot.y - 0.3 * *height, |h| tp.pivot.y - *height + h);
                let braco = Braco {
                    world,
                    pivot: tp.pivot,
                    dir,
                    peito,
                };
                let ate = braco.alcance(desejada, *min_distance);
                let rumo = |de: f32, para: f32, sobe: bool| {
                    let r = if sobe {
                        RAPIDEZ_CHEGAR
                    } else {
                        RAPIDEZ_AFASTAR
                    };
                    de + (para - de) * alpha(r, dt)
                };
                if primeira {
                    tp.distance = ate.livre;
                } else {
                    tp.distance = rumo(tp.distance, ate.livre, ate.livre < tp.distance);
                }
                tp.distance = tp.distance.min(ate.limite);
                let p = braco.ponto(tp.distance.min(ate.parede));
                let sobe = braco.subida(p, SONDA);
                tp.sobe = if primeira {
                    sobe
                } else {
                    // bem embaixo da lente não há espera
                    rumo(tp.sobe, sobe, sobe > tp.sobe)
                        .max(braco.subida(p, 0.0) - 0.6 * SONDA)
                        .max(0.0)
                };
                let position = p + Vec3::Y * tp.sobe;
                let mut rotation = look_rotation(dir, Vec3::Y);
                let alto = braco.encurralada(position, pivot_alvo, *min_distance);
                let position = position + Vec3::Y * alto;
                if alto > 0.0 {
                    // quanto mais alto, mais ela olha para baixo, para o alvo
                    let rumo = (pivot_alvo - position).normalize_or(dir);
                    let peso = (alto / *min_distance).min(1.0);
                    rotation = rotation.slerp(look_rotation(rumo, Vec3::Y), peso);
                }
                CameraPose {
                    position,
                    rotation,
                    projection: perspectiva(def),
                }
            }
            (CameraMode::FixedLookAt { position, target }, _) => {
                let rot = match world.entity_pose(target) {
                    Some((t, _)) => look_rotation(t - *position, Vec3::Y),
                    None => fallback.rotation,
                };
                CameraPose {
                    position: *position,
                    rotation: rot,
                    projection: perspectiva(def),
                }
            }
            (CameraMode::Fixed { position, rotation }, _) => CameraPose {
                position: *position,
                rotation: rotation.normalize(),
                projection: perspectiva(def),
            },
            (
                CameraMode::Orbit {
                    center,
                    radius,
                    height,
                    speed_deg_s,
                },
                EstadoModo::Orbita {
                    angle,
                    radius_scale,
                },
            ) => {
                *angle += speed_deg_s.to_radians() * dt;
                let c = match center {
                    OrbitCenter::Point(p) => *p,
                    OrbitCenter::Entity(id) => world
                        .entity_pose(id)
                        .map(|(p, _)| p)
                        .unwrap_or(fallback.position),
                };
                let r = *radius * *radius_scale;
                let pos = c + Vec3::new(angle.sin() * r, *height, angle.cos() * r);
                CameraPose {
                    position: pos,
                    rotation: look_rotation(c - pos, Vec3::Y),
                    projection: perspectiva(def),
                }
            }
            (
                CameraMode::Rail {
                    points,
                    look,
                    duration_s,
                    looped,
                },
                EstadoModo::Trilho(trilho),
            ) => {
                if trilho.points != *points || trilho.looped != *looped {
                    let t = trilho.time;
                    **trilho = Trilho::new(points, *looped);
                    trilho.time = t;
                }
                trilho.time += dt;
                let dur = duration_s.max(1e-3);
                let f = if *looped {
                    (trilho.time / dur).rem_euclid(1.0)
                } else {
                    (trilho.time / dur).min(1.0)
                };
                let pos = trilho.em(f);
                let dir = match look {
                    RailLook::Forward => trilho.tangente(f),
                    RailLook::Point(p) => *p - pos,
                    RailLook::Entity(id) => world
                        .entity_pose(id)
                        .map(|(p, _)| p - pos)
                        .unwrap_or_else(|| trilho.tangente(f)),
                };
                CameraPose {
                    position: pos,
                    rotation: look_rotation(dir, Vec3::Y),
                    projection: perspectiva(def),
                }
            }
            (
                CameraMode::Free { .. },
                EstadoModo::Livre {
                    position,
                    yaw,
                    pitch,
                },
            ) => CameraPose {
                position: *position,
                rotation: yaw_pitch_rotation(*yaw, *pitch),
                projection: perspectiva(def),
            },
            (
                CameraMode::Side2D {
                    target,
                    half_height,
                    bounds,
                },
                EstadoModo::Seguir2D { center },
            ) => {
                let alvo = world.entity_pose(target).map(|(p, _)| p);
                let desejado = alvo.map(|p| Vec2::new(p.x, p.y)).unwrap_or(*center);
                *center = if ultima.is_none() {
                    desejado
                } else {
                    center.lerp(desejado, alpha(6.0, dt))
                };
                *center = clamp_bounds(*center, bounds);
                let z = alvo.map(|p| p.z).unwrap_or(0.0);
                let recuo = recuo_2d(def);
                CameraPose {
                    position: Vec3::new(center.x, center.y, z + recuo),
                    rotation: Quat::IDENTITY,
                    projection: ortografica(def, *half_height),
                }
            }
            (
                CameraMode::Top2D {
                    target,
                    half_height,
                    bounds,
                },
                EstadoModo::Seguir2D { center },
            ) => {
                let alvo = world.entity_pose(target).map(|(p, _)| p);
                let desejado = alvo.map(|p| Vec2::new(p.x, p.z)).unwrap_or(*center);
                *center = if ultima.is_none() {
                    desejado
                } else {
                    center.lerp(desejado, alpha(6.0, dt))
                };
                *center = clamp_bounds(*center, bounds);
                let y = alvo.map(|p| p.y).unwrap_or(0.0);
                let recuo = recuo_2d(def);
                CameraPose {
                    position: Vec3::new(center.x, y + recuo, center.y),
                    rotation: look_rotation(Vec3::NEG_Y, Vec3::NEG_Z),
                    projection: ortografica(def, *half_height),
                }
            }
            // Estado incompatível com o modo (não acontece: o estado é recriado na troca).
            _ => CameraPose {
                projection: perspectiva(def),
                ..fallback
            },
        };
        e.ultima = Some(pose);
        pose
    }
}

fn estado_inicial(def: &CameraDef) -> EstadoModo {
    match &def.mode {
        CameraMode::ThirdPerson {
            distance,
            yaw,
            pitch,
            ..
        } => EstadoModo::TerceiraPessoa(TerceiraPessoa {
            pivot: Vec3::ZERO,
            distance: *distance,
            sobe: 0.0,
            yaw: yaw.to_radians(),
            pitch: pitch.to_radians().clamp(-LIMITE_TP, LIMITE_TP),
            parada: 0.0,
            ultimo_alvo: Vec3::ZERO,
            zoom: 1.0,
            nasceu: false,
            retomada: false,
        }),
        CameraMode::Orbit { .. } => EstadoModo::Orbita {
            angle: 0.0,
            radius_scale: 1.0,
        },
        CameraMode::Rail { points, looped, .. } => {
            EstadoModo::Trilho(Box::new(Trilho::new(points, *looped)))
        }
        CameraMode::Free {
            position,
            yaw,
            pitch,
        } => EstadoModo::Livre {
            position: *position,
            yaw: yaw.to_radians(),
            pitch: pitch.to_radians(),
        },
        CameraMode::Side2D { bounds, .. } | CameraMode::Top2D { bounds, .. } => {
            EstadoModo::Seguir2D {
                center: bounds.map(|(a, b)| (a + b) * 0.5).unwrap_or(Vec2::ZERO),
            }
        }
        CameraMode::Head { .. } | CameraMode::FixedLookAt { .. } | CameraMode::Fixed { .. } => {
            EstadoModo::Nenhum
        }
    }
}

/// Curva de suavização da transição (aceleração e frenagem cúbicas).
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

/// Interpola duas poses: posição linear, rotação por slerp, projeção por
/// [`Projection::lerp`].
pub fn lerp_pose(a: &CameraPose, b: &CameraPose, t: f32) -> CameraPose {
    let t = t.clamp(0.0, 1.0);
    let ra = a.rotation.normalize();
    let mut rb = b.rotation.normalize();
    if ra.dot(rb) < 0.0 {
        rb = -rb;
    }
    CameraPose {
        position: a.position.lerp(b.position, t),
        rotation: ra.slerp(rb, t).normalize(),
        projection: Projection::lerp(&a.projection, &b.projection, t),
    }
}

/// Troca entre câmeras de cena: corte seco ou transição suave (posição com easing, slerp da
/// rotação, interpolação de FOV e entre perspectiva e ortográfica).
#[derive(Clone, Debug)]
pub struct CameraSwitcher {
    ativa: String,
    origem: Option<CameraPose>,
    decorrido: f32,
    duracao: f32,
    saida: Option<CameraPose>,
}

impl CameraSwitcher {
    /// Começa na câmera `id`.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            ativa: id.into(),
            origem: None,
            decorrido: 0.0,
            duracao: 0.0,
            saida: None,
        }
    }

    /// Câmera ativa.
    pub fn active(&self) -> &str {
        &self.ativa
    }

    /// Há uma transição em andamento.
    pub fn in_transition(&self) -> bool {
        self.origem.is_some()
    }

    /// Progresso da transição, 0..1 (1 sem transição).
    pub fn progress(&self) -> f32 {
        if self.origem.is_some() && self.duracao > 0.0 {
            (self.decorrido / self.duracao).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Última pose entregue.
    pub fn last_pose(&self) -> Option<CameraPose> {
        self.saida
    }

    /// Troca para a câmera `id`. Na transição suave, parte da última pose entregue (mesmo se
    /// outra transição estiver no meio).
    pub fn switch_to(&mut self, id: impl Into<String>, transition: CameraTransition) {
        let id = id.into();
        if id == self.ativa && self.origem.is_none() {
            return;
        }
        self.ativa = id;
        match transition {
            CameraTransition::Cut => {
                self.origem = None;
                self.duracao = 0.0;
            }
            CameraTransition::Smooth { duration_s } => {
                if duration_s > 1e-4 && self.saida.is_some() {
                    self.origem = self.saida;
                    self.duracao = duration_s;
                    self.decorrido = 0.0;
                } else {
                    self.origem = None;
                    self.duracao = 0.0;
                }
            }
        }
    }

    /// Avalia a câmera ativa (por `rig`) e aplica a transição; devolve a pose do quadro.
    pub fn update(
        &mut self,
        rig: &mut CameraRig,
        cameras: &[CameraDef],
        world: &dyn CameraWorld,
        dt: f32,
    ) -> CameraPose {
        self.update_with(rig, |id| cameras.iter().find(|c| c.id == id), world, dt)
    }

    /// Como [`CameraSwitcher::update`], buscando a definição da câmera por `lookup(id)` (ex.:
    /// `|id| world.camera(id)`), sem copiar a lista de câmeras.
    pub fn update_with<'c>(
        &mut self,
        rig: &mut CameraRig,
        lookup: impl Fn(&str) -> Option<&'c CameraDef>,
        world: &dyn CameraWorld,
        dt: f32,
    ) -> CameraPose {
        let alvo = match lookup(&self.ativa) {
            Some(def) => rig.evaluate(def, world, dt),
            None => self.saida.unwrap_or_default(),
        };
        let pose = match self.origem {
            Some(origem) => {
                self.decorrido += dt.max(0.0);
                let t = if self.duracao > 0.0 {
                    self.decorrido / self.duracao
                } else {
                    1.0
                };
                if t >= 1.0 {
                    self.origem = None;
                    alvo
                } else {
                    lerp_pose(&origem, &alvo, ease_in_out(t))
                }
            }
            None => alvo,
        };
        self.saida = Some(pose);
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Alvo que o teste move e uma parede no plano `x = parede`.
    struct Cena {
        pos: Cell<Vec3>,
        rot: Cell<Quat>,
        tipo: CameraTarget,
        parede: Option<f32>,
        existe: Cell<bool>,
    }

    impl CameraWorld for Cena {
        fn entity_pose(&self, _: &str) -> Option<(Vec3, Quat)> {
            self.existe.get().then(|| (self.pos.get(), self.rot.get()))
        }
        fn head_eye_pose(&self, _: &str) -> Option<(Vec3, Quat)> {
            Some((self.pos.get(), yaw_pitch_rotation(0.3, 0.6)))
        }
        fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
            let t = (self.parede? - o.x) / d.x;
            (t.is_finite() && t >= 0.0 && t <= max).then_some(t)
        }
        fn camera_target(&self, _: &str) -> CameraTarget {
            self.tipo
        }
    }

    fn cena(tipo: CameraTarget) -> Cena {
        Cena {
            pos: Cell::new(Vec3::ZERO),
            rot: Cell::new(Quat::IDENTITY),
            tipo,
            parede: None,
            existe: Cell::new(true),
        }
    }

    fn terceira() -> CameraDef {
        CameraDef {
            mode: CameraMode::ThirdPerson {
                target: "a".into(),
                distance: 4.0,
                height: 1.5,
                min_distance: 0.5,
                spring: 10.0,
                yaw: 0.0,
                pitch: 0.0,
            },
            ..CameraDef::free("c", Vec3::ZERO)
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// Anda para a direita da câmera por `s` segundos, virando o corpo para onde anda.
    fn andar_de_lado(rig: &mut CameraRig, c: &Cena, s: f32) -> f32 {
        let def = terceira();
        let ini = rig.evaluate(&def, c, 0.0);
        let mut giro = 0.0;
        let mut antes = yaw_de(ini.rotation);
        for _ in 0..(s / DT) as usize {
            let dir = rig.last_pose("c").expect("avaliada").right();
            c.rot.set(look_rotation(dir, Vec3::Y));
            c.pos.set(c.pos.get() + dir * 4.0 * DT);
            let y = yaw_de(rig.evaluate(&def, c, DT).rotation);
            giro += girar(y - antes).abs();
            antes = y;
        }
        giro
    }

    #[test]
    fn andar_de_lado_nao_gira_a_camera() {
        let mut rig = CameraRig::new();
        assert!(andar_de_lado(&mut rig, &cena(CameraTarget::Personagem), 10.0) < 1e-3);
        // nem com a volta sempre ligada: de lado ela não tem para onde ir
        let mut rig = CameraRig::new();
        rig.set_return(CameraReturn::Sempre);
        assert!(andar_de_lado(&mut rig, &cena(CameraTarget::Personagem), 10.0) < 0.05);
    }

    #[test]
    fn a_entrada_gira_e_o_corpo_nao() {
        let (mut rig, c, def) = (CameraRig::new(), cena(CameraTarget::Personagem), terceira());
        rig.evaluate(&def, &c, 0.0);
        rig.fly(
            &def,
            &FlyInput {
                look: Vec2::new(90.0, 20.0),
                ..Default::default()
            },
            DT,
        );
        let (y, p) = rig.orbit("c").expect("terceira pessoa");
        assert!((y + 90f32.to_radians()).abs() < 1e-4 && (p - 20f32.to_radians()).abs() < 1e-4);
        c.rot.set(Quat::from_rotation_y(2.0));
        rig.evaluate(&def, &c, DT);
        assert_eq!(rig.orbit("c"), Some((y, p)));
    }

    fn igual(a: CameraPose, b: CameraPose) -> bool {
        a.position.distance(b.position) < 1e-3 && a.forward().dot(b.forward()) > 0.99999
    }

    /// Gira 90 graus, aproxima e devolve o giro e a pose parada.
    fn girada(def: &CameraDef, c: &Cena) -> (CameraTurn, CameraPose) {
        let mut rig = CameraRig::new();
        rig.evaluate(def, c, 0.0);
        let entrada = FlyInput {
            look: Vec2::new(90.0, 15.0),
            movement: Vec3::new(0.0, 0.0, 1.0),
            ..Default::default()
        };
        rig.fly(def, &entrada, 0.3);
        // o braço chega à distância nova
        for _ in 0..600 {
            rig.evaluate(def, c, DT);
        }
        let g = rig.turn("c").expect("gira");
        (g, rig.last_pose("c").expect("avaliada"))
    }

    #[test]
    fn giro_guardado_volta_igual_com_o_corpo_virado() {
        let (c, def) = (cena(CameraTarget::Personagem), terceira());
        let (giro, antes) = girada(&def, &c);
        assert!(giro.zoom < 0.8, "aproximou: {}", giro.zoom);
        c.rot.set(Quat::from_rotation_y(2.5));
        let mut rig = CameraRig::new();
        rig.set_turn(&def, giro);
        let depois = rig.evaluate(&def, &c, DT);
        assert!(igual(antes, depois), "{antes:?} {depois:?}");
        assert_eq!(rig.turn("c"), Some(giro));
        // sem o giro guardado, nasce atrás do corpo, como sempre
        assert!(!igual(antes, CameraRig::new().evaluate(&def, &c, DT)));
    }

    #[test]
    fn giro_guardado_espera_o_alvo_existir() {
        let (c, def) = (cena(CameraTarget::Veiculo), terceira());
        c.pos.set(Vec3::new(300.0, 5.0, -80.0));
        let (giro, antes) = girada(&def, &c);
        c.rot.set(Quat::from_rotation_y(-1.0));
        c.existe.set(false);
        let mut rig = CameraRig::new();
        rig.set_turn(&def, giro);
        for _ in 0..2 {
            rig.evaluate(&def, &c, DT);
            assert_eq!(rig.turn("c"), None, "ainda não há o que guardar");
        }
        c.existe.set(true);
        let depois = rig.evaluate(&def, &c, DT);
        assert!(igual(antes, depois), "{antes:?} {depois:?}");
    }

    #[test]
    fn giro_invalido_ou_de_camera_fixa_nao_muda_nada() {
        let (c, def) = (cena(CameraTarget::Personagem), terceira());
        let padrao = CameraRig::new().evaluate(&def, &c, DT);
        let t = |yaw, pitch, zoom| CameraTurn { yaw, pitch, zoom };
        for ruim in [
            t(f32::NAN, 0.0, 1.0),
            t(0.0, f32::INFINITY, 1.0),
            t(0.0, 0.0, f32::NAN),
        ] {
            let mut rig = CameraRig::new();
            rig.set_turn(&def, ruim);
            assert!(igual(padrao, rig.evaluate(&def, &c, DT)));
        }
        // fora dos limites, fica no limite
        let mut rig = CameraRig::new();
        rig.set_turn(&def, t(0.0, 9.0, 99.0));
        rig.evaluate(&def, &c, DT);
        let g = rig.turn("c").expect("gira");
        assert!(g.pitch <= LIMITE_TP && g.zoom <= 4.0);
        let fixa = CameraDef {
            mode: CameraMode::Fixed {
                position: Vec3::ONE,
                rotation: Quat::IDENTITY,
            },
            ..CameraDef::free("c", Vec3::ZERO)
        };
        let mut rig = CameraRig::new();
        rig.set_turn(&fixa, t(1.0, 0.0, 1.0));
        assert_eq!(rig.evaluate(&fixa, &c, DT).position, Vec3::ONE);
        assert_eq!(rig.turn("c"), None);
    }

    #[test]
    fn volta_para_tras_do_veiculo_so_depois_da_espera() {
        let (mut rig, c, def) = (CameraRig::new(), cena(CameraTarget::Veiculo), terceira());
        rig.evaluate(&def, &c, 0.0);
        c.rot.set(Quat::from_rotation_y(1.0));
        let mut passo = |s: f32| {
            for _ in 0..(s / DT) as usize {
                c.pos
                    .set(c.pos.get() + c.rot.get() * Vec3::NEG_Z * 10.0 * DT);
                rig.evaluate(&def, &c, DT);
            }
            rig.orbit("c").expect("terceira pessoa").0
        };
        assert!(passo(1.0).abs() < 1e-4);
        assert!((passo(4.0) - 1.0).abs() < 0.02);
    }

    #[test]
    fn parede_encurta_o_braco() {
        let (mut rig, mut c, def) = (CameraRig::new(), cena(CameraTarget::Outro), terceira());
        // olhando para -X, a câmera fica em +X; a parede está a 2 m
        c.rot.set(look_rotation(Vec3::NEG_X, Vec3::Y));
        c.parede = Some(2.0);
        let p = rig.evaluate(&def, &c, 0.0);
        assert!(p.position.x < 1.8 && p.position.x > 1.0, "{}", p.position.x);
    }

    /// Alvo na origem, olhando para -Z (a câmera fica em +Z), sobre um chão em y = 0 e entre caixas.
    struct Quintal {
        pos: Cell<Vec3>,
        caixas: Vec<(Vec3, Vec3)>,
    }

    impl CameraWorld for Quintal {
        fn entity_pose(&self, _: &str) -> Option<(Vec3, Quat)> {
            Some((self.pos.get(), Quat::IDENTITY))
        }
        fn head_eye_pose(&self, _: &str) -> Option<(Vec3, Quat)> {
            None
        }
        fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<f32> {
            let chao = (Vec3::new(-99.0, -9.0, -99.0), Vec3::new(99.0, 0.0, 99.0));
            let v = self.caixas.iter().chain([&chao]).filter_map(|(a, b)| {
                let (x, y) = ((*a - o) / d, (*b - o) / d);
                let (perto, longe) = (x.min(y).max_element().max(0.0), x.max(y).min_element());
                (perto <= longe.min(max)).then_some(perto)
            });
            v.min_by(f32::total_cmp)
        }
        fn chest_height(&self, _: &str) -> Option<f32> {
            Some(1.25)
        }
    }

    fn quintal(caixas: &[([f32; 3], [f32; 3])]) -> Quintal {
        let v = |(c, m): &([f32; 3], [f32; 3])| {
            let (c, m) = (Vec3::from_array(*c), Vec3::from_array(*m));
            (c - m, c + m)
        };
        Quintal {
            pos: Cell::new(Vec3::ZERO),
            caixas: caixas.iter().map(v).collect(),
        }
    }

    fn inclinada(pitch: f32) -> CameraDef {
        let mut def = terceira();
        if let CameraMode::ThirdPerson { pitch: p, .. } = &mut def.mode {
            *p = pitch;
        }
        def
    }

    fn braco(p: CameraPose) -> f32 {
        Vec2::new(p.position.x, p.position.z).length()
    }

    /// Caixote, cerca, caco no ar, galho e poste atrás do alvo: o braço fica do tamanho que é.
    #[test]
    fn baixo_ou_miudo_nao_encurta_o_braco() {
        for (nome, pitch, c, m) in [
            ("caixote", 8.0, [0.0, 0.5, 2.5], [0.5, 0.5, 0.5]),
            ("cerca baixa", 8.0, [0.0, 0.5, 3.0], [6.0, 0.55, 0.05]),
            ("caco no ar", 0.0, [0.0, 1.5, 2.0], [0.08, 0.08, 0.08]),
            ("galho", 0.0, [0.0, 1.5, 2.0], [1.5, 0.06, 0.06]),
            ("poste", 0.0, [0.0, 2.0, 2.0], [0.08, 2.0, 0.08]),
        ] {
            let p = CameraRig::new().evaluate(&inclinada(pitch), &quintal(&[(c, m)]), 0.0);
            assert!(braco(p) > 3.9, "{nome}: a {} m", braco(p));
        }
    }

    #[test]
    fn parede_teto_tronco_e_rocha_contam_sempre() {
        for (nome, pitch, c, m, ate) in [
            ("parede", 0.0, [0.0, 1.5, 3.0], [5.0, 1.5, 0.1], 2.9),
            (
                "muro acima do peito",
                0.0,
                [0.0, 0.8, 3.0],
                [5.0, 0.8, 0.1],
                2.9,
            ),
            ("tronco", 0.0, [0.0, 2.0, 3.0], [0.25, 2.0, 0.25], 2.75),
            ("rocha", 0.0, [0.3, 1.0, 3.0], [1.0, 1.0, 1.0], 2.0),
            ("teto", -40.0, [0.0, 2.6, 0.0], [5.0, 0.1, 5.0], 1.2),
        ] {
            let p = CameraRig::new().evaluate(&inclinada(pitch), &quintal(&[(c, m)]), 0.0);
            assert!(braco(p) < ate, "{nome}: a {} m", braco(p));
        }
    }

    /// Parede vista de raspão, de lado para o braço, ainda segura a câmera.
    #[test]
    fn parede_de_raspao_segura_a_camera() {
        let q = quintal(&[([1.0, 1.5, 0.0], [0.1, 1.5, 20.0])]);
        for graus in [20.0f32, 30.0, 50.0, 70.0] {
            let mut def = terceira();
            if let CameraMode::ThirdPerson { yaw, .. } = &mut def.mode {
                *yaw = graus;
            }
            let p = CameraRig::new().evaluate(&def, &q, 0.0).position;
            assert!(p.x < 0.9, "{graus} graus: atravessou, x = {}", p.x);
        }
    }

    /// Encurralada contra a parede, ela sobe: nem atravessa, nem vira primeira pessoa.
    #[test]
    fn parede_atras_nao_vira_primeira_pessoa() {
        let minima = 0.5;
        for atras in [0.45f32, 0.3, 0.15, 0.05] {
            let q = quintal(&[([0.0, 2.0, atras + 0.1], [5.0, 2.0, 0.1])]);
            let p = CameraRig::new().evaluate(&terceira(), &q, 0.0);
            let d = p.position.distance(Vec3::Y * 1.5);
            assert!(d > minima - 0.02, "parede a {atras}: a {d} m do alvo");
            assert!(p.position.z < atras, "parede a {atras}: {}", p.position);
        }
        // de costas até encostar, em nenhum quadro ela passa da mínima, e a subida não é um pulo
        let q = quintal(&[([0.0, 2.0, 5.1], [5.0, 2.0, 0.1])]);
        let (mut rig, def) = (CameraRig::new(), terceira());
        let mut antes: Option<Vec3> = None;
        for k in 0..240 {
            let z = (k as f32 * 2.6 * DT).min(4.7);
            q.pos.set(Vec3::Z * z);
            let p = rig.evaluate(&def, &q, DT).position;
            let d = p.distance(Vec3::new(0.0, 1.5, z));
            assert!(d > minima - 0.02, "quadro {k}: a {d} m do alvo");
            assert!(p.z < 5.0, "quadro {k}: {p}");
            if let Some(a) = antes {
                assert!(a.distance(p) < 0.25, "quadro {k}: pulou de {a} para {p}");
            }
            antes = Some(p);
        }
    }

    /// Onde a câmera cairia dentro do caixote, ela fica por cima dele; dentro do chão, também.
    #[test]
    fn nunca_dentro_do_caixote_nem_do_chao() {
        let q = quintal(&[([0.0, 0.5, 4.0], [0.5, 0.5, 0.5])]);
        for pitch in [0.0f32, 5.0, 10.0, 20.0, 45.0, 80.0] {
            let p = CameraRig::new().evaluate(&inclinada(pitch), &q, 0.0);
            let y = p.position.y;
            assert!(y > 0.2, "arfagem {pitch}: y = {y}");
            let dentro = (p.position.z - 4.0).abs() < 0.5 && y < 1.15;
            assert!(
                !dentro,
                "arfagem {pitch}: dentro do caixote, {}",
                p.position
            );
        }
        // andando de costas para cima dele, nenhum quadro passa por dentro
        let q = quintal(&[([0.0, 0.5, 8.0], [0.5, 0.5, 0.5])]);
        let (mut rig, def) = (CameraRig::new(), inclinada(12.0));
        for k in 0..240 {
            q.pos.set(Vec3::Z * (k as f32 * 4.0 * DT));
            let p = rig.evaluate(&def, &q, DT).position;
            let dentro = (p.z - 8.0).abs() < 0.5 && p.y < 1.05;
            assert!(!dentro, "quadro {k}: {p}");
        }
    }

    /// Terreno que sobe atrás do alvo, em degraus de 5 cm: a câmera fica sempre acima dele.
    #[test]
    fn rampa_nao_engole_a_camera() {
        for tangente in [0.2f32, 0.5, 1.0] {
            let degraus: Vec<_> = (0..200)
                .map(|k| {
                    let (z, h) = (0.5 + k as f32 * 0.05, (k + 1) as f32 * 0.05 * tangente);
                    ([0.0, h * 0.5, z + 5.0], [9.0, h * 0.5, 5.0])
                })
                .collect();
            let p = CameraRig::new().evaluate(&terceira(), &quintal(&degraus), 0.0);
            let chao = (p.position.z - 0.5).max(0.0) * tangente;
            assert!(
                p.position.y > chao + 0.1,
                "{tangente}: {} no chão a {chao}",
                p.position
            );
            assert!(braco(p) >= 0.5, "não vira primeira pessoa");
        }
    }

    /// Andar de lado com postes e cacos passando: nenhum quadro muda o braço de repente. Com uma parede chegando por
    /// trás, a aproximação é suave e nunca passa dela, em qualquer taxa de quadros.
    #[test]
    fn a_camera_nao_pula() {
        let postes: Vec<_> = (0..12)
            .map(|k| {
                (
                    [k as f32 * 0.9, 2.0, 2.0 + 0.3 * (k % 3) as f32],
                    [0.07, 2.0, 0.07],
                )
            })
            .collect();
        let (mut rig, q, def) = (CameraRig::new(), quintal(&postes), terceira());
        for k in 0..180 {
            q.pos.set(Vec3::X * (k as f32 * 3.0 * DT));
            let p = rig.evaluate(&def, &q, DT).position;
            assert!(p.z > 3.9, "quadro {k}: a {} m", p.z);
        }
        let mut fim = Vec::new();
        for fps in [30.0f32, 60.0, 240.0] {
            let q = quintal(&[([0.0, 1.5, 6.0], [9.0, 1.5, 0.1])]);
            let mut rig = CameraRig::new();
            let mut antes = braco(rig.evaluate(&def, &q, 0.0));
            for k in 0..(1.5 * fps) as usize {
                let z = k as f32 / fps * 3.0;
                q.pos.set(Vec3::Z * z);
                let p = rig.evaluate(&def, &q, 1.0 / fps).position;
                assert!(p.z < 5.9, "{fps}: passou da parede, {}", p.z);
                let agora = p.z - z;
                assert!(
                    (agora - antes).abs() < 14.0 / fps,
                    "{fps}: pulou de {antes} a {agora}"
                );
                antes = agora;
            }
            fim.push(antes);
        }
        assert!((fim[0] - fim[2]).abs() < 0.1, "{fim:?}");
    }

    /// Tirada a parede, ela volta devagar.
    #[test]
    fn volta_devagar() {
        let (mut rig, def) = (CameraRig::new(), terceira());
        let perto = braco(rig.evaluate(&def, &quintal(&[([0.0, 1.5, 2.0], [5.0, 1.5, 0.1])]), 0.0));
        let livre = quintal(&[]);
        let mut p = perto;
        for _ in 0..15 {
            p = braco(rig.evaluate(&def, &livre, DT));
        }
        assert!(
            p > perto && p < perto + 1.2,
            "em 0,25 s foi de {perto} a {p}"
        );
        for _ in 0..240 {
            p = braco(rig.evaluate(&def, &livre, DT));
        }
        assert!(p > 3.95, "{p}");
    }

    #[test]
    fn primeira_pessoa_segue_a_arfagem_dos_olhos() {
        let def = CameraDef {
            mode: CameraMode::Head { entity: "a".into() },
            ..CameraDef::free("h", Vec3::ZERO)
        };
        let p = CameraRig::new().evaluate(&def, &cena(CameraTarget::Personagem), DT);
        assert!((p.forward().y - 0.6f32.sin()).abs() < 1e-5);
    }
}
