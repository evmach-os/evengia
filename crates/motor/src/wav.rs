//! WAV PCM de 16 bits: escrever a fala e cortar áudio longo para a transcrição.

/// WAV PCM 16 bits a partir das amostras little-endian.
pub(crate) fn escrever(pcm: &[u8], taxa: u32, canais: u16) -> Vec<u8> {
    let bloco = canais * 2;
    let mut v = Vec::with_capacity(44 + pcm.len());
    v.extend(b"RIFF");
    v.extend((36 + pcm.len() as u32).to_le_bytes());
    v.extend(b"WAVEfmt ");
    v.extend(16u32.to_le_bytes());
    v.extend(1u16.to_le_bytes());
    v.extend(canais.to_le_bytes());
    v.extend(taxa.to_le_bytes());
    v.extend((taxa * u32::from(bloco)).to_le_bytes());
    v.extend(bloco.to_le_bytes());
    v.extend(16u16.to_le_bytes());
    v.extend(b"data");
    v.extend((pcm.len() as u32).to_le_bytes());
    v.extend(pcm);
    v
}

/// Corta em trechos de até `max_s`, com o início de cada um em segundos. `None` se não for WAV PCM
/// de 16 bits (quem chama manda o arquivo como está).
pub(crate) fn dividir(wav: &[u8], max_s: u32) -> Option<Vec<(f64, Vec<u8>)>> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let u16_em = |i: usize| Some(u16::from_le_bytes(wav.get(i..i + 2)?.try_into().ok()?));
    let u32_em = |i: usize| Some(u32::from_le_bytes(wav.get(i..i + 4)?.try_into().ok()?));
    let (mut i, mut formato) = (12, None);
    loop {
        let id = wav.get(i..i + 4)?;
        let n = u32_em(i + 4)? as usize;
        let corpo = i + 8;
        match id {
            b"fmt " => {
                if u16_em(corpo)? != 1 || u16_em(corpo + 14)? != 16 {
                    return None;
                }
                formato = Some((u16_em(corpo + 2)?, u32_em(corpo + 4)?));
            }
            b"data" => {
                let (canais, taxa) = formato.filter(|(c, t)| *c > 0 && *t > 0)?;
                let dados = &wav[corpo..corpo.saturating_add(n).min(wav.len())];
                let bloco = usize::from(canais) * 2;
                let passo = bloco * taxa as usize * max_s as usize;
                return Some(
                    dados
                        .chunks(passo)
                        .enumerate()
                        .map(|(k, c)| {
                            (
                                k as f64 * f64::from(max_s),
                                escrever(&c[..c.len() - c.len() % bloco], taxa, canais),
                            )
                        })
                        .collect(),
                );
            }
            _ => {}
        }
        i = corpo + n + n % 2;
    }
}

/// Parte um texto em pedaços de até `max` caracteres, de preferência no fim das frases.
pub(crate) fn dividir_texto(texto: &str, max: usize) -> Vec<String> {
    let mut partes = Vec::new();
    let mut resto = texto.trim();
    while resto.chars().count() > max {
        let limite = resto
            .char_indices()
            .nth(max)
            .map_or(resto.len(), |(i, _)| i);
        let janela = &resto[..limite];
        let corte = janela
            .rfind(['.', '!', '?', '\n'])
            .map(|i| i + 1)
            .or_else(|| janela.rfind(' '))
            .filter(|i| *i > 0)
            .unwrap_or(limite);
        partes.push(resto[..corte].trim().to_string());
        resto = resto[corte..].trim_start();
    }
    if !resto.is_empty() {
        partes.push(resto.to_string());
    }
    partes.retain(|p| !p.is_empty());
    partes
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn divide_wav_no_tempo_certo() {
        let wav = escrever(&vec![0; 16_000 * 2 * 5], 16_000, 1);
        let p = dividir(&wav, 2).unwrap_or_default();
        let inicios: Vec<f64> = p.iter().map(|x| x.0).collect();
        assert_eq!(inicios, [0.0, 2.0, 4.0]);
        assert_eq!(p[2].1.len(), 44 + 16_000 * 2);
        assert!(dividir(b"nada", 2).is_none());
        assert!(dividir(&wav[..30], 2).is_none());
    }

    #[test]
    fn divide_texto_sem_perder_nem_passar_do_limite() {
        let t = "Olá, viajante. Está frio aqui! Quer entrar? sim";
        let p = dividir_texto(t, 20);
        assert!(p.iter().all(|x| x.chars().count() <= 20), "{p:?}");
        assert_eq!(p.join(" "), t);
        assert_eq!(dividir_texto(&"é".repeat(25), 10).len(), 3);
        assert!(dividir_texto("  ", 10).is_empty());
    }
}
