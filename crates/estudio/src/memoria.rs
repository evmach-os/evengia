//! Falta de memória ao gerar imagem, som ou 3D: conferida antes, com o que dá para liberar liberado, e dita
//! em português de quem não programa. O pedido fica guardado para tentar de novo.

use motor::{Cabe, Funcao, ModeloInfo, Motor};
use std::time::Duration;

/// De quanto em quanto tempo se olha se a memória já voltou, e quantas vezes no máximo (15 s).
const OLHAR: Duration = Duration::from_millis(500);
const OLHADAS: u32 = 30;

/// O que uma ferramenta de geração usa e como a pessoa chama isso.
fn geracao(ferramenta: &str) -> Option<(Funcao, &'static str)> {
    Some(match ferramenta {
        "asset_imagem" => (Funcao::Imagem, "a imagem"),
        "asset_3d" | "asset_aperfeicoar" => (Funcao::Modelo3d, "o modelo 3D"),
        "asset_musica" => (Funcao::Musica, "a música"),
        "asset_som" => (Funcao::Efeitos, "o som"),
        "asset_voz" => (Funcao::Voz, "a voz"),
        _ => return None,
    })
}

/// O modelo que vai atender: o padrão da função ou o primeiro deste computador que está pronto.
fn que_atende(modelos: &[ModeloInfo], funcao: Funcao) -> Option<&ModeloInfo> {
    modelos
        .iter()
        .find(|m| m.padrao_em.contains(&funcao))
        .or_else(|| {
            modelos
                .iter()
                .find(|m| m.online == Some(false) && m.situacao != motor::Situacao::Ausente)
        })
}

/// Antes de gerar: solta o modelo de conversa se é ele que ocupa o lugar. `Err`: não cabe de jeito nenhum.
pub(crate) async fn abrir_espaco(motor: &Motor, ferramenta: &str) -> Result<(), String> {
    let Some((funcao, o_que)) = geracao(ferramenta) else {
        return Ok(());
    };
    // Sem resposta do motor, a geração segue e diz o erro dela.
    let Ok(modelos) = motor.modelos_de(funcao).await else {
        return Ok(());
    };
    let Some(m) = que_atende(&modelos, funcao).filter(|m| m.online == Some(false)) else {
        return Ok(());
    };
    match m.cabe {
        Cabe::Nao => Err(format!(
            "o criador de {} (`{}`) não cabe na memória deste computador. Escolha um mais leve na página Modelos.",
            o_que.split_once(' ').map_or(o_que, |(_, n)| n),
            m.id
        )),
        Cabe::SeLiberar => {
            soltar_conversa(motor).await;
            Ok(())
        }
        Cabe::Agora | Cabe::NaoSei => Ok(()),
    }
}

/// Gera imagem, som ou 3D: é o que disputa a memória com o modelo de conversa.
pub(crate) fn gera(ferramenta: &str) -> bool {
    geracao(ferramenta).is_some()
}

/// A memória parou de voltar: já subiu desde o começo e não mudou entre duas olhadas.
fn assentou(antes: u64, anterior: u64, agora: u64) -> bool {
    agora > antes && agora == anterior
}

/// Memória livre das placas, em fatias de 64 MiB; sem placa, a do computador. A do computador oscila com os
/// outros programas e não serviria para saber se a placa esvaziou.
async fn livre(motor: &Motor) -> Option<u64> {
    let e = motor.estado().await.ok()?;
    let bytes = if e.placas.is_empty() {
        e.ram_livre
    } else {
        e.placas.iter().map(|p| p.vram_livre).sum()
    };
    Some(bytes / (64 << 20))
}

/// O modelo de conversa sai da memória; volta sozinho na próxima pergunta. Só termina quando a memória
/// voltou de fato: pedir a geração no mesmo instante encontra a placa ainda cheia.
pub(crate) async fn soltar_conversa(motor: &Motor) {
    let Ok(l) = motor.modelos_de(Funcao::Conversa).await else {
        return;
    };
    let antes = livre(motor).await;
    let mut soltou = false;
    for m in l.iter().filter(|m| {
        m.online == Some(false)
            && matches!(m.situacao, motor::Situacao::NaVram | motor::Situacao::NaRam)
    }) {
        match motor.descarregar(&m.id).await {
            Ok(()) => soltou = true,
            Err(e) => tracing::info!("não soltei `{}`: {e}", m.id),
        }
    }
    let Some(antes) = antes.filter(|_| soltou) else {
        return;
    };
    let mut anterior = antes;
    for _ in 0..OLHADAS {
        tokio::time::sleep(OLHAR).await;
        let Some(agora) = livre(motor).await else {
            return;
        };
        if assentou(antes, anterior, agora) {
            return;
        }
        anterior = agora;
    }
}

