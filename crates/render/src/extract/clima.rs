//! Clima da tela: o que o céu, a névoa e a chuva desenhada leem.
//!
//! A simulação guarda o clima em células de poucos metros, e a chuva de uma nuvem da cena começa inteira na
//! linha da célula. Desenhado assim, um passo da câmera trocaria o céu todo. Aqui fica uma cópia da grade só
//! para desenhar, suave no tempo (cada célula chega aos poucos ao valor do mundo, no tempo do jogo) e lida suave
//! no espaço. Como quem amacia é a célula, e não o valor que a câmera leu, corte de câmera e teleporte acertam na
//! hora. O mundo não lê nada daqui.

use crate::scene::{Deriva, Molhado};
use glam::{DVec2, Vec2, Vec3};
use sim_core::Dim;
use world::quadro::{ClimaQuadro, QuadroMundo};

/// Ritmo em que a tela segue o clima do lugar, s: a pé não se nota; de carro, a chuva não chega inteira num instante.
const DEMORA_CAMERA: f64 = 0.5;

/// A câmera que anda mais que isto num quadro, m, além do que andaria a 90 m/s, saltou: vale na hora.
const CORTE: f32 = 8.0;

/// Ritmo da passagem para o clima novo, s. A mudança começa e termina devagar: 90% em 3,9 vezes isto.
const DEMORA: f64 = 1.7;

/// Mais tempo que isto entre dois quadros é salto, não andamento, s.
const SALTO: f64 = 5.0;

/// Até onde fora da chuva o céu já se fecha, m: vê-se a chuva chegando de longe, em mapa de qualquer tamanho. A
/// cena pode fixar outra distância (`ambiente.beira_do_ceu`).
const BEIRA_CEU: f32 = 45.0;

/// Região de chuva muito grande se anuncia de mais longe: esta fração do lado dela, até o máximo, m.
const BEIRA_GRANDE: f32 = 0.25;
const BEIRA_CEU_MAX: f32 = 150.0;

/// Até onde fora da chuva ainda caem gotas desenhadas: fração da beira do céu, e no máximo, m.
const BEIRA_CHUVA: f32 = 0.6;
const BEIRA_CHUVA_MAX: f32 = 9.0;

/// O mais depressa que o céu e a chuva mudam para a câmera, por segundo: a cavalo ou de carro a beira passa num
/// instante.
const RITMO_CEU: f32 = 0.22;
const RITMO_CHUVA: f32 = 0.7;

/// Raio em que a umidade da névoa é a média, m.
const RAIO_NEVOA: f32 = 24.0;

/// Em quanto tempo o vento desenhado toma o rumo do vento do mundo, s.
const DEMORA_VENTO: f64 = 1.0;

/// O ruído das ondas repete a cada 256 células, e as três marolas andam a 7, 10 e 22 vigésimos de célula por
/// segundo: nesta distância todas deram voltas inteiras, e a soma recomeça sem corte.
const VOLTA_ONDAS: f64 = 256.0 * 20.0;

/// Lado da caixa de gotas em volta da câmera sobre a parte do vento que elas seguem (`vs_rain`), m.
const VOLTA_CHUVA: f64 = 36.0 / 0.35;

/// Em quanto tempo o chão escurece na chuva e em quanto seca depois dela, s: 63% da mudança.
const MOLHA: f32 = 5.0;
const SECA: f32 = 45.0;

/// Chuva que enche a tela, mm/h.
pub(super) const CHUVA_CHEIA: f32 = 8.0;

/// O que a tela lê de uma célula.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Celula {
    /// Chuva, 0..1.
    chuva: f32,
    nuvens: f32,
    /// Umidade relativa, 0..1.
    umidade: f32,
    /// Até onde fora dela o céu já se fecha, m; zero = céu aberto.
    beira: f32,
}

/// Clima num ponto, para desenhar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct NaTela {
    /// Chuva que cai em volta do ponto, 0..1.
    pub chuva: f32,
    /// Chuva que fecha o céu: nunca menor que [`Self::chuva`], e começa bem antes dela.
    pub chuva_ceu: f32,
    pub nuvens: f32,
    pub umidade: f32,
}

/// Leva `a` até `b` em `x` tempos do ritmo, em duas etapas, na conta exata: `a` persegue `meio`, que persegue
/// `b`. Com uma só, a mudança arrancaria na velocidade máxima; e assim dá o mesmo a 30 e a 144 quadros.
fn anda(a: &mut f32, meio: &mut f32, b: f32, x: f32) {
    let resta = (-x).exp();
    *a = b + ((*a - b) + (*meio - b) * x) * resta;
    *meio = b + (*meio - b) * resta;
}

