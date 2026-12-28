//! Níveis de detalhe com trabalho em tarefas: mesmo mundo com threads diferentes, e snapshot no
//! meio de leituras e gerações.

mod comum;

use comum::{Pasta, bloco, mundo};
use glam::Vec3;
use sim_core::{Aabb, Dim, Motor, ParticleFlags};
use world::{EntityKind, Scene, Value, World, WorldOptions};

/// Blocos espalhados num corredor de 200 m, com regiões pequenas: o foco que anda provoca subidas,
/// descidas, disco e construção.
fn corredor() -> Scene {
    let mut c = comum::cena();
    c.nome = "corredor".into();
    c.dim = Dim::D3;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-10.0, -1.0, -10.0),
        Vec3::new(210.0, 12.0, 10.0),
    ));
    for k in 0..12 {
        c.entidades
            .push(bloco(&format!("b{k:02}"), "terra", 0.8).at(Vec3::new(
                16.0 * k as f32,
                1.0,
                0.0,
            )));
    }
    c
}

fn opcoes(pasta: Option<&Pasta>) -> WorldOptions {
    let mut o = WorldOptions::default();
    o.lod.pasta_regioes = pasta.map(|p| p.caminho().to_path_buf());
    o.lod.decidir_a_cada = 3;
    o.lod.politica.active_radius = 12.0;
    o.lod.politica.reduced_radius = 30.0;
    o.lod.politica.load_radius = 45.0;
    o.lod.politica.unload_radius = 60.0;
    o
}

fn montar(pasta: Option<&Pasta>) -> World {
    let mut w = World::from_scene(corredor(), opcoes(pasta)).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

/// O foco vai até o fim do corredor e volta.
fn andar(w: &mut World, passos: std::ops::Range<u64>) -> Vec<u64> {
    passos
        .map(|p| {
            let x = if p < 100 { 2 * p } else { 400 - 2 * p.min(200) } as f32;
            w.lod_set_focus("teste", Vec3::new(x, 1.0, 0.0));
            w.step();
            w.state_hash()
        })
        .collect()
}

#[test]
fn numero_de_threads_e_disco_nao_mudam_o_mundo() {
    let correr = |threads: usize, pasta: Option<&Pasta>| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool")
            .install(|| andar(&mut montar(pasta), 0..200))
    };
    let pasta = Pasta::nova("niveis");
    let um = correr(1, None);
    assert_eq!(um, correr(6, None));
    assert_eq!(um, correr(3, Some(&pasta)));
}

#[test]
fn tarefas_lentas_nao_mudam_o_mundo() {
    let rapido = andar(&mut montar(None), 0..120);
    // as threads de tarefas ocupadas: quem precisa do resultado calcula ou espera
    let ocupadas: Vec<_> = (0..40)
        .map(|_| world::Tarefa::nova(|| std::thread::sleep(std::time::Duration::from_millis(50))))
        .collect();
    let lento = andar(&mut montar(None), 0..120);
    assert_eq!(rapido, lento);
    drop(ocupadas);
}

#[test]
fn snapshot_no_meio_de_tarefas_continua_igual() {
    let mut w = montar(None);
    andar(&mut w, 0..70);
    for corte in 70..90 {
        let s = w.snapshot("corte").expect("snapshot");
        let mut outro = montar(None);
        outro.restore(&s).expect("restaurar");
        assert_eq!(outro.state_hash(), w.state_hash(), "passo {corte}");
        let a = andar(&mut outro, corte..corte + 12);
        let b = andar(&mut w, corte..corte + 1);
        assert_eq!(a[0], b[0], "passo {corte}");
    }
}

fn com_agua() -> World {
    com_agua_em(15.0)
}

