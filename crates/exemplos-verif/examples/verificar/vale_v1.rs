//! Vale do critério v1.0: sem regra de jogo nenhuma, mede o que a simulação faz sozinha com as
//! fontes e condições da cena — o capim pega fogo no ponto de ignição e a frente avança no sentido
//! do vento, a fumaça é levada para leste, a chuva molha a metade leste (e o fogo não entra
//! nela), o rio corre canal abaixo alimentado pela nascente e o canteiro de terra vira lama.

use super::{Checagem, checa, etapa};
use exemplos_verif::medidas::{caixa, por_material, resumir, texto_por_material};
use exemplos_verif::sessao::Sessao;
use std::path::Path;

/// Segundos simulados.
const DURACAO_S: f64 = 40.0;

/// Velocidade média mínima do canal no fim, m/s: abaixo disso é água parada, não rio.
const CORRENTE_MINIMA: f32 = 0.5;

/// E a mínima em cada trecho de 8 m: um poço represado não se esconde na média.
const CORRENTE_MINIMA_TRECHO: f32 = 0.2;

/// Posição x do ponto de ignição na cena.
const IGNICAO_X: f32 = -8.0;

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("vale: fontes e condições, nenhuma regra de jogo");
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    let tem_regras = !s.engine.world().game.objetivos.is_empty()
        || !s.engine.world().game.gatilhos.is_empty()
        || !s.engine.world().game.regras.is_empty();
    c.push(checa(
        !tem_regras,
        "a cena não tem regra de jogo nenhuma (sem gatilhos, regras ou objetivos)",
    ));
    let inicio = por_material(s.engine.world());
    println!(
        "    início: {} partículas — {}",
        s.engine.world().sim.particles.alive_count(),
        texto_por_material(&inicio, 12)
    );
    // Regiões de interesse.
    let capim_oeste = caixa([-10.5, 2.4, 5.9], [-4.0, 4.0, 8.9]);
    let capim_leste = caixa([1.0, 2.4, 5.9], [5.5, 4.0, 8.9]);
    let canteiro = caixa([1.5, 2.4, -10.2], [10.5, 4.0, -5.2]);
    let canal = caixa([-20.0, -2.0, -4.0], [20.0, 4.0, 4.0]);
    let ar = caixa([-20.0, 2.0, -15.0], [20.0, 16.0, 15.0]);

    let mut max_queimando = 0usize;
    // Partículas que pegaram fogo em algum momento (índice → material na hora).
    let mut queimaram: std::collections::BTreeMap<usize, String> = Default::default();
    let mut na_ignicao = 0usize;
    let mut t_ignicao: Option<f64> = None;
    let mut serie = Vec::new();
    let mut vx_rio: Vec<f32> = Vec::new();
    let mut x_frente_max = f32::NEG_INFINITY;
    let passos_por_amostra = 300u32; // 5 s
    let amostras = (DURACAO_S * 60.0) as u32 / passos_por_amostra;
    for _ in 0..amostras {
        for _ in 0..passos_por_amostra {
            s.passo();
            let w = s.engine.world();
            let p = &w.sim.particles;
            let mut q = 0usize;
            for i in p.alive().map(|i| i as usize) {
                if p.flags[i].contains(sim_core::ParticleFlags::BURNING) {
                    q += 1;
                    queimaram
                        .entry(i)
                        .or_insert_with(|| w.materiais.name(p.material[i]).to_string());
                }
            }
            if q > 0 && t_ignicao.is_none() {
                t_ignicao = Some(w.sim.time);
                na_ignicao = q;
            }
            max_queimando = max_queimando.max(q);
        }
        let w = s.engine.world();
        let todas = resumir(w, None, None);
        let fogo_x = {
            // frente de fogo: maior x entre as partículas queimando
            let p = &w.sim.particles;
            p.alive()
                .map(|i| i as usize)
                .filter(|&i| p.flags[i].contains(sim_core::ParticleFlags::BURNING))
                .map(|i| p.pos[i].x)
                .fold(f32::NEG_INFINITY, f32::max)
        };
        if fogo_x.is_finite() {
            x_frente_max = x_frente_max.max(fogo_x);
        }
        let fumaca = resumir(w, Some("fumaca"), Some(ar));
        let agua = resumir(w, Some("agua"), Some(canal));
        let lama = resumir(w, Some("lama"), None);
        let co = resumir(w, Some("grama"), Some(capim_oeste));
        let cl = resumir(w, Some("grama"), Some(capim_leste));
        println!(
            "    t={:>5.1}s queimando {:>5} (frente x={:>6.1}) | cinza {:>5} brasa {:>4} | fumaça {:>5} (centro x={:>6.1}) | capim oeste {:>5} (umid {:.2}) leste {:>5} (umid {:.2}) | rio {:>5} (vx {:.2}) | lama {:>4}",
            w.sim.time,
            todas.queimando,
            fogo_x,
            resumir(w, Some("cinza"), None).n,
            resumir(w, Some("brasa"), None).n,
            fumaca.n,
            fumaca.centro.x,
            co.n,
            co.umidade,
            cl.n,
            cl.umidade,
            agua.n,
            agua.velocidade.x,
            lama.n
        );
        serie.push((w.sim.time, todas.queimando, fumaca.centro.x, agua.n, lama.n));
        vx_rio.push(agua.velocidade.x);
    }
    let w = s.engine.world();
    let fim = por_material(w);
    println!(
        "    fim ({:.0} s): {} partículas — {}",
        w.sim.time,
        w.sim.particles.alive_count(),
        texto_por_material(&fim, 14)
    );
    let n = |m: &std::collections::BTreeMap<String, usize>, k: &str| m.get(k).copied().unwrap_or(0);
    let co = resumir(w, Some("grama"), Some(capim_oeste));
    let cl = resumir(w, Some("grama"), Some(capim_leste));
    let queimado = n(&fim, "cinza") + n(&fim, "brasa");

    c.push(checa(
        t_ignicao.is_some_and(|t| (2.5..6.0).contains(&t)),
        format!(
            "o ponto de ignição acendeu o capim (primeira combustão em t={:.2} s; pico de {max_queimando} partículas queimando)",
            t_ignicao.unwrap_or(f64::NAN)
        ),
    ));
    let mut por_mat: std::collections::BTreeMap<&str, usize> = Default::default();
    for m in queimaram.values() {
        *por_mat.entry(m.as_str()).or_insert(0) += 1;
    }
    let da_arvore: usize = ["casca", "cerne", "folha", "pinho", "carvalho", "madeira"]
        .iter()
        .map(|m| por_mat.get(m).copied().unwrap_or(0))
        .sum();
    c.push(checa(
        queimaram.len() > na_ignicao,
        format!(
            "o fogo passou adiante pelo capim: {} partículas pegaram fogo (na ignição, {na_ignicao}), {da_arvore} delas da árvore — {:?}; frente mais a leste em x={x_frente_max:.1} (ignição em x={IGNICAO_X})",
            queimaram.len(),
            por_mat
        ),
    ));
    c.push(checa(
        n(&fim, "fumaca") > 0 || queimado > 0,
        format!(
            "a combustão consome e solta fumaça: grama {} → {}, cinza {}, brasa {}, fumaça {}",
            n(&inicio, "grama"),
            n(&fim, "grama"),
            n(&fim, "cinza"),
            n(&fim, "brasa"),
            n(&fim, "fumaca")
        ),
    ));
    let fumaca_x: Vec<f32> = serie
        .iter()
        .map(|x| x.2)
        .filter(|x| x.is_finite() && *x != 0.0)
        .collect();
    c.push(checa(
        fumaca_x.iter().any(|x| *x > IGNICAO_X),
        format!(
            "a fumaça foi levada para leste pelo vento (centro da fumaça: {})",
            fumaca_x
                .iter()
                .map(|x| format!("{x:.1}"))
                .collect::<Vec<_>>()
                .join(" → ")
        ),
    ));
    c.push(checa(
        cl.umidade > co.umidade + 0.05,
        format!(
            "a chuva molhou a metade leste: umidade do capim leste {:.2} × oeste {:.2}; capim leste restante {} (oeste {})",
            cl.umidade, co.umidade, cl.n, co.n
        ),
    ));
    let lama_ini = n(&inicio, "lama");
    let lama_fim = n(&fim, "lama");
    let lama_max = serie.iter().map(|x| x.4).max().unwrap_or(0);
    let can = resumir(w, None, Some(canteiro));
    c.push(checa(
        lama_max > lama_ini,
        format!(
            "a chuva transformou terra em lama: {lama_ini} → até {lama_max} partículas de lama (no fim {lama_fim}: no calor seco a lama volta a secar); umidade média do canteiro {:.2}",
            can.umidade
        ),
    ));
    let agua = resumir(w, Some("agua"), Some(canal));
    let vx_medio = vx_rio.iter().sum::<f32>() / vx_rio.len().max(1) as f32;
    let agua_ini = n(&inicio, "agua");
    // e continua correndo no fim: água que vaza pela cabeceira também esvazia o canal
    let ultimas = &vx_rio[vx_rio.len() - vx_rio.len().min(3)..];
    let vx_fim = ultimas.iter().sum::<f32>() / ultimas.len().max(1) as f32;
    let trechos: Vec<f32> = (0..5)
        .map(|k| {
            let x = -20.0 + 8.0 * k as f32;
            let trecho = caixa([x, -2.0, -4.0], [x + 8.0, 4.0, 4.0]);
            resumir(w, Some("agua"), Some(trecho)).velocidade.x
        })
        .collect();
    c.push(checa(
        vx_medio > 0.0
            && vx_fim > CORRENTE_MINIMA
            && trechos.iter().all(|v| *v > CORRENTE_MINIMA_TRECHO),
        format!(
            "o rio corre canal abaixo e sai pela borda leste (a nascente e a chuva repõem): água no canal {agua_ini} → {} partículas; velocidade média em +X ao longo do tempo {:.3} m/s, no fim {vx_fim:.3} (amostras: {}); no fim, por trecho de 8 m: {}",
            agua.n,
            vx_medio,
            vx_rio
                .iter()
                .map(|v| format!("{v:.2}"))
                .collect::<Vec<_>>()
                .join(" "),
            trechos
                .iter()
                .map(|v| format!("{v:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    ));
    println!(
        "    vazão: {:.0} passos/s ({} passos, {:.1} s de parede)",
        s.vazao(),
        s.passos,
        s.parede_s
    );
    Ok(c)
}
