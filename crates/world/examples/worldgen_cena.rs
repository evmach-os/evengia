//! Gera um mundo de 16 km², monta a cena autoral num projeto novo (modelo `templates/projeto`),
//! salva `cenas/mundo.scene.ron`, valida, expande os prefabs, edita à mão uma entidade da
//! região A e cria outra, regenera a região A (mesmo seed) e a região B (outro seed de
//! detalhe) e mostra que a edição e a entidade nova ficaram, que B mudou e o resto não.
//!
//! `cargo run --release -p world --example worldgen_cena`

use generators::worldgen::{RegionCoord, WorldGenParams, WorldPlan};
use std::collections::BTreeMap;
use std::time::Instant;
use world::scene::{EntityKind, Scene, SceneEntity, ValidationContext, validate_scene};
use world::worldgen::{
    content_hash, entity_region, is_edited, is_generated, plan_to_scene, regenerate_region,
};
use world::{PrefabLibrary, Project, Severity, Value, resolve_scene};

fn snapshot(cena: &Scene) -> BTreeMap<String, String> {
    cena.entidades
        .iter()
        .map(|e| (e.id.clone(), content_hash(e)))
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let params = WorldGenParams {
        seed: 2026,
        ..WorldGenParams::default()
    };
    let dir = std::env::temp_dir().join(format!("evengia_mundo_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let projeto = Project::create_from_template(&dir, "Mundo gerado", &modelo)?;
    let raiz = projeto.raiz.clone();

    let t0 = Instant::now();
    let plan = WorldPlan::generate(&params)?;
    let t_plan = t0.elapsed();
    let t1 = Instant::now();
    let cena: Scene = plan_to_scene(&plan, &params);
    let t_cena = t1.elapsed();
    let arquivo = raiz.join("cenas/mundo.scene.ron");
    cena.save(&arquivo)?;
    let tamanho = std::fs::metadata(&arquivo)?.len();
    let mut por_tipo: BTreeMap<String, usize> = BTreeMap::new();
    for e in &cena.entidades {
        let chave = match &e.kind {
            EntityKind::Gerador { tipo, .. } => format!("gerador:{tipo}"),
            EntityKind::Prefab { caminho, .. } => format!("prefab:{caminho}"),
            outro => outro.name().to_string(),
        };
        *por_tipo.entry(chave).or_insert(0) += 1;
    }
    println!(
        "Plano em {:.2} s, cena em {:.2} s: {} entidades, arquivo {:.1} MB",
        t_plan.as_secs_f64(),
        t_cena.as_secs_f64(),
        cena.entidades.len(),
        tamanho as f64 / 1.0e6
    );
    for (k, n) in &por_tipo {
        println!("  {k:<42} {n}");
    }

    // validação e expansão dos prefabs do projeto
    let texto = std::fs::read_to_string(&arquivo)?;
    let mut lib: PrefabLibrary = PrefabLibrary::new(Some(&raiz));
    let diags = {
        let mut ctx = ValidationContext::new("cenas/mundo.scene.ron")
            .with_root(&raiz)
            .with_prefabs(&mut lib);
        validate_scene(&cena, Some(&texto), &mut ctx)
    };
    let erros = diags
        .iter()
        .filter(|d| d.severidade == Severity::Erro)
        .count();
    println!("Validação: {} erros, {} avisos", erros, diags.len() - erros);
    for d in diags.iter().take(5) {
        println!("  {:?} {}: {}", d.severidade, d.codigo, d.mensagem);
    }
    let resolvida = resolve_scene(&cena, &mut lib)?;
    println!(
        "Prefabs expandidos: {} instâncias → {} entidades finais",
        resolvida.instancias.len(),
        resolvida.entidades.len()
    );

    // recarrega do disco: nenhuma entidade deve parecer editada
    let mut cena: Scene = Scene::load(&arquivo)?;
    let editadas = cena.entidades.iter().filter(|e| is_edited(e)).count();
    println!("Recarregada do disco: {editadas} entidades parecem editadas (esperado 0)");

    let a = RegionCoord::new(3, 4);
    let b = RegionCoord::new(4, 4);
    // edição manual na região A: move a primeira casa (ou árvore) 5 m e muda um parâmetro
    let alvo = cena
        .entidades
        .iter()
        .find(|e| entity_region(e) == Some(a) && e.tags.iter().any(|t| t == "prefab:casa"))
        .or_else(|| {
            cena.entidades
                .iter()
                .find(|e| entity_region(e) == Some(a) && e.tags.iter().any(|t| t == "arvore"))
        })
        .map(|e| e.id.clone())
        .ok_or("região A sem casa nem árvore")?;
    let editada = {
        let e = cena.entity_mut(&alvo).ok_or("entidade sumiu")?;
        e.transform.translation.x += 5.0;
        e.nome = "Editada à mão".into();
        e.clone()
    };
    let (amin, amax) = plan.grade.region_bounds(a);
    let centro_a = (amin + amax) * 0.5;
    let nova = SceneEntity::new(
        "bau_do_tesouro",
        EntityKind::Marcador {
            tipo: "bau".into(),
            props: [("ouro".to_string(), Value::Int(50))].into_iter().collect(),
        },
    )
    .at(glam::Vec3::new(
        centro_a.x,
        plan.height_at(centro_a.x, centro_a.y),
        centro_a.y,
    ));
    cena.entidades.push(nova.clone());
    println!(
        "Editada à mão: `{alvo}` (+5 m em x); criada `{}` no centro de {}",
        nova.id,
        a.id()
    );
    let antes = snapshot(&cena);

    // regenera A com o mesmo seed
    let t2 = Instant::now();
    let rep_a = regenerate_region(&mut cena, &params, a)?;
    println!(
        "Região {} regenerada em {:.2} s: {} saíram, {} entraram, editadas preservadas {:?}, manuais preservadas {:?}, conflitos {:?}, {} outras intactas",
        rep_a.regiao,
        t2.elapsed().as_secs_f64(),
        rep_a.removidas,
        rep_a.adicionadas,
        rep_a.preservadas_editadas,
        rep_a.preservadas_manuais,
        rep_a.conflitos,
        rep_a.outras_intactas
    );
    // regenera B com outro seed de detalhe
    let mut params_b = params.clone();
    params_b.sementes_regiao.insert(b.key(), 999);
    let rep_b = regenerate_region(&mut cena, &params_b, b)?;
    println!(
        "Região {} regenerada com seed de detalhe 999: {} saíram, {} entraram, {} outras intactas",
        rep_b.regiao, rep_b.removidas, rep_b.adicionadas, rep_b.outras_intactas
    );

    let depois = snapshot(&cena);
    let edicao_ok = cena
        .entity(&alvo)
        .is_some_and(|e| e.transform == editada.transform && e.nome == editada.nome);
    let nova_ok = cena.entity(&nova.id) == Some(&nova);
    let regiao_de = |id: &str, mapa: &Scene| mapa.entity(id).and_then(entity_region);
    let antes_cena: Scene = Scene::load(&arquivo)?;
    let mut b_mudou = 0usize;
    let mut a_igual = true;
    let mut resto_igual = true;
    let mut resto = 0usize;
    for (id, h) in &antes {
        let reg = regiao_de(id, &cena).or_else(|| regiao_de(id, &antes_cena));
        match reg {
            Some(r) if r == b => {
                if depois.get(id) != Some(h) {
                    b_mudou += 1;
                }
            }
            Some(r) if r == a => {
                if depois.get(id) != Some(h) {
                    a_igual = false;
                }
            }
            _ => {
                resto += 1;
                if depois.get(id) != Some(h) {
                    resto_igual = false;
                }
            }
        }
    }
    let b_novas = depois.keys().filter(|id| !antes.contains_key(*id)).count();
    println!("Edição manual preservada: {edicao_ok}");
    println!("Entidade criada à mão preservada: {nova_ok}");
    println!("Região A (mesmo seed) igual ao que era: {a_igual}");
    println!(
        "Região B mudou: {} entidades diferentes ou removidas, {b_novas} ids novos",
        b_mudou
    );
    println!("Resto do mundo ({resto} entidades) inalterado: {resto_igual}");
    let geradas = cena.entidades.iter().filter(|e| is_generated(e)).count();
    cena.save(&arquivo)?;
    println!(
        "Cena salva de novo: {} entidades ({} geradas) em {}",
        cena.entidades.len(),
        geradas,
        arquivo.display()
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
