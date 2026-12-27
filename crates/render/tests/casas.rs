//! O que está perto da câmera não some nem muda de aspecto enquanto os níveis de detalhe o guardam, gravam em disco e
//! trazem de volta: a casa inteira, a quebrada, a que tem peça balançando e a árvore que cai.

use glam::Vec3;
use render::{ExtractCache, ExtractOptions, RenderScene, extract_quadro};
use sim_core::{Aabb, Dim, MaterialId, Motor, ParticleFlags};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;
use world::quadro::Publicador;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

struct Pasta(PathBuf);

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gerador(id: &str, tipo: &str, p: Vec<(&str, Value)>) -> SceneEntity {
    let kind = EntityKind::Gerador {
        tipo: tipo.into(),
        params: Value::map_from(p),
    };
    SceneEntity::new(id, kind)
}

fn mundo(pasta: &Pasta, entidades: Vec<SceneEntity>) -> World {
    let mut c: Scene = Scene::new("casas", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-10.0, -1.0, -10.0),
        Vec3::new(210.0, 12.0, 10.0),
    ));
    c.entidades = entidades;
    let mut o = WorldOptions::default();
    o.lod.pasta_regioes = Some(pasta.0.clone());
    o.lod.decidir_a_cada = 1;
    o.lod.politica.active_radius = 12.0;
    o.lod.politica.reduced_radius = 30.0;
    o.lod.politica.load_radius = 45.0;
    o.lod.politica.unload_radius = 60.0;
    let mut w = World::from_scene(c, o).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn casa() -> SceneEntity {
    let p = vec![
        ("montagem", "casa".into()),
        ("material", "madeira".into()),
        ("comprimento", Value::Float(3.0)),
        ("largura", Value::Float(3.0)),
        ("altura", Value::Float(2.4)),
        ("seed", Value::Int(5)),
    ];
    gerador("casa", "construcao", p)
}

struct Cena {
    w: World,
    p: Publicador,
    cache: ExtractCache,
    cena: RenderScene,
}

impl Cena {
    /// `coisa` num chão plano.
    fn nova(pasta: &Pasta, coisa: SceneEntity) -> Self {
        let chao = gerador("chao", "plano", vec![("material", "terra".into())]);
        Self::com(pasta, vec![chao, coisa])
    }

    fn com(pasta: &Pasta, entidades: Vec<SceneEntity>) -> Self {
        Self {
            w: mundo(pasta, entidades),
            p: Publicador::new(),
            cache: ExtractCache::default(),
            cena: RenderScene::default(),
        }
    }

    fn fora(&self, id: &str) -> bool {
        self.p.vitrine().par().atual.fora.contains_key(id)
    }

    /// Partículas do corpo no `Sim` de alguma região reduzida, onde ele perde a forma no desenho.
    fn no_reduzido(&self, id: &str) -> usize {
        let corpo = self.w.entities[id].corpo;
        let l = self.w.lod_extension().expect("níveis");
        l.reduced_regions()
            .map(|(_, r)| {
                let p = &r.sim.particles;
                p.alive().filter(|&i| p.body[i as usize] == corpo).count()
            })
            .sum()
    }

    /// Um passo com o foco em `x`; a câmera fica parada a 8 m da casa. Devolve (peças inteiras, impostores).
    fn quadro(&mut self, x: f32) -> (usize, usize) {
        self.w.lod_set_focus("teste", Vec3::new(x, 1.0, 0.0));
        self.w.step();
        self.p.publicar(&self.w, Default::default(), None);
        let opts = ExtractOptions {
            camera_position: Some(Vec3::new(0.0, 2.0, 8.0)),
            esperar: false,
            ..ExtractOptions::default()
        };
        self.cena = extract_quadro(&self.p.vitrine().par(), &opts, &mut self.cache);
        std::thread::sleep(Duration::from_millis(4));
        let s = self.cache.mesh_stats();
        (s.pieces, s.outside_impostors)
    }
}

