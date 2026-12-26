//! Câmera do viewport: câmera livre do editor (voo WASD + mouse pelo `CameraRig`/`FlyInput`,
//! órbita em torno de um pivô, aproximação), vistas ortográficas 2D (lateral XY e superior XZ),
//! visão por qualquer câmera da cena e pela câmera ativa do jogo (com as transições pedidas pelo
//! mundo, pelo `CameraSwitcher`), e troca entre elas com corte seco ou transição suave.
//!
//! Ritmos: as câmeras da cena que seguem entidades usam as posições interpoladas do quadro
//! (`QuadroCameraView` com o `alpha` da extração), para não andar aos saltos
//! quando o passo da simulação é longo (75–100 ms).

use glam::{Mat4, Vec2, Vec3, Vec4};
use render::camera::{yaw_pitch_dir, yaw_pitch_rotation};
use render::{
    CameraPose, CameraRig, CameraSwitcher, EmptyWorld, FlyInput, Projection, QuadroCameraView,
    active_camera_pose_quadro, ease_in_out, lerp_pose,
};
use world::quadro::QuadroPar;
use world::{CameraDef, CameraMode};

/// Id interno da câmera livre do editor no `CameraRig`.
pub const ID_EDITOR: &str = "__editor__";

/// Projeção da câmera do editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoVista {
    /// Perspectiva com voo e órbita.
    Perspectiva,
    /// Ortográfica lateral (plano XY, olhando para -Z): o modo 2D.
    OrtoLateral,
    /// Ortográfica superior (plano XZ, olhando para baixo).
    OrtoSuperior,
}

impl ModoVista {
    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            ModoVista::Perspectiva => "3D perspectiva",
            ModoVista::OrtoLateral => "2D lateral (XY)",
            ModoVista::OrtoSuperior => "2D superior (XZ)",
        }
    }
}

/// O que o viewport mostra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FonteVista {
    /// Câmera do editor.
    Editor,
    /// Câmera ativa do jogo (segue as trocas do mundo, com as transições dele).
    Ativa,
    /// Uma câmera da cena, vista pelo editor (sem mudar o jogo).
    Cena(String),
}

impl FonteVista {
    /// Nome para exibir.
    pub fn nome(&self) -> String {
        match self {
            FonteVista::Editor => "câmera do editor".into(),
            FonteVista::Ativa => "câmera ativa do jogo".into(),
            FonteVista::Cena(id) => format!("câmera '{id}'"),
        }
    }
}

/// Transição suave em andamento no viewport.
#[derive(Clone, Copy, Debug)]
struct Transicao {
    origem: CameraPose,
    decorrido: f32,
    duracao: f32,
}

/// Entrada do usuário num quadro.
#[derive(Clone, Copy, Debug, Default)]
pub struct EntradaCamera {
    /// Voo: movimento local (x direita, y cima, z frente), -1..1.
    pub voo: Vec3,
    /// Olhar (graus: x direita, y cima), com o botão direito.
    pub olhar: Vec2,
    /// Acelera.
    pub turbo: bool,
    /// Órbita em torno do pivô (graus: x guinada, y arfagem).
    pub orbita: Vec2,
    /// Deslocamento lateral (pixels de tela).
    pub arrasto_px: Vec2,
    /// Rolagem (positivo aproxima).
    pub rolagem: f32,
    /// Vem do jogo tocando no viewport, não da navegação do editor.
    pub do_jogo: bool,
}

impl EntradaCamera {
    /// Algo a aplicar.
    pub fn ativa(&self) -> bool {
        self.voo != Vec3::ZERO
            || self.olhar != Vec2::ZERO
            || self.orbita != Vec2::ZERO
            || self.arrasto_px != Vec2::ZERO
            || self.rolagem != 0.0
    }
}

/// Câmera do viewport.
#[derive(Clone, Debug)]
pub struct CameraEditor {
    /// Posição da câmera livre.
    pub posicao: Vec3,
    /// Guinada, graus.
    pub yaw: f32,
    /// Arfagem, graus.
    pub pitch: f32,
    /// Campo de visão vertical, graus.
    pub fov: f32,
    /// Pivô da órbita.
    pub pivo: Vec3,
    /// Velocidade de voo, m/s.
    pub velocidade: f32,
    /// Projeção.
    pub modo: ModoVista,
    /// Centro das vistas ortográficas (x, y na lateral; x, z na superior).
    pub centro_orto: Vec2,
    /// Meia altura visível nas vistas ortográficas, m.
    pub meia_altura: f32,
    /// O que o viewport mostra.
    pub fonte: FonteVista,
    /// Duração das transições suaves pedidas pela interface, s (0 = corte seco).
    pub duracao_transicao: f32,
    rig: CameraRig,
    switcher: CameraSwitcher,
    transicao: Option<Transicao>,
    ultima: Option<CameraPose>,
}

