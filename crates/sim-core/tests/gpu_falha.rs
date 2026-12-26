//! Troca de motor por erro, num processo próprio (mexe na chave da GPU do processo inteiro).
#![cfg(feature = "gpu")]

use sim_core::{Dim, Motor, OrigemMotor, gpu, scenes};

#[test]
fn falha_da_gpu_passa_para_a_cpu_com_aviso_e_sem_perder_passo() {
    if gpu::enable_shared(true).is_err() {
        eprintln!("sem GPU, teste pulado");
        return;
    }
    let mut s = scenes::pile(Dim::D3, 6).sim;
    s.definir_motor(Motor::Gpu);
    s.step_n(5);
    assert_eq!(s.motor.motor, Motor::Gpu);
    gpu::enable_shared(false).expect("desligar não falha");
    s.step();
    assert_eq!(
        (s.motor.motor, s.motor.origem),
        (Motor::Cpu, OrigemMotor::Erro)
    );
    assert_eq!(s.avisos.len(), 1);
    assert_eq!(s.step_index, 6);
    s.step_n(4);
    assert_eq!(s.step_index, 10);
    assert!(s.avisos.is_empty(), "o aviso vale por um passo");
}
