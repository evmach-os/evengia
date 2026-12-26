//! Decodificação de arquivos de áudio em memória: o formato sai da assinatura dos bytes, nunca da
//! extensão. WAV pelo `hound`, OGG Vorbis pelo `lewton`.

use crate::buffer::SampleBuffer;
use crate::erro::AudioError;
use lewton::VorbisError;
use lewton::inside_ogg::OggStreamReader;
use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// Maior áudio aceito depois de decodificado, em bytes de amostras `f32` (cerca de 11 minutos em
/// estéreo a 48 kHz).
pub(crate) const LIMITE_DECODIFICADO: usize = 256 << 20;

/// Taxas de amostragem aceitas em arquivos, Hz.
const TAXAS: std::ops::RangeInclusive<u32> = 1_000..=768_000;

/// Formato reconhecido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Formato {
    Wav,
    OggVorbis,
}

/// Erro de áudio acima do limite.
pub(crate) fn grande_demais(caminho: &Path) -> AudioError {
    AudioError::GrandeDemais {
        caminho: caminho.to_path_buf(),
        limite_mib: LIMITE_DECODIFICADO >> 20,
    }
}

/// Recusa taxas de amostragem absurdas (um cabeçalho corrompido pediria uma reamostragem enorme).
pub(crate) fn conferir_taxa(taxa: u32) -> Result<(), String> {
    if TAXAS.contains(&taxa) {
        Ok(())
    } else {
        Err(format!(
            "taxa de amostragem de {taxa} Hz fora de {}..{}",
            TAXAS.start(),
            TAXAS.end()
        ))
    }
}

/// Reconhece o formato pelos primeiros bytes.
fn identificar(b: &[u8]) -> Result<Formato, String> {
    if b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WAVE" {
        return Ok(Formato::Wav);
    }
    if b.starts_with(b"OggS") {
        // O primeiro pacote vem depois do cabeçalho de 27 bytes e da tabela de segmentos.
        let inicio = b.get(26).map_or(27, |n| 27 + *n as usize);
        let pacote = b.get(inicio..).unwrap_or_default();
        return if pacote.starts_with(b"\x01vorbis") {
            Ok(Formato::OggVorbis)
        } else if pacote.starts_with(b"OpusHead") {
            Err("OGG com Opus não é suportado; converta para OGG Vorbis ou WAV".into())
        } else {
            Err("OGG sem áudio Vorbis no começo do arquivo".into())
        };
    }
    let achado = if b.is_empty() {
        "o arquivo está vazio"
    } else if b.starts_with(b"ID3") || matches!(b, [0xFF, s, ..] if s & 0xE0 == 0xE0) {
        "parece MP3"
    } else if b.starts_with(b"fLaC") {
        "parece FLAC"
    } else {
        "assinatura desconhecida"
    };
    Err(format!("{achado}; use WAV ou OGG Vorbis"))
}

/// Decodifica WAV ou OGG Vorbis, com no máximo `limite` bytes de amostras.
pub(crate) fn decodificar(
    bytes: &[u8],
    caminho: &Path,
    limite: usize,
) -> Result<SampleBuffer, AudioError> {
    match identificar(bytes) {
        Ok(Formato::Wav) => SampleBuffer::ler_wav(bytes, &caminho.display().to_string()),
        Ok(Formato::OggVorbis) => {
            // O decodificador tem asserções internas que um arquivo adulterado pode alcançar.
            catch_unwind(AssertUnwindSafe(|| ler_ogg(bytes, caminho, limite))).unwrap_or_else(
                |_| {
                    Err(AudioError::Ogg {
                        caminho: caminho.to_path_buf(),
                        detalhe: "arquivo corrompido (o decodificador parou no meio)".into(),
                    })
                },
            )
        }
        Err(detalhe) => Err(AudioError::FormatoDesconhecido {
            caminho: caminho.to_path_buf(),
            detalhe,
        }),
    }
}

fn detalhe_vorbis(e: VorbisError) -> String {
    match e {
        VorbisError::BadAudio(e) => format!("pacote de áudio corrompido ({e:?})"),
        VorbisError::BadHeader(e) => format!("cabeçalho Vorbis corrompido ({e:?})"),
        VorbisError::OggError(e) => format!("página OGG corrompida ou cortada ({e:?})"),
    }
}