impl Default for CameraEditor {
    fn default() -> Self {
        Self {
            posicao: Vec3::new(0.0, 6.0, 18.0),
            yaw: 0.0,
            pitch: -15.0,
            fov: 60.0,
            pivo: Vec3::ZERO,
            velocidade: 8.0,
            modo: ModoVista::Perspectiva,
            centro_orto: Vec2::new(0.0, 2.0),
            meia_altura: 8.0,
            fonte: FonteVista::Editor,
            duracao_transicao: 0.6,
            rig: CameraRig::new(),
            switcher: CameraSwitcher::new(""),
            transicao: None,
            ultima: None,
        }
    }
}

/// Guinada e arfagem (graus) de uma direção.
pub fn yaw_pitch_de(dir: Vec3) -> (f32, f32) {
    let d = dir.normalize_or(Vec3::NEG_Z);
    let yaw = (-d.x).atan2(-d.z).to_degrees();
    let pitch = d.y.clamp(-1.0, 1.0).asin().to_degrees();
    (yaw, pitch)
}

impl CameraEditor {
    /// Definição da câmera livre (para o `CameraRig`).
    fn def_livre(&self) -> CameraDef {
        CameraDef {
            id: ID_EDITOR.into(),
            name: "Editor".into(),
            mode: CameraMode::Free {
                position: self.posicao,
                yaw: self.yaw,
                pitch: self.pitch,
            },
            fov_deg: self.fov,
            near: 0.05,
            far: 4000.0,
        }
    }

    /// Frente da câmera livre.
    pub fn frente(&self) -> Vec3 {
        yaw_pitch_dir(self.yaw.to_radians(), self.pitch.to_radians())
    }

    /// Distância ao pivô.
    pub fn distancia(&self) -> f32 {
        self.posicao.distance(self.pivo).max(0.1)
    }

    /// Esquece o estado do rig (a câmera livre recomeça do estado guardado aqui).
    fn sincronizar_rig(&mut self) {
        self.rig.reset(ID_EDITOR);
    }

    /// Começa uma transição a partir da última pose (duração 0 = corte seco).
    fn iniciar_transicao(&mut self, duracao: f32) {
        self.transicao = match (self.ultima, duracao > 1e-3) {
            (Some(origem), true) => Some(Transicao {
                origem,
                decorrido: 0.0,
                duracao,
            }),
            _ => None,
        };
    }

    /// Troca o que o viewport mostra (com a duração dada; 0 = corte seco).
    pub fn trocar_fonte(&mut self, fonte: FonteVista, duracao: f32) {
        if fonte == self.fonte {
            return;
        }
        if let FonteVista::Cena(id) = &fonte {
            self.rig.reset(id);
        }
        self.fonte = fonte;
        self.iniciar_transicao(duracao);
    }

    /// Troca a projeção do editor (volta para a câmera do editor).
    pub fn trocar_modo(&mut self, modo: ModoVista, duracao: f32) {
        if modo == self.modo && self.fonte == FonteVista::Editor {
            return;
        }
        if modo != ModoVista::Perspectiva && self.modo == ModoVista::Perspectiva {
            self.centro_orto = match modo {
                ModoVista::OrtoSuperior => Vec2::new(self.pivo.x, self.pivo.z),
                _ => Vec2::new(self.pivo.x, self.pivo.y),
            };
            self.meia_altura = (self.distancia() * 0.5).clamp(1.0, 500.0);
        }
        self.modo = modo;
        self.fonte = FonteVista::Editor;
        self.iniciar_transicao(duracao);
    }

    /// Enquadra uma caixa (foco na seleção).
    pub fn enquadrar(&mut self, centro: Vec3, raio: f32, duracao: f32) {
        let r = raio.max(0.5);
        self.pivo = centro;
        let dist = r / (self.fov.to_radians() * 0.5).tan().max(0.1) * 1.3;
        self.posicao = centro - self.frente() * dist;
        match self.modo {
            ModoVista::OrtoSuperior => self.centro_orto = Vec2::new(centro.x, centro.z),
            _ => self.centro_orto = Vec2::new(centro.x, centro.y),
        }
        self.meia_altura = (r * 1.4).max(1.0);
        self.fonte = FonteVista::Editor;
        self.sincronizar_rig();
        self.iniciar_transicao(duracao);
    }

    /// Posiciona a câmera livre olhando para um ponto.
    pub fn olhar_para(&mut self, posicao: Vec3, alvo: Vec3) {
        self.posicao = posicao;
        let (y, p) = yaw_pitch_de(alvo - posicao);
        self.yaw = y;
        self.pitch = p;
        self.pivo = alvo;
        self.sincronizar_rig();
    }

