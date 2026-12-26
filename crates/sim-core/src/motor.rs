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

/// Quanto o passo na CPU precisa custar a mais que na GPU para a GPU vencer, quando a mesma placa também
/// desenha: o passo nela atrasa o quadro, e isso não aparece no custo do passo.
///
/// O envio do passo espera o quadro que está na tela, então o custo medido na GPU sai em quadros inteiros
/// (16,6 ou 33,3 ms a 60 Hz) e a mesma cena pode cair num ou noutro. A folga cobre a maior razão que esse
/// sorteio deu nas cenas medidas (84,1 / 16,9 = 4,98, no `mundo-aberto`), sem sobra: para baixá-la é preciso
/// antes tirar essa espera da medida.
pub const FOLGA_DIVIDIDA: f32 = 5.0;

/// Custo de um passo da cena em cada motor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MedidaMotor {
    /// Na CPU, ms.
    pub cpu_ms: f32,
    /// Na GPU, ms.
    pub gpu_ms: f32,
    /// A placa também desenha.
    pub dividida: bool,
}

impl MedidaMotor {
    /// Motor para estes custos. A mesma medida dá sempre o mesmo motor.
    pub fn motor(&self) -> Motor {
        let folga = if self.dividida { FOLGA_DIVIDIDA } else { 1.0 };
        if self.gpu_ms * folga < self.cpu_ms {
            Motor::Gpu
        } else {
            Motor::Cpu
        }
    }

    /// Por que [`Self::motor`] ficou com ele.
    pub fn motivo(&self) -> &'static str {
        match (self.motor(), self.gpu_ms < self.cpu_ms) {
            (Motor::Gpu, _) if self.dividida => "a GPU ganha com folga, mesmo desenhando",
            (Motor::Gpu, _) => "a GPU é mais rápida",
            (Motor::Cpu, true) => "a GPU ganha por pouco e também desenha",
            (Motor::Cpu, false) => "a CPU é mais rápida",
        }
    }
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
            let m = self.medir_motor();
            self.usar_medida(m);
        }
        self.motor
    }

    /// Mede um passo da cena em cada motor, em cópias. `None`: só há a CPU para ela (sem GPU ligada, a GPU
    /// falhou, ou poucas partículas).
    pub fn medir_motor(&self) -> Option<MedidaMotor> {
        #[cfg(feature = "gpu")]
        {
            crate::gpu::medir_motor(self)
        }
        #[cfg(not(feature = "gpu"))]
        {
            None
        }
    }

    /// Grava a escolha que sai de `medida` (de agora, ou guardada da mesma cena na mesma máquina). `None`
    /// fica na CPU.
    pub fn usar_medida(&mut self, medida: Option<MedidaMotor>) {
        self.motor = EstadoMotor {
            motor: medida.map_or(Motor::Cpu, |m| m.motor()),
            origem: OrigemMotor::Medida,
            custo_cpu_ms: medida.map_or(0.0, |m| m.cpu_ms),
            custo_gpu_ms: medida.map_or(0.0, |m| m.gpu_ms),
        };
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

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn placa_que_desenha_so_vence_com_folga() {
        let m = |cpu_ms, gpu_ms, dividida| MedidaMotor {
            cpu_ms,
            gpu_ms,
            dividida,
        };
        // medidas de cenas em que a GPU perde quadros no jogo aberto: mundo_completo, vale e mundo-aberto
        for (c, g) in [
            (28.0, 28.3),
            (30.8, 24.1),
            (18.3, 16.6),
            (29.4, 33.3),
            (30.8, 17.0),
            (31.5, 16.6),
            (71.0, 16.5),
            (84.1, 16.9),
        ] {
            assert_eq!(m(c, g, true).motor(), Motor::Cpu, "{c} x {g}");
        }
        assert_eq!(m(18.3, 16.6, false).motor(), Motor::Gpu);
        assert_eq!(m(90.0, 16.6, true).motor(), Motor::Gpu);
        assert_eq!(m(10.0, 40.0, true).motor(), Motor::Cpu);
    }
}
