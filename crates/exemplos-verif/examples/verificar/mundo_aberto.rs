//! Mundo aberto (16 km² do worldgen): abre a cena gerada inteira, mede o custo, deixa os níveis
//! de detalhe agregarem e mandarem para o disco as regiões longe do viajante, cavalga até outro
//! assentamento (streaming: regiões voltam do disco e outras vão) e confere a população agregada
//! dos aldeões e a rotina deles (máquina de estados pela hora do dia).

use super::{Checagem, checa, etapa};
use exemplos_verif::medidas::{Forma, Pegada, de_pe, forma_na_pegada, pegada};
use exemplos_verif::sessao::Sessao;
use glam::{Vec2, Vec3};
use std::path::Path;
use std::time::Instant;
use world::EntityKind;

fn lod(s: &Sessao) -> String {
    let m = s.engine.world().lod_metrics().unwrap_or_default();
    format!(
        "regiões {} ativas/{} reduzidas/{} agregadas/{} em disco (salvas {}, carregadas {}) | população {:?} | corpos absorvidos {}, criados {}",
        m.ativas,
        m.reduzidas,
        m.agregadas,
        m.em_disco,
        m.salvas,
        m.carregadas,
        m.populacao
            .iter()
            .map(|(k, v)| format!("{k} {v:.1}"))
            .collect::<Vec<_>>(),
        m.corpos_absorvidos,
        m.individuos_criados
    )
}

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("mundo aberto: abrir a cena gerada inteira");
    let t0 = Instant::now();
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    let abrir = t0.elapsed().as_secs_f64();
    let (n_ent, n_part, n_col) = {
        let w = s.engine.world();
        (
            w.scene.entidades.len(),
            w.sim.particles.alive_count(),
            w.sim.colliders.len(),
        )
    };
    println!(
        "    aberto em {abrir:.1} s: {n_ent} entidades na cena, {n_part} partículas, {n_col} colisores"
    );
    // Assentamento de destino: o marcador de vila/cidade mais longe do viajante.
    let inicio = s.pos("viajante").unwrap_or(Vec3::ZERO);
    let destino = s
        .engine
        .scene()
        .entidades
        .iter()
        .filter(|e| matches!(&e.kind, EntityKind::Marcador { tipo, .. } if tipo == "vila" || tipo == "cidade"))
        .map(|e| (e.nome.clone(), e.transform.translation))
        .max_by(|a, b| {
            a.1.distance(inicio)
                .partial_cmp(&b.1.distance(inicio))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .ok_or_else(|| anyhow::anyhow!("sem assentamentos na cena"))?;
    println!(
        "    viajante em ({:.0}, {:.0}); destino: {} em ({:.0}, {:.0}), a {:.0} m",
        inicio.x,
        inicio.z,
        destino.0,
        destino.1.x,
        destino.1.z,
        Vec2::new(destino.1.x - inicio.x, destino.1.z - inicio.z).length()
    );
    // Construções perto do viajante (casas, mercado, acampamento, pontes das regiões ativas):
    // a pegada de cada uma é tirada logo ao abrir e medida depois pelo espaço (as listas de
    // partículas das entidades são refeitas pelos níveis de detalhe).
    let pegadas: Vec<(String, Pegada)> = {
        let w = s.engine.world();
        w.scene
            .entidades
            .iter()
            .filter(|e| {
                let id = e.id.as_str();
                (id.contains("casa")
                    || id.contains("mercado")
                    || id.contains("acampamento")
                    || id.contains("ponte"))
                    && w.entity_position(id)
                        .is_some_and(|q| Vec2::new(q.x - inicio.x, q.z - inicio.z).length() < 60.0)
            })
            .filter_map(|e| pegada(w, &e.id, 0.5, 2.0).map(|p| (e.id.clone(), p)))
            .collect()
    };
    let antes: Vec<Forma> = pegadas
        .iter()
        .map(|(_, p)| forma_na_pegada(s.engine.world(), p))
        .collect();
    const PASSOS: usize = 6;
    for k in 1..=PASSOS {
        let t = Instant::now();
        s.passos(1);
        println!(
            "    passo {k}: {:.1} s de parede, {} partículas vivas",
            t.elapsed().as_secs_f64(),
            s.engine.world().sim.particles.alive_count()
        );
    }
    let mut todas_de_pe = !pegadas.is_empty();
    for ((id, pg), a) in pegadas.iter().zip(&antes) {
        let d = forma_na_pegada(s.engine.world(), pg);
        let ok = de_pe(*a, d, 0.25);
        todas_de_pe &= ok;
        println!(
            "    {id}: {} → {} partículas, topo {:.2} → {:.2} m, média {:.2} → {:.2} m{}",
            a.n,
            d.n,
            a.y_topo,
            d.y_topo,
            a.y_medio,
            d.y_medio,
            if ok { "" } else { "  <- mexeu" }
        );
    }
    c.push(checa(
        todas_de_pe,
        format!(
            "as {} construções a menos de 60 m do viajante ficaram de pé nos primeiros {PASSOS} passos ({:.2} s simulados)",
            pegadas.len(),
            PASSOS as f32 * s.engine.world().sim.config.dt
        ),
    ));
    println!("    depois de {PASSOS} passos: {}", lod(&s));
    let m0 = s.engine.world().lod_metrics().unwrap_or_default();
    c.push(checa(
        m0.agregadas + m0.em_disco > 0 && m0.ativas > 0,
        format!(
            "níveis de detalhe: perto do viajante ativo, longe agregado/em disco ({} ativas, {} reduzidas, {} agregadas, {} em disco)",
            m0.ativas, m0.reduzidas, m0.agregadas, m0.em_disco
        ),
    ));

    // Streaming: o viajante anda 150 m na direção do destino (comando `api.mover`, o mesmo do
    // efeito `Mover`) e o mundo dá alguns passos: regiões em volta do novo ponto voltam do disco
    // e as de trás vão. (A viagem inteira, 2,7 km, custaria milhares de passos com o mundo todo
    // na memória; para a verificação basta um trecho.)
    etapa("um trecho da viagem (streaming de regiões)");
    let dir = Vec2::new(destino.1.x - inicio.x, destino.1.z - inicio.z).normalize_or_zero();
    let alvo = inicio + Vec3::new(dir.x, 0.0, dir.y) * 150.0;
    let t = sim_core::Transform::from_translation(alvo);
    s.engine
        .apply_input(api::ext::comando_mover("viajante", &t))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    s.passos(4);
    let p = s.pos("viajante").unwrap_or(Vec3::ZERO);
    let m = s.engine.world().lod_metrics().unwrap_or_default();
    println!(
        "    viajante em ({:.0}, {:.0}) — {} — {:.2} passos/s",
        p.x,
        p.z,
        lod(&s),
        s.vazao()
    );
    c.push(checa(
        m.carregadas > m0.carregadas || m.salvas > m0.salvas,
        format!(
            "streaming: regiões gravadas no disco {} → {}, carregadas de volta {} → {} ({} em disco agora)",
            m0.salvas, m.salvas, m0.carregadas, m.carregadas, m.em_disco
        ),
    ));
    println!(
        "    objetivo de viagem: {} ({})",
        s.objetivos(),
        s.resultado()
    );
    // Rotina dos aldeões pela hora: o relógio vai para as 19h30 (comando `api.hora`, o mesmo do
    // painel de ambiente do editor) e o ciclo de dia os recolhe.
    let na_rua = s.num("count_alive('aldeao')");
    s.engine
        .apply_input(api::ext::comando_hora(19.5))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    s.passos(3);
    let de_noite = s.num("count_alive('aldeao')");
    c.push(checa(
        na_rua > 0.0 && de_noite == 0.0 && s.n("day.sunset") > 0,
        format!(
            "rotina dos aldeões pela hora do dia (agora {}): {na_rua:.0} na rua de dia, {de_noite:.0} à noite",
            s.engine.world().clock.label()
        ),
    ));
    println!(
        "    vazão média: {:.0} passos/s ({} passos em {:.0} s de parede)",
        s.vazao(),
        s.passos,
        s.parede_s
    );
    Ok(c)
}
