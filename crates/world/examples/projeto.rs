//! Projeto portátil: cria um projeto a partir do modelo numa pasta temporária, valida, empacota
//! (sem `.evengia/`, caches, `bin/`, `obj/` nem temporários), desempacota noutra pasta, abre,
//! lista e roda a cena inicial; mostra a recusa de caminhos que saem da pasta do projeto e a
//! migração de um projeto de versão antiga.
//!
//! `cargo run -p world --example projeto`

use world::project::summarize;
use world::{AvisoDeVersao, Project, World, pack, unpack};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::temp_dir().join("evengia-exemplo-projeto");
    let _ = std::fs::remove_dir_all(&base);
    let origem = base.join("origem");

    // ------------------------------------------------------------- criar
    let p = Project::create(&origem, "Vale das Águas")?;
    println!("projeto criado em {}", p.raiz.display());
    println!(
        "manifesto: '{}', engine {}, formatos {:?}",
        p.manifesto.nome, p.manifesto.versao_engine, p.manifesto.formatos
    );
    let usadas: Vec<&String> = p
        .manifesto
        .dependencias_externas
        .iter()
        .filter(|(_, d)| d.usada)
        .map(|(k, _)| k)
        .collect();
    println!("dependências externas usadas: {usadas:?} (nenhuma é necessária para abrir e rodar)");
    println!(
        ".mcp.json:\n{}",
        std::fs::read_to_string(origem.join(".mcp.json"))?.trim_end()
    );
    let diags = p.validate::<()>();
    let (erros, avisos, _) = summarize(&diags);
    println!("validação do projeto novo: {erros} erro(s), {avisos} aviso(s)");
    for d in &diags {
        println!("    {d}");
    }

    // Lixo que não deve ir no pacote.
    std::fs::create_dir_all(origem.join("scripts/bin/Debug"))?;
    std::fs::write(origem.join("scripts/bin/Debug/Jogo.dll"), b"binario")?;
    std::fs::create_dir_all(origem.join("scripts/obj"))?;
    std::fs::write(origem.join("scripts/obj/cache.json"), b"{}")?;
    std::fs::write(origem.join("notas.tmp"), b"rascunho")?;
    std::fs::write(origem.join(".evengia/cache/particles.evpart"), b"cache")?;
    std::fs::write(origem.join("scripts/Jogo.cs"), b"// script de jogo\n")?;

    // ------------------------------------------------------------- empacotar e abrir noutra pasta
    let pacote = base.join("vale_das_aguas.evpack");
    let r = pack(&origem, &pacote)?;
    println!(
        "\npacote {}: {} arquivos, {} → {} bytes",
        r.saida
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
        r.arquivos,
        r.bytes_originais,
        r.bytes_pacote
    );
    println!("ignorados: {:?}", r.ignorados);
    let pacote2 = base.join("de_novo.evpack");
    pack(&origem, &pacote2)?;
    println!(
        "empacotar de novo dá o mesmo arquivo: {}",
        std::fs::read(&pacote)? == std::fs::read(&pacote2)?
    );

    let destino = base.join("outra_maquina");
    let u = unpack(&pacote, &destino)?;
    println!(
        "\ndesempacotado em {}: {} arquivos (pacote da engine {})",
        u.destino.display(),
        u.arquivos.len(),
        u.manifesto.versao_engine
    );
    let (aberto, avisos) = Project::open(&destino)?;
    println!(
        "aberto: '{}', avisos de versão: {}",
        aberto.manifesto.nome,
        avisos.len()
    );
    println!("cenas:   {:?}", aberto.scenes());
    println!("prefabs: {:?}", aberto.prefabs());
    let indice = aberto.rebuild_caches()?;
    println!(
        "caches reconstruídos em .evengia/ (índice com {} arquivos)",
        indice.arquivos.len()
    );
    let mut w =
        World::<()>::from_project_scene(&aberto.raiz, &aberto.manifesto.cena_inicial, Vec::new())?;
    w.step_n(30);
    println!(
        "cena inicial rodando: {} partículas, {} entidades, câmera ativa {:?}, passo {}",
        w.sim.particles.alive_count(),
        w.entities.len(),
        w.cameras.ativa,
        w.sim.step_index
    );
    for d in &w.diagnosticos {
        println!("    {d}");
    }
    let mut w2 =
        World::<()>::from_project_scene(&aberto.raiz, "cenas/inicial_2d.scene.ron", Vec::new())?;
    w2.step_n(30);
    println!(
        "cena 2D rodando: {} partículas, todas em z = 0: {}",
        w2.sim.particles.alive_count(),
        w2.sim
            .particles
            .alive()
            .all(|i| w2.sim.particles.pos[i as usize].z == 0.0)
    );

    // ------------------------------------------------------------- caminhos fora do projeto
    println!("\ncaminhos:");
    for c in [
        "cenas/inicial.scene.ron",
        "cenas/../prefabs/casa.prefab.ron",
        "../fora.txt",
        "prefabs/../../fora.txt",
        "C:\\Windows\\win.ini",
        "/etc/passwd",
    ] {
        match aberto.resolve(c) {
            Ok(p) => println!("  ok      {c:<34} → {}", p.display()),
            Err(e) => println!("  recusa  {c:<34} → {e}"),
        }
    }
    #[cfg(windows)]
    {
        // Junção (link de pasta) que aponta para fora do projeto.
        let fora = base.join("fora");
        std::fs::create_dir_all(&fora)?;
        std::fs::write(fora.join("segredo.txt"), b"x")?;
        let link = destino.join("assets").join("atalho");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&fora)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok {
            match aberto.resolve("assets/atalho/segredo.txt") {
                Ok(p) => println!(
                    "  ok      {:<34} → {}",
                    "assets/atalho/segredo.txt",
                    p.display()
                ),
                Err(e) => println!("  recusa  {:<34} → {e}", "assets/atalho/segredo.txt"),
            }
        }
    }

    // ------------------------------------------------------------- versão antiga e migração
    let velho = base.join("projeto_antigo");
    Project::create(&velho, "Projeto antigo")?;
    let man = velho.join("projeto.evengia.ron");
    let texto = std::fs::read_to_string(&man)?
        .replace(
            &format!("versao_engine: \"{}\"", world::ENGINE_VERSION),
            "versao_engine: \"0.0.3\"",
        )
        .replace("formatos: (cena: 1,", "formatos: (cena: 0,");
    std::fs::write(&man, texto)?;
    std::fs::write(
        velho.join("cenas/prototipo.scene.ron"),
        "(version: 0, name: \"Protótipo\", dim: D3, seed: 5, entities: [(id: \"chao\", kind: Gerador(tipo: \"plano\", params: {\"material\": \"terra\"}))], cameras: [], active_camera: None)\n",
    )?;
    let (mut antigo, avisos) = Project::open(&velho)?;
    println!("\nprojeto antigo aberto com {} aviso(s):", avisos.len());
    for a in &avisos {
        println!(
            "  {} {a}",
            if a.migravel() {
                "[migrável]"
            } else {
                "[atualize a engine]"
            }
        );
    }
    if avisos.iter().any(AvisoDeVersao::migravel) {
        let m = antigo.migrate::<()>()?;
        println!(
            "migrado: {:?}; cópias {:?}; manifesto atualizado: {}",
            m.migrados, m.copias, m.manifesto_atualizado
        );
    }
    let (_, depois) = Project::open(&velho)?;
    println!("reaberto depois da migração: {} aviso(s)", depois.len());
    let cena = std::fs::read_to_string(velho.join("cenas/prototipo.scene.ron"))?;
    println!("cenas/prototipo.scene.ron agora começa com:");
    for l in cena.lines().take(5) {
        println!("    {l}");
    }

    std::fs::remove_dir_all(&base)?;
    Ok(())
}