/// Joga para cima as partículas `quais`.
fn jogar(w: &mut World, quais: &[u32]) {
    for &i in quais {
        if i != u32::MAX && w.sim.particles.is_alive(i) {
            w.sim.particles.vel[i as usize] = Vec3::Y * 3.0;
            w.sim.wake(i);
        }
    }
}

#[test]
fn casa_perto_nunca_perde_detalhe_e_o_que_quebrou_fica_quebrado() {
    let nome = format!("evengia-casas-{}", std::process::id());
    let pasta = Pasta(std::env::temp_dir().join(nome));
    let mut t = Cena::nova(&pasta, casa());
    let mut inteira = 0;
    for _ in 0..200 {
        inteira = t.quadro(0.0).0;
    }
    assert!(inteira > 20, "{inteira} peças");
    let corpo = t.w.entities["casa"].corpo;
    let vivas = |w: &World| {
        let p = &w.sim.particles;
        p.alive().filter(|&i| p.body[i as usize] == corpo).count()
    };
    let antes = vivas(&t.w);
    let mut piores = Vec::new();
    let volta =
        |t: &mut Cena, espero: usize, piores: &mut Vec<String>| {
            let mut disco = false;
            // vai a 150 m, espera, volta, e de novo por perto da borda da área ativa
            let ida = (0..=75).map(|k| 2.0 * k as f32);
            let caminho = ida
                .clone()
                .chain(std::iter::repeat_n(150.0, 60))
                .chain(ida.rev())
                .chain((0..120).map(|k| 14.0 + 12.0 * (k as f32 * 0.3).sin()))
                .chain(std::iter::repeat_n(0.0, 60));
            for (k, x) in caminho.enumerate() {
                let (n, grossas) = t.quadro(x);
                let guardada = t.p.vitrine().par().atual.fora.get("casa").cloned();
                disco |= format!("{guardada:?}").contains("em_disco: true");
                if n != espero || grossas > 0 {
                    piores.push(format!(
                    "quadro {k}, foco em {x:.0} m: {n} de {espero} peças, {grossas} impostores, {}",
                    if guardada.is_some() { "fora do Sim" } else { "no Sim" }
                ));
                }
            }
            assert!(disco, "a região não foi para o disco");
        };
    volta(&mut t, inteira, &mut piores);
    println!(
        "inteira: {} quadros errados {:?}",
        piores.len(),
        piores.first()
    );
    assert_eq!(vivas(&t.w), antes, "a casa voltou com outra quantidade");

    // quebra: some com três peças inteiras
    let fora: Vec<u32> = t.w.entity_pieces("casa").expect("peças")[..3]
        .iter()
        .flat_map(|p| p.particulas.clone())
        .filter(|&i| i != u32::MAX)
        .collect();
    t.w.sim.despawn_particles(&fora);
    let mut quebrada = 0;
    // o que ficou sem apoio cai e para
    for _ in 0..400 {
        quebrada = t.quadro(0.0).0;
    }
    assert!(quebrada <= inteira - 3, "{quebrada} de {inteira}");
    println!("{inteira} peças; quebrada, {quebrada}");
    let antes = vivas(&t.w);
    volta(&mut t, quebrada, &mut piores);
    println!(
        "e quebrada: {} quadros errados {:?}",
        piores.len(),
        piores.last()
    );
    assert_eq!(
        vivas(&t.w),
        antes,
        "a casa quebrada voltou com outra quantidade"
    );
    // uma peça que não para: a região espera, desce assim mesmo no fim do prazo, e só ela pode perder a forma
    // (a mais alta da casa, solta das vizinhas e jogada para cima de novo a cada 36 passos)
    let alto = |w: &World, p: &[u32]| {
        let ps = &w.sim.particles;
        p.iter()
            .filter(|&&i| i != u32::MAX && ps.is_alive(i))
            .map(|&i| ps.pos[i as usize].y)
            .fold(f32::MIN, f32::max)
    };
    let mut pecas: Vec<Vec<u32>> = (t.w.entity_pieces("casa").expect("peças").iter())
        .map(|p| p.particulas.clone())
        .collect();
    pecas.sort_by(|a, b| alto(&t.w, b).total_cmp(&alto(&t.w, a)));
    // a primeira, de cima para baixo, que sobe quando empurrada: umas estão encaixadas debaixo de outras
    let mut solta = Vec::new();
    for p in pecas.into_iter().take(12) {
        let c = &t.w.sim.constraints;
        let presas: Vec<usize> = (c.distance.iter().enumerate())
            .filter(|(_, d)| p.contains(&d.a) != p.contains(&d.b))
            .map(|(k, _)| k)
            .collect();
        let grupos = (c.shape.iter())
            .filter(|g| g.particles.iter().any(|i| p.contains(i)))
            .map(|g| g.particles.len())
            .collect::<Vec<_>>();
        t.w.sim.break_distances(&presas);
        let de = alto(&t.w, &p);
        jogar(&mut t.w, &p);
        for _ in 0..8 {
            t.quadro(0.0);
        }
        let subiu = alto(&t.w, &p) - de;
        println!(
            "peça de {} partículas a {de:.2} m, {} ligantes, grupos {grupos:?}: subiu {subiu:.3} m",
            p.len(),
            presas.len()
        );
        if subiu > 0.15 {
            solta = p;
            break;
        }
    }
    assert!(!solta.is_empty(), "nenhuma peça se soltou");
    // a que é jogada derruba outras: no `Sim` nenhuma some sem virar pedaço; fora dele ficam as que saíram inteiras
    let mut saiu_com = 0;
    for k in 0..480 {
        let x = 2.0 * k.min(75) as f32;
        if k % 36 == 0 {
            jogar(&mut t.w, &solta);
        }
        let (n, grossas) = t.quadro(x);
        let no_reduzido = t.no_reduzido("casa");
        let pedacos = t.cache.mesh_stats().broken_pieces;
        let espero = if t.fora("casa") {
            saiu_com
        } else {
            saiu_com = n;
            quebrada.saturating_sub(pedacos)
        };
        if n < espero || grossas > 0 || no_reduzido > 0 {
            piores.push(format!(
                "peça solta, quadro {k}, foco em {x:.0} m: {n} de {espero} peças, {pedacos} em pedaços, {grossas} impostores, \
                 {no_reduzido} partículas no Sim reduzido"
            ));
        }
        if k == 200 {
            assert!(!t.fora("casa"), "não esperou a peça parar");
        }
    }
    assert!(t.fora("casa"), "a peça que não para prendeu a região");
    assert!(
        piores.is_empty(),
        "{} quadros com a casa errada:\n{}",
        piores.len(),
        piores[..piores.len().min(12)].join("\n")
    );
}

