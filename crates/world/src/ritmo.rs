//! Ritmo da simulação: o passo (`dt`) pode trocar durante o jogo entre as predefinições
//! [`PREDEFINICOES_MS`] (100, 75, 50, 33, 25, 16 e 10 ms) ou, abaixo de 10 ms, ficar livre
//! (contínuo) até o piso técnico [`DT_MIN_MS`] (2 ms). [`DT_MAX_MS`] (100 ms) é o teto: a
//! resposta às ações do personagem não passa disso. Quem escolhe é o governador de ritmo da
//! `api` (pelo custo medido dos passos); o mundo só aplica, pela entrada
//! [`crate::InputEvent::Sistema`], que fica no replay e no anel de voltar no tempo — e o passo
//! atual vai no snapshot (`SimConfig::dt`). Assim replays e snapshots reproduzem exatamente a
//! mesma sequência de passos. O treino sem janela continua com o passo fixo da cena.
//!
//! **Subpassos** ([`substeps_for`]): o solver avança em subpassos de tamanho `h = dt / n`.
//! Abaixo do passo base da cena (o da configuração autoral, ex. 16,7 ms), `n` mantém `h` igual
//! ao da base (mesma precisão, menos subpassos). Acima dela há uma **troca de precisão
//! documentada**: o limite de `h` cresce linearmente de 1× o da base (no passo base) até
//! [`TOLERANCIA_H_MAX`]× (2×) no teto de 100 ms — passos maiores custam menos por segundo
//! simulado, com subpassos até 2× maiores (contatos um pouco mais moles, músculos um pouco mais
//! fracos). Corpos articulados usam o mesmo critério a partir do mínimo do `bodies`
//! (16 subpassos a 1/60 s). `n` fica entre 1 e [`SUBSTEPS_MAX`].

/// Predefinições do passo, ms, da maior para a menor (≈ 10, 13, 20, 30, 40, 60 e 100 passos
/// por segundo de tempo real).
pub const PREDEFINICOES_MS: [f32; 7] = [100.0, 75.0, 50.0, 33.0, 25.0, 16.0, 10.0];

/// Teto do passo, ms.
pub const DT_MAX_MS: f32 = 100.0;

/// Fim das predefinições: abaixo disto o passo é livre (contínuo), ms.
pub const DT_LIVRE_MS: f32 = 10.0;

/// Piso técnico do passo livre, ms (abaixo disso o custo fixo de cada passo — eventos,
/// extensões, grade — domina e não há ganho de resposta).
pub const DT_MIN_MS: f32 = 2.0;

/// Menor passo que o governador escolhe sem a cena pedir, ms (60 passos por segundo): abaixo disso
/// a folga fica para o quadro, não para mais passos.
pub const DT_GOVERNADO_MIN_MS: f32 = 1000.0 / 60.0;

/// Quanto o subpasso pode crescer em relação ao da configuração base no teto de 100 ms.
pub const TOLERANCIA_H_MAX: f32 = 2.0;

/// Máximo de subpassos por passo.
pub const SUBSTEPS_MAX: u32 = 128;

/// Prende um passo em segundos à faixa [`DT_MIN_MS`]..[`DT_MAX_MS`] (NaN vira o teto).
pub fn clamp_dt_s(dt_s: f32) -> f32 {
    if dt_s.is_nan() {
        return DT_MAX_MS / 1000.0;
    }
    dt_s.clamp(DT_MIN_MS / 1000.0, DT_MAX_MS / 1000.0)
}

/// O passo é uma das predefinições (com tolerância de 0,01 ms) ou livre.
pub fn preset_index(dt_ms: f32) -> Option<usize> {
    PREDEFINICOES_MS
        .iter()
        .position(|p| (p - dt_ms).abs() < 0.01)
}

/// Subpassos para o passo `dt_s` a partir da configuração base (`base_dt_s`, `base_substeps`):
/// ver o módulo.
pub fn substeps_for(dt_s: f32, base_dt_s: f32, base_substeps: u32) -> u32 {
    let base_dt = base_dt_s.max(1e-5);
    let base_n = base_substeps.max(1);
    let dt = clamp_dt_s(dt_s);
    if (dt - base_dt).abs() <= base_dt * 1e-4 {
        return base_n.min(SUBSTEPS_MAX);
    }
    let h_base = base_dt / base_n as f32;
    let tol = if dt > base_dt {
        let teto = DT_MAX_MS / 1000.0;
        let x = if teto > base_dt {
            ((dt - base_dt) / (teto - base_dt)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        1.0 + (TOLERANCIA_H_MAX - 1.0) * x
    } else {
        1.0
    };
    let n = (dt / (h_base * tol) - 1e-4).ceil().max(1.0) as u32;
    if dt > base_dt {
        n.max(base_n).min(SUBSTEPS_MAX)
    } else {
        n.min(SUBSTEPS_MAX)
    }
}
