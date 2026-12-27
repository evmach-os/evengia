//! O mundo rígido: a mesma API sobre o núcleo 3D ou 2D.

use crate::tipos::*;
use crate::{d2, d3};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Maior passo de integração, s. Passos maiores são divididos ([`subpassos`]).
pub const PASSO_MAX_S: f32 = 1.0 / 60.0;

/// Em quantas partes dividir um passo de `dt` segundos.
pub fn subpassos(dt: f32) -> u32 {
    (dt / PASSO_MAX_S - 1e-3).ceil().max(1.0) as u32
}

#[derive(Clone, Serialize, Deserialize)]
enum Nucleo {
    D3(Box<d3::Nucleo>),
    D2(Box<d2::Nucleo>),
}

macro_rules! no {
    ($s:expr, $n:ident => $e:expr) => {
        match $s {
            Nucleo::D3($n) => $e,
            Nucleo::D2($n) => $e,
        }
    };
}

/// Mundo de corpos rígidos, em 3D ou 2D.
#[derive(Clone, Serialize, Deserialize)]
pub struct MundoRigido {
    nucleo: Nucleo,
    gravidade: Vec3,
    proximo_corpo: u64,
    proxima_junta: u64,
    ids: std::collections::BTreeSet<CorpoId>,
    sujo: bool,
    pendentes: Vec<EventoRigido>,
    /// Do último passo; não vai no estado salvo.
    #[serde(skip)]
    choques: Vec<Choque>,
}

impl std::fmt::Debug for MundoRigido {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MundoRigido")
            .field("dimensao", &self.dimensao())
            .field("corpos", &self.ids.len())
            .finish()
    }
}

fn finito(v: Vec3, onde: &'static str) -> Resultado<()> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(ErroRigido::NaoFinito(onde))
    }
}

/// Uma rotação estragada é erro de quem chama: trocá-la calada pela identidade giraria o corpo sozinho.
fn giro(q: Quat) -> Resultado<()> {
    if q.is_finite() && q.length_squared() > 1e-6 {
        Ok(())
    } else {
        Err(ErroRigido::NaoFinito("rotação"))
    }
}

impl MundoRigido {
    /// Mundo vazio. `plano_z` é o plano das cenas 2D.
    pub fn novo(dimensao: Dimensao, gravidade: Vec3, plano_z: f32) -> Self {
        Self {
            nucleo: match dimensao {
                Dimensao::D3 => Nucleo::D3(Box::new(d3::Nucleo::novo(gravidade, 0.0))),
                Dimensao::D2 => Nucleo::D2(Box::new(d2::Nucleo::novo(gravidade, plano_z))),
            },
            gravidade,
            proximo_corpo: 1,
            proxima_junta: 1,
            ids: Default::default(),
            sujo: false,
            pendentes: Vec::new(),
            choques: Vec::new(),
        }
    }

    /// A forma pode ser montada nesta dimensão (casco com volume, malha com triângulos...).
    pub fn forma_valida(d: Dimensao, f: &Forma) -> bool {
        match d {
            Dimensao::D3 => d3::forma_valida(f),
            Dimensao::D2 => d2::forma_valida(f),
        }
    }

    /// Dimensão.
    pub fn dimensao(&self) -> Dimensao {
        match self.nucleo {
            Nucleo::D3(_) => Dimensao::D3,
            Nucleo::D2(_) => Dimensao::D2,
        }
    }

    /// Gravidade, m/s².
    pub fn gravidade(&self) -> Vec3 {
        self.gravidade
    }

    /// Troca a gravidade.
    pub fn definir_gravidade(&mut self, g: Vec3) {
        if g.is_finite() && g != self.gravidade {
            self.gravidade = g;
            no!(&mut self.nucleo, n => n.gravidade(g));
            for id in self.ids.clone() {
                self.acordar(id);
            }
        }
    }

