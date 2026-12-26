//! Brilho próprio num GLB gerado: os geradores entregam a peça fosca, e um cristal some na sombra.

use serde_json::{Value, json};

/// Acrescenta emissão a todos os materiais; a cor e as texturas ficam. `None` = não é um GLB que se leia.
pub(crate) fn acender(glb: &[u8], cor: [f32; 3]) -> Option<Vec<u8>> {
    let u32_em = |i: usize| Some(u32::from_le_bytes(glb.get(i..i + 4)?.try_into().ok()?));
    // Cabeçalho (12 bytes) e o primeiro bloco, que é sempre o JSON.
    if glb.get(..4)? != b"glTF" || glb.get(16..20)? != b"JSON" {
        return None;
    }
    let fim = 20 + u32_em(12)? as usize;
    let mut doc: Value = serde_json::from_slice(glb.get(20..fim)?).ok()?;
    let materiais = doc.get_mut("materials")?.as_array_mut()?;
    if materiais.is_empty() {
        return None;
    }
    for m in materiais {
        m["emissiveFactor"] = json!(cor);
    }
    let mut texto = serde_json::to_vec(&doc).ok()?;
    texto.resize(texto.len().next_multiple_of(4), b' ');
    let resto = &glb[fim..];
    let total = 20 + texto.len() + resto.len();
    let mut saida = Vec::with_capacity(total);
    saida.extend_from_slice(&glb[..8]);
    saida.extend_from_slice(&u32::try_from(total).ok()?.to_le_bytes());
    saida.extend_from_slice(&u32::try_from(texto.len()).ok()?.to_le_bytes());
    saida.extend_from_slice(b"JSON");
    saida.extend_from_slice(&texto);
    saida.extend_from_slice(resto);
    Some(saida)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn acende_sem_tocar_no_resto() {
        let mut j = br#"{"asset":{"version":"2.0"},"materials":[{"name":"a"}]}"#.to_vec();
        j.resize(j.len().next_multiple_of(4), b' ');
        let bin = b"\x04\0\0\0BIN\0abcd";
        let mut g = b"glTF\x02\0\0\0".to_vec();
        g.extend(((20 + j.len() + bin.len()) as u32).to_le_bytes());
        g.extend((j.len() as u32).to_le_bytes());
        g.extend(b"JSON");
        g.extend(&j);
        g.extend(bin);
        let a = acender(&g, [0.1, 0.5, 1.0]).unwrap();
        assert!(a.ends_with(bin));
        assert_eq!(
            a.len(),
            u32::from_le_bytes(a[8..12].try_into().unwrap()) as usize
        );
        let n = u32::from_le_bytes(a[12..16].try_into().unwrap()) as usize;
        let v: Value = serde_json::from_slice(&a[20..20 + n]).unwrap();
        assert_eq!(v["materials"][0]["emissiveFactor"][1], 0.5);
        assert_eq!(v["materials"][0]["name"], "a");
        assert!(acender(b"nada", [0.0; 3]).is_none());
        assert!(acender(&g[..30], [0.0; 3]).is_none());
    }
}