impl NaTela {
    fn campos(&mut self) -> [&mut f32; 4] {
        [
            &mut self.chuva,
            &mut self.chuva_ceu,
            &mut self.nuvens,
            &mut self.umidade,
        ]
    }
}

/// O clima que a câmera vê: segue o do lugar com um pequeno atraso.
#[derive(Clone, Copy, Debug)]
struct NaCamera {
    onde: Vec3,
    /// Clima do lugar no quadro anterior.
    lugar: NaTela,
    visto: NaTela,
    meio: NaTela,
}

/// Grade do clima amaciada no tempo, uma por vista.
#[derive(Clone, Debug, Default)]
pub(super) struct ClimaDaTela {
    /// Mundo e geometria da grade: outra, o que havia não serve.
    chave: Option<(u64, u32, u32, [u32; 3])>,
    passo: u64,
    numero: u64,
    tempo: f64,
    nx: u32,
    nz: u32,
    origem: Vec2,
    lado: f32,
    d2: bool,
    celulas: Vec<Celula>,
    alvo: Vec<Celula>,
    /// Etapa entre o que se vê e o alvo.
    meio: Vec<Celula>,
    nuvens_meio: Vec<f32>,
    /// Chão molhado em cada célula, 0..1.
    molhado: Vec<f32>,
    /// Quanto cada nuvem da cena chove, na ordem delas, 0..1.
    nuvens: Vec<f32>,
    /// Quanto o vento já levou nuvens e gotas, m.
    caminho: DVec2,
    /// Quanto as ondas já andaram, no rumo que o vento tinha a cada instante.
    ondas: DVec2,
    /// Rumo das ondas: chega ao do vento aos poucos, e com o ar parado fica no último.
    rumo: Vec2,
    /// Vento na câmera, amaciado, m/s.
    vento: Vec3,
    camera: Option<NaCamera>,
}

impl ClimaDaTela {
    /// Leva a grade até o instante do quadro.
    pub(super) fn atualizar(&mut self, q: &QuadroMundo, camera: Option<Vec3>, alpha: f32) {
        let antes = self.tempo;
        let direto = self.grade(q, camera, alpha);
        let dt = (self.tempo - antes).max(0.0);
        self.camera = camera
            .and_then(|p| Some((p, self.em(p)?)))
            .map(|(p, lugar)| self.seguir(p, lugar, dt, direto));
    }

    fn seguir(&self, p: Vec3, lugar: NaTela, dt: f64, direto: bool) -> NaCamera {
        let novo = NaCamera {
            onde: p,
            lugar,
            visto: lugar,
            meio: lugar,
        };
        let Some(mut c) = self.camera.filter(|_| !direto) else {
            return novo;
        };
        if c.onde.distance(p) > CORTE + 90.0 * dt as f32 {
            return novo;
        }
        let x = (dt / DEMORA_CAMERA) as f32;
        let (mut antes, mut agora) = (c.lugar, lugar);
        let valores = c.visto.campos().into_iter().zip(c.meio.campos());
        let ritmos = [RITMO_CHUVA, RITMO_CEU, RITMO_CEU, RITMO_CEU].map(|r| r * dt as f32);
        for (((v, m), (a, b)), r) in valores
            .zip(antes.campos().into_iter().zip(agora.campos()))
            .zip(ritmos)
        {
            if dt > 0.0 {
                let de = *v;
                anda(v, m, (*a + *b) * 0.5, x);
                *v = v.clamp(de - r, de + r);
            } else {
                // tempo parado, câmera andando: muda o que o lugar mudou
                *v = (*v + *b - *a).clamp(0.0, 1.0);
                *m = (*m + *b - *a).clamp(0.0, 1.0);
            }
        }
        // não chove cheio de um céu ainda aberto
        c.visto.chuva = c.visto.chuva.min(c.visto.chuva_ceu);
        (c.onde, c.lugar) = (p, lugar);
        c
    }

    /// O clima que a câmera vê; `None` sem grade ou sem câmera.
    pub(super) fn na_camera(&self) -> Option<NaTela> {
        self.camera.map(|c| c.visto)
    }