pub(crate) fn faltou(erro: &str) -> bool {
    // O programa de som morre por falta de memória e o motor só conta como erro interno.
    erro.contains("SemMemoria")
        || erro.contains("exceeds available cuda memory")
        || erro.to_lowercase().contains("cuda out of memory")
}

/// Os dois números de "precisa de 13.96 GB e dá para usar 9.74 GB".
fn numeros(erro: &str) -> Option<(f64, f64)> {
    let gb: Vec<f64> = erro
        .split(" GB")
        .filter_map(|t| t.rsplit(' ').next()?.parse().ok())
        .collect();
    (gb.len() >= 2).then(|| (gb[0], gb[1]))
}

/// O erro de memória do motor, em português claro.
pub(crate) fn explicar(ferramenta: &str, erro: &str) -> String {
    let o_que = geracao(ferramenta).map_or("isso", |g| g.1);
    let quanto = numeros(erro).map_or(String::new(), |(precisa, ha)| {
        let n = |x: f64| format!("{x:.1}").replace('.', ",");
        format!(": precisa de {} GB livres e há {}", n(precisa), n(ha))
    });
    let onde = if erro.contains("placa") || erro.to_lowercase().contains("cuda") {
        "na placa de vídeo"
    } else {
        "no computador"
    };
    format!(
        "faltou memória {onde} para criar {o_que}{quanto}. Feche outros programas (jogos e navegador são os que mais ocupam) e diga \"tenta de novo\", ou escolha um modelo mais leve na página Modelos. O seu pedido ficou guardado."
    )
}

/// "tenta de novo" e parecidos, sem mais nada.
pub(crate) fn pede_de_novo(texto: &str) -> bool {
    let t = crate::internas::sem_acento(texto);
    let p: Vec<&str> = t
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect();
    p.len() <= 5
        && (t.contains("de novo") || t.contains("novamente"))
        && p.iter()
            .any(|p| p.starts_with("tent") || p.starts_with("faz") || p.starts_with("repet"))
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Erro de verdade do motor, com a máquina cheia.
    #[test]
    fn erro_do_motor_em_portugues() {
        let e = "o motor-llm recusou o pedido (SemMemoria): falta memória reservada do Windows (RAM + arquivo de paginação): o Z-Image-Turbo precisa de 13.96 GB e dá para usar 9.74 GB agora sem travar o computador.";
        assert!(faltou(e));
        let t = explicar("asset_imagem", e);
        assert!(t.contains("14,0 GB") && t.contains("há 9,7"), "{t}");
        assert!(t.contains("tenta de novo") && !t.contains("paginação"));
        assert!(!explicar("asset_som", "SemMemoria").contains(" GB"));
        // Quem tem memória de sobra no computador não pode ouvir que falta nele.
        let e = "(SemMemoria): falta memória na placa de vídeo: o ACE-Step 1.5 Turbo precisa de 7.4 GB e dá para usar 5.5 GB agora";
        assert!(explicar("asset_musica", e).contains("na placa de vídeo para criar a música"));
        assert!(t.contains("no computador"));
        // Erro de verdade do programa de som, com o modelo de conversa na mesma placa.
        let e = "o motor-llm recusou o pedido (Interno): o programa de som parou sem terminar: audiocpp_server failed: cannot load model 'som': estimated 5.71 GiB + 512 MiB headroom exceeds available cuda memory (5.02 GiB)";
        assert!(faltou(e));
        assert!(explicar("asset_som", e).contains("na placa de vídeo para criar o som"));
        assert!(!faltou("(Interno): o programa de som parou sem terminar"));
    }

    #[test]
    fn memoria_so_assenta_depois_de_subir() {
        assert!(!assentou(80, 80, 80));
        assert!(!assentou(80, 80, 150));
        assert!(assentou(80, 180, 180));
    }

    #[test]
    fn tenta_de_novo() {
        for t in ["tenta de novo", "Tente de novo, por favor", "faz de novo"] {
            assert!(pede_de_novo(t), "{t}");
        }
        assert!(!pede_de_novo(
            "faz o sol nascer de novo atrás da casa grande"
        ));
        assert!(!pede_de_novo("quero um cachorro"));
    }
}
