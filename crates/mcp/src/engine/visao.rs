//! Grupo Visão: prints (PNG) de qualquer câmera, da cabeça de um corpo (`head:<entidade>`), do
//! viewport do editor e das visualizações de depuração, e sequências curtas de quadros.

use std::time::Instant;

use api::CaptureRequest;
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Visao;

fn propriedades_print() -> Value {
    json!({
        "camera": { "type": "string", "description": "Vazio = câmera ativa; \"editor\" = viewport do editor; \"head:<entidade>\" = olhos de um corpo; ou o id de uma câmera da cena." },
        "largura": { "type": "integer", "minimum": 16, "maximum": 4096, "description": "Padrão: 960." },
        "altura": { "type": "integer", "minimum": 16, "maximum": 4096, "description": "Padrão: 540." },
        "visualizacao": {
            "type": "string",
            "enum": ["", "temperature", "moisture", "tension", "wind", "lod", "temperatura", "umidade", "tensao", "vento"],
            "description": "Visualização de depuração: temperatura, umidade, tensão das restrições, vento ou níveis de detalhe (vazio = cena normal)."
        }
    })
}

/// Esquema de `recorte`.
pub(super) fn esquema_recorte() -> Value {
    json!({
        "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 },
        "minItems": 4, "maxItems": 4,
        "description": "Só esta parte da imagem: [x, y, largura, altura] em frações de 0 a 1, do canto superior esquerdo. Metade direita: [0.5, 0, 0.5, 1]."
    })
}

/// Aplica o `recorte` da chamada, se houver.
pub(super) fn recorte_pedido(a: &Value, png: Vec<u8>) -> Result<Vec<u8>, ToolError> {
    let Some(l) = a.get("recorte").and_then(Value::as_array) else {
        return Ok(png);
    };
    let mut area = [0.0; 4];
    for (d, v) in area.iter_mut().zip(l) {
        *d = v.as_f64().unwrap_or(-1.0);
    }
    crate::imagem::recortar(&png, area)
}

/// Pedido de captura a partir dos argumentos.
fn pedido(a: &Value) -> Result<CaptureRequest, ToolError> {
    let vis = match texto_opcional(a, "visualizacao").unwrap_or("") {
        "temperatura" => "temperature",
        "umidade" => "moisture",
        "tensao" => "tension",
        "vento" => "wind",
        outro => outro,
    };
    Ok(CaptureRequest {
        camera: texto_opcional(a, "camera").unwrap_or("").trim().to_string(),
        largura: inteiro_opcional(a, "largura").unwrap_or(960) as u32,
        altura: inteiro_opcional(a, "altura").unwrap_or(540) as u32,
        visualizacao: vis.to_string(),
    })
}

fn nome_camera(req: &CaptureRequest) -> String {
    match req.camera.as_str() {
        "" => "ativa".to_string(),
        c => c.to_string(),
    }
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "print",
            G,
            "Print da cena",
            "Imagem da cena: câmera ativa, uma câmera, os olhos de um corpo ou o viewport do editor; `visualizacao` mostra temperatura, umidade e afins.",
            crate::engine::util::objeto(
                {
                    let mut p = propriedades_print();
                    p["recorte"] = esquema_recorte();
                    p
                },
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let req = pedido(&a)?;
                let rotulo = nome_camera(&req);
                let vis = req.visualizacao.clone();
                let inicio = Instant::now();
                let png = c.ler(move |e| e.screenshot(req)).await?;
                let ms = inicio.elapsed().as_secs_f64() * 1000.0;
                let legenda = format!(
                    "Print {}×{} da câmera {rotulo}{} ({} bytes, {ms:.0} ms).",
                    png.largura,
                    png.altura,
                    if vis.is_empty() { String::new() } else { format!(", visualização {vis}") },
                    png.bytes.len()
                );
                Ok(ToolOutput::png(&recorte_pedido(&a, png.bytes)?, Some(legenda)))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "print_sequencia",
            G,
            "Sequência curta de quadros",
            "Vários prints seguidos, avançando a simulação `passos_entre` passos entre um quadro e outro. Avança só o jogo em andamento; a cena não muda.",
            crate::engine::util::objeto(
                {
                    let mut p = propriedades_print();
                    p["quadros"] = json!({ "type": "integer", "minimum": 2, "maximum": 8, "description": "Padrão: 4." });
                    p["passos_entre"] = json!({ "type": "integer", "minimum": 0, "maximum": 600, "description": "Passos de simulação entre quadros (padrão: 15 = 0,25 s a 60 Hz)." });
                    p
                },
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let req = pedido(&a)?;
                let quadros = inteiro_opcional(&a, "quadros").unwrap_or(4).clamp(2, 8) as usize;
                let passos = inteiro_opcional(&a, "passos_entre").unwrap_or(15) as u32;
                let inicio = Instant::now();
                let mut saida = ToolOutput::default();
                let mut tempos = Vec::new();
                for i in 0..quadros {
                    if i > 0 && passos > 0 {
                        c.mudar(move |e| Ok(e.step(passos))).await?;
                    }
                    let r = req.clone();
                    let (png, passo) = c
                        .ler(move |e| Ok((e.screenshot(r)?, e.state().passo)))
                        .await?;
                    saida
                        .conteudo
                        .push(Content::texto(format!("Quadro {} (passo {passo}):", i + 1)));
                    saida.conteudo.push(Content::png(&png.bytes));
                    tempos.push(passo);
                }
                saida.conteudo.insert(
                    0,
                    Content::texto(format!(
                        "{quadros} quadros da câmera {}, {passos} passos entre eles ({:.0} ms no total).",
                        nome_camera(&req),
                        inicio.elapsed().as_secs_f64() * 1000.0
                    )),
                );
                saida.estruturado = Some(json!({ "passos": tempos }));
                Ok(saida)
            },
        )
        .aditiva(),
    ]
}