    /// A grade no instante do quadro. `true` = tomou o valor do mundo na hora.
    fn grade(&mut self, q: &QuadroMundo, camera: Option<Vec3>, alpha: f32) -> bool {
        let c = &q.clima;
        let tempo = q.tempo_s - f64::from(q.dt) * f64::from(1.0 - alpha);
        let chave = Some((
            q.sessao,
            c.nx,
            c.nz,
            [
                c.origem.x.to_bits(),
                c.origem.y.to_bits(),
                c.celula.to_bits(),
            ],
        ));
        // o mesmo passo publicado de novo é a cena editada parada: vale na hora
        let editada = self.passo == q.passo && self.numero != q.numero;
        let dt = tempo - self.tempo;
        let direto = self.chave != chave
            || self.celulas.len() != c.celulas.len()
            || self.nuvens.len() != c.nuvens.len()
            || editada
            || !(-SALTO..=SALTO).contains(&dt);
        if direto || self.numero != q.numero {
            self.ler(c, q.dim == Dim::D2, q.beira_do_ceu);
        }
        (self.passo, self.numero) = (q.passo, q.numero);
        let chove = |n: &world::quadro::NuvemQuadro| if n.chovendo { 1.0 } else { 0.0 };
        let finito = |v: Vec3| if v.is_finite() { v } else { Vec3::ZERO };
        let global = finito(c.vento_global);
        let local = finito(camera.map_or(global, |p| c.amostra(p).vento));
        let plano = Vec2::new(global.x, global.z);
        if self.chave.is_none() {
            self.rumo = plano.try_normalize().unwrap_or(Vec2::new(0.8, 0.6));
            self.caminho = plano.as_dvec2() * tempo;
            self.ondas = (self.rumo.as_dvec2() * tempo) % VOLTA_ONDAS;
        }
        self.chave = chave;
        if direto {
            self.tempo = tempo;
            self.vento = local;
            self.celulas.clone_from(&self.alvo);
            self.meio.clone_from(&self.alvo);
            self.molhado.clear();
            self.molhado.extend(self.alvo.iter().map(|c| c.chuva));
            self.nuvens.clear();
            self.nuvens.extend(c.nuvens.iter().map(chove));
            self.nuvens_meio.clone_from(&self.nuvens);
            return true;
        }
        // a interpolação pode voltar uma fração de passo: espera o tempo passar dali
        if dt <= 0.0 {
            return false;
        }
        self.tempo = tempo;
        let x = (dt / DEMORA) as f32;
        for ((a, m), b) in (self.celulas.iter_mut().zip(&mut self.meio)).zip(&self.alvo) {
            anda(&mut a.chuva, &mut m.chuva, b.chuva, x);
            anda(&mut a.nuvens, &mut m.nuvens, b.nuvens, x);
            anda(&mut a.umidade, &mut m.umidade, b.umidade, x);
            // a que parou de chover guarda a beira que tinha enquanto some
            if b.beira > 0.0 {
                if a.beira == 0.0 {
                    (a.beira, m.beira) = (b.beira, b.beira);
                } else {
                    anda(&mut a.beira, &mut m.beira, b.beira, x);
                }
            }
        }
        for (m, c) in self.molhado.iter_mut().zip(&self.celulas) {
            let t = if c.chuva > *m { MOLHA } else { SECA };
            *m = c.chuva + (*m - c.chuva) * (-dt as f32 / t).exp();
        }
        for ((a, m), n) in (self.nuvens.iter_mut().zip(&mut self.nuvens_meio)).zip(&c.nuvens) {
            anda(a, m, chove(n), x);
        }
        // o vento só muda o rumo dali em diante; vento vezes o tempo todo saltaria a cada mudança
        let k = (1.0 - (-dt / DEMORA_VENTO).exp()) as f32;
        self.vento += (local - self.vento) * k;
        self.caminho += plano.as_dvec2() * dt;
        if plano.length() > 0.05 {
            self.rumo += (plano.normalize() - self.rumo) * k;
        }
        self.ondas = (self.ondas + self.rumo.as_dvec2() * dt) % VOLTA_ONDAS;
        false
    }

    fn ler(&mut self, c: &ClimaQuadro, d2: bool, beira: Option<f32>) {
        (self.nx, self.nz, self.origem, self.lado, self.d2) = (c.nx, c.nz, c.origem, c.celula, d2);
        self.alvo.clear();
        self.alvo.extend(c.celulas.iter().map(|x| Celula {
            chuva: (x.precipitacao / CHUVA_CHEIA).clamp(0.0, 1.0),
            nuvens: x.nuvens.clamp(0.0, 1.0),
            umidade: x.relative_humidity().clamp(0.0, 1.0),
            beira: 0.0,
        }));
        self.medir_beiras(beira);
    }