/// Um tanque de água de 1,8 m de lado em volta de `x`.
fn com_agua_em(x: f32) -> World {
    let mut c = corredor();
    c.entidades.retain(|e| e.id == "chao");
    c.entidades
        .push(bloco("agua", "agua", 1.6).at(Vec3::new(x, 1.0, 0.0)));
    let mut w = World::from_scene(c, opcoes(None)).expect("mundo");
    // um tanque, para a água ficar funda
    for (normal, offset) in [
        (Vec3::X, x - 0.9),
        (Vec3::NEG_X, -x - 0.9),
        (Vec3::Z, -0.9),
        (Vec3::NEG_Z, -0.9),
    ] {
        w.sim.colliders.push(sim_core::StaticCollider {
            shape: sim_core::Collider::Plane { normal, offset },
            material: sim_core::MaterialId::UNKNOWN,
        });
    }
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn ficar(w: &mut World, x: f32, passos: u32) {
    for _ in 0..passos {
        w.lod_set_focus("teste", Vec3::new(x, 1.0, 0.0));
        w.step();
    }
}

/// A água assentada e, depois, a região dela no nível reduzido.
fn agua_longe() -> World {
    let mut w = com_agua();
    ficar(&mut w, 16.0, 600);
    ficar(&mut w, 60.0, 60);
    w
}

/// Save da versão 4 dos níveis de detalhe, que não tinha as posições originais: abre, continua e a água
/// volta com a mesma massa.
#[test]
fn save_sem_as_posicoes_originais_ainda_abre() {
    let w = agua_longe();
    let mut s = w.snapshot("antigo").expect("snapshot");
    let originais: std::collections::BTreeMap<_, _> = w
        .lod_extension()
        .expect("níveis")
        .reduced_regions()
        .map(|(c, r)| (c, r.originais.clone()))
        .collect();
    assert!(originais.values().any(|o| !o.is_empty()));
    // a versão 5 é a 7 sem o que vem depois das originais (voltas, avanço e regiões que esperam), e a 4 é a 5 sem elas
    let blob = s.dados.extensoes.get_mut("lod").expect("blob dos níveis");
    let fim = postcard::to_allocvec(&originais).expect("originais");
    let onde = blob.windows(fim.len()).rposition(|x| x == fim);
    let onde = onde.expect("originais no blob");
    assert!(blob[0] == 7);
    // a 6 não tem só o último item, aqui um mapa vazio (um byte)
    let mut da_6 = s.clone();
    let b = da_6
        .dados
        .extensoes
        .get_mut("lod")
        .expect("blob dos níveis");
    assert_eq!(b.pop(), Some(0));
    b[0] = 6;
    com_agua().restore(&da_6).expect("restaurar a versão 6");
    let blob = s.dados.extensoes.get_mut("lod").expect("blob dos níveis");
    blob.truncate(onde + fim.len());
    blob[0] = 5;
    let mut da_5 = com_agua();
    da_5.restore(&s).expect("restaurar a versão 5");
    let l = da_5.lod_extension().expect("níveis");
    let lidas = l.reduced_regions().map(|(c, r)| (c, r.originais.clone()));
    assert_eq!(
        lidas.collect::<std::collections::BTreeMap<_, _>>(),
        originais
    );
    let blob = s.dados.extensoes.get_mut("lod").expect("blob dos níveis");
    blob.truncate(blob.len() - fim.len());
    blob[0] = 4;
    let mut outro = com_agua();
    let avisos = outro.restore(&s).expect("restaurar");
    println!("{avisos:?}");
    let l = outro.lod_extension().expect("níveis");
    let fundidas: usize = l.reduced_regions().map(|(_, r)| r.merged.len()).sum();
    assert!(fundidas > 50, "{fundidas} fundidas");
    assert!(l.reduced_regions().all(|(_, r)| r.originais.is_empty()));
    ficar(&mut outro, 16.0, 60);
    let l = outro.lod_extension().expect("níveis");
    assert!(l.reduced_regions().all(|(_, r)| r.merged.is_empty()));
    let massa = |w: &World| -> f64 {
        let p = &w.sim.particles;
        p.alive()
            .map(|i| 1.0 / f64::from(p.inv_mass[i as usize]))
            .sum()
    };
    let mut novo = w;
    ficar(&mut novo, 16.0, 60);
    let (a, b) = (massa(&outro), massa(&novo));
    assert!(
        (a - b).abs() < b * 1e-4,
        "{a} kg do save antigo, {b} do novo"
    );
}

/// Save feito com a região no nível reduzido: ao voltar, cada partícula cai onde cairia sem ele.
#[test]
fn save_com_a_regiao_reduzida_volta_igual() {
    let mut w = agua_longe();
    let l = w.lod_extension().expect("níveis");
    let (mut fundidas, mut guardadas) = (0, 0);
    for (_, r) in l.reduced_regions() {
        fundidas += r.originais.len();
        guardadas += r.originais.values().map(|o| o.cada.len()).sum::<usize>();
    }
    assert!(
        fundidas > 50,
        "{fundidas} fundidas; {} no mundo; níveis {:?}",
        w.sim.particles.alive_count(),
        w.lod_metrics()
    );
    let s = w
        .snapshot("longe")
        .expect("snapshot")
        .to_bytes()
        .expect("bytes");
    println!(
        "{fundidas} fundidas guardam {guardadas} originais: {} bytes na memória; save de {} bytes",
        fundidas * size_of::<sim_lod::Originais>() + guardadas * size_of::<sim_lod::Original>(),
        s.len()
    );
    let mut outro = com_agua();
    let s = world::Snapshot::from_bytes(&s).expect("ler");
    outro.restore(&s).expect("restaurar");
    assert_eq!(outro.state_hash(), w.state_hash());
    for passo in 0..60 {
        ficar(&mut w, 16.0, 1);
        ficar(&mut outro, 16.0, 1);
        assert_eq!(outro.state_hash(), w.state_hash(), "passo {passo}");
    }
    let vivas = w.sim.particles.alive_count();
    assert!(
        vivas >= guardadas,
        "{vivas} de volta, {guardadas} guardadas"
    );
}

/// Material solto ainda a caminho do mundo.
fn voltando(w: &World) -> usize {
    let l = w.lod_extension().expect("níveis");
    l.regioes_voltando().count()
}

/// A volta corre fora do passo e o mundo é o mesmo com 1 e 7 threads e com as tarefas atrasadas.
#[test]
fn volta_da_agua_igual_com_1_e_7_threads() {
    let correr = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        pool.expect("pool").install(|| {
            let mut w = agua_longe();
            let mut no_meio = 0;
            let passos: Vec<u64> = (0..60)
                .map(|_| {
                    ficar(&mut w, 16.0, 1);
                    no_meio += usize::from(voltando(&w) > 0);
                    w.state_hash()
                })
                .collect();
            assert!(no_meio >= 8 && voltando(&w) == 0, "{no_meio} passos");
            passos
        })
    };
    let um = correr(1);
    assert_eq!(um, correr(7));
    let ocupadas: Vec<_> = (0..12)
        .map(|_| world::Tarefa::nova(|| std::thread::sleep(std::time::Duration::from_millis(300))))
        .collect();
    assert_eq!(um, correr(7));
    drop(ocupadas);
}

