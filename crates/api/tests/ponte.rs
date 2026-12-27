//! Quem anda de uma margem à outra passa pela ponte, acordada ou dormindo longe do jogador; sem ponte, atravessa a vau
//! onde é raso, e a nado se não houver outro jeito.

use api::{NavExtension, NavSettings};
use game::{GameRules, GameRuntime};
use glam::{Vec2, Vec3};
use world::{InputEvent, Value, ValueMap, World, WorldOptions};

/// Nível do rio, m.
const NIVEL: f32 = -0.6;
const MARGENS: [Vec3; 2] = [Vec3::new(80.0, 0.3, 82.0), Vec3::new(112.0, 0.3, 82.0)];

/// Margens planas a 0,3 m com um rio de 12 m atravessado em x = 96, e uma serra longe, noutro mapa de alturas: a borda
/// dela é mais alta que tudo isto. A ponte fica em z = 96, a 14 m da reta entre as margens.
fn cena(leito: f32, ponte: Option<&str>, jogador: Vec3, aldeao: Vec3) -> String {
    let n = 49;
    let mapa = |f: &dyn Fn(usize) -> f32| -> String {
        (0..n * n).map(|k| format!("{},", f(k % n))).collect()
    };
    let vale = mapa(&|x| if (23..=25).contains(&x) { leito } else { 0.3 });
    let serra = mapa(&|x| 50.0 + x as f32);
    let ponte = ponte.map_or(String::new(), |material| {
        format!(
            r#"(id: "ponte", transform: (translation: (96.0, -1.5, 96.0), scale: (2.486, 1.0, 1.75)),
                kind: Gerador(tipo: "construcao", params: {{"montagem": "ponte", "material": "{material}",
                    "corrimao": true, "comprimento": 8.0, "largura": 2.0, "altura": 2.1}})),"#
        )
    });
    let gente = |id: &str, p: Vec3, tags: &str| {
        format!(
            r#"(id: "{id}", tags: [{tags}], transform: (translation: ({}, {}, {})),
                kind: Modelo((caminho: "forma:capsula",
                    personagem: Some((altura: 1.7, raio: 0.3, velocidade: 4.0))))),"#,
            p.x, p.y, p.z
        )
    };
    format!(
        r#"(version: 2, nome: "ponte", dim: D3, seed: 1,
        sim: (dt: 0.016666668, substeps: 4, gravity: (0.0, -9.81, 0.0),
              bounds: Some((min: (0.0, -20.0, 0.0), max: (576.0, 120.0, 192.0)))),
        entidades: [
            (id: "vale", kind: Gerador(tipo: "mapa_alturas",
                params: {{"nx": {n}, "nz": {n}, "celula": 4.0, "material": "terra", "alturas": [{vale}]}})),
            (id: "serra", transform: (translation: (384.0, 0.0, 0.0)), kind: Gerador(tipo: "mapa_alturas",
                params: {{"nx": {n}, "nz": {n}, "celula": 4.0, "material": "terra", "alturas": [{serra}]}})),
            (id: "rio", transform: (translation: (96.0, {NIVEL}, 0.0)), kind: Gerador(tipo: "agua",
                params: {{"tipo": "rio", "corrente": 1.0, "espacamento": 0.3, "janela": 18.0, "larguras": [12.0],
                    "max_particulas": 12000, "pontos": [(x: 0.0, y: 0.0, z: 0.0), (x: 0.0, y: 0.0, z: 192.0)]}})),
            {ponte}
            {}{}
        ])"#,
        gente("viajante", jogador, "\"jogador\""),
        gente("aldeao", aldeao, ""),
    )
}

struct Jogo {
    w: World<GameRules>,
}

impl Jogo {
    fn opcoes() -> WorldOptions<GameRules> {
        let mut o = WorldOptions::<GameRules>::default();
        o.lod.tamanho_regiao = 8.0;
        o.lod.orcamento_subidas = 2;
        o.lod.politica.active_radius = 4.0;
        o.lod.politica.reduced_radius = 32.0;
        o.lod.politica.hysteresis = 4.0;
        o.lod.politica.unload_radius = 64.0;
        o.lod.politica.load_radius = 48.0;
        o.extensoes = vec![
            GameRuntime::boxed(),
            NavExtension::boxed(NavSettings::default()),
        ];
        o
    }

    fn novo(cena: &str) -> Self {
        let cena = world::format::from_ron_str(cena, "ponte").expect("cena");
        Self {
            w: World::from_scene(cena, Self::opcoes()).expect("mundo"),
        }
    }

    fn passos(&mut self, n: u32) {
        for _ in 0..n {
            self.w.step();
        }
    }