    /// Beira de cada região de chuva ou nuvem fechada, pelo tamanho dela.
    fn medir_beiras(&mut self, fixa: Option<f32>) {
        let nx = self.nx as usize;
        let fechada = |c: &Celula| c.beira == 0.0 && (c.chuva > 0.05 || c.nuvens > 0.3);
        let mut regiao = Vec::new();
        for i in 0..self.alvo.len() {
            if nx == 0 || !fechada(&self.alvo[i]) {
                continue;
            }
            regiao.clear();
            regiao.push(i);
            // marca ao pôr na lista: cada célula entra uma vez
            self.alvo[i].beira = 1.0;
            let mut k = 0;
            while k < regiao.len() {
                let j = regiao[k];
                k += 1;
                let vizinhas = [
                    (j % nx > 0).then(|| j - 1),
                    (j % nx + 1 < nx).then_some(j + 1),
                    j.checked_sub(nx),
                    Some(j + nx).filter(|v| *v < self.alvo.len()),
                ];
                for v in vizinhas.into_iter().flatten() {
                    if fechada(&self.alvo[v]) {
                        self.alvo[v].beira = 1.0;
                        regiao.push(v);
                    }
                }
            }
            let n = regiao.len() as f32;
            let lado = self.lado * if self.d2 { n } else { n.sqrt() };
            let beira = fixa.filter(|b| b.is_finite()).map_or_else(
                || (lado * BEIRA_GRANDE).clamp(BEIRA_CEU, BEIRA_CEU_MAX),
                |b| b.max(1.0),
            );
            for &j in &regiao {
                self.alvo[j].beira = beira;
            }
        }
    }

    /// Quanto a chuva molhou o chão em `p`, 0..1; onde ela cai agora, pelo menos 0,4.
    pub(super) fn molhado_em(&self, p: Vec3) -> f32 {
        if self.molhado.is_empty() || self.lado <= 0.0 || self.d2 {
            return 0.0;
        }
        let c = ((Vec2::new(p.x, p.z) - self.origem) / self.lado).floor();
        let x = (c.x as i64).clamp(0, i64::from(self.nx) - 1);
        let z = (c.y as i64).clamp(0, i64::from(self.nz) - 1);
        let i = z * i64::from(self.nx) + x;
        let ja = self.molhado.get(i as usize).copied().unwrap_or(0.0);
        let cai = (self.celulas.get(i as usize)).is_some_and(|c| c.chuva > 0.1);
        if cai { ja.max(0.4) } else { ja }
    }

    /// Chão molhado na janela em volta de `p`; `None` sem grade.
    pub(super) fn molhado(&self, p: Vec3) -> Option<Molhado> {
        if self.molhado.is_empty() || self.nx == 0 || self.nz == 0 || self.lado <= 0.0 || self.d2 {
            return None;
        }
        let n = Molhado::N as i64;
        let c = ((Vec2::new(p.x, p.z) - self.origem) / self.lado).floor();
        let (x0, z0) = (c.x as i64 - n / 2, c.y as i64 - n / 2);
        let (valores, chove) = (0..n * n)
            .map(|k| {
                let x = (x0 + k % n).clamp(0, i64::from(self.nx) - 1);
                let z = (z0 + k / n).clamp(0, i64::from(self.nz) - 1);
                let i = (z * i64::from(self.nx) + x) as usize;
                (self.molhado[i], self.celulas[i].chuva)
            })
            .unzip();
        Some(Molhado {
            origem: self.origem + Vec2::new(x0 as f32, z0 as f32) * self.lado,
            lado: self.lado,
            valores,
            chove,
        })
    }

    /// Quanto a nuvem de número `k` chove, 0..1.
    pub(super) fn nuvem(&self, k: usize) -> f32 {
        self.nuvens.get(k).copied().unwrap_or(0.0)
    }

    /// Vento na câmera, amaciado, m/s.
    pub(super) fn vento(&self) -> Vec3 {
        self.vento
    }

    /// Quanto o vento já levou cada coisa.
    pub(super) fn deriva(&self) -> Deriva {
        Deriva {
            nuvens: self.caminho.as_vec2(),
            ondas: self.ondas.as_vec2(),
            chuva: (self.caminho % VOLTA_CHUVA).as_vec2(),
        }
    }

