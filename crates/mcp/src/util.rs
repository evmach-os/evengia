//! Utilitários internos: horário em ISO 8601, identificadores de sessão e resumo de argumentos.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Milissegundos desde a época Unix para um instante.
pub(crate) fn unix_ms(instante: SystemTime) -> u64 {
    instante
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Formata milissegundos desde a época Unix como ISO 8601 em UTC (`2026-12-20T14:03:12.345Z`).
pub(crate) fn iso_utc(ms: u64) -> String {
    let segundos = ms / 1000;
    let milis = ms % 1000;
    let dias = (segundos / 86_400) as i64;
    let resto = segundos % 86_400;
    let (h, m, s) = (resto / 3600, (resto % 3600) / 60, resto % 60);
    let (ano, mes, dia) = civil_de_dias(dias);
    format!("{ano:04}-{mes:02}-{dia:02}T{h:02}:{m:02}:{s:02}.{milis:03}Z")
}

/// Converte dias desde 1970-01-01 em (ano, mês, dia) do calendário gregoriano proléptico
/// (algoritmo de Howard Hinnant).
fn civil_de_dias(dias: i64) -> (i64, u32, u32) {
    let z = dias + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let ano = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dia = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if mes <= 2 { ano + 1 } else { ano }, mes, dia)
}

/// Gera um identificador de sessão de 128 bits em hexadecimal, imprevisível de fora do processo
/// (SipHash com chaves aleatórias do sistema sobre contador, horário e PID).
pub(crate) fn novo_id_sessao() -> String {
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut partes = [0u64; 2];
    for (i, parte) in partes.iter_mut().enumerate() {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u128(t);
        h.write_u32(std::process::id());
        h.write_usize(i);
        *parte = h.finish();
    }
    format!("{:016x}{:016x}", partes[0], partes[1])
}

/// Tamanho máximo do resumo de argumentos no histórico.
const RESUMO_MAX: usize = 400;
/// Strings maiores que isto aparecem abreviadas no resumo.
const TEXTO_MAX: usize = 80;

/// Resume os argumentos de uma chamada para o histórico: textos longos abreviados com a
/// contagem de caracteres, listas e objetos aninhados compactados.
pub(crate) fn resumir_argumentos(args: &Value) -> String {
    let mut saida = match args {
        Value::Object(mapa) if mapa.is_empty() => String::from("(sem argumentos)"),
        Value::Object(mapa) => mapa
            .iter()
            .map(|(k, v)| format!("{k}={}", resumir_valor(v, 0)))
            .collect::<Vec<_>>()
            .join(", "),
        outro => resumir_valor(outro, 0),
    };
    if saida.chars().count() > RESUMO_MAX {
        saida = saida.chars().take(RESUMO_MAX).collect::<String>() + "…";
    }
    saida
}

fn resumir_valor(v: &Value, profundidade: usize) -> String {
    match v {
        Value::String(s) => {
            let n = s.chars().count();
            if n <= TEXTO_MAX {
                Value::String(s.clone()).to_string()
            } else {
                let inicio: String = s.chars().take(TEXTO_MAX * 3 / 4).collect();
                format!("{}… ({n} caracteres)", Value::String(inicio))
            }
        }
        Value::Array(itens) if profundidade > 0 || itens.len() > 8 => {
            format!("[{} itens]", itens.len())
        }
        Value::Array(itens) => format!(
            "[{}]",
            itens
                .iter()
                .map(|i| resumir_valor(i, profundidade + 1))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(mapa) if profundidade > 0 => format!("{{{} campos}}", mapa.len()),
        Value::Object(mapa) => format!(
            "{{{}}}",
            mapa.iter()
                .map(|(k, v)| format!("{k}={}", resumir_valor(v, profundidade + 1)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        outro => outro.to_string(),
    }
}
