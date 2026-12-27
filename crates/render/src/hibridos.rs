//! Entrada do renderer para o que não é feito de partículas: modelos com malha e textura,
//! sprites, emissores de efeito, luzes de cena e ícones do editor.

use crate::scene::Highlight;
use glam::{Mat4, Vec2, Vec3};
use sim_core::Aabb;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use visual::{Modelo, Textura};
use world::ext::rigidos::superficies::SuperficieQuadro;
use world::scene::EmissorDef;

/// Material que substitui um do modelo (`*.visual.ron`). As texturas são próprias: os índices de
/// [`visual::MaterialVisual`] apontam para `texturas`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialTrocado {
    /// Material.
    pub material: visual::MaterialVisual,
    /// Texturas que os índices do material usam.
    pub texturas: Vec<Arc<Textura>>,
}

/// Textura procedural leve de um modelo sem imagem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Superficie {
    /// Cor chapada.
    #[default]
    Lisa,
    /// Concreto e pedra trabalhada: manchas, poros e juntas de placa.
    Concreto,
    /// Madeira aparelhada em tábuas.
    Madeira,
    /// Metal escovado ou pintado.
    Metal,
    /// Chão natural: terra, areia, grama.
    Chao,
    /// Tijolo.
    Tijolo,
    /// Asfalto: brita miúda e remendos, sem juntas.
    Asfalto,
}

impl Superficie {
    /// Pelo nome do material físico.
    pub fn do_material(nome: &str) -> Self {
        let n = nome.to_lowercase();
        let tem = |v: &[&str]| v.iter().any(|x| n.contains(x));
        if tem(&["asfalto"]) {
            Self::Asfalto
        } else if tem(&["tijolo", "telha"]) {
            Self::Tijolo
        } else if tem(&[
            "pedra", "concreto", "granito", "reboco", "gesso", "calcario",
        ]) {
            Self::Concreto
        } else if tem(&["madeira", "pinho", "carvalho", "tabua", "bambu"]) {
            Self::Madeira
        } else if tem(&["ferro", "aco", "aço", "metal", "aluminio", "cobre"]) {
            Self::Metal
        } else if tem(&["terra", "areia", "grama", "lama", "solo", "cascalho"]) {
            Self::Chao
        } else {
            Self::Lisa
        }
    }

    pub(crate) fn code(self) -> f32 {
        match self {
            Self::Lisa => 0.0,
            Self::Concreto => 1.0,
            Self::Madeira => 2.0,
            Self::Metal => 3.0,
            Self::Chao => 4.0,
            Self::Tijolo => 5.0,
            Self::Asfalto => 6.0,
        }
    }
}

/// Modelo desenhado (objeto, personagem, veículo, item encaixado).
#[derive(Clone, Debug)]
pub struct ModeloCena {
    /// Modelo. Enquanto o `Arc` for o mesmo, nada é reenviado à GPU.
    pub modelo: Arc<Modelo>,
    /// Do espaço do modelo para o mundo (já com a escala).
    pub transform: Mat4,
    /// Matriz global de cada nó no espaço do modelo ([`globais_dos_nos`]), em
    /// [`crate::RenderScene::matrizes`]; vazio = repouso.
    pub nos: Range<u32>,
    /// Matrizes de pele (junta × inversa do repouso), os esqueletos do modelo em sequência, em
    /// [`crate::RenderScene::matrizes`]; vazio = pelos `nos`.
    pub pele: Range<u32>,
    /// Pesos das formas de expressão em [`crate::RenderScene::pesos`]: nó a nó, só os nós cuja
    /// malha tem formas. Vazio = pesos iniciais.
    pub pesos: Range<u32>,
    /// Identidade estável da instância (guarda a malha com a expressão dela).
    pub chave: u64,
    /// Multiplica a cor do material, linear com alfa.
    pub cor: [f32; 4],
    /// Textura procedural nas partes sem imagem de cor, pelo material físico.
    pub superficie: Superficie,
    /// Trocas de material: índice em [`Modelo::materiais`] → material.
    pub trocas: BTreeMap<u32, Arc<MaterialTrocado>>,
    /// Não projeta sombra.
    pub sem_sombra: bool,
    /// Ordem entre modelos com faces no mesmo plano (maior = por cima).
    pub ordem: u8,
    /// Preso à câmera (mãos e arma): `transform` é no referencial dela (x direita, y cima, −z frente) e
    /// este é o campo de visão próprio, rad. Fica sempre na frente do cenário e não projeta sombra.
    pub na_camera: Option<f32>,
    /// Não aparece na imagem, mas projeta sombra (o próprio jogador em primeira pessoa).
    pub so_sombra: bool,
    /// Desfaz-se colado à lente, em vez de tapar a tela. A sombra fica inteira.
    pub some_perto: bool,
    /// Amassados e sujeira. `None` = intacto e limpo.
    pub marcas: Option<Arc<SuperficieQuadro>>,
    /// Destaque de seleção (contorno).
    pub destaque: Highlight,
}