    /// Clima em volta de um ponto; `None` sem grade.
    pub(super) fn em(&self, p: Vec3) -> Option<NaTela> {
        if self.celulas.is_empty() || self.nx == 0 || self.lado <= 0.0 {
            return None;
        }
        let p = Vec2::new(p.x, p.z);
        let mut s = NaTela::default();
        // o valor da célula cai com a distância até ela: o maior deles não tem degrau em linha nenhuma
        let cai = |d: f32, ate: f32| {
            let t = (1.0 - d / ate).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for (i, c) in self.celulas.iter().enumerate() {
            if c.chuva <= s.chuva && c.chuva <= s.chuva_ceu && c.nuvens <= s.nuvens {
                continue;
            }
            let d = self.distancia(i, p);
            let beira = c.beira.max(0.1);
            let ceu = cai(d, beira);
            let gotas = (beira * BEIRA_CHUVA).min(BEIRA_CHUVA_MAX);
            s.chuva = s.chuva.max(c.chuva * cai(d, gotas));
            s.chuva_ceu = s.chuva_ceu.max(c.chuva * ceu);
            s.nuvens = s.nuvens.max(c.nuvens * ceu);
        }
        let passos = [-1.0, -0.5, 0.0, 0.5, 1.0];
        let mut n = 0.0;
        for z in passos {
            for x in passos {
                s.umidade += self.umidade(p + Vec2::new(x, z) * RAIO_NEVOA);
                n += 1.0;
            }
        }
        s.umidade /= n;
        Some(s)
    }

    /// Distância de um ponto à célula, m (zero dentro dela).
    fn distancia(&self, i: usize, p: Vec2) -> f32 {
        let (x, z) = (i % self.nx as usize, i / self.nx as usize);
        let a = self.origem + Vec2::new(x as f32, z as f32) * self.lado;
        let mut d = (a - p).max(p - a - self.lado).max(Vec2::ZERO);
        if self.d2 {
            d.y = 0.0;
        }
        d.length()
    }

    /// Umidade bilinear entre os centros das células.
    fn umidade(&self, p: Vec2) -> f32 {
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        let mut f = (p - self.origem) / self.lado - 0.5;
        if self.d2 {
            f.y = 0.0;
        }
        let i = f.floor();
        let t = f - i;
        let em = |dx: i64, dz: i64| {
            let x = (i.x as i64 + dx).clamp(0, nx - 1);
            let z = (i.y as i64 + dz).clamp(0, nz.max(1) - 1);
            self.celulas[(z * nx + x) as usize].umidade
        };
        let a = em(0, 0) + (em(1, 0) - em(0, 0)) * t.x;
        let b = em(0, 1) + (em(1, 1) - em(0, 1)) * t.x;
        a + (b - a) * t.y
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ExtractOptions, ambiente_do_quadro};
    use super::*;
    use crate::scene::Environment;
    use crate::sky::SkyState;
    use world::climate::ClimateCell;
    use world::quadro::NuvemQuadro;

    /// Grade de 160 m em células de 4 m, com chuva cheia de x = 0 a 16 (se `chove`).
    fn quadro(tempo_s: f64, chove: bool) -> QuadroMundo {
        let mut q = QuadroMundo {
            numero: (tempo_s * 1000.0) as u64 + 1,
            sessao: 1,
            passo: (tempo_s * 1000.0) as u64,
            tempo_s,
            dt: 1.0 / 60.0,
            ..QuadroMundo::default()
        };
        let c = &mut q.clima;
        (c.origem, c.celula, c.nx, c.nz) = (Vec2::splat(-80.0), 4.0, 40, 40);
        for i in 0..1600 {
            let x = -80.0 + (i % 40) as f32 * 4.0;
            let z = -80.0 + (i / 40) as f32 * 4.0;
            let na_chuva = chove && (0.0..16.0).contains(&x) && (-12.0..12.0).contains(&z);
            c.celulas.push(ClimateCell {
                temperatura: 20.0,
                vapor: 10.0,
                pressao: 1013.0,
                precipitacao: if na_chuva { 900.0 } else { 0.0 },
                nuvens: if na_chuva { 1.0 } else { 0.0 },
                ..ClimateCell::default()
            });
        }
        c.nuvens.push(NuvemQuadro {
            chovendo: chove,
            ..NuvemQuadro::default()
        });
        q
    }

    fn ambiente(q: &QuadroMundo, tela: &mut ClimaDaTela, p: Vec3) -> Environment {
        tela.atualizar(q, Some(p), 1.0);
        let opts = ExtractOptions {
            camera_position: Some(p),
            ..ExtractOptions::default()
        };
        ambiente_do_quadro(q, &opts, tela, 1.0)
    }

    /// Chuva, névoa, nuvens e o logaritmo da exposição.
    fn medidas(e: &Environment) -> [f32; 5] {
        let ceu = SkyState::compute(e);
        [
            e.rain,
            e.rain_sky,
            e.fog,
            e.cloud_cover,
            ceu.exposure.log2(),
        ]
    }

    fn maior_salto(v: &[[f32; 5]]) -> [f32; 5] {
        v.windows(2).fold([0.0; 5], |m, w| {
            std::array::from_fn(|k| m[k].max((w[1][k] - w[0][k]).abs()))
        })
    }

    #[test]
    fn atravessar_a_beira_da_chuva_nao_da_salto() {
        let q = quadro(10.0, true);
        let mut tela = ClimaDaTela::default();
        // de 60 m antes até o outro lado, a cada 10 cm
        let v: Vec<[f32; 5]> = (0..=1360)
            .map(|k| Vec3::new(-60.0 + k as f32 * 0.1, 1.7, 0.0))
            .map(|p| medidas(&ambiente(&q, &mut tela, p)))
            .collect();
        // o que a simulação guarda muda inteiro de um passo de 10 cm para o outro
        let cru = |x: f32| q.clima.amostra(Vec3::new(x, 1.7, 0.0)).precipitacao / CHUVA_CHEIA;
        assert!(cru(-0.05) == 0.0 && cru(0.05) > 1.0);
        let por_metro = maior_salto(&v).map(|x| x * 10.0);
        println!(
            "maior mudança por metro (chuva, chuva no céu, névoa, nuvens, exposição): {por_metro:.3?}"
        );
        // a pé, 4 m/s: o mesmo limite de quem está parado quando começa a chover
        assert!(por_metro.iter().all(|x| *x * 4.0 < 0.7), "{por_metro:?}");
        // no meio chove cheio; a 20 m da beira o céu já fecha e ainda não chove; longe, céu limpo
        let em = |x: f32| v[((x + 60.0) * 10.0).round() as usize];
        assert!(em(8.0)[0] > 0.99 && em(8.0)[3] > 0.89);
        assert!(em(-20.0)[0] == 0.0 && em(-20.0)[3] > 0.2);
        assert!(em(-55.0)[..4].iter().all(|x| *x < 0.1), "{:?}", em(-55.0));
    }

    #[test]
    fn chuva_que_comeca_e_para_leva_o_tempo_do_jogo() {
        let p = Vec3::new(8.0, 1.7, 0.0);
        let roda = |fps: f64| {
            let mut tela = ClimaDaTela::default();
            let n = (fps * 20.0) as usize;
            (0..=n)
                .map(|k| {
                    let t = k as f64 / fps;
                    // seca, chove de 2 a 11 s, seca de novo
                    medidas(&ambiente(
                        &quadro(t, (2.0..11.0).contains(&t)),
                        &mut tela,
                        p,
                    ))
                })
                .collect::<Vec<_>>()
        };
        let (a, b) = (roda(30.0), roda(144.0));
        for (nome, trecho) in [("começa", &b[..11 * 144]), ("para", &b[11 * 144..])] {
            let por_s = maior_salto(trecho).map(|x| x * 144.0);
            println!("{nome} de chover, maior mudança por segundo: {por_s:.3?}");
            assert!(por_s.iter().all(|x| *x < 0.7), "{nome}: {por_s:?}");
        }
        // igual a 30 e a 144 quadros
        for s in [3, 5, 8, 10, 12, 15, 19] {
            let (x, y) = (a[s * 30], b[s * 144]);
            assert!(
                (0..5).all(|k| (x[k] - y[k]).abs() < 0.02),
                "{s} s: {x:?} {y:?}"
            );
        }
        assert!(a[10 * 30][0] > 0.9 && a[19 * 30][0] < 0.1);
    }

    #[test]
    fn a_beira_e_de_45_m_maior_na_chuva_grande_e_a_cena_pode_fixar() {
        let beira = |q: &QuadroMundo| {
            let mut t = ClimaDaTela::default();
            t.atualizar(q, None, 1.0);
            let perto = |d: f32| t.em(Vec3::new(-d, 1.7, 0.0)).expect("grade").chuva_ceu > 0.0;
            (1..=200).take_while(|d| perto(*d as f32)).count()
        };
        let mut q = quadro(1.0, true);
        assert_eq!(beira(&q), 44);
        q.beira_do_ceu = Some(10.0);
        assert_eq!(beira(&q), 9);
        q.beira_do_ceu = None;
        // uma célula só: de 4 m, de 250 m e de 1 km
        for (i, c) in q.clima.celulas.iter_mut().enumerate() {
            if i != 20 * 40 + 20 {
                (c.precipitacao, c.nuvens) = (0.0, 0.0);
            }
        }
        assert_eq!(beira(&q), 44);
        q.clima.celula = 250.0;
        q.clima.origem = Vec2::splat(-5000.0);
        assert_eq!(beira(&q), 62);
        q.clima.celula = 1000.0;
        q.clima.origem = Vec2::splat(-20_000.0);
        assert_eq!(beira(&q), 149);
    }

    #[test]
    fn a_cavalo_e_de_carro_a_chuva_nao_chega_de_uma_vez() {
        // Exposição, pontos por segundo. A pé e a cavalo, o mesmo limite de quem está parado. De carro, 1: a 60 quadros
        // dá 1,2% de brilho por quadro, e o olho só começa a ver degrau entre 1 e 2%.
        for (nome, v, exposicao) in [
            ("a pé", 4.0, 0.7),
            ("a cavalo", 15.0, 0.7),
            ("de carro", 30.0, 1.0),
        ] {
            let mut tela = ClimaDaTela::default();
            let n = (156.0 / v * 60.0) as usize;
            let r: Vec<[f32; 5]> = (0..=n)
                .map(|k| k as f32 / 60.0)
                .map(|t| {
                    let p = Vec3::new(-78.0 + v * t, 1.7, 0.0);
                    medidas(&ambiente(&quadro(f64::from(t), true), &mut tela, p))
                })
                .collect();
            // o meio da chuva divide a entrada da saída
            let meio = (86.0 / v * 60.0) as usize;
            for (lado, trecho) in [("entrando", &r[..meio]), ("saindo", &r[meio..])] {
                let por_s = maior_salto(trecho).map(|x| x * 60.0);
                println!("{nome}, {lado}, maior mudança por segundo: {por_s:.3?}");
                assert!(
                    por_s[..4].iter().all(|x| *x < 0.8),
                    "{nome}, {lado}: {por_s:?}"
                );
                assert!(por_s[4] < exposicao, "{nome}, {lado}: {por_s:?}");
            }
        }
    }

    #[test]
    fn pausa_para_e_corte_salto_e_edicao_valem_na_hora() {
        let (fora, dentro) = (Vec3::new(-70.0, 1.7, 0.0), Vec3::new(8.0, 1.7, 0.0));
        let mut tela = ClimaDaTela::default();
        assert_eq!(ambiente(&quadro(1.0, true), &mut tela, fora).rain, 0.0);
        // corte de câmera
        assert_eq!(ambiente(&quadro(1.0, true), &mut tela, dentro).rain, 1.0);
        // para de chover e o jogo pausa no meio
        let mut meio = 1.0;
        for k in 0..=228 {
            let t = 1.0 + f64::from(k) / 60.0;
            meio = ambiente(&quadro(t, false), &mut tela, dentro).rain;
        }
        assert!((0.3..0.7).contains(&meio), "{meio}");
        assert_eq!(ambiente(&quadro(4.8, false), &mut tela, dentro).rain, meio);
        // edição com o jogo parado: mesmo passo, outra publicação
        let mut q = quadro(4.8, true);
        q.numero += 7;
        assert_eq!(ambiente(&q, &mut tela, dentro).rain, 1.0);
        // save aberto (outra sessão) e salto no tempo
        let mut q = quadro(3.5, false);
        q.sessao = 2;
        assert_eq!(ambiente(&q, &mut tela, dentro).rain, 0.0);
        q = quadro(200.0, true);
        q.sessao = 2;
        assert_eq!(ambiente(&q, &mut tela, dentro).rain, 1.0);
    }

    /// O chão molha só onde chove, em poucos segundos, e seca bem mais devagar.
    #[test]
    fn chao_molha_onde_chove_e_seca_devagar() {
        let (dentro, fora) = (Vec3::new(8.0, 0.0, 0.0), Vec3::new(-20.0, 0.0, 0.0));
        let mut tela = ClimaDaTela::default();
        let em = |t: &ClimaDaTela, p: Vec3| {
            let m = t.molhado(dentro).expect("tem grade");
            let c = ((Vec2::new(p.x, p.z) - m.origem) / m.lado).floor();
            m.valores[c.y as usize * Molhado::N + c.x as usize]
        };
        tela.atualizar(&quadro(1.0, false), Some(dentro), 1.0);
        assert_eq!(em(&tela, dentro), 0.0);
        let mut t = 1.0;
        let mut anda = |tela: &mut ClimaDaTela, chove: bool, s: f64| {
            for _ in 0..(s * 30.0) as usize {
                t += 1.0 / 30.0;
                tela.atualizar(&quadro(t, chove), Some(dentro), 1.0);
            }
        };
        anda(&mut tela, true, 1.0);
        let cedo = em(&tela, dentro);
        assert!(cedo < 0.2, "molhou de uma vez: {cedo}");
        anda(&mut tela, true, 29.0);
        assert!(em(&tela, dentro) > 0.9);
        assert_eq!(em(&tela, fora), 0.0, "molhou fora da chuva");
        anda(&mut tela, false, 15.0);
        assert!(em(&tela, dentro) > 0.6, "secou junto com a chuva");
        anda(&mut tela, false, 200.0);
        assert!(em(&tela, dentro) < 0.03);
    }

    /// Mil quadros com o vento virando 10 graus, passando por zero e caindo do outro lado, aos 600 s.
    fn vento_do_teste(k: u32) -> Vec3 {
        let (forca, graus) = match k {
            0..300 => (3.0, 0.0f32),
            300..600 => (3.0, 10.0),
            600..700 => (3.0 * (1.0 - (k - 600) as f32 / 50.0), 10.0),
            _ => (-3.0, 10.0),
        };
        Vec3::new(graus.to_radians().cos(), 0.0, graus.to_radians().sin()) * forca
    }

    #[test]
    fn vento_que_vira_nao_da_salto_nas_ondas_nuvens_e_gotas() {
        let mut tela = ClimaDaTela::default();
        let mut antes: Option<Deriva> = None;
        // a conta de antes: rumo do instante vezes o tempo todo
        let (mut antigo, mut salto_antigo) = (None::<Vec2>, 0.0f32);
        let volta = |d: Vec2, v: f32| (d - (d / v).round() * v).length();
        for k in 0..1000 {
            let mut q = quadro(600.0 + f64::from(k) / 60.0, false);
            let vento = vento_do_teste(k);
            q.clima.vento_global = vento;
            tela.atualizar(&q, None, 1.0);
            let d = tela.deriva();
            if let Some(a) = antes.replace(d) {
                // um quadro de vento, e nada mais
                assert!((d.nuvens - a.nuvens).length() < 0.06, "nuvens, quadro {k}");
                assert!(
                    volta(d.chuva - a.chuva, VOLTA_CHUVA as f32) < 0.06,
                    "gotas, quadro {k}"
                );
                assert!(
                    volta(d.ondas - a.ondas, VOLTA_ONDAS as f32) < 0.02,
                    "ondas, quadro {k}"
                );
            }
            let v =
                Vec2::new(vento.x, vento.z).normalize_or(Vec2::new(0.8, 0.6)) * q.tempo_s as f32;
            if let Some(a) = antigo.replace(v) {
                salto_antigo = salto_antigo.max((v - a).length());
            }
        }
        println!("maior salto das ondas num quadro: antes {salto_antigo:.1}, agora abaixo de 0.02");
        assert!(salto_antigo > 100.0);
    }

    #[test]
    fn deriva_igual_a_30_e_144_quadros_e_nao_muda_com_pausa_nem_corte() {
        let roda = |fps: f64| {
            let mut tela = ClimaDaTela::default();
            for k in 0..=(fps * 10.0) as usize {
                let t = k as f64 / fps;
                let mut q = quadro(t, false);
                let giro = (t as f32 * 0.3).sin();
                q.clima.vento_global = Vec3::new(3.0, 0.0, 2.0 * giro);
                // a câmera corta de um lado para o outro
                let x = if k % 20 < 10 { -70.0 } else { 70.0 };
                tela.atualizar(&q, Some(Vec3::new(x, 1.7, 0.0)), 1.0);
                let parada = tela.deriva();
                tela.atualizar(&q, None, 1.0);
                assert_eq!(tela.deriva(), parada);
            }
            tela.deriva()
        };
        let (a, b) = (roda(30.0), roda(144.0));
        assert!((a.nuvens - b.nuvens).length() < 0.05, "{a:?} {b:?}");
        assert!((a.ondas - b.ondas).length() < 0.05, "{a:?} {b:?}");
    }

    #[test]
    fn horas_de_jogo_nao_tiram_a_precisao_das_ondas() {
        let mut tela = ClimaDaTela::default();
        let dia = 86_400.0;
        let mut maior = 0.0f32;
        for k in 0..600 {
            let mut q = quadro(dia + f64::from(k) / 60.0, false);
            q.clima.vento_global = Vec3::X * 3.0;
            let a = tela.deriva().ondas.x;
            tela.atualizar(&q, None, 1.0);
            if k > 0 {
                let passo = (tela.deriva().ondas.x - a).rem_euclid(VOLTA_ONDAS as f32);
                maior = maior.max((passo - 1.0 / 60.0).abs());
            }
        }
        assert!(maior < 0.001, "{maior}");
    }
}
