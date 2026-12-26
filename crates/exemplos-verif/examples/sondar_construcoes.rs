//! Sonda das construções de um projeto: abre a cena inicial sem janela e mostra, para as
//! entidades cujo id contém o filtro, as partículas (quantas, caixa, centro, corpos, velocidade
//! máxima) logo ao abrir e depois de cada passo, com o tempo de parede de cada passo e os níveis
//! de detalhe. Para cada entidade, mostra também o chão embaixo dela pelo terreno (só o mapa de
//! alturas que cobre o ponto) e o "chão" que os mapas dariam se a borda de cada um valesse fora
//! da grade (o defeito de terrenos em ladrilhos: a borda de um ladrilho longe vira chão em
//! toda parte).
//!
//! No fim, o custo médio de cada fase do passo (depois dos passos de aquecimento, se dados).
//!
//! ```text
//! cargo run -p exemplos-verif --release --example sondar_construcoes -- <projeto> <filtro> [passos=2] [aquecimento=0] [mover:<id>[:<dx>:<dz>]]
//! ```

use exemplos_verif::{copiar_projeto, pasta_exemplos, pasta_trabalho};
use glam::Vec3;
use sim_core::Collider;
use sim_lod::TerrainHeight;
use std::collections::BTreeSet;
use std::time::Instant;
use world::ext::lod::ColliderTerrain;
use world::{SceneGame, World, WorldExtension};

fn mostrar<G: SceneGame>(w: &World<G>, ids: &[String]) {
    let p = &w.sim.particles;
    let altas = p.alive().filter(|&i| p.pos[i as usize].y > 200.0).count();
    let m = w.lod_metrics().unwrap_or_default();
    println!(
        "  {} partículas vivas ({} acima de 200 m) | regiões {} ativas/{} reduzidas/{} agregadas/{} em disco, {} partículas reduzidas, {} entidades adormecidas",
        p.alive_count(),
        altas,
        m.ativas,
        m.reduzidas,
        m.agregadas,
        m.em_disco,
        m.particulas_reduzidas,
        w.lod_extension().map_or(0, |l| l.dormant_entities().len())
    );
    if altas > 0 {
        // de quem são as partículas altas (material, corpo, entidade)
        let mut por: std::collections::BTreeMap<(String, u32), (usize, f32, f32)> =
            std::collections::BTreeMap::new();
        for i in p.alive().filter(|&i| p.pos[i as usize].y > 200.0) {
            let k = i as usize;
            let e = por
                .entry((w.materiais.name(p.material[k]).to_string(), p.body[k].0))
                .or_insert((0, f32::MAX, 0.0));
            e.0 += 1;
            e.1 = e.1.min(p.pos[k].y);
            e.2 = e.2.max(p.vel[k].length());
        }
        for ((mat, corpo), (n, y, v)) in por {
            let dono = w
                .entities
                .values()
                .find(|e| corpo != 0 && e.corpo.0 == corpo)
                .map_or("-".to_string(), |e| e.id.clone());
            println!("    altas: {n} de {mat}, corpo {corpo} ({dono}), y ≥ {y:.1}, vel ≤ {v:.1}");
        }
    }
    for id in ids {
        let (mut n, mut soma, mut lo, mut hi, mut vmax) = (
            0usize,
            Vec3::ZERO,
            Vec3::splat(f32::MAX),
            Vec3::splat(f32::MIN),
            0.0f32,
        );
        let mut corpos = BTreeSet::new();
        for i in w.entity_particles(id) {
            if !p.is_alive(i) {
                continue;
            }
            let i = i as usize;
            n += 1;
            soma += p.pos[i];
            lo = lo.min(p.pos[i]);
            hi = hi.max(p.pos[i]);
            vmax = vmax.max(p.vel[i].length());
            corpos.insert(p.body[i]);
        }
        if n == 0 {
            println!("  {id}: sem partículas no Sim principal");
            continue;
        }
        let c = soma / n as f32;
        println!(
            "  {id}: {n} partículas, {} corpos, centro ({:.1}, {:.2}, {:.1}), caixa y {:.2}..{:.2}, x {:.1}..{:.1}, vel máx {:.2} m/s",
            corpos.len(),
            c.x,
            c.y,
            c.z,
            lo.y,
            hi.y,
            lo.x,
            hi.x,
            vmax
        );
    }
}

/// Move a entidade `desloc` (x, z) pelo comando `api.mover` (o mesmo do efeito `Mover` e da
/// API), com a altura do centro de massa atual, e mostra onde ela fica (um corpo `no_chao` deve
/// continuar no chão, não voar) e o tempo dos passos seguintes.
fn mover(
    s: &mut exemplos_verif::sessao::Sessao,
    id: &str,
    desloc: (f32, f32),
) -> anyhow::Result<()> {
    let Some(antes) = s.pos(id) else {
        println!("mover: '{id}' não existe");
        return Ok(());
    };
    let w = s.engine.world();
    let chao_antes = ColliderTerrain::from_sim(&w.sim).height_at(antes.x, antes.z);
    let viva = w.live_pose(id).map(|t| t.translation);
    println!(
        "mover '{id}': centro ({:.2}, {:.2}, {:.2}), chão {:.2}, pose viva {:?}, transformação guardada {:?}",
        antes.x,
        antes.y,
        antes.z,
        chao_antes,
        viva,
        w.entity(id).map(|e| e.transform.translation)
    );
    let alvo = antes + Vec3::new(desloc.0, 0.0, desloc.1);
    let t = sim_core::Transform::from_translation(alvo);
    s.engine
        .apply_input(api::ext::comando_mover(id, &t))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    for k in [1usize, 30] {
        let t = Instant::now();
        let n = if k == 1 { 1 } else { 29 };
        s.passos(n);
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let w = s.engine.world();
        let m = w.lod_metrics().unwrap_or_default();
        println!(
            "  {ms:.0} ms/passo; {} partículas, regiões {} ativas/{} reduzidas/{} agregadas/{} em disco",
            w.sim.particles.alive_count(),
            m.ativas,
            m.reduzidas,
            m.agregadas,
            m.em_disco
        );
        if let Some(q) = w.entity_position(id) {
            println!(
                "  depois de {k} passo(s): centro ({:.2}, {:.2}, {:.2}), chão {:.2}, altura sobre o chão {:.2} (antes {:.2})",
                q.x,
                q.y,
                q.z,
                ColliderTerrain::from_sim(&w.sim).height_at(q.x, q.z),
                q.y - ColliderTerrain::from_sim(&w.sim).height_at(q.x, q.z),
                antes.y - chao_antes
            );
        }
    }
    Ok(())
}

