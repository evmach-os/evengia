//! Onde o passo roda (CPU ou GPU) como **estado** da simulação.
//!
//! A escolha é feita uma vez, ao abrir a cena, por custo medido ([`crate::Sim::escolher_motor`]) ou
//! imposta por quem abre ([`crate::Sim::definir_motor`]). O valor vai no snapshot: retomar uma
//! gravação usa o mesmo motor sem medir de novo. Em jogo ele só muda por erro da GPU, com registro
//! no log e um [`AvisoMotor`].

use serde::{Deserialize, Serialize};

/// Motor que roda o passo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Motor {
    /// Solver de referência.
    #[default]
    Cpu,
    /// Compute shaders (feature `gpu`).
    Gpu,
}

/// Como a escolha do motor foi feita.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OrigemMotor {
    /// Ainda não houve escolha: o primeiro passo decide.
    #[default]
    Indefinida,
    /// Custo medido ao abrir a cena.
    Medida,
    /// Definida por quem abriu a cena (configuração, replay, teste).
    Imposta,
    /// A GPU falhou e a simulação passou para a CPU.
    Erro,
}

/// Escolha do motor e o que a justificou (parte do estado, vai no snapshot).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EstadoMotor {
    /// Motor em uso.
    pub motor: Motor,
    /// Como foi escolhido.
    pub origem: OrigemMotor,
    /// Custo medido de um passo na CPU, ms (0 = não medido).
    pub custo_cpu_ms: f32,
    /// Custo medido de um passo na GPU, ms (0 = não medido).
    pub custo_gpu_ms: f32,
}

/// Aviso de troca de motor em jogo (só por erro). Fica em [`crate::Sim::avisos`] até o próximo
/// passo; a camada de cima o transforma em evento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AvisoMotor {
    /// Passo em que a troca aconteceu.
    pub passo: u64,
    /// Motor anterior.
    pub de: Motor,
    /// Motor a partir de agora.
    pub para: Motor,
    /// Causa.
    pub causa: String,
}

impl AvisoMotor {
    /// Nome estável do evento.
    pub const EVENTO: &'static str = "simulacao.motor_trocado";
}

impl crate::Sim {
    /// Impõe o motor (configuração do usuário, retomada de um replay, teste). Vale a partir do
    /// próximo passo e não é medido de novo.
    pub fn definir_motor(&mut self, motor: Motor) {
        self.motor = EstadoMotor {
            motor,
            origem: OrigemMotor::Imposta,
            ..self.motor
        };
    }

    /// Escolhe o motor pelo custo medido de alguns passos numa cópia da cena e grava a escolha.
    /// Chame ao abrir a cena; sem a chamada, o primeiro passo faz o mesmo. Não mede de novo se já
    /// houver escolha. Sem GPU ligada, ou com poucas partículas, fica na CPU.
    pub fn escolher_motor(&mut self) -> EstadoMotor {
        if self.motor.origem == OrigemMotor::Indefinida {
            #[cfg(feature = "gpu")]
            {
                self.motor = crate::gpu::medir_motor(self);
            }
            #[cfg(not(feature = "gpu"))]
            {
                self.motor.origem = OrigemMotor::Medida;
            }
        }
        self.motor
    }

    /// Passa para a CPU por erro da GPU: registra no log e avisa.
    pub(crate) fn motor_falhou(&mut self, causa: String) {
        if self.motor.motor == Motor::Cpu {
            return;
        }
        tracing::error!(
            passo = self.step_index,
            "a GPU falhou e a simulação passou para a CPU: {causa}"
        );
        self.avisos.push(AvisoMotor {
            passo: self.step_index,
            de: self.motor.motor,
            para: Motor::Cpu,
            causa,
        });
        self.motor.motor = Motor::Cpu;
        self.motor.origem = OrigemMotor::Erro;
    }
}