    /// Corpos, em ordem.
    pub fn corpos(&self) -> impl Iterator<Item = CorpoId> + '_ {
        self.ids.iter().copied()
    }

    /// O corpo existe.
    pub fn existe(&self, id: CorpoId) -> bool {
        self.ids.contains(&id)
    }

    /// Cria um corpo.
    pub fn criar(&mut self, d: &CorpoDesc) -> Resultado<CorpoId> {
        finito(d.posicao, "posição")?;
        finito(d.centro, "centro")?;
        finito(d.velocidade, "velocidade")?;
        finito(d.angular, "velocidade angular")?;
        giro(d.rotacao)?;
        let id = CorpoId(self.proximo_corpo);
        no!(&mut self.nucleo, n => n.criar(id, d))?;
        self.proximo_corpo += 1;
        self.ids.insert(id);
        self.mexeu(id);
        Ok(id)
    }

    /// Tira um corpo e as juntas dele. Os contatos e sensores em curso terminam com evento no
    /// próximo passo. `false` se não existia.
    pub fn remover(&mut self, id: CorpoId) -> bool {
        if !self.ids.remove(&id) {
            return false;
        }
        for outro in self.contatos(id) {
            self.pendentes.push(EventoRigido::ContatoFim {
                a: id.min(outro),
                b: id.max(outro),
            });
        }
        for (sensor, outro) in no!(&self.nucleo, n => n.sensores(id)) {
            self.pendentes
                .push(EventoRigido::SensorSaiu { sensor, outro });
        }
        self.sujo = true;
        no!(&mut self.nucleo, n => n.remover(id))
    }

    fn mexeu(&mut self, id: CorpoId) {
        self.sujo = true;
        no!(&mut self.nucleo, n => n.mexeu(id));
    }

    /// Troca a forma do colisor (agachar, reconstruir terreno).
    pub fn trocar_forma(&mut self, id: CorpoId, forma: &Forma, centro: Vec3) -> Resultado<()> {
        finito(centro, "centro")?;
        self.mexeu(id);
        no!(&mut self.nucleo, n => n.trocar_forma(id, forma, centro))
    }

    /// Troca as camadas de colisão.
    pub fn definir_camadas(&mut self, id: CorpoId, camadas: Camadas) -> Resultado<()> {
        self.mexeu(id);
        no!(&mut self.nucleo, n => n.camadas(id, camadas))
    }

    /// Estado de um corpo.
    pub fn estado(&self, id: CorpoId) -> Option<EstadoCorpo> {
        no!(&self.nucleo, n => n.estado(id))
    }

    /// Velocidade de um ponto do mundo preso ao corpo.
    pub fn velocidade_no_ponto(&self, id: CorpoId, ponto: Vec3) -> Vec3 {
        no!(&self.nucleo, n => n.velocidade_no_ponto(id, ponto))
    }

    /// Põe o corpo noutro lugar sem varrer o caminho.
    pub fn teleportar(&mut self, id: CorpoId, posicao: Vec3, rotacao: Quat) -> Resultado<()> {
        finito(posicao, "posição")?;
        giro(rotacao)?;
        self.mexeu(id);
        no!(&mut self.nucleo, n => n.teleportar(id, posicao, rotacao))
    }

    /// Define as velocidades de um corpo dinâmico.
    pub fn definir_velocidade(&mut self, id: CorpoId, v: Vec3, angular: Vec3) -> Resultado<()> {
        finito(v, "velocidade")?;
        finito(angular, "velocidade angular")?;
        no!(&mut self.nucleo, n => n.velocidades(id, v, angular))
    }

    /// Soma um impulso (N·s) a um corpo dinâmico, no centro de massa ou num ponto do mundo.
    pub fn impulso(&mut self, id: CorpoId, i: Vec3, ponto: Option<Vec3>) -> Resultado<()> {
        self.impulso_com(id, i, ponto, true)
    }

    /// Como [`MundoRigido::impulso`]; `acordar: false` não impede o corpo de dormir.
    pub fn impulso_com(
        &mut self,
        id: CorpoId,
        i: Vec3,
        ponto: Option<Vec3>,
        acordar: bool,
    ) -> Resultado<()> {
        finito(i, "impulso")?;
        finito(ponto.unwrap_or_default(), "ponto do impulso")?;
        no!(&mut self.nucleo, n => n.impulso(id, i, ponto, acordar))
    }

    /// Soma um impulso angular (N·m·s) a um corpo dinâmico.
    pub fn impulso_angular(&mut self, id: CorpoId, i: Vec3) -> Resultado<()> {
        finito(i, "impulso angular")?;
        no!(&mut self.nucleo, n => n.impulso_angular(id, i))
    }

    /// Liga ou desliga um corpo. Desligado, fica parado, não colide nem aparece nas consultas.
    pub fn ativar(&mut self, id: CorpoId, ativo: bool) -> Resultado<()> {
        if no!(&mut self.nucleo, n => n.ativar(id, ativo))? {
            self.mexeu(id);
        }
        Ok(())
    }

    /// Acorda um corpo.
    pub fn acordar(&mut self, id: CorpoId) {
        no!(&mut self.nucleo, n => n.acordar(id));
    }

    /// Leva um corpo cinemático a esta pose durante o próximo passo, empurrando os dinâmicos.
    pub fn mover_para(&mut self, id: CorpoId, posicao: Vec3, rotacao: Quat) -> Resultado<()> {
        finito(posicao, "posição")?;
        giro(rotacao)?;
        no!(&mut self.nucleo, n => n.mover_para(id, posicao, rotacao))
    }

    /// Soma um impulso e um impulso angular (N·s, N·m·s, no centro de massa) que mudam com o próprio movimento
    /// que causam. `impulso` e `torque` valem para a pose que o corpo teria ao fim de `h` segundos na velocidade
    /// de agora; a conta implícita não deixa um empuxo forte jogar um corpo leve para fora da água.
    pub fn impulso_implicito(
        &mut self,
        id: CorpoId,
        impulso: Vec3,
        torque: Vec3,
        r: &Reacao,
        h: f32,
    ) -> Resultado<()> {
        finito(impulso, "impulso")?;
        finito(torque, "torque")?;
        no!(&mut self.nucleo, n => n.impulso_implicito(id, impulso, torque, r, h))
    }

    /// Quanto um ponto preso ao corpo anda no próximo passo de `dt` segundos.
    pub fn arrasto(&self, id: CorpoId, ponto: Vec3, dt: f32) -> Vec3 {
        no!(&self.nucleo, n => n.arrasto(id, ponto, dt))
    }

    /// Cria uma junta.
    pub fn ligar(&mut self, d: &JuntaDesc) -> Resultado<JuntaId> {
        finito(d.ancora_a, "âncora")?;
        finito(d.ancora_b, "âncora")?;
        let id = JuntaId(self.proxima_junta);
        no!(&mut self.nucleo, n => n.ligar(id, d))?;
        self.proxima_junta += 1;
        Ok(id)
    }

    /// Desfaz uma junta. `false` se não existia.
    pub fn soltar(&mut self, id: JuntaId) -> bool {
        no!(&mut self.nucleo, n => n.soltar(id))
    }

    /// Faz corpos criados, tirados ou teleportados aparecerem nas consultas. O passo e o deslize
    /// chamam sozinhos; chame antes de consultar logo depois de mudar o mundo.
    pub fn sincronizar(&mut self) {
        if self.sujo {
            self.sujo = false;
            no!(&mut self.nucleo, n => n.sincronizar());
        }
    }

    /// Avança `dt` segundos e devolve os eventos, ordenados por tipo e corpos.
    pub fn passo(&mut self, dt: f32) -> Vec<EventoRigido> {
        self.sincronizar();
        let mut v = std::mem::take(&mut self.pendentes);
        no!(&mut self.nucleo, n => n.passo(dt, &mut v, &mut self.choques));
        v.sort_by_key(EventoRigido::chave);
        v.dedup_by_key(|e| e.chave());
        v
    }

    /// Pares que se empurram no fim do último passo, por número dos corpos.
    pub fn contatos_com_forca(&self) -> Vec<Contato> {
        no!(&self.nucleo, n => n.contatos_com_forca())
    }

    /// Choques fortes do último passo, com todos os pontos de toque, em ordem dos corpos.
    pub fn choques(&self) -> &[Choque] {
        &self.choques
    }

    /// Primeiro corpo atingido por um raio.
    pub fn raio(&self, origem: Vec3, direcao: Vec3, max: f32, f: &Filtro) -> Option<Acerto> {
        let d = direcao.normalize_or_zero();
        if d == Vec3::ZERO || !origem.is_finite() || max.is_nan() || max <= 0.0 {
            return None;
        }
        no!(&self.nucleo, n => n.raio(origem, d, max, f))
    }

    /// Primeiro corpo atingido por uma forma levada em linha reta.
    pub fn varredura(
        &self,
        forma: &Forma,
        posicao: Vec3,
        rotacao: Quat,
        direcao: Vec3,
        max: f32,
        f: &Filtro,
    ) -> Resultado<Option<Acerto>> {
        finito(posicao, "posição")?;
        let d = direcao.normalize_or_zero();
        if d == Vec3::ZERO || max.is_nan() || max <= 0.0 {
            return Ok(None);
        }
        no!(&self.nucleo, n => n.varredura(forma, posicao, rotacao, d, max, f))
    }

    /// Corpos que tocam uma forma parada, em ordem.
    pub fn sobreposicao(
        &self,
        forma: &Forma,
        posicao: Vec3,
        rotacao: Quat,
        f: &Filtro,
    ) -> Resultado<Vec<CorpoId>> {
        finito(posicao, "posição")?;
        no!(&self.nucleo, n => n.sobreposicao(forma, posicao, rotacao, f))
    }

    /// Em que outros corpos este encostaria se estivesse noutra pose, em ordem. Vale a forma dele.
    pub fn tocaria(
        &self,
        id: CorpoId,
        posicao: Vec3,
        rotacao: Quat,
        f: &Filtro,
    ) -> Resultado<Vec<CorpoId>> {
        finito(posicao, "posição")?;
        Ok(no!(&self.nucleo, n => n.tocaria(id, posicao, rotacao, f)))
    }

    /// Distância com sinal de um ponto à superfície do corpo (negativa dentro) e normal para fora.
    pub fn distancia(&self, id: CorpoId, ponto: Vec3) -> Option<(f32, Vec3)> {
        no!(&self.nucleo, n => n.distancia(id, ponto))
    }

    /// Caixa envolvente do corpo no mundo.
    pub fn limites(&self, id: CorpoId) -> Option<sim_core::Aabb> {
        no!(&self.nucleo, n => n.limites(id)).map(|(a, b)| sim_core::Aabb::new(a, b))
    }

    /// Volume do colisor, m³ (em 2D, com 1 m de espessura; malha = 0).
    pub fn volume(&self, id: CorpoId) -> f32 {
        no!(&self.nucleo, n => n.volume(id))
    }

    /// Corpos em contato com este, em ordem.
    pub fn contatos(&self, id: CorpoId) -> Vec<CorpoId> {
        no!(&self.nucleo, n => n.contatos(id))
    }

    /// Move um corpo cinemático deslizando pelas superfícies, com rampa, degrau e empurrão nos
    /// dinâmicos. O corpo chega ao destino no próximo passo de `dt` segundos.
    pub fn deslizar(
        &mut self,
        id: CorpoId,
        desejado: Vec3,
        d: &Deslize,
        dt: f32,
    ) -> Resultado<ResultadoDeslize> {
        finito(desejado, "deslocamento")?;
        self.sincronizar();
        no!(&mut self.nucleo, n => n.deslizar(id, desejado, d, dt))
    }

    /// Estado que define o futuro da simulação, em bytes estáveis, para hash: pose e velocidades
    /// de todo corpo, em ordem.
    pub fn bytes_de_estado(&self, saida: &mut Vec<u8>) {
        for id in &self.ids {
            let Some(e) = self.estado(*id) else {
                continue;
            };
            saida.extend_from_slice(&id.0.to_le_bytes());
            let q = e.rotacao.to_array();
            for v in e
                .posicao
                .to_array()
                .iter()
                .chain(&q)
                .chain(&e.velocidade.to_array())
                .chain(&e.angular.to_array())
            {
                saida.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            saida.push(e.dormindo as u8);
        }
    }
}