fn ler_ogg(bytes: &[u8], caminho: &Path, limite: usize) -> Result<SampleBuffer, AudioError> {
    let erro = |detalhe: String| AudioError::Ogg {
        caminho: caminho.to_path_buf(),
        detalhe,
    };
    let mut leitor =
        OggStreamReader::new(Cursor::new(bytes)).map_err(|e| erro(detalhe_vorbis(e)))?;
    let taxa = leitor.ident_hdr.audio_sample_rate;
    let canais = leitor.ident_hdr.audio_channels as usize;
    conferir_taxa(taxa).map_err(erro)?;
    let saida_canais = canais.clamp(1, 2);
    let mut dados: Vec<f32> = Vec::new();
    while let Some(pacote) = leitor
        .read_dec_packet_generic::<Vec<Vec<f32>>>()
        .map_err(|e| erro(detalhe_vorbis(e)))?
    {
        if leitor.ident_hdr.audio_sample_rate != taxa || pacote.len() != canais {
            return Err(erro(
                "trechos encadeados com taxa ou canais diferentes".into(),
            ));
        }
        let quadros = pacote.iter().map(Vec::len).min().unwrap_or(0);
        if (dados.len() + quadros * saida_canais) * std::mem::size_of::<f32>() > limite {
            return Err(AudioError::GrandeDemais {
                caminho: caminho.to_path_buf(),
                limite_mib: limite >> 20,
            });
        }
        match pacote.as_slice() {
            [mono] => dados.extend_from_slice(&mono[..quadros]),
            // Estéreo e quadrifônico: os dois primeiros são os da frente.
            [e, d] | [e, d, _, _] => {
                dados.extend(e.iter().zip(d).flat_map(|(e, d)| [*e, *d]));
            }
            // Nos demais arranjos do Vorbis a ordem é esquerda, centro, direita.
            [e, c, d, ..] => {
                let peso = std::f32::consts::FRAC_1_SQRT_2;
                let g = 1.0 / (1.0 + peso);
                dados.extend(e.iter().zip(c).zip(d).flat_map(|((e, c), d)| {
                    let centro = c * peso;
                    [(e + centro) * g, (d + centro) * g]
                }));
            }
            [] => return Err(erro("pacote sem canais".into())),
        }
    }
    if dados.is_empty() {
        return Err(erro("arquivo sem amostras".into()));
    }
    for s in &mut dados {
        if !s.is_finite() {
            *s = 0.0;
        }
    }
    SampleBuffer::novo(taxa, saida_canais as u16, dados)
}

#[cfg(test)]
mod testes {
    use super::*;

    /// 0,5 s de seno de 440 Hz, mono, 22 050 Hz.
    const SENO: &[u8] = include_bytes!("dados_teste/seno440.ogg");

    fn ler(b: &[u8]) -> Result<SampleBuffer, AudioError> {
        decodificar(b, Path::new("teste.wav"), LIMITE_DECODIFICADO)
    }

    #[test]
    fn ogg_e_reconhecido_pelo_conteudo() {
        // O nome diz `.wav`; vale a assinatura.
        let b = ler(SENO).expect("OGG válido");
        assert_eq!((b.taxa(), b.canais()), (22_050, 1));
        assert!((b.duracao_s() - 0.5).abs() < 0.01, "{} s", b.duracao_s());
        // 440 Hz cruza o zero 880 vezes por segundo.
        let d = b.dados();
        let trocas = d
            .windows(2)
            .filter(|p| p[0].is_sign_negative() != p[1].is_sign_negative())
            .count();
        assert!((420..=460).contains(&trocas), "{trocas} cruzamentos");
    }

    #[test]
    fn wav_e_reconhecido_pelo_conteudo() {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut c = Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(&mut c, spec).expect("escritor");
        for i in 0..80i16 {
            w.write_sample(i * 100).expect("amostra");
        }
        w.finalize().expect("fim");
        assert_eq!(ler(c.get_ref()).expect("WAV válido").quadros(), 80);
    }

    #[test]
    fn corrompidos_dao_erro_sem_panico() {
        assert!(matches!(ler(&SENO[..200]), Err(AudioError::Ogg { .. })));
        let mut ruim = SENO.to_vec();
        for b in &mut ruim[100..1500] {
            *b ^= 0x5A;
        }
        assert!(matches!(ler(&ruim), Err(AudioError::Ogg { .. })));
        for (b, texto) in [
            (&b""[..], "vazio"),
            (&b"ID3\x04aaaaaaaaaaaa"[..], "MP3"),
            (&b"fLaCaaaaaaaaaaaa"[..], "FLAC"),
            (&b"qualquer coisa aqui"[..], "desconhecida"),
        ] {
            let e = ler(b).expect_err("deveria falhar");
            assert!(matches!(e, AudioError::FormatoDesconhecido { .. }));
            assert!(e.to_string().contains(texto), "{e}");
        }
    }

    #[test]
    fn limite_de_tamanho_decodificado() {
        let e = decodificar(SENO, Path::new("x.ogg"), 1024);
        assert!(matches!(e, Err(AudioError::GrandeDemais { .. })));
    }
}
