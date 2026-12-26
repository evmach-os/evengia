//! Grupo Modelagem: sons e músicas por síntese da própria engine (`audio::partitura`), e a conferência de
//! um som em números e em imagem, para quem não pode ouvir.

use audio::SampleBuffer;
use audio::partitura::{self, BANDAS, Medidas, Partitura};
use exportar::procedencia::{Origem, Procedencia};
use serde_json::json;

use super::criacao::nome_de_arquivo;
use super::util::*;
use super::{Ctx, ferramenta};
use crate::history::AUTOR_CLAUDE_ID;
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Modelagem;

const LARGURA: u32 = 800;
const ALTURA_ONDA: u32 = 120;
const ALTURA_ESPECTRO: u32 = 240;

/// Forma de onda em cima e espectrograma embaixo (agudo no alto).
fn desenhar(b: &SampleBuffer) -> Option<Vec<u8>> {
    let mut img = image::RgbImage::from_pixel(
        LARGURA,
        ALTURA_ONDA + ALTURA_ESPECTRO,
        image::Rgb([16, 18, 24]),
    );
    let n = b.quadros();
    if n == 0 {
        return None;
    }
    let meio = ALTURA_ONDA as f32 / 2.0;
    for x in 0..LARGURA {
        let a = n * x as usize / LARGURA as usize;
        let z = (n * (x as usize + 1) / LARGURA as usize).clamp(a + 1, n.max(a + 1));
        let (mut menor, mut maior) = (0.0f32, 0.0f32);
        for i in a..z.min(n) {
            let v = b.quadro_mono(i);
            menor = menor.min(v);
            maior = maior.max(v);
        }
        let y0 = (meio - maior.min(1.0) * (meio - 2.0)) as u32;
        let y1 = (meio - menor.max(-1.0) * (meio - 2.0)) as u32;
        for y in y0..=y1.min(ALTURA_ONDA - 1) {
            img.put_pixel(x, y, image::Rgb([90, 190, 230]));
        }
    }
    let colunas = LARGURA as usize / 2;
    let e = partitura::espectrograma(b, colunas, ALTURA_ESPECTRO as usize / 2);
    for (c, linha) in e.iter().enumerate() {
        for (k, db) in linha.iter().enumerate() {
            // de -70 dB (preto) a 0 (claro), do azul ao amarelo
            let t = ((db + 70.0) / 70.0).clamp(0.0, 1.0);
            let cor = image::Rgb([
                (255.0 * (t * 1.6 - 0.4).clamp(0.0, 1.0)) as u8,
                (255.0 * (t * 1.8 - 0.9).clamp(0.0, 1.0)) as u8,
                (180.0 * (1.0 - (t * 2.0 - 0.8).abs()).clamp(0.0, 1.0)) as u8,
            ]);
            let y = ALTURA_ONDA + ALTURA_ESPECTRO - 1 - 2 * k as u32;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                img.put_pixel(2 * c as u32 + dx, y - dy, cor);
            }
        }
    }
    let mut saida = std::io::Cursor::new(Vec::new());
    img.write_to(&mut saida, image::ImageFormat::Png).ok()?;
    Some(saida.into_inner())
}

/// As medidas em texto, com o que chama a atenção.
fn relatar(m: &Medidas, emenda: bool) -> String {
    let bandas: Vec<String> = m
        .bandas
        .iter()
        .map(|(n, p)| format!("{n} {p:.0}%"))
        .collect();
    let curva: Vec<String> = m.curva_db.iter().map(|v| format!("{v:.0}")).collect();
    let mut t = format!(
        "{:.2} s, {} canal(is), {} Hz. Pico {:.1} dBFS, volume médio {:.1} dBFS.\nEspectro: {}. Mais forte em {:.0} Hz; centro em {:.0} Hz.\nVolume em 16 trechos, dBFS: {}.",
        m.duracao_s,
        m.canais,
        m.taxa,
        m.pico_db,
        m.volume_db,
        bandas.join(", "),
        m.principal_hz,
        m.centro_hz,
        curva.join(" ")
    );
    let mut avisos = Vec::new();
    if m.saturadas > 0 {
        avisos.push(format!(
            "{} amostras no limite: distorce. Baixe `pico_db` ou os ganhos.",
            m.saturadas
        ));
    }
    if m.volume_db < -40.0 {
        avisos.push("muito baixo: quase não se ouve.".into());
    }
    if !emenda && m.silencio_inicio_s > 0.05 {
        avisos.push(format!(
            "{:.2} s de silêncio no começo: o som chega atrasado.",
            m.silencio_inicio_s
        ));
    }
    if emenda && m.salto_da_emenda > 1.5 {
        avisos.push(format!(
            "a emenda estala (salto {:.1}× o normal).",
            m.salto_da_emenda
        ));
    }
    if emenda && m.degrau_da_emenda_db.abs() > 9.0 {
        avisos.push(format!(
            "o volume muda {:+.0} dB na emenda.",
            -m.degrau_da_emenda_db
        ));
    }
    if m.bandas.iter().take(1).any(|b| b.1 > 50.0) {
        avisos.push("mais da metade da energia é subgrave: some em caixas pequenas.".into());
    }
    for a in &avisos {
        t.push_str(&format!("\n- Atenção: {a}"));
    }
    t
}