/// Save em cada passo da volta: reabre no mesmo estado e segue igual até depois de a água entrar.
#[test]
fn save_no_meio_da_volta_continua_igual() {
    let mut w = agua_longe();
    let mut saves = Vec::new();
    let mut certos = Vec::new();
    for passo in 0..50 {
        ficar(&mut w, 16.0, 1);
        certos.push(w.state_hash());
        if voltando(&w) > 0 {
            let s = w.snapshot("meio").expect("snapshot").to_bytes();
            saves.push((passo, s.expect("bytes")));
        }
    }
    assert!(saves.len() >= 8, "{} saves no meio", saves.len());
    for (passo, s) in saves.iter().step_by(3) {
        let mut outro = com_agua();
        let s = world::Snapshot::from_bytes(s).expect("ler");
        outro.restore(&s).expect("restaurar");
        assert_eq!(outro.state_hash(), certos[*passo], "ao abrir, {passo}");
        for (k, certo) in certos.iter().enumerate().skip(passo + 1) {
            ficar(&mut outro, 16.0, 1);
            assert_eq!(outro.state_hash(), *certo, "save do passo {passo}, no {k}");
        }
    }
}

/// Água em cima da divisa de duas regiões (x = 10): longe, uma metade segura a outra, e nenhuma escorre para o
/// lugar da vizinha. Igual com 1 e 7 threads e com um save no meio de um avanço delas.
#[test]
fn agua_na_divisa_nao_se_atravessa() {
    // de lado, à mesma distância das duas regiões: as duas ficam no nível reduzido
    let longe = |w: &mut World, passos: u32| {
        for _ in 0..passos {
            w.lod_set_focus("teste", Vec3::new(10.0, 1.0, 35.0));
            w.step();
        }
    };
    let lados = |w: &World| {
        let l = w.lod_extension().expect("níveis");
        let mut m = [0.0f64; 2];
        for (_, r) in l.reduced_regions() {
            let p = &r.sim.particles;
            for i in p.alive().map(|i| i as usize) {
                m[usize::from(p.pos[i].x > 10.0)] += 1.0 / f64::from(p.inv_mass[i]);
            }
        }
        m
    };
    let correr = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        pool.expect("pool").install(|| {
            let mut w = com_agua_em(10.0);
            ficar(&mut w, 10.0, 60);
            // acordada, para não ficar no lugar só por dormir
            w.sim.acordar_tudo();
            for v in &mut w.sim.particles.vel {
                v.z += 0.4;
            }
            longe(&mut w, 2);
            let antes = lados(&w);
            assert!(antes[0] > 0.0 && antes[1] > 0.0, "{antes:?}");
            let mut hashes = Vec::new();
            for passo in 0..240 {
                longe(&mut w, 1);
                if passo == 121 {
                    let s = w.snapshot("divisa").expect("snapshot");
                    let mut outro = com_agua_em(10.0);
                    outro.restore(&s).expect("restaurar");
                    assert_eq!(outro.state_hash(), w.state_hash());
                    for _ in 0..12 {
                        longe(&mut w, 1);
                        longe(&mut outro, 1);
                        assert_eq!(outro.state_hash(), w.state_hash());
                    }
                }
                hashes.push(w.state_hash());
                let m = lados(&w);
                let total = antes[0] + antes[1];
                assert!((m[0] + m[1] - total).abs() < total * 1e-4);
                assert!(
                    (m[0] - antes[0]).abs() < 0.15 * total,
                    "passo {passo}: {antes:?} -> {m:?}"
                );
            }
            // cada partícula está na região dona do lugar dela
            let l = w.lod_extension().expect("níveis");
            let g = l.grid().expect("grade");
            for (c, r) in l.reduced_regions() {
                let p = &r.sim.particles;
                let fora = (p.alive()).filter(|&i| g.coord_of(p.pos[i as usize]) != c);
                assert!(fora.count() * 20 <= p.alive_count(), "{c}");
            }
            hashes
        })
    };
    assert_eq!(correr(1), correr(7));
}