    fn mandar(&mut self, quem: &str, para: Vec3) {
        let mut params = ValueMap::new();
        params.insert("destino".into(), Value::Vec3(para));
        let e = InputEvent::Acao {
            entidade: quem.into(),
            acao: "andar_ate".into(),
            valor: 1.0,
            eixo: Vec2::ZERO,
            params,
        };
        self.w.apply_input(&e).expect("ação");
    }

    /// Manda ir e espera chegar: por onde os pés passaram. `None` = não chegou em `segundos`.
    fn ir(&mut self, quem: &str, para: Vec3, segundos: u32) -> Option<Vec<Vec3>> {
        self.mandar(quem, para);
        let mut pes = Vec::new();
        for _ in 0..segundos * 60 {
            self.w.step();
            let p = self.w.entity_position(quem).expect("posição");
            pes.push(p);
            if Vec2::new(p.x - para.x, p.z - para.z).length() < 0.6 {
                return Some(pes);
            }
        }
        println!("{quem} parou em {:.2}", pes[pes.len() - 1]);
        None
    }

    /// Nenhuma partícula da ponte no `Sim` (a lista da entidade pode ter lugares já ocupados por outras).
    fn dormindo(&self) -> bool {
        let p = &self.w.sim.particles;
        let corpo = self.w.entity("ponte").expect("ponte").corpo;
        !p.alive()
            .any(|i| corpo.is_some() && p.body[i as usize] == corpo)
    }
}

fn menor_altura(pes: &[Vec3]) -> f32 {
    pes.iter().map(|p| p.y).fold(f32::INFINITY, f32::min)
}

/// Ida e volta com os pés acima da água o tempo todo.
fn ida_e_volta(j: &mut Jogo, quem: &str) {
    for para in [MARGENS[1], MARGENS[0]] {
        let pes = j.ir(quem, para, 60).expect("atravessou");
        let menor = menor_altura(&pes);
        println!(
            "{quem}: {} passos, menor altura {menor:.2}, dormindo {}",
            pes.len(),
            j.dormindo()
        );
        assert!(menor > NIVEL + 0.5, "{quem} pisou na água: {menor}");
    }
}

#[test]
fn pela_ponte_que_dorme_longe_do_jogador() {
    for material in ["pedra", "madeira"] {
        let c = cena(-1.5, Some(material), Vec3::new(8.0, 0.3, 8.0), MARGENS[0]);
        let mut j = Jogo::novo(&c);
        ida_e_volta(&mut j, "aldeao");
        assert!(j.dormindo(), "a ponte acordou");
    }
}

#[test]
fn pela_ponte_com_o_jogador_por_perto() {
    let c = cena(-1.5, Some("pedra"), MARGENS[0], MARGENS[0] + Vec3::Z * 3.0);
    let mut j = Jogo::novo(&c);
    ida_e_volta(&mut j, "viajante");
    // o jogador para em cima dela: acordada
    j.ir("viajante", Vec3::new(96.0, 0.6, 96.6), 60)
        .expect("meio");
    assert!(!j.dormindo(), "a ponte não acordou");
    ida_e_volta(&mut j, "aldeao");
}

/// Tira o que há da ponte nas faixas de x dadas.
fn cortar(j: &mut Jogo, faixas: &[std::ops::Range<f32>]) {
    let w = &mut j.w;
    let ids: Vec<u32> = (w.entity_particles("ponte").into_iter())
        .filter(|&i| (faixas.iter()).any(|f| f.contains(&w.sim.particles.pos[i as usize].x)))
        .collect();
    assert!(ids.len() > 100, "nada a cortar: {}", ids.len());
    // como no fogo: o que sai do sólido separa o que sobrou em pedaços
    w.sim.soltar_particulas(&ids);
    w.sim.despawn_particles(&ids);
}