impl ModeloCena {
    /// Modelo parado em `transform`.
    pub fn novo(modelo: Arc<Modelo>, transform: Mat4) -> Self {
        Self {
            modelo,
            transform,
            nos: 0..0,
            pele: 0..0,
            pesos: 0..0,
            chave: 0,
            cor: [1.0; 4],
            superficie: Superficie::Lisa,
            trocas: BTreeMap::new(),
            sem_sombra: false,
            ordem: 0,
            na_camera: None,
            so_sombra: false,
            some_perto: false,
            marcas: None,
            destaque: Highlight::Nenhum,
        }
    }

    /// Matriz do nó `nome` no mundo (encaixe de arma, mão, roda). `matrizes` são as da cena.
    /// `None` se o nó não existe.
    pub fn encaixe(&self, nome: &str, matrizes: &[Mat4]) -> Option<Mat4> {
        let i = self.modelo.no(nome)?;
        let local = match fatia(matrizes, &self.nos).get(i) {
            Some(m) => *m,
            None => *globais_dos_nos(&self.modelo, None).get(i)?,
        };
        Some(self.transform * local)
    }
}

/// Trecho de `v`; vazio se não couber.
pub(crate) fn fatia<'a, T>(v: &'a [T], r: &Range<u32>) -> &'a [T] {
    v.get(r.start as usize..r.end as usize).unwrap_or(&[])
}

/// Matriz global de cada nó no espaço do modelo, na pose dada (ou no repouso).
pub fn globais_dos_nos(modelo: &Modelo, pose: Option<&visual::PoseLocal>) -> Vec<Mat4> {
    let mut globais: Vec<Mat4> = Vec::with_capacity(modelo.nos.len());
    for (i, no) in modelo.nos.iter().enumerate() {
        let t = pose.and_then(|p| p.nos.get(i)).copied().unwrap_or(no.local);
        let local =
            Mat4::from_scale_rotation_translation(t.scale, t.rotation.normalize(), t.translation);
        let pai = no.pai.and_then(|p| globais.get(p as usize)).copied();
        globais.push(pai.map_or(local, |p| p * local));
    }
    globais
}

/// Sprite: imagem (ou um quadro da folha) num plano.
#[derive(Clone, Debug)]
pub struct SpriteCena {
    /// Imagem.
    pub textura: Arc<Textura>,
    /// Centro, m.
    pub centro: Vec3,
    /// Meia largura, para a direita da imagem, m.
    pub direita: Vec3,
    /// Meia altura, para o alto da imagem, m.
    pub cima: Vec3,
    /// Recorte na textura: canto superior esquerdo e inferior direito.
    pub uv: [f32; 4],
    /// Multiplica a imagem, linear com alfa.
    pub cor: [f32; 4],
    /// Ordem de desenho (maior = na frente).
    pub camada: i32,
    /// Sempre virado para a câmera (só o comprimento dos eixos conta).
    pub voltado: bool,
    /// Destaque de seleção.
    pub destaque: Highlight,
}

impl SpriteCena {
    /// Recorte do quadro `quadro` numa folha de `colunas` × `linhas`, da esquerda para a direita
    /// e de cima para baixo.
    pub fn uv_da_folha(folha: (u32, u32), quadro: u32) -> [f32; 4] {
        let (c, l) = (folha.0.max(1), folha.1.max(1));
        let q = quadro % (c * l);
        let (x, y) = ((q % c) as f32, (q / c) as f32);
        let (w, h) = (1.0 / c as f32, 1.0 / l as f32);
        [x * w, y * h, (x + 1.0) * w, (y + 1.0) * h]
    }