/// Quem vai embora no meio da volta leva a água toda.
#[test]
fn sair_no_meio_da_volta_guarda_a_massa() {
    let mut w = agua_longe();
    let massa = |w: &World| -> f64 {
        let de = |p: &sim_core::Particles| -> f64 {
            (p.alive().map(|i| 1.0 / f64::from(p.inv_mass[i as usize]))).sum()
        };
        let l = w.lod_extension().expect("níveis");
        let fora = l.reduced_regions().chain(l.regioes_voltando());
        de(&w.sim.particles) + fora.map(|(_, r)| de(&r.sim.particles)).sum::<f64>()
    };
    let m = massa(&w);
    ficar(&mut w, 16.0, 3);
    assert!(voltando(&w) > 0);
    assert!((massa(&w) - m).abs() < m * 1e-4);
    ficar(&mut w, 60.0, 30);
    assert_eq!(voltando(&w), 0);
    assert!((massa(&w) - m).abs() < m * 1e-4);
    ficar(&mut w, 16.0, 40);
    assert!((massa(&w) - m).abs() < m * 1e-4);
}

#[test]
fn camera_parada_ou_andando_nao_acorda_quem_dorme() {
    let assentar = || {
        let mut w = mundo(comum::cena());
        w.lod_set_focus("camera", Vec3::new(0.0, 2.0, 0.0));
        let mut curva = Vec::new();
        for k in 0..900 {
            w.step();
            if k % 100 == 99 {
                curva.push(w.sim.total_dormindo());
            }
        }
        println!(
            "dormindo a cada 100 passos, de {}: {curva:?}",
            w.sim.particles.alive_count()
        );
        w
    };
    // um gêmeo com a câmera parada: grão ainda se ajeitando acorda sozinho nos dois
    let (mut w, mut gemeo) = (assentar(), assentar());
    assert!(w.sim.total_dormindo() > 0, "o monte assentou e dorme");
    for k in 0..30 {
        // foco dentro da mesma região: nenhum nível troca
        w.lod_set_focus("camera", Vec3::new(0.05 * k as f32, 2.0, 0.0));
        w.step();
        gemeo.step();
        assert_eq!(w.sim.total_dormindo(), gemeo.sim.total_dormindo());
        assert_eq!(w.sim.particles.pos, gemeo.sim.particles.pos);
    }
    let dormindo = w.sim.total_dormindo();
    // mexer numa entidade acorda
    let mut t = w.entity("monte").expect("monte").transform;
    t.translation.y += 0.5;
    w.move_entity("monte", t).expect("mover");
    w.step();
    assert!(w.sim.total_dormindo() < dormindo);
}