/// Texto, imagem e números de um som.
fn saida(b: &SampleBuffer, emenda: bool, antes: String, caminho: &str) -> ToolOutput {
    let m = partitura::conferir(b);
    let mut o = ToolOutput::texto_e_json(
        format!("{antes}\n{}", relatar(&m, emenda)),
        json!({ "caminho": caminho, "medidas": m }),
    );
    if let Some(png) = desenhar(b) {
        o.conteudo.push(Content::texto(
            "Forma de onda em cima; embaixo o espectro no tempo, de 40 Hz (base) a 16 kHz (topo):",
        ));
        o.conteudo.push(Content::png(&png));
    }
    o
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    let bandas: Vec<String> = BANDAS
        .iter()
        .map(|(n, a, z)| format!("{n} {a:.0}-{z:.0} Hz"))
        .collect();
    vec![
        ferramenta(
            c,
            "som_sintetizar",
            G,
            "Sintetizar som ou música",
            "Cria um WAV em `audio/` a partir de instrumentos e notas, e devolve medidas e a imagem do som. Notas: `C4:1 E4:0.5*0.8 -:1 [C4 E4 G4]:2 (x:0.25)x4` (duração em batidas, força, pausa, acorde, repetição; `x` sem altura). Todos os campos: `guia` `formatos 19`.",
            objeto(
                json!({
                    "nome": { "type": "string", "description": "Nome do arquivo, sem extensão." },
                    "partitura": { "type": "object", "description": "O som (ver a descrição e o exemplo)." },
                    "sobrescrever": { "type": "boolean", "description": "Troca um arquivo que já existe (padrão: false)." }
                }),
                &["nome", "partitura"],
                false,
            ),
            |c, a, ctx| async move {
                let nome = nome_de_arquivo(texto(&a, "nome")?)?;
                let p: Partitura = serde_json::from_value(a["partitura"].clone()).map_err(|e| {
                    ToolError::new(format!(
                        "`partitura`: {e}. Os campos estão em `guia` com `topico: \"formatos 19\"`."
                    ))
                })?;
                let rel = format!("audio/{nome}.wav");
                let real = c.sandbox.resolver_escrita(&rel)?;
                if real.exists() && !booleano(&a, "sobrescrever", false) {
                    return Err(ToolError::new(format!(
                        "`{rel}` já existe; dê outro `nome` ou use `sobrescrever: true`"
                    )));
                }
                let mut edicao = ctx
                    .desfazer()
                    .abrir(AUTOR_CLAUDE_ID, format!("sintetizar {rel}"));
                edicao.antes(&real)?;
                let emenda = p.emenda;
                let r2 = real.clone();
                let b = tokio::task::spawn_blocking(move || {
                    let b = p.sintetizar().map_err(|e| e.to_string())?;
                    b.salvar_wav(&r2, audio::FormatoWav::Pcm16)
                        .map_err(|e| e.to_string())?;
                    Ok::<_, String>(b)
                })
                .await
                .map_err(|e| ToolError::new(e.to_string()))?
                .map_err(ToolError::new)?;
                edicao.concluir();
                let registro = Procedencia::registrar(
                    c.sandbox.raiz(),
                    &rel,
                    Origem {
                        origem: "sintetizado".into(),
                        licenca: "do projeto".into(),
                        data: crate::history::horario_iso(std::time::SystemTime::now()),
                        ..Origem::default()
                    },
                );
                let mut antes = format!("Som gravado em `{rel}`.");
                if let Err(e) = registro {
                    antes.push_str(&format!(" Procedência não registrada: {e}."));
                }
                Ok(saida(&b, emenda, antes, &rel))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "som_conferir",
            ToolGroup::Visao,
            "Conferir um som",
            &format!(
                "Descreve um WAV ou OGG do projeto sem ouvir: duração, pico, volume médio, volume ao longo do tempo, energia por faixa ({}), emenda do laço e a imagem da onda e do espectro.",
                bandas.join(", ")
            ),
            objeto(
                json!({
                    "caminho": { "type": "string" },
                    "emenda": { "type": "boolean", "description": "O som toca em laço: confere a passagem do fim para o começo." }
                }),
                &["caminho"],
                false,
            ),
            |c, a, _ctx| async move {
                let caminho = texto(&a, "caminho")?;
                let real = c.sandbox.resolver(caminho)?;
                if !real.is_file() {
                    return Err(ToolError::new(format!("`{caminho}` não existe no projeto")));
                }
                let rel = c.sandbox.relativo(&real);
                let emenda = booleano(&a, "emenda", false);
                let r2 = rel.clone();
                tokio::task::spawn_blocking(move || {
                    let b = SampleBuffer::carregar(&real).map_err(|e| ToolError::new(e.to_string()))?;
                    Ok(saida(&b, emenda, format!("`{r2}`:"), &rel))
                })
                .await
                .map_err(|e| ToolError::new(e.to_string()))?
            },
        )
        .somente_leitura(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn exemplo_da_ferramenta_soa_e_emenda() {
        let e = crate::exemplos::exemplo("som_sintetizar").unwrap();
        let p: Partitura = serde_json::from_value(e["partitura"].clone()).unwrap();
        let b = p.sintetizar().unwrap();
        assert!((b.duracao_s() - 5.0).abs() < 0.01, "{}", b.duracao_s());
        let t = relatar(&partitura::conferir(&b), true);
        assert!(!t.contains("estala") && !t.contains("distorce"), "{t}");
        let img = image::load_from_memory(&desenhar(&b).unwrap()).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (LARGURA, ALTURA_ONDA + ALTURA_ESPECTRO)
        );
    }
}
