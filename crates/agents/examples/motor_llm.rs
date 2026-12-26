//! Cliente do motor-llm: resolve o endereço, consulta a saúde e, se o motor estiver
//! rodando, faz uma pergunta curta e uma pergunta com resposta JSON validada. Sem o motor, informa
//! "motor-llm indisponível" e sai com sucesso (a IA é opcional).
//!
//! `cargo run -p agents --example motor_llm`

use agents::llm::{Endereco, ErroLlm, MotorLlmBloqueante, OpcoesPergunta};
use serde::Deserialize;
use std::time::Instant;

#[derive(Debug, Deserialize)]
struct Decisao {
    acao: String,
    motivo: String,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("Endereços (só locais):");
    for texto in [
        "pipe://motor-llm",
        "tcp://127.0.0.1:47950",
        "tcp://localhost:47950",
        "tcp://192.168.0.10:47950",
        "http://motor",
    ] {
        match Endereco::ler(texto) {
            Ok(e) => println!("  {texto:28} → {e}"),
            Err(e) => println!("  {texto:28} → recusado: {e}"),
        }
    }

    let motor = MotorLlmBloqueante::new()?;
    let t = Instant::now();
    let saude = match motor.saude() {
        Ok(s) => s,
        Err(ErroLlm::MotorIndisponivel(m)) => {
            println!(
                "\nmotor-llm indisponível ({:.0} ms): {m}",
                t.elapsed().as_secs_f64() * 1000.0
            );
            println!(
                "Sem o motor-llm a engine segue normalmente; só os recursos de IA ficam parados."
            );
            return Ok(());
        }
        Err(e) => {
            println!("\nmotor-llm respondeu com erro: {e}");
            return Ok(());
        }
    };
    println!(
        "\nmotor-llm {} (protocolo {}) em {} — {:.0} ms",
        saude.versao_motor,
        saude.versao_protocolo,
        motor.endereco().unwrap_or_else(|| "?".into()),
        t.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "  clientes {}, sessões {}, na fila {}, placas: {}",
        saude.clientes,
        saude.sessoes,
        saude.na_fila,
        saude
            .placas
            .iter()
            .map(|p| p.nome.clone())
            .collect::<Vec<_>>()
            .join(", ")
    );
    match motor.modelos() {
        Ok(l) => {
            for m in &l {
                println!(
                    "  modelo {}{} — situação {:?}, dispositivo {}",
                    m.id,
                    if !m.padrao_em.is_empty() {
                        " (padrão)"
                    } else {
                        ""
                    },
                    m.situacao,
                    m.dispositivo
                );
            }
        }
        Err(e) => println!("  modelos: {e}"),
    }

    let t = Instant::now();
    match motor.perguntar(
        "Você é um assistente conciso. Responda em português.",
        "Diga olá em uma frase curta.",
        &OpcoesPergunta::curta(32),
    ) {
        Ok(r) => println!(
            "\nPergunta curta ({:.0} ms): {}",
            t.elapsed().as_secs_f64() * 1000.0,
            r.trim()
        ),
        Err(e) => println!("\nPergunta curta falhou: {e}"),
    }

    let esquema = serde_json::json!({
        "type": "object",
        "properties": {
            "acao": { "type": "string", "enum": ["fugir", "atacar", "esconder"] },
            "motivo": { "type": "string" }
        },
        "required": ["acao", "motivo"],
        "additionalProperties": false
    });
    let t = Instant::now();
    match motor.perguntar_json::<Decisao>(
        "Você decide a ação de uma criatura num jogo.",
        "Um lobo grande se aproxima e a criatura está ferida. O que ela faz?",
        &esquema,
        &OpcoesPergunta::curta(96),
    ) {
        Ok(d) => println!(
            "Pergunta JSON ({:.0} ms): ação = {}, motivo = {}",
            t.elapsed().as_secs_f64() * 1000.0,
            d.acao,
            d.motivo
        ),
        Err(e) => println!("Pergunta JSON falhou: {e}"),
    }
    Ok(())
}
