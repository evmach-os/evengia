//! Exportação inteira com uma instalação sintética, e o jogo aberto do outro lado.

use crate::pe::{self, Id, RT_GROUP_ICON, RT_ICON, RT_VERSION};
use crate::*;
use std::io::Write as _;
use std::sync::atomic::{AtomicU32, Ordering};

/// Pasta temporária apagada no fim do teste.
pub(crate) struct Pasta(PathBuf);

impl Pasta {
    pub(crate) fn nova(nome: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "evengia-exportar-{nome}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    pub(crate) fn caminho(&self) -> &Path {
        &self.0
    }

    pub(crate) fn escrever(&self, rel: &str, b: &[u8]) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b).unwrap();
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Projeto, instalação e destino.
fn cenario(nome: &str) -> (Pasta, Opcoes) {
    let p = Pasta::nova(nome);
    let raiz = p.caminho().to_path_buf();
    let mut m = world::ProjectManifest::new("Vale do Aço");
    m.cena_inicial = "cenas/inicial.scene.ron".into();
    p.escrever(
        "projeto/projeto.evengia.ron",
        m.to_ron_string().unwrap().as_bytes(),
    );
    let citado = format!(
        "// feito em {}\n(a: 1)",
        raiz.join("projeto").join("assets").join("a.png").display()
    );
    p.escrever("projeto/cenas/inicial.scene.ron", citado.as_bytes());
    p.escrever("projeto/assets/a.png", b"imagem");
    p.escrever("projeto/assets/b.png", b"outra");
    p.escrever(
        "projeto/assets/procedencia.ron",
        br#"(versao: 1, arquivos: {"assets/a.png": (origem: "gerado", modelo: "m1", restricao: "uso pessoal", pedido: "segredo do autor")})"#,
    );
    for proibido in PROIBIDOS {
        p.escrever(&format!("projeto/{proibido}"), b"x");
    }
    p.escrever("motor/bin/evengia-runtime.exe", &pe::sintetico(true));
    p.escrever("motor/bin/evengia-editor.exe", b"editor");
    p.escrever("motor/assets/materials/pedra.material.ron", b"()");
    p.escrever("motor/assets/samples/cena.glb", b"amostra");
    p.escrever("motor/assets/modelos/LICENCA-Base.md", b"CC0 da base");
    let op = Opcoes {
        projeto: raiz.join("projeto"),
        destino: raiz.join("saida").join("jogos"),
        nome: String::new(),
        versao: "1.2.3".into(),
        empresa: "Estúdio X".into(),
        icone: None,
        zip: true,
        substituir: false,
        dados_na_pasta: false,
        instalacao: Instalacao {
            runtime: raiz.join("motor/bin/evengia-runtime.exe"),
            host: None,
            assets: raiz.join("motor/assets"),
        },
    };
    (p, op)
}

const PROIBIDOS: &[&str] = &[
    ".evengia/cache/x.bin",
    ".mcp.json",
    ".claude/settings.json",
    ".git/config",
    ".env",
    "CLAUDE.md",
    "ROTEIRO.md",
    "assets/modelo.blend1",
    "ferramentas/Gerador.cs",
    "testes/vencer.partida.ron",
];

fn rodar(op: &Opcoes) -> Result<Relatorio, ErroExportar> {
    exportar(
        op,
        &Acompanhar {
            progresso: &|_| {},
            cancelar: &AtomicBool::new(false),
        },
    )
}

fn nomes_do_zip(p: &Path) -> Vec<String> {
    let z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
    z.file_names().map(|n| n.unwrap().into_owned()).collect()
}

fn vazia_ou_ausente(p: &Path) -> bool {
    std::fs::read_dir(p).map_or(true, |mut d| d.next().is_none())
}

