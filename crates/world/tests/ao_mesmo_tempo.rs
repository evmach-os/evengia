//! O Studio e o jogo abrem o mesmo projeto juntos: os dois gravam os mesmos arquivos de cache.

use std::path::PathBuf;
use std::sync::Barrier;
use world::Project;
use world::format::{read_text, write_bytes_patient};

fn pasta(nome: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("evengia-junto-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

fn sobras(p: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(p)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("tmp-evengia"))
        .collect()
}

#[test]
fn projeto_sem_cache_abre_em_varios_ao_mesmo_tempo() {
    let raiz = pasta("projeto");
    Project::create(&raiz, "Junto").unwrap();
    for _ in 0..10 {
        std::fs::remove_dir_all(raiz.join(".evengia")).unwrap();
        let largada = Barrier::new(6);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    largada.wait();
                    Project::open(&raiz).unwrap();
                });
            }
        });
        let cache = raiz.join(".evengia/cache");
        assert!(
            read_text(&cache.join("indice.ron"))
                .unwrap()
                .contains("projeto.evengia.ron")
        );
        assert_eq!(sobras(&cache), Vec::<String>::new());
    }
    std::fs::remove_dir_all(&raiz).unwrap();
}

#[test]
fn gravacoes_juntas_deixam_um_arquivo_inteiro() {
    let raiz = pasta("arquivo");
    let arquivo = raiz.join("a.ron");
    let textos: Vec<String> = (0..6).map(|i| format!("{i}").repeat(200_000 + i)).collect();
    std::thread::scope(|s| {
        for t in &textos {
            let arquivo = &arquivo;
            s.spawn(move || {
                for _ in 0..20 {
                    write_bytes_patient(arquivo, t.as_bytes()).unwrap();
                }
            });
        }
    });
    let fim = read_text(&arquivo).unwrap();
    assert!(textos.contains(&fim), "misturado: {} bytes", fim.len());
    assert_eq!(sobras(&raiz), Vec::<String>::new());
    std::fs::remove_dir_all(&raiz).unwrap();
}

#[test]
fn sobra_de_uma_queda_sai_depois_de_um_dia() {
    let raiz = pasta("sobra");
    Project::create(&raiz, "Sobra").unwrap();
    let cache = raiz.join(".evengia/cache");
    let dia = std::time::Duration::from_secs(24 * 60 * 60);
    for (nome, idade) in [
        ("indice.ron.1-0.tmp-evengia", dia * 2),
        ("indice.ron.2-0.tmp-evengia", dia / 2),
        ("da-pessoa.txt", dia * 2),
    ] {
        let f = std::fs::File::create(cache.join(nome)).unwrap();
        f.set_modified(std::time::SystemTime::now() - idade)
            .unwrap();
    }
    Project::open(&raiz).unwrap();
    assert_eq!(sobras(&cache), ["indice.ron.2-0.tmp-evengia"]);
    assert!(cache.join("da-pessoa.txt").is_file());
    let _ = std::fs::remove_dir_all(raiz);
}