    /// Gira em torno do pivô (graus).
    pub fn orbitar(&mut self, guinada: f32, arfagem: f32) {
        let dist = self.distancia();
        self.yaw -= guinada;
        self.pitch = (self.pitch - arfagem).clamp(-89.0, 89.0);
        self.posicao = self.pivo - self.frente() * dist;
        self.sincronizar_rig();
    }

    /// Pose da câmera do editor (sem transição).
    fn pose_editor(&mut self, entrada: &EntradaCamera, dt: f32, altura_px: f32) -> CameraPose {
        match self.modo {
            ModoVista::Perspectiva => {
                if entrada.orbita != Vec2::ZERO {
                    self.orbitar(entrada.orbita.x, entrada.orbita.y);
                }
                if entrada.arrasto_px != Vec2::ZERO {
                    let rot = yaw_pitch_rotation(self.yaw.to_radians(), self.pitch.to_radians());
                    let escala = self.distancia() * (self.fov.to_radians() * 0.5).tan() * 2.0
                        / altura_px.max(1.0);
                    let d = (rot * Vec3::X) * (-entrada.arrasto_px.x * escala)
                        + (rot * Vec3::Y) * (entrada.arrasto_px.y * escala);
                    self.posicao += d;
                    self.pivo += d;
                    self.sincronizar_rig();
                }
                if entrada.rolagem != 0.0 {
                    let dist = self.distancia();
                    let nova = (dist * 0.85f32.powf(entrada.rolagem)).clamp(0.2, 5000.0);
                    self.posicao = self.pivo - self.frente() * nova;
                    self.sincronizar_rig();
                }
                let def = self.def_livre();
                if entrada.voo != Vec3::ZERO || entrada.olhar != Vec2::ZERO {
                    let fly = FlyInput {
                        movement: entrada.voo,
                        look: entrada.olhar,
                        speed: self.velocidade,
                        boost: entrada.turbo,
                    };
                    self.rig.fly(&def, &fly, dt);
                }
                let pose = self.rig.evaluate(&def, &EmptyWorld, dt);
                if entrada.voo != Vec3::ZERO || entrada.olhar != Vec2::ZERO {
                    // O rig é a fonte da verdade durante o voo: o pivô acompanha a câmera.
                    let dist = self.distancia();
                    self.posicao = pose.position;
                    let (y, p) = yaw_pitch_de(pose.forward());
                    self.yaw = y;
                    self.pitch = p;
                    self.pivo = self.posicao + self.frente() * dist;
                }
                pose
            }
            ModoVista::OrtoLateral | ModoVista::OrtoSuperior => {
                let escala = self.meia_altura * 2.0 / altura_px.max(1.0);
                self.centro_orto += Vec2::new(-entrada.arrasto_px.x, entrada.arrasto_px.y) * escala;
                let mov = Vec2::new(entrada.voo.x, entrada.voo.z.max(entrada.voo.y));
                self.centro_orto +=
                    mov * self.meia_altura * dt * if entrada.turbo { 4.0 } else { 1.0 };
                if entrada.rolagem != 0.0 {
                    self.meia_altura =
                        (self.meia_altura * 0.85f32.powf(entrada.rolagem)).clamp(0.05, 5000.0);
                }
                let proj = Projection::Ortografica {
                    meia_altura: self.meia_altura,
                    near: 0.1,
                    far: 4000.0,
                };
                if self.modo == ModoVista::OrtoLateral {
                    CameraPose {
                        position: Vec3::new(self.centro_orto.x, self.centro_orto.y, 1000.0),
                        rotation: glam::Quat::IDENTITY,
                        projection: proj,
                    }
                } else {
                    let alvo = Vec3::new(self.centro_orto.x, 0.0, self.centro_orto.y);
                    CameraPose::look_at(alvo + Vec3::Y * 1000.0, alvo, Vec3::NEG_Z, proj)
                }
            }
        }
    }