/// As cabeceiras são presas ao barranco; o que fica entre dois cortes não tem quem o segure.
#[test]
fn o_meio_cortado_dos_dois_lados_cai() {
    let perto = MARGENS[0] + Vec3::new(4.0, 0.0, 14.0);
    let mut j = Jogo::novo(&cena(-1.5, Some("pedra"), perto, MARGENS[0]));
    // vai até o meio, para ela acordar, e volta para a cabeceira
    for x in [94.0, 90.0] {
        j.ir("viajante", Vec3::new(x, 0.6, 96.6), 60)
            .expect("na ponte");
    }
    assert!(!j.dormindo(), "a ponte não acordou");
    let topo = |w: &World<GameRules>| -> f32 {
        let p = &w.sim.particles;
        (w.entity_particles("ponte").into_iter())
            .map(|i| i as usize)
            .filter(|&i| (94.0..98.0).contains(&p.pos[i].x))
            .map(|i| p.pos[i].y)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let antes = topo(&j.w);
    cortar(&mut j, &[92.0..93.0, 99.0..100.0]);
    j.passos(240);
    let depois = topo(&j.w);
    println!("o meio desceu de {antes:.2} a {depois:.2}");
    assert!(depois < antes - 0.8, "o meio não caiu");
}

/// Parada e cortada ao meio, a de madeira não se desfaz sozinha segundos depois, nem lança as peças que se soltam.
#[test]
fn madeira_cortada_nao_salta() {
    let c = cena(
        -1.5,
        Some("madeira"),
        Vec3::new(92.0, -1.5, 91.0),
        MARGENS[0],
    );
    // chão plano: nada enterrado
    let c = c.replace("alturas\": [0.3,", "alturas\": [-1.5,");
    let c = c
        .replace(",0.3,0.3", ",-1.5,-1.5")
        .replace(",0.3,", ",-1.5,");
    let mut j = Jogo::novo(&c);
    j.passos(200);
    assert!(!j.dormindo(), "a ponte não acordou");
    let topo = |w: &World<GameRules>| -> f32 {
        let p = &w.sim.particles;
        (w.entity_particles("ponte").into_iter())
            .filter(|&i| p.is_alive(i))
            .map(|i| p.pos[i as usize].y)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let antes = topo(&j.w);
    cortar(&mut j, std::slice::from_ref(&(95.5..96.5)));
    let (mut alto, mut rapido) = (antes, 0.0f32);
    for _ in 0..420 {
        j.passos(1);
        alto = alto.max(topo(&j.w));
        let p = &j.w.sim.particles;
        rapido = (j.w.entity_particles("ponte").into_iter())
            .filter(|&i| p.is_alive(i))
            .map(|i| p.vel[i as usize].length())
            .fold(rapido, f32::max);
    }
    println!("topo de {antes:.2} a {alto:.2} m, a até {rapido:.2} m/s");
    // o tabuleiro está a 3 m do chão: nada cai mais depressa que isso
    let queda = (2.0f32 * 9.81 * (antes + 1.5)).sqrt();
    assert!(alto < antes + 0.1 && rapido < queda, "uma peça foi lançada");
}

#[test]
fn ponte_cortada_deixa_de_ser_caminho() {
    let perto = MARGENS[0] + Vec3::new(4.0, 0.0, 14.0);
    let c = cena(-1.5, Some("pedra"), perto, MARGENS[0]);
    for dorme in [false, true] {
        let mut j = Jogo::novo(&c);
        // vai até o meio, para ela acordar, e volta para a cabeceira
        for x in [94.0, 90.0] {
            j.ir("viajante", Vec3::new(x, 0.6, 96.6), 60)
                .expect("na ponte");
        }
        cortar(&mut j, std::slice::from_ref(&(93.0..99.0)));
        j.passos(120);
        if dorme {
            // o jogador vai embora: ela dorme do jeito que ficou
            j.ir("viajante", Vec3::new(12.0, 0.3, 12.0), 120)
                .expect("longe");
        }
        assert_eq!(j.dormindo(), dorme);
        let pes = (j.ir("aldeao", MARGENS[1], 90)).expect("a nado, sem outro jeito");
        println!("cortada, dorme {dorme}: {:.2}", menor_altura(&pes));
        assert!(menor_altura(&pes) < NIVEL, "passou por onde não há ponte");
    }
}

/// O centro da ponte cai na divisa de duas regiões. Com o jogador indo embora rio abaixo, uma desce de nível antes da
/// outra, e os pedaços que se mexem um pouco passam a divisa.
#[test]
fn ponte_cortada_volta_a_dormir() {
    let perto = MARGENS[0] + Vec3::new(4.0, 0.0, 14.0);
    let mut j = Jogo::novo(&cena(-1.5, Some("pedra"), perto, MARGENS[0]));
    j.ir("viajante", Vec3::new(94.0, 0.6, 96.6), 60)
        .expect("na ponte");
    cortar(&mut j, std::slice::from_ref(&(93.0..99.0)));
    // sem a ponte embaixo dele, ele cai na água, ao lado e embaixo do que sobrou: a rota não pode partir de cima
    j.passos(240);
    j.ir("viajante", Vec3::new(12.0, 0.3, 12.0), 120)
        .expect("longe");
    assert!(j.dormindo(), "a ponte continua no `Sim`");
}

#[test]
fn sem_ponte_vai_a_vau_no_raso_e_a_nado_no_fundo() {
    for (nome, leito) in [("raso", -0.9), ("fundo", -2.6)] {
        let c = cena(leito, None, Vec3::new(8.0, 0.3, 8.0), MARGENS[0]);
        let mut j = Jogo::novo(&c);
        for para in [MARGENS[1], MARGENS[0]] {
            let pes = j.ir("aldeao", para, 90).expect("atravessou");
            let desvio = pes.iter().map(|p| (p.z - para.z).abs()).fold(0.0, f32::max);
            println!(
                "{nome}: {} passos, menor altura {:.2}, desvio {desvio:.1}",
                pes.len(),
                menor_altura(&pes)
            );
            // a nado, a correnteza o leva alguns metros
            let folga = if leito < NIVEL - 1.0 { 10.0 } else { 3.0 };
            assert!(desvio < folga, "deu volta: {desvio}");
        }
    }
}

/// Resumo do mundo depois de `passos` com o aldeão atravessando.
fn resumo(threads: usize, passos: u32) -> (u64, Vec3) {
    let c = cena(-1.5, Some("pedra"), Vec3::new(8.0, 0.3, 8.0), MARGENS[0]);
    let mut j = Jogo::novo(&c);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("threads");
    pool.install(|| {
        j.mandar("aldeao", MARGENS[1]);
        j.passos(passos);
        (
            j.w.state_hash(),
            j.w.entity_position("aldeao").expect("posição"),
        )
    })
}

#[test]
fn o_mesmo_com_1_e_7_threads() {
    let (a, b) = (resumo(1, 900), resumo(7, 900));
    println!("{a:?} {b:?}");
    assert!(a.1.distance(MARGENS[0]) > 5.0, "não andou: {}", a.1);
    assert_eq!(a, b);
}

#[test]
#[ignore = "uns três minutos"]
fn ponte_queimada_deixa_de_ser_caminho() {
    // a madeira mal chega à margem: o jogador fica no leito, ao lado do meio dela
    let c = cena(
        -1.5,
        Some("madeira"),
        Vec3::new(96.0, -1.5, 91.0),
        MARGENS[0],
    );
    let mut j = Jogo::novo(&c);
    j.passos(240);
    assert!(!j.dormindo(), "a ponte não acordou");
    // o meio arde por inteiro
    let meio = |w: &World<GameRules>| -> Vec<usize> {
        let p = &w.sim.particles;
        (w.entity_particles("ponte").into_iter())
            .filter(|&i| p.is_alive(i))
            .map(|i| i as usize)
            .filter(|&i| (92.0..100.0).contains(&p.pos[i].x) && p.pos[i].y > -0.2)
            .collect()
    };
    let havia = meio(&j.w).len();
    // quase no fim do combustível: o ensaio não espera a tábua inteira arder
    for i in meio(&j.w) {
        j.w.sim.particles.fuel[i] *= 0.03;
    }
    for _ in 0..120 {
        for i in meio(&j.w) {
            let p = &mut j.w.sim.particles;
            p.temperature[i] = p.temperature[i].max(700.0);
            p.flags[i].insert(sim_core::ParticleFlags::BURNING);
        }
        j.passos(30);
        if meio(&j.w).len() * 10 < havia {
            break;
        }
    }
    println!(
        "sobraram {} de {havia} partículas do meio",
        meio(&j.w).len()
    );
    let pes = j
        .ir("aldeao", MARGENS[1], 90)
        .expect("a nado, sem outro jeito");
    println!("queimada: {:.2}", menor_altura(&pes));
    assert!(menor_altura(&pes) < NIVEL, "passou por onde não há ponte");
}

#[test]
fn save_no_caminho_segue_igual() {
    let c = cena(-1.5, Some("pedra"), Vec3::new(8.0, 0.3, 8.0), MARGENS[0]);
    // com o trecho ainda sendo montado, e já em cima da ponte
    for corte in [40, 600] {
        let mut a = Jogo::novo(&c);
        a.passos(10);
        a.mandar("aldeao", MARGENS[1]);
        a.passos(corte);
        let s = a.w.snapshot("meio").expect("save");
        let mut b = Jogo {
            w: World::from_snapshot(&s, Jogo::opcoes()).expect("reabrir"),
        };
        for passo in 0..700 {
            a.passos(1);
            b.passos(1);
            assert_eq!(
                a.w.entity_position("aldeao"),
                b.w.entity_position("aldeao"),
                "corte {corte}, {passo} passos depois"
            );
        }
        assert_eq!(a.w.state_hash(), b.w.state_hash(), "corte {corte}");
        println!("corte {corte}: {:?}", a.w.entity_position("aldeao"));
    }
}