/// De longe, sem água nenhuma, o lago é a folha plana da definição. A água que volta já não tem dono: ele aparece por
/// ela, sem a folha por cima.
#[test]
fn lago_que_volta_nao_fica_com_a_folha_por_cima() {
    let pasta = Pasta(std::env::temp_dir().join(format!("evengia-lago-{}", std::process::id())));
    let ponto = |x: f32, z: f32| Value::Vec3(Vec3::new(x, 0.0, z));
    let contorno = [(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)];
    let p = vec![
        ("tipo", "lago".into()),
        (
            "contorno",
            Value::List(contorno.map(|(x, z)| ponto(x, z)).to_vec()),
        ),
        ("espacamento", Value::Float(0.3)),
    ];
    // uma cova de um metro de fundo no chão
    let lado = 21i32;
    let alturas = (0..lado * lado).map(|k| {
        let fora = (k % lado - 10).abs().max((k / lado - 10).abs());
        Value::Float(f64::from((fora as f32 - 4.0).clamp(-1.0, 0.0)))
    });
    let chao = vec![
        ("material", "terra".into()),
        ("nx", Value::Int(lado.into())),
        ("nz", Value::Int(lado.into())),
        ("celula", Value::Float(1.0)),
        ("alturas", Value::List(alturas.collect())),
    ];
    let chao = gerador("chao", "mapa_alturas", chao).at(Vec3::new(-10.0, 0.0, -10.0));
    let lago = gerador("lago", "agua", p).at(Vec3::new(0.0, -0.2, 0.0));
    let mut t = Cena::com(&pasta, vec![chao, lago]);
    for _ in 0..30 {
        t.quadro(0.0);
        assert!(t.cena.surfaces.is_empty(), "a água está ali");
    }
    for _ in 0..200 {
        t.quadro(150.0);
    }
    assert!(!t.cena.surfaces.is_empty(), "de longe, o lago some");
    for _ in 0..300 {
        t.quadro(0.0);
    }
    assert!(t.w.sim.particles.alive_count() > 300, "a água não voltou");
    let sem_dono = t.w.entities["lago"].particulas.is_empty();
    assert!(sem_dono, "a água voltou com dono: o teste não prova nada");
    assert!(t.cena.surfaces.is_empty(), "folha por cima da água");
}

