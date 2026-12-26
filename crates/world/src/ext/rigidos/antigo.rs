//! Entidades híbridas de um estado salvo no formato 1, de antes das listas de corpos mexidos, dos amassados e da sujeira. O corpo rígido é refeito
//! a partir delas ([`RigidosExtension::remontar`]): pose, velocidade, rumo, animação e encaixe continuam.

use super::animacao::Animador;
use super::campos::Chave;
use super::rosto::Rosto;
use super::{Encaixe, Ente, Jogavel, Ligacao};
use crate::scene::TipoCorpo;
use glam::Vec3;
use rigid::{CorpoId, EstadoRoda, Veiculo};
use serde::Deserialize;
use sim_core::{Collider, MaterialId, Transform};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[expect(dead_code, reason = "o apoio apontava para um corpo do mundo antigo")]
struct RodaV1 {
    comprimento: f32,
    giro: f32,
    direcao: f32,
    no_chao: bool,
    derrapando: bool,
    contato: Vec3,
    apoio: Option<CorpoId>,
}

#[derive(Deserialize)]
struct VeiculoV1 {
    corpo: CorpoId,
    rodas: Vec<RodaV1>,
    velocidade: f32,
    direcao: f32,
    virado_s: f32,
}

/// [`Ente`] no formato 1. A ordem dos campos é o formato.
#[derive(Deserialize)]
#[expect(dead_code, reason = "o corpo antigo não é usado")]
struct EnteV1 {
    corpo: Option<CorpoId>,
    tipo: TipoCorpo,
    autoral: Transform,
    pose: Transform,
    repor: bool,
    velocidade: Vec3,
    angular: Vec3,
    partes: Vec<Collider>,
    campo: Option<Chave>,
    fator_fluido: f32,
    material: MaterialId,
    chaves: Vec<u64>,
    particulas: bool,
    massa: f32,
    jogavel: Option<Jogavel>,
    veiculo: Option<VeiculoV1>,
    animador: Option<Animador>,
    rosto: Option<Rosto>,
    espelhado: bool,
    encaixe: Option<Encaixe>,
    suspenso: bool,
    passeia: bool,
    submerso: f32,
    ligacoes: Vec<Option<Ligacao>>,
}

/// Lê as entidades. `bytes` começa depois do número da versão.
pub(super) fn entes_v1(bytes: &[u8]) -> Result<BTreeMap<String, Ente>, String> {
    let texto = |e: postcard::Error| e.to_string();
    let (tem, bytes): (bool, _) = postcard::take_from_bytes(bytes).map_err(texto)?;
    if !tem {
        return Ok(BTreeMap::new());
    }
    let (_, bytes): (rigid::MundoDaVersao1, _) = postcard::take_from_bytes(bytes).map_err(texto)?;
    let (v, _): (BTreeMap<String, EnteV1>, _) = postcard::take_from_bytes(bytes).map_err(texto)?;
    Ok(v.into_iter().map(|(id, e)| (id, e.converter())).collect())
}

impl EnteV1 {
    fn converter(self) -> Ente {
        Ente {
            // os números eram do mundo antigo
            corpo: None,
            chaves: Vec::new(),
            ligacoes: Vec::new(),
            veiculo: self.veiculo.map(|v| {
                let mut novo = Veiculo::restaurado(v.corpo, v.velocidade, v.direcao, v.virado_s);
                novo.rodas = v
                    .rodas
                    .iter()
                    .map(|r| EstadoRoda {
                        comprimento: r.comprimento,
                        giro: r.giro,
                        direcao: r.direcao,
                        no_chao: r.no_chao,
                        derrapando: r.derrapando,
                        contato: r.contato,
                        normal: Vec3::Y,
                        apoio: None,
                    })
                    .collect();
                novo
            }),
            tipo: self.tipo,
            autoral: self.autoral,
            pose: self.pose,
            repor: self.repor,
            velocidade: self.velocidade,
            angular: self.angular,
            partes: self.partes,
            campo: self.campo,
            fator_fluido: self.fator_fluido,
            material: self.material,
            particulas: self.particulas,
            massa: self.massa,
            jogavel: self.jogavel,
            animador: self.animador,
            rosto: self.rosto,
            espelhado: self.espelhado,
            encaixe: self.encaixe,
            superficie: None,
            // `construir` a põe de novo pela definição
            vedacao: 1.0,
            suspenso: self.suspenso,
            passeia: self.passeia,
            submerso: self.submerso,
        }
    }
}