    /// Quadro da folha no instante `t` (s) de uma animação (primeiro, quantidade, por segundo).
    pub fn quadro_da_animacao(animacao: (u32, u32, f32), t: f32) -> u32 {
        let (primeiro, n, fps) = animacao;
        let passo = (t.max(0.0) * fps.max(0.0)) as u32;
        primeiro + passo % n.max(1)
    }

    /// Tamanho no mundo, m.
    pub fn tamanho(&self) -> Vec2 {
        Vec2::new(self.direita.length(), self.cima.length()) * 2.0
    }
}

/// Desenho de cada partícula de um emissor sem imagem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormaGota {
    /// Disco suave.
    #[default]
    Nevoa,
    /// Gota lisa, com um brilho.
    Gota,
    /// Torrão de contorno torto.
    Torrao,
    /// Lasca, folha ou caco comprido que gira no ar.
    Lamina,
}

/// Jeito das partículas de um emissor da apresentação; o padrão é o dos emissores da cena.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EstiloGota {
    /// Desenho.
    pub forma: FormaGota,
    /// Quanto estica no rumo em que voa, em segundos da velocidade dela.
    pub alonga: f32,
    /// Sai em anel, aberta pelo cone, em vez de encher o cone.
    pub coroa: bool,
    /// Some ao voltar ao plano de onde saiu (a água).
    pub piso: bool,
    /// A névoa não muda de cor: a ordem entre as partículas dela não aparece, e ninguém gasta com isso.
    pub uma_cor: bool,
}

/// Rajadas de um emissor que anda, num desenho só.
#[derive(Clone, Debug, Default)]
pub struct Seguidas {
    /// Número da mais nova, desde a primeira.
    pub numero: u32,
    /// Instante e lugar de cada uma, da mais nova para a mais velha; só as 16 primeiras saem.
    pub quais: Vec<(f64, Vec3)>,
}

impl EstiloGota {
    /// As partículas precisam ir da mais longe para a mais perto. As de forma nítida cobrem o que está atrás.
    pub(crate) fn em_ordem(self) -> bool {
        self.forma == FormaGota::Nevoa && !self.uma_cor
    }

    pub(crate) fn para_o_shader(self) -> [f32; 4] {
        let sim = |b: bool| if b { 1.0 } else { 0.0 };
        let forma = match self.forma {
            FormaGota::Nevoa => 0.0,
            FormaGota::Gota => 1.0,
            FormaGota::Torrao => 2.0,
            FormaGota::Lamina => 3.0,
        };
        [self.alonga.max(0.0), sim(self.coroa), sim(self.piso), forma]
    }
}

/// Emissor de efeito. As partículas saem prontas do shader pela idade de cada uma: nada passa
/// pela CPU por partícula.
#[derive(Clone, Debug)]
pub struct EmissorCena {
    /// Identidade estável entre quadros (guarda o rastro do emissor que anda).
    pub chave: u64,
    /// Definição.
    pub def: Arc<EmissorDef>,
    /// Imagem (`None` = disco suave).
    pub textura: Option<Arc<Textura>>,
    /// Transformação atual.
    pub transform: sim_core::Transform,
    /// Tempo da cena, s.
    pub tempo: f64,
    /// Instante em que a emissão contínua ligou (`None` = nunca).
    pub ligado_em: Option<f64>,
    /// Instante em que desligou (`None` = ligada).
    pub desligado_em: Option<f64>,
    /// Instantes das rajadas recentes.
    pub rajadas: Vec<f64>,
    /// Em vez de `rajadas`, várias com o mesmo jeito, cada uma no lugar dela.
    pub seguidas: Option<Seguidas>,
    /// Jeito das partículas.
    pub estilo: EstiloGota,
}

/// Forma de uma luz de cena.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormaLuz {
    /// Ponto: ilumina em volta.
    #[default]
    Ponto,
    /// Holofote: ilumina num cone.
    Holofote,
}