/// Fora do lugar por uns centímetros, como no vento, a árvore vai para longe e volta com as partículas em outra ordem:
/// cada folha continua com cor de folha, sem pegar a da madeira ao lado.
#[test]
fn arvore_que_volta_nao_troca_folha_por_madeira() {
    let nome = format!("evengia-inclinada-{}", std::process::id());
    let pasta = Pasta(std::env::temp_dir().join(nome));
    let p = vec![
        ("especie", "Carvalho".into()),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(1)),
        ("folhas", Value::Bool(true)),
    ];
    let mut t = Cena::nova(&pasta, gerador("arvore", "arvore", p));
    for _ in 0..150 {
        t.quadro(0.0);
    }
    assert!(t.cache.mesh_stats().tree_segments > 0);
    for i in t.w.entities["arvore"].particulas.clone() {
        t.w.sim.particles.pos[i as usize].x += 0.07;
    }
    let ida = (0..=75).map(|k| 2.0 * k as f32);
    let caminho = ida.clone().chain(std::iter::repeat_n(150.0, 60));
    let mut saiu = false;
    for x in caminho.chain(ida.rev()).chain(std::iter::repeat_n(0.0, 60)) {
        t.quadro(x);
        saiu |= t.fora("arvore");
        // madeira pintada com o tom da folha fica vermelha
        let vermelhas = (t.cena.poses.iter())
            .filter(|p| p.cor[0] > 2.5 * p.cor[1])
            .count();
        assert_eq!(vermelhas, 0, "foco em {x} m: folhas com a cor da madeira");
    }
    assert!(saiu && t.cache.mesh_stats().tree_segments > 0);
}