/// Blocos de madeira em chamas em mais de oito regiões: com o jogador longe, oito esperam no nível ativo e as outras
/// queimam no `Sim` reduzido. Nenhum para de queimar, e na volta cada um perdeu perto da massa que perderia com o
/// jogador ao lado.
#[test]
fn fogo_em_regioes_demais_segue_no_nivel_reduzido() {
    const N: usize = 12;
    let onde = |k: usize| 16.0 * k as f32 + 8.0;
    let massa = |w: &World, k: usize| -> (f32, usize) {
        let corpo = w.entities[&format!("m{k}")].corpo;
        let l = w.lod_extension().expect("níveis");
        let sims = std::iter::once(&w.sim).chain(l.reduced_regions().map(|(_, r)| &r.sim));
        let (mut m, mut acesas) = (0.0, 0);
        for s in sims {
            let p = &s.particles;
            for i in p
                .alive()
                .map(|i| i as usize)
                .filter(|&i| p.body[i] == corpo)
            {
                m += 1.0 / p.inv_mass[i].max(1e-6);
                acesas += usize::from(p.flags[i].contains(ParticleFlags::BURNING));
            }
        }
        (m, acesas)
    };
    let queimar = |longe: bool| {
        let pasta = Pasta::nova(if longe { "fogo-longe" } else { "fogo-perto" });
        let mut c = corredor();
        c.entidades.retain(|e| e.id == "chao");
        for k in 0..N {
            let mut e = bloco(&format!("m{k}"), "madeira", 0.4).at(Vec3::new(onde(k), 0.2, 5.0));
            e.tags.push("importante".into());
            if let EntityKind::Gerador { params, .. } = &mut e.kind {
                (params.set_path("ligado", Some(Value::Bool(true)))).expect("ligado");
            }
            c.entidades.push(e);
        }
        let mut w: World = World::from_scene(c, opcoes(Some(&pasta))).expect("mundo");
        w.sim.definir_motor(Motor::Cpu);
        let andar = |w: &mut World, perto: bool, passos: u32| {
            for _ in 0..passos {
                for k in 0..N {
                    let x = if perto { onde(k) } else { 1000.0 };
                    w.lod_set_focus(&format!("f{k}"), Vec3::new(x, 1.0, 0.0));
                }
                w.step();
            }
        };
        andar(&mut w, true, 30);
        for k in 0..N {
            for i in w.entities[&format!("m{k}")].particulas.clone() {
                w.sim.particles.temperature[i as usize] = 700.0;
                w.sim.wake(i);
            }
        }
        andar(&mut w, true, 60);
        let saida: Vec<_> = (0..N).map(|k| massa(&w, k)).collect();
        andar(&mut w, !longe, 60);
        let reduzidas = (w.lod_extension().expect("níveis").reduced_regions()).count();
        let meio: Vec<_> = (0..N).map(|k| massa(&w, k)).collect();
        andar(&mut w, !longe, 540);
        andar(&mut w, true, 60);
        let fim: Vec<_> = (0..N).map(|k| massa(&w, k)).collect();
        (saida, meio, fim, reduzidas)
    };
    let (saida, _, perto, _) = queimar(false);
    let (_, meio, longe, reduzidas) = queimar(true);
    println!(
        "ao sair {saida:?}\nno meio {meio:?}, {reduzidas} reduzidas\nperto {perto:?}\nlonge {longe:?}"
    );
    assert!(reduzidas > 0, "todas esperaram no nível ativo");
    for k in 0..N {
        assert!(
            saida[k].1 > 0 && meio[k].1 > 0,
            "bloco {k} parou de queimar"
        );
        let (a, b) = (saida[k].0 - perto[k].0, saida[k].0 - longe[k].0);
        assert!(
            a > 0.0 && (a - b).abs() < 0.25 * a,
            "bloco {k}: {a} kg perto, {b} kg longe"
        );
    }
}