#[test]
fn pacote_nao_leva_o_que_e_do_autor() {
    let (p, op) = cenario("proibidos");
    let r = rodar(&op).unwrap();
    let nomes = nomes_do_zip(&r.pasta.join(DADOS));
    for x in PROIBIDOS.iter().chain(&[procedencia::ARQUIVO]) {
        assert!(!nomes.iter().any(|n| n == x), "{x} no pacote: {nomes:?}");
    }
    assert!(nomes.iter().any(|n| n == "assets/a.png"));
    let na_pasta: Vec<String> = walkdir::WalkDir::new(&r.pasta)
        .into_iter()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !na_pasta
            .iter()
            .any(|n| n.contains("editor") || n == "samples")
    );
    assert!(
        !na_pasta.iter().any(|n| n == PASTA_SCRIPTS),
        "sem scripts, sem host"
    );
    // o jogo só guarda os dados na própria pasta se quem exporta escolher
    assert!(!na_pasta.iter().any(|n| n == pastas::ARQUIVO_PORTATIL));
    let mut portatil = op.clone();
    portatil.destino = p.caminho().join("saida/portatil");
    portatil.dados_na_pasta = true;
    let r2 = rodar(&portatil).unwrap();
    assert!(r2.pasta.join(pastas::ARQUIVO_PORTATIL).is_file());

    let zip = nomes_do_zip(r.zip.as_ref().unwrap());
    assert!(zip.iter().any(|n| n == "Vale do Aço/Vale do Aço.exe"));
    assert!(zip.iter().all(|n| n.starts_with("Vale do Aço/")));

    let licencas = std::fs::read_to_string(r.pasta.join("LICENCAS.txt")).unwrap();
    assert!(licencas.contains("CC0 da base"));
    assert!(licencas.contains("# Licença da Evengia") && !licencas.contains("AFFERO"));
    assert!(licencas.contains("uso pessoal"));
    assert!(!licencas.contains("segredo do autor"));
    let avisos = r.avisos.join("\n");
    assert!(avisos.contains("uso pessoal"), "{avisos}");
    assert!(avisos.contains("assets/b.png"), "{avisos}");
    assert!(avisos.contains("cenas/inicial.scene.ron"), "{avisos}");
    // nada além do jogo no destino
    let sobra: Vec<_> = std::fs::read_dir(p.caminho().join("saida/jogos"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(sobra.is_empty(), "{sobra:?}");
}

#[test]
fn so_as_pecas_do_kit_usadas_vao_para_o_jogo() {
    let (p, op) = cenario("kit");
    for n in ["casa", "arvore", "poco"] {
        p.escrever(&format!("projeto/assets/kit/{n}.glb"), b"glb");
    }
    // a textura vai com a peça que a cita, e só com ela
    p.escrever(
        "projeto/assets/kit/casa.glb",
        br#"glTF {"uri":"texturas/telha.jpg"}"#,
    );
    p.escrever("projeto/assets/kit/texturas/telha.jpg", b"jpg");
    p.escrever("projeto/assets/kit/texturas/lona.jpg", b"jpg");
    p.escrever(
        "projeto/prefabs/vila.prefab.ron",
        br#"(caminho: "assets/kit/casa.glb")"#,
    );
    p.escrever(
        "projeto/scripts/Plantar.cs",
        br#"criar("assets/kit/arvore.glb");"#,
    );
    // um teste do autor não faz a peça parte do jogo
    p.escrever("projeto/testes/x.partida.ron", br#""assets/kit/poco.glb""#);
    let do_kit = || -> Vec<String> {
        let s = crate::pacote::selecionar(&op.projeto, &[]).unwrap();
        s.itens
            .into_iter()
            .map(|i| i.nome)
            .filter(|n| n.starts_with("assets/kit/"))
            .collect()
    };
    assert_eq!(
        do_kit(),
        [
            "assets/kit/arvore.glb",
            "assets/kit/casa.glb",
            "assets/kit/texturas/telha.jpg"
        ]
    );
    for monta in [
        r#"criar("assets/kit/" + nome + ".glb");"#,
        r#"criar($"assets/kit/{nome}.glb");"#,
    ] {
        p.escrever("projeto/scripts/Plantar.cs", monta.as_bytes());
        assert_eq!(do_kit().len(), 5, "{monta}");
    }
}

#[test]
fn manifesto_e_dados_abrem_do_outro_lado() {
    let (p, op) = cenario("abrir");
    let r = rodar(&op).unwrap();
    let (m, pasta) = ManifestoJogo::na_pasta(&r.pasta).unwrap().unwrap();
    assert_eq!(m.nome, "Vale do Aço");
    assert_eq!(m.versao, "1.2.3");
    assert_eq!(m.id, "estudio-x.vale-do-aco");
    assert!(!m.scripts);
    assert!(m.scripts_em(&pasta).is_none());
    let nao = AtomicBool::new(false);
    let ac = Acompanhar {
        progresso: &|_| {},
        cancelar: &nao,
    };
    let cache = p.caminho().join("cache");
    let projeto = m.preparar_em(&pasta, &cache, &ac).unwrap();
    let cena = std::fs::read_to_string(projeto.join("cenas/inicial.scene.ron")).unwrap();
    assert!(!cena.contains("evengia-exportar-"), "{cena}");
    assert!(cena.contains("a.png"));
    // a segunda vez aproveita, e um arquivo que falta é refeito
    assert_eq!(m.preparar_em(&pasta, &cache, &ac).unwrap(), projeto);
    std::fs::remove_file(projeto.join("assets/a.png")).unwrap();
    m.preparar_em(&pasta, &cache, &ac).unwrap();
    assert!(projeto.join("assets/a.png").is_file());
    // dados alterados são recusados
    let dados = pasta.join(DADOS);
    let mut b = std::fs::read(&dados).unwrap();
    b[40] ^= 1;
    std::fs::write(&dados, b).unwrap();
    assert!(matches!(
        m.preparar_em(&pasta, &cache, &ac),
        Err(ErroExportar::Dados(_))
    ));
}

#[test]
fn manifesto_invalido_e_recusado() {
    let p = Pasta::nova("manifesto");
    assert!(ManifestoJogo::na_pasta(p.caminho()).is_none());
    let hash = "0".repeat(64);
    let texto = |formato: u32, id: &str, hash: &str| {
        format!(
            r#"(formato: {formato}, nome: "J", versao: "1", id: "{id}", dados_blake3: "{hash}", scripts: false)"#
        )
    };
    for (t, vale) in [
        (texto(1, "jogo", &hash), true),
        (texto(2, "jogo", &hash), false),
        (texto(1, "../fora", &hash), false),
        (texto(1, "jogo", "xyz"), false),
        ("lixo".to_string(), false),
    ] {
        p.escrever(MANIFESTO_JOGO, t.as_bytes());
        assert_eq!(
            ManifestoJogo::na_pasta(p.caminho()).unwrap().is_ok(),
            vale,
            "{t}"
        );
    }
}

#[test]
fn executavel_leva_nome_versao_e_icone() {
    let (_p, op) = cenario("exe");
    let r = rodar(&op).unwrap();
    let b = std::fs::read(&r.executavel).unwrap();
    assert!(pe::e_de_janela(&b));
    let recursos = pe::ler_recursos(&b).unwrap();
    let do_tipo = |t: u32| recursos.iter().filter(move |r| r.tipo == Id::Numero(t));
    assert_eq!(do_tipo(RT_ICON).count(), icone::LADOS.len());
    assert_eq!(do_tipo(RT_GROUP_ICON).count(), 1);
    assert_eq!(do_tipo(24).count(), 1, "o manifesto do Windows fica");
    let v = pe::ler_versao(&do_tipo(RT_VERSION).next().unwrap().dados);
    assert_eq!(v["ProductName"], "Vale do Aço");
    assert_eq!(v["CompanyName"], "Estúdio X");
    assert_eq!(v["FileVersion"], "1.2.3");
    assert_eq!(v["OriginalFilename"], "Vale do Aço.exe");
    assert_eq!(icone::do_executavel(&r.executavel).unwrap().largura, 256);
}

#[test]
fn cancelar_nao_deixa_resto_nem_apaga_a_anterior() {
    let (p, mut op) = cenario("cancelar");
    let saida = p.caminho().join("saida");
    let cancelar_em = |op: &Opcoes, limite: f32| {
        let cancelar = AtomicBool::new(false);
        exportar(
            op,
            &Acompanhar {
                progresso: &|p| {
                    if p.fracao >= limite {
                        cancelar.store(true, Ordering::Relaxed);
                    }
                },
                cancelar: &cancelar,
            },
        )
    };
    for limite in [0.0, 0.3, 0.7, 0.9] {
        assert!(matches!(
            cancelar_em(&op, limite),
            Err(ErroExportar::Cancelada)
        ));
        assert!(!saida.exists(), "a pasta criada some junto ({limite})");
    }
    let r = rodar(&op).unwrap();
    let antes = std::fs::read(r.pasta.join(MANIFESTO_JOGO)).unwrap();
    op.substituir = true;
    op.versao = "2.0.0".into();
    assert!(cancelar_em(&op, 0.9).is_err());
    assert_eq!(std::fs::read(r.pasta.join(MANIFESTO_JOGO)).unwrap(), antes);
    assert_eq!(std::fs::read_dir(&op.destino).unwrap().count(), 2);
    let r = rodar(&op).unwrap();
    assert_ne!(std::fs::read(r.pasta.join(MANIFESTO_JOGO)).unwrap(), antes);
    assert_eq!(std::fs::read_dir(&op.destino).unwrap().count(), 2);
}

#[test]
fn so_substitui_jogo_exportado() {
    let (p, mut op) = cenario("substituir");
    p.escrever("saida/jogos/Vale do Aço/fotos.txt", b"importante");
    op.substituir = true;
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
    assert!(
        p.caminho()
            .join("saida/jogos/Vale do Aço/fotos.txt")
            .is_file()
    );
    // o manifesto do jogo não basta: a marca é do exportador
    p.escrever("saida/jogos/Vale do Aço/jogo.ron", b"()");
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
    std::fs::remove_dir_all(p.caminho().join("saida")).unwrap();
    // um zip alheio com o mesmo nome também não
    p.escrever("saida/jogos/Vale do Aço.zip", b"meu backup");
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
    assert_eq!(
        std::fs::read(p.caminho().join("saida/jogos/Vale do Aço.zip")).unwrap(),
        b"meu backup"
    );
    std::fs::remove_dir_all(p.caminho().join("saida")).unwrap();
    rodar(&op).unwrap();
    rodar(&op).unwrap();
    // alguém guardou algo na pasta exportada: não se apaga
    p.escrever("saida/jogos/Vale do Aço/notas.txt", b"importante");
    let Err(ErroExportar::Opcao(m)) = rodar(&op) else {
        panic!("devia recusar");
    };
    assert!(m.contains("notas.txt"), "{m}");
    assert!(
        p.caminho()
            .join("saida/jogos/Vale do Aço/notas.txt")
            .is_file()
    );
    std::fs::remove_file(p.caminho().join("saida/jogos/Vale do Aço/notas.txt")).unwrap();
    op.substituir = false;
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
}

#[test]
fn nome_malicioso_fica_no_destino() {
    let (p, mut op) = cenario("nome");
    op.nome = "..\\..\\fora/../CON".into();
    op.zip = false;
    let r = rodar(&op).unwrap();
    assert_eq!(r.pasta.parent().unwrap(), p.caminho().join("saida/jogos"));
    let (m, _) = ManifestoJogo::na_pasta(&r.pasta).unwrap().unwrap();
    assert_eq!(m.nome, op.nome, "o nome mostrado continua o pedido");
    op.nome = "linha\nquebrada".into();
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
}

/// Campo do futuro e engano de digitação: os dois param a exportação, com o lugar e o que fazer.
#[test]
fn material_com_campo_desconhecido_nao_se_exporta() {
    let (p, op) = cenario("campo");
    let material = |campo: &str| {
        format!(
            "(\n    version: 1,\n    name: \"lodo\",\n    physics: (\n        {campo}: 0.5,\n    ),\n)"
        )
    };
    for campo in ["aderencia_magnetica", "frictoin"] {
        p.escrever(
            "projeto/materiais/lodo.material.ron",
            material(campo).as_bytes(),
        );
        let e = rodar(&op).unwrap_err().to_string();
        assert!(e.contains("materiais/lodo.material.ron, linha 5"), "{e}");
        assert!(
            e.contains(&format!("`{campo}`")) && e.contains("apague-o"),
            "{e}"
        );
        assert!(vazia_ou_ausente(&op.destino));
    }
    p.escrever(
        "projeto/materiais/lodo.material.ron",
        material("friction").as_bytes(),
    );
    rodar(&op).unwrap();
}

#[test]
fn destino_dentro_do_projeto_e_recusado() {
    let (p, mut op) = cenario("dentro");
    let projeto = p.caminho().join("projeto");
    let maiusculo = p.caminho().join("PROJETO").join("x");
    let mut dentro = vec![
        projeto.clone(),
        projeto.join("exportado"),
        projeto.join(".evengia/exportados"),
        p.caminho().join("outra/../projeto/x"),
    ];
    if cfg!(windows) {
        dentro.push(maiusculo);
    }
    for d in dentro {
        op.destino = d;
        assert!(
            matches!(rodar(&op), Err(ErroExportar::Opcao(_))),
            "{}",
            op.destino.display()
        );
    }
    // o padrão fica ao lado, e o nome parecido não confunde
    let padrao = crate::destino_padrao(&projeto);
    assert_eq!(padrao.file_name().unwrap(), "projeto-exportado");
    assert!(!crate::destino_no_projeto(&projeto, &padrao));
}

#[test]
fn runtime_de_desenvolvimento_nao_se_exporta() {
    let (p, op) = cenario("perfil");
    let com = |marca: &[u8]| {
        let mut b = pe::sintetico(true);
        b.extend_from_slice(marca);
        p.escrever("motor/bin/evengia-runtime.exe", &b);
        rodar(&op)
    };
    let e = com(b"evengia-runtime:perfil:desenvolvimento;").unwrap_err();
    assert!(e.to_string().contains("de desenvolvimento"), "{e}");
    assert!(!op.destino.exists());
    let sem_saber = |r: Relatorio| r.avisos.iter().any(|a| a.contains("não dá para saber"));
    assert!(!sem_saber(
        com(b"evengia-runtime:perfil:lancamento;").unwrap()
    ));
    std::fs::remove_dir_all(&op.destino).unwrap();
    // executável de antes da marca: exporta, e diz que não sabe
    assert!(sem_saber(com(b"evengia-runtime:perfil:").unwrap()));
}

#[test]
fn scripts_sem_host_param_a_exportacao() {
    let (p, op) = cenario("sem-host");
    p.escrever("projeto/scripts/Iara.cs", b"class Iara {}");
    assert!(matches!(rodar(&op), Err(ErroExportar::Opcao(_))));
    assert!(vazia_ou_ausente(&op.destino));
}

#[test]
fn procedencia_ilegivel_so_avisa() {
    let (p, op) = cenario("ilegivel");
    p.escrever("projeto/assets/procedencia.ron", b"quebrado(");
    let r = rodar(&op).unwrap();
    assert!(r.avisos.iter().any(|a| a.contains("ilegível")));
}

#[test]
fn so_a_conversao_do_modelo_usado_sai_do_cache() {
    let (p, op) = cenario("modelos");
    p.escrever("projeto/assets/nave.obj", b"v 0 0 0\n");
    p.escrever("projeto/assets/sem.obj", b"v 1 0 0\n");
    p.escrever("projeto/.evengia/cache/modelos/velho.evmodelo", b"velho");
    let cache = import::modelo::caminho_cache(&op.projeto, "assets/nave.obj")
        .unwrap()
        .unwrap();
    std::fs::write(&cache, b"pronto").unwrap();
    let r = rodar(&op).unwrap();
    let nomes = nomes_do_zip(&r.pasta.join(DADOS));
    let do_cache: Vec<&String> = nomes.iter().filter(|n| n.starts_with('.')).collect();
    assert_eq!(do_cache.len(), 1, "{nomes:?}");
    assert!(do_cache[0].ends_with(&*cache.file_name().unwrap().to_string_lossy()));
    let aviso = r
        .avisos
        .iter()
        .find(|a| a.starts_with("modelos sem conversão"))
        .unwrap();
    assert!(aviso.contains("sem.obj") && !aviso.contains("nave.obj"));
}

#[test]
fn pacote_que_sai_da_pasta_e_recusado() {
    let p = Pasta::nova("escapar");
    let nao = AtomicBool::new(false);
    let ac = Acompanhar {
        progresso: &|_| {},
        cancelar: &nao,
    };
    for ruim in [
        "../fora.txt",
        "a/../../fora.txt",
        "..\\fora.txt",
        "/fora.txt",
        "C:/fora.txt",
        "NUL",
        "PROJETO.evengia.ron",
    ] {
        let arquivo = p.caminho().join("ruim.evpack");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&arquivo).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for nome in [world::project::MANIFEST_FILE, ruim] {
            z.start_file(nome, o).unwrap();
            z.write_all(b"x").unwrap();
        }
        z.finish().unwrap();
        let destino = p.caminho().join("destino");
        assert!(
            matches!(
                pacote::extrair(&arquivo, &destino, &ac),
                Err(ErroExportar::Dados(_))
            ),
            "{ruim}"
        );
        assert!(!destino.exists(), "{ruim}: nada é escrito");
        assert!(!p.caminho().join("fora.txt").exists());
    }
}

#[test]
fn instalacao_no_layout_do_portatil() {
    let (p, _) = cenario("instalacao");
    let bin = p.caminho().join("motor/bin");
    let acima = [bin.clone(), p.caminho().join("motor")];
    let i = Instalacao::procurar(&acima, &[], None).unwrap();
    assert_eq!(i.host, None);
    assert_eq!(i.assets, p.caminho().join("motor/assets"));
    p.escrever("motor/bin/evengia-scripthost.exe", b"x");
    let i = Instalacao::procurar(&acima, &[], None).unwrap();
    assert_eq!(i.host, Some(bin));
    assert!(Instalacao::procurar(&[p.caminho().join("nada")], &[], None).is_err());
}