/// Uma árvore cortada tomba enquanto o foco vai a 150 m e volta. Ela não some, não vira partículas de nível reduzido e
/// não aparece em pé de novo.
#[test]
fn arvore_que_cai_continua_arvore_e_caida() {
    let pasta = Pasta(std::env::temp_dir().join(format!("evengia-tomba-{}", std::process::id())));
    let p = vec![
        ("especie", "Pinheiro".into()),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(3)),
    ];
    let mut t = Cena::nova(&pasta, gerador("arvore", "arvore", p));
    // topo da árvore no desenho, e se ela aparece
    let olhar = |t: &Cena| {
        let s = t.cache.mesh_stats();
        let topo = (t.cena.objetos.iter())
            .map(|o| o.limites.max.y)
            .fold(0.0, f32::max);
        (topo, s.tree_segments > 0 || s.outside_full > 0)
    };
    for _ in 0..150 {
        t.quadro(0.0);
    }
    let (em_pe, aparece) = olhar(&t);
    assert!(aparece && em_pe > 2.0, "árvore de {em_pe} m");
    let pe: Vec<u32> = t.w.entities["arvore"].particulas.clone();
    let ps = &t.w.sim.particles;
    let corte: Vec<u32> = (pe.iter().copied())
        .filter(|&i| (0.25..0.45).contains(&ps.pos[i as usize].y))
        .collect();
    assert!(!corte.is_empty());
    t.w.sim.despawn_particles(&corte);
    for i in pe {
        let ps = &mut t.w.sim.particles;
        if ps.is_alive(i) && ps.pos[i as usize].y >= 0.45 {
            ps.vel[i as usize] = Vec3::new(1.2 * ps.pos[i as usize].y, 0.0, 0.0);
            t.w.sim.wake(i);
        }
    }
    let mut ruins = Vec::new();
    let (mut ultimo, mut saiu) = (em_pe, false);
    let ida = (0..=75).map(|k| 2.0 * k as f32);
    let caminho = ida.clone().chain(std::iter::repeat_n(150.0, 480));
    let caminho = caminho.chain(ida.rev()).chain(std::iter::repeat_n(0.0, 60));
    for (k, x) in caminho.enumerate() {
        t.quadro(x);
        let (topo, aparece) = olhar(&t);
        let (fora, reduzidas) = (t.fora("arvore"), t.no_reduzido("arvore"));
        saiu |= fora;
        // no `Sim` ela cai aos poucos; fora dele, fica como estava
        let pulou = (topo - ultimo).abs() > 0.9;
        if !aparece || reduzidas > 0 || pulou {
            ruins.push(format!(
                "quadro {k}, foco em {x:.0} m, fora do Sim {fora}: aparece {aparece}, topo {topo:.1} m (era \
                 {ultimo:.1}), {reduzidas} partículas no Sim reduzido"
            ));
        }
        if !pulou {
            ultimo = topo;
        }
    }
    println!("em pé {em_pe:.1} m, no fim {ultimo:.1} m");
    assert!(saiu, "a árvore não saiu do Sim");
    assert!(
        ultimo < 0.7 * em_pe,
        "a árvore não tombou: {ultimo} de {em_pe} m"
    );
    assert!(
        ruins.is_empty(),
        "{} quadros errados:\n{}",
        ruins.len(),
        ruins[..ruins.len().min(12)].join("\n")
    );
}

/// O estado do fogo num corpo, somado no `Sim` principal e nos das regiões reduzidas.
#[derive(Clone, Copy, Debug, Default)]
struct Queima {
    /// Partículas do corpo que existem.
    vivas: usize,
    /// Em chamas.
    acesas: usize,
    /// Já viraram outro material (carvão, cinza).
    viradas: usize,
    /// Massa do que não está preso ao chão, kg.
    massa: f32,
    /// Peças no desenho.
    pecas: usize,
}

fn queima(w: &World, id: &str, crus: &BTreeSet<MaterialId>) -> Queima {
    let corpo = w.entities[id].corpo;
    let l = w.lod_extension().expect("níveis");
    let sims = std::iter::once(&w.sim).chain(l.reduced_regions().map(|(_, r)| &r.sim));
    let mut q = Queima::default();
    for s in sims {
        let p = &s.particles;
        for k in p.alive().map(|i| i as usize) {
            if p.body[k] != corpo {
                continue;
            }
            q.vivas += 1;
            q.acesas += usize::from(p.flags[k].contains(ParticleFlags::BURNING));
            q.viradas += usize::from(!crus.contains(&p.material[k]));
            if p.inv_mass[k] > 0.0 {
                q.massa += 1.0 / p.inv_mass[k];
            }
        }
    }
    q
}

/// Esquenta o pé de `id`, até `altura`, como uma chama encostada.
fn acender(w: &mut World, id: &str, altura: f32) {
    for i in w.entities[id].particulas.clone() {
        let p = &mut w.sim.particles;
        if p.is_alive(i) && p.pos[i as usize].y < altura {
            p.temperature[i as usize] = 700.0;
            w.sim.wake(i);
        }
    }
}