/// Luz de ponto ou holofote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LuzCena {
    /// Forma.
    pub forma: FormaLuz,
    /// Posição, m.
    pub posicao: Vec3,
    /// Direção do cone (holofote).
    pub direcao: Vec3,
    /// Cor linear.
    pub cor: Vec3,
    /// Intensidade, cd.
    pub intensidade: f32,
    /// Alcance, m.
    pub alcance: f32,
    /// Abertura total do cone, graus.
    pub angulo_deg: f32,
    /// Meio ângulo em que o holofote é cheio, graus (`None` = 80% do meio cone).
    pub interno_deg: Option<f32>,
    /// Projeta sombra (as mais importantes primeiro, ver `QualitySettings::local_shadows`).
    pub sombras: bool,
}

impl Default for LuzCena {
    fn default() -> Self {
        Self {
            forma: FormaLuz::Ponto,
            posicao: Vec3::ZERO,
            direcao: Vec3::NEG_Y,
            cor: Vec3::ONE,
            intensidade: 100.0,
            alcance: 10.0,
            angulo_deg: 45.0,
            interno_deg: None,
            sombras: true,
        }
    }
}

/// Sol da cena, quando ela traz uma luz `Sol`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolCena {
    /// Direção para o sol; `None` = acompanha a hora do dia.
    pub direcao: Option<Vec3>,
    /// Cor e intensidade: multiplicam a luz calculada (ou são a própria luz, com direção fixa).
    pub cor: Vec3,
    /// Projeta sombras.
    pub sombras: bool,
}

/// Desenho de um ícone do editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FormaIcone {
    /// Marcador (alfinete).
    #[default]
    Marcador,
    /// Luz.
    Luz,
    /// Câmera.
    Camera,
    /// Som.
    Som,
    /// Emissor de efeito.
    Emissor,
    /// Ponto de nascimento.
    Nascimento,
}

impl FormaIcone {
    pub(crate) fn code(self) -> f32 {
        match self {
            Self::Marcador => 0.0,
            Self::Luz => 1.0,
            Self::Camera => 2.0,
            Self::Som => 3.0,
            Self::Emissor => 4.0,
            Self::Nascimento => 5.0,
        }
    }
}

/// Ícone do editor: tamanho fixo na tela, por cima da imagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconeCena {
    /// Desenho.
    pub forma: FormaIcone,
    /// Posição, m.
    pub posicao: Vec3,
    /// Cor linear.
    pub cor: [f32; 4],
    /// Lado, px.
    pub lado_px: f32,
    /// Destaque de seleção.
    pub destaque: Highlight,
}

/// Caixa transformada (caixa alinhada que envolve os oito cantos).
pub fn transformar_caixa(b: &Aabb, m: &Mat4) -> Aabb {
    let centro = m.transform_point3((b.min + b.max) * 0.5);
    let meia = (b.max - b.min) * 0.5;
    let ext = m.x_axis.truncate().abs() * meia.x
        + m.y_axis.truncate().abs() * meia.y
        + m.z_axis.truncate().abs() * meia.z;
    Aabb::new(centro - ext, centro + ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folha_recorta_o_quadro_certo() {
        assert_eq!(SpriteCena::uv_da_folha((4, 2), 5), [0.25, 0.5, 0.5, 1.0]);
        assert_eq!(SpriteCena::uv_da_folha((0, 0), 9), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(SpriteCena::quadro_da_animacao((4, 3, 10.0), 0.45), 5);
    }

    #[test]
    fn caixa_girada_envolve() {
        let b = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        let m = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let t = transformar_caixa(&b, &m);
        assert!((t.max.x - 2f32.sqrt()).abs() < 1e-5 && (t.max.y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn encaixe_segue_a_hierarquia() {
        let no = |nome: &str, pai, x: f32| visual::No {
            nome: nome.into(),
            pai,
            local: sim_core::Transform {
                translation: Vec3::X * x,
                ..Default::default()
            },
            malha: None,
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        };
        let m = Modelo {
            nos: vec![no("raiz", None, 1.0), no("mao", Some(0), 2.0)],
            ..Default::default()
        };
        let c = ModeloCena::novo(Arc::new(m), Mat4::from_translation(Vec3::Y));
        let e = c.encaixe("mao", &[]).expect("nó existe");
        assert!((e.w_axis.truncate() - Vec3::new(3.0, 1.0, 0.0)).length() < 1e-6);
        assert!(c.encaixe("pe", &[]).is_none());
    }
}