    /// Pose do quadro: avalia a fonte atual (câmera do editor, câmera da cena ou a ativa do
    /// jogo) e aplica a transição em andamento.
    ///
    /// `par` e `alpha` são os mesmos da extração: as câmeras que seguem entidades andam junto com
    /// as posições interpoladas.
    pub fn atualizar(
        &mut self,
        par: &QuadroPar,
        alpha: f32,
        entrada: &EntradaCamera,
        dt: f32,
        altura_px: f32,
    ) -> CameraPose {
        let q = &par.atual;
        let alvo = match &self.fonte {
            FonteVista::Editor => self.pose_editor(entrada, dt, altura_px),
            FonteVista::Ativa => {
                // o jogador gira as câmeras que seguem um alvo
                if entrada.do_jogo
                    && entrada.olhar != Vec2::ZERO
                    && let Some(def) = q.camera_ativa()
                    && matches!(
                        def.mode,
                        CameraMode::ThirdPerson { .. } | CameraMode::Orbit { .. }
                    )
                {
                    let fly = FlyInput {
                        look: entrada.olhar,
                        ..FlyInput::default()
                    };
                    self.rig.fly(def, &fly, dt);
                }
                active_camera_pose_quadro(par, alpha, &mut self.rig, &mut self.switcher, dt)
            }
            FonteVista::Cena(id) => match q.camera(id) {
                Some(def) => {
                    let view = QuadroCameraView::new(par, alpha);
                    if entrada.ativa() {
                        // Câmeras que seguem alvo aceitam órbita manual (pré-visualização).
                        let fly = FlyInput {
                            movement: entrada.voo,
                            look: entrada.olhar + entrada.orbita,
                            speed: self.velocidade,
                            boost: entrada.turbo,
                        };
                        self.rig.fly(def, &fly, dt);
                    }
                    self.rig.evaluate(def, &view, dt)
                }
                None => {
                    self.fonte = FonteVista::Editor;
                    self.pose_editor(entrada, dt, altura_px)
                }
            },
        };
        let pose = match &mut self.transicao {
            Some(t) => {
                t.decorrido += dt.max(0.0);
                let x = t.decorrido / t.duracao.max(1e-4);
                if x >= 1.0 {
                    self.transicao = None;
                    alvo
                } else {
                    lerp_pose(&t.origem, &alvo, ease_in_out(x))
                }
            }
            None => alvo,
        };
        self.ultima = Some(pose);
        pose
    }

    /// Pose de uma câmera da cena num rig separado (pré-visualização do painel de câmeras).
    pub fn pose_previa(
        rig: &mut CameraRig,
        par: &QuadroPar,
        alpha: f32,
        id: &str,
        dt: f32,
    ) -> Option<CameraPose> {
        let def = par.atual.camera(id)?;
        let view = QuadroCameraView::new(par, alpha);
        Some(rig.evaluate(def, &view, dt))
    }

    /// Para onde a câmera de terceira pessoa `id` olha, pelo giro próprio dela.
    pub fn olhar_da_orbita(&self, id: &str) -> Option<Vec3> {
        self.rig
            .orbit(id)
            .map(|(yaw, pitch)| yaw_pitch_dir(yaw, pitch))
    }

    /// Última pose entregue.
    pub fn ultima_pose(&self) -> Option<CameraPose> {
        self.ultima
    }

    /// Há transição em andamento.
    pub fn em_transicao(&self) -> bool {
        self.transicao.is_some()
    }

    /// Definição de câmera de cena a partir da pose atual (para "criar câmera aqui").
    pub fn def_da_pose(&self, id: &str, nome: &str) -> CameraDef {
        let pose = self.ultima.unwrap_or_default();
        let (yaw, pitch) = yaw_pitch_de(pose.forward());
        CameraDef {
            id: id.into(),
            name: nome.into(),
            mode: CameraMode::Free {
                position: pose.position,
                yaw,
                pitch,
            },
            fov_deg: self.fov,
            near: 0.05,
            far: 2000.0,
        }
    }
}

/// Raio de um ponto do viewport: `uv` em 0..1 (origem no canto superior esquerdo).
pub fn raio_da_tela(pose: &CameraPose, aspecto: f32, uv: Vec2) -> (Vec3, Vec3) {
    let inv = pose.view_projection(aspecto).inverse();
    let ndc = Vec2::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let perto = desprojetar(&inv, ndc, 0.0);
    let longe = desprojetar(&inv, ndc, 1.0);
    let dir = (longe - perto).normalize_or(pose.forward());
    (perto, dir)
}

fn desprojetar(inv: &Mat4, ndc: Vec2, z: f32) -> Vec3 {
    let p = *inv * Vec4::new(ndc.x, ndc.y, z, 1.0);
    if p.w.abs() < 1e-9 {
        p.truncate()
    } else {
        p.truncate() / p.w
    }
}

/// Projeta um ponto do mundo no viewport: posição em pixels relativa ao canto superior esquerdo
/// (ou `None` atrás da câmera).
pub fn projetar(view_proj: &Mat4, p: Vec3, tamanho: Vec2) -> Option<Vec2> {
    let c = *view_proj * p.extend(1.0);
    if c.w <= 1e-5 {
        return None;
    }
    let ndc = c.truncate() / c.w;
    Some(Vec2::new(
        (ndc.x * 0.5 + 0.5) * tamanho.x,
        (0.5 - ndc.y * 0.5) * tamanho.y,
    ))
}