/// Queima `coisa` com o foco indo a 150 m (ou, sem `longe`, ficando perto) e voltando depois de cada tempo de `s`.
/// Diz como ela estava ao sair e no fim de cada tempo.
fn queimar(coisa: &SceneEntity, altura: f32, longe: bool, s: &[u32]) -> Vec<Queima> {
    let id = coisa.id.as_str();
    let nome = format!("evengia-fogo-{id}-{longe}-{}-{}", s[0], std::process::id());
    let pasta = Pasta(std::env::temp_dir().join(nome));
    let mut t = Cena::nova(&pasta, coisa.clone());
    let andar = |t: &mut Cena, d: f32, passos: u32| {
        for _ in 0..passos {
            t.w.lod_set_focus("teste", Vec3::new(d, 1.0, 0.0));
            t.w.step();
        }
    };
    andar(&mut t, 0.0, 60);
    let crus: BTreeSet<_> = (t.w.entities[id].particulas.iter())
        .map(|&i| t.w.sim.particles.material[i as usize])
        .collect();
    acender(&mut t.w, id, altura);
    andar(&mut t, 0.0, 120);
    let mut r = vec![queima(&t.w, id, &crus)];
    let mut passo = 0;
    for fim in s {
        while passo < fim * 60 {
            passo += 1;
            let d = if longe { (2 * passo).min(150) } else { 0 };
            andar(&mut t, d as f32, 1);
        }
        // a volta: o corpo entra no `Sim` e o desenho o acha
        for _ in 0..90 {
            t.quadro(0.0);
        }
        // com as formas prontas, qualquer que seja o ritmo da máquina
        let opts = ExtractOptions {
            camera_position: Some(Vec3::new(0.0, 2.0, 8.0)),
            esperar: true,
            ..ExtractOptions::default()
        };
        t.cena = extract_quadro(&t.p.vitrine().par(), &opts, &mut t.cache);
        let m = t.cache.mesh_stats();
        let mut q = queima(&t.w, id, &crus);
        q.pecas = m.pieces + m.tree_segments + m.outside_full;
        r.push(q);
    }
    r
}

/// Casa e árvore em chamas: com o jogador longe por 20 e por 120 s, queima o mesmo que com ele perto, e na volta não
/// falta peça no desenho.
#[test]
#[ignore = "são vários minutos de fogo simulado, demais para a integração contínua. Roda em: \
            cargo test --release -p render --test casas -- --ignored --nocapture chamas"]
fn o_que_esta_em_chamas_continua_queimando_longe() {
    let arvore = vec![
        ("especie", "Pinheiro".into()),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(21)),
        ("umidade", Value::Float(0.1)),
    ];
    let mut casa = casa();
    if let EntityKind::Gerador { params, .. } = &mut casa.kind {
        for lado in ["comprimento", "largura", "altura"] {
            (params.set_path(lado, Some(Value::Float(2.0)))).expect("lado");
        }
    }
    let mut ruins = Vec::new();
    for (coisa, altura) in [(gerador("arvore", "arvore", arvore), 3.0), (casa, 0.5)] {
        let perto = queimar(&coisa, altura, false, &[20, 120]);
        let saida = perto[0];
        println!("{}: ao sair {saida:?}", coisa.id);
        for (k, s) in [(1, 20), (2, 120)] {
            let volta = queimar(&coisa, altura, true, &[s])[1];
            let perto = perto[k];
            println!("  {s} s\n    perto {perto:?}\n    longe {volta:?}");
            let igual = |a: usize, b: usize, de: usize| a.abs_diff(b) <= de / 10;
            if !igual(perto.vivas, volta.vivas, saida.vivas)
                || !igual(perto.viradas, volta.viradas, saida.vivas)
                || !igual(perto.pecas, volta.pecas, perto.pecas)
                || (perto.massa - volta.massa).abs() > 0.1 * saida.massa
            {
                ruins.push(format!("{}, {s} s", coisa.id));
            }
        }
    }
    assert!(ruins.is_empty(), "queimou diferente: {ruins:?}");
}
