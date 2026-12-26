//! Formato 1 do mundo rígido, de antes da normal nos eventos e das listas de corpos que saem. Serve só para
//! atravessá-lo num estado salvo e ler o que vem depois: os corpos são refeitos por quem chama.

use crate::tipos::{CorpoId, JuntaId};
use glam::Vec3;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

macro_rules! nucleo {
    ($nome:ident, $rp:ident) => {
        #[derive(Deserialize)]
        #[expect(dead_code, reason = "a ordem dos campos é o formato; nenhum é usado")]
        struct $nome {
            mundo: $rp::prelude::PhysicsWorld,
            corpos:
                BTreeMap<CorpoId, ($rp::prelude::RigidBodyHandle, $rp::prelude::ColliderHandle)>,
            juntas: BTreeMap<JuntaId, $rp::prelude::ImpulseJointHandle>,
            alvos: BTreeMap<CorpoId, $rp::math::Pose>,
            mexidos: BTreeSet<CorpoId>,
            plano_z: f32,
        }
    };
}
nucleo!(Nucleo3, rapier3d);
nucleo!(Nucleo2, rapier2d);

#[derive(Deserialize)]
#[expect(dead_code, reason = "a ordem das variantes é o formato")]
enum Nucleo {
    D3(Box<Nucleo3>),
    D2(Box<Nucleo2>),
}

#[derive(Deserialize)]
#[expect(dead_code, reason = "a ordem das variantes é o formato")]
enum Evento {
    ContatoInicio {
        a: CorpoId,
        b: CorpoId,
        ponto: Vec3,
        velocidade: f32,
    },
    ContatoFim {
        a: CorpoId,
        b: CorpoId,
    },
    SensorEntrou {
        sensor: CorpoId,
        outro: CorpoId,
    },
    SensorSaiu {
        sensor: CorpoId,
        outro: CorpoId,
    },
}

/// [`crate::MundoRigido`] no formato 1.
#[derive(Deserialize)]
#[expect(dead_code, reason = "a ordem dos campos é o formato; nenhum é usado")]
pub struct MundoDaVersao1 {
    nucleo: Nucleo,
    gravidade: Vec3,
    proximo_corpo: u64,
    proxima_junta: u64,
    ids: BTreeSet<CorpoId>,
    sujo: bool,
    pendentes: Vec<Evento>,
}