/// As entidades com mais partículas no `Sim` principal.
fn maiores<G: SceneGame>(w: &World<G>) {
    let mut v: Vec<(usize, &String)> = w
        .entities
        .iter()
        .filter(|(_, e)| !e.particulas.is_empty())
        .map(|(id, e)| (e.particulas.len(), id))
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    let lista: Vec<String> = v
        .iter()
        .take(10)
        .map(|(n, id)| format!("{id} {n}"))
        .collect();
    println!("  com mais partículas: {}", lista.join(", "));
}

/// Chão embaixo de cada entidade: pelo terreno de verdade e pela borda estendida dos mapas.
fn chao<G: SceneGame>(w: &World<G>, ids: &[String]) {
    let terreno = ColliderTerrain::from_sim(&w.sim);
    let mapas: Vec<&sim_core::Heightfield> = w
        .sim
        .colliders
        .iter()
        .filter_map(|c| match &c.shape {
            Collider::Heightfield(h) => Some(h),
            _ => None,
        })
        .collect();
    println!("  {} mapas de alturas no Sim", mapas.len());
    for id in ids {
        let Some(q) = w.entity_position(id) else {
            continue;
        };
        let estendido = mapas
            .iter()
            .map(|h| h.height_at(q.x, q.z))
            .fold(f32::NEG_INFINITY, f32::max);
        println!(
            "  {id}: em ({:.1}, {:.1}): chão do terreno {:.2} m; maior borda estendida dos mapas {:.2} m; ground_height {:?}",
            q.x,
            q.z,
            terreno.height_at(q.x, q.z),
            estendido,
            w.ground_height(q.x, q.z)
        );
    }
}

/// Liga a medição do custo por fase do passo ao montar o mundo e zera a medição depois de
/// `aquecimento` passos (para o perfil mostrar o regime, sem as primeiras trocas de nível).
struct Perfil {
    aquecimento: u64,
    passos: u64,
}

impl<G: SceneGame> WorldExtension<G> for Perfil {
    fn name(&self) -> &str {
        ""
    }

    fn on_build(&mut self, world: &mut World<G>) -> world::WorldResult<()> {
        world.set_profiling(true);
        Ok(())
    }

    fn on_events(&mut self, world: &mut World<G>, _eventos: &[world::WorldEvent]) {
        self.passos += 1;
        if self.aquecimento > 0 && self.passos == self.aquecimento {
            world.reset_profile();
        }
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let projeto = args
        .first()
        .cloned()
        .unwrap_or_else(|| "mundo-aberto".into());
    let filtro = args.get(1).cloned().unwrap_or_else(|| "casa_000".into());
    let passos: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(2);
    let aquecimento: u64 = args.get(3).and_then(|a| a.parse().ok()).unwrap_or(0);
    let pasta = pasta_trabalho(&format!("sonda-{projeto}"));
    copiar_projeto(&pasta_exemplos().join(&projeto), &pasta)?;
    let t0 = Instant::now();
    let mut s = exemplos_verif::sessao::Sessao::abrir_com(
        &pasta,
        None,
        vec![Box::new(Perfil {
            aquecimento,
            passos: 0,
        })],
    )?;
    s.imprimir = false;
    let abrir = t0.elapsed().as_secs_f64();
    let ids: Vec<String> = s
        .engine
        .world()
        .entities
        .keys()
        .filter(|id| id.contains(&filtro) && !id.contains('/'))
        .cloned()
        .collect();
    println!("ao abrir ({abrir:.1} s):");
    mostrar(s.engine.world(), &ids);
    chao(s.engine.world(), &ids);
    maiores(s.engine.world());
    for k in 1..=passos {
        let t = Instant::now();
        s.passos(1);
        println!("depois do passo {k} ({:.3} s):", t.elapsed().as_secs_f64());
        // as entidades no primeiro passo e no último; nos outros, só o resumo
        let detalhe = if k == 1 || k == passos { &ids[..] } else { &[] };
        mostrar(s.engine.world(), detalhe);
    }
    maiores(s.engine.world());
    // mover:<id>[:<dx>:<dz>] (padrão: 6 m em +X)
    if let Some(m) = args.get(4).and_then(|a| a.strip_prefix("mover:")) {
        let partes: Vec<&str> = m.split(':').collect();
        let num = |k: usize, p: f32| partes.get(k).and_then(|v| v.parse().ok()).unwrap_or(p);
        mover(&mut s, partes[0], (num(1, 6.0), num(2, 0.0)))?;
    }
    if let Some(p) = s.engine.world().profile() {
        println!(
            "custo por fase (média dos {passos} passos):\n{}",
            p.report()
        );
    }
    Ok(())
}
