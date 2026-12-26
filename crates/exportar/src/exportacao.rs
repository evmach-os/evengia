//! A exportação: tudo nasce numa pasta temporária ao lado do destino e só no fim toma o lugar.

use crate::autor::Autor;
use crate::licencas::{Fontes, montar};
use crate::marca;
use crate::pe::{self, Id, RT_GROUP_ICON, RT_ICON, RT_VERSION};
use crate::procedencia::Procedencia;
use crate::{
    Acompanhar, DADOS, ErroExportar, MANIFESTO_JOGO, ManifestoJogo, Opcoes, PASTA_SCRIPTS,
    Relatorio, VERSAO_MANIFESTO, avancar, cancelada, copiar, higienizar_nome, icone, identificador,
    io, nomes, pacote, scripts,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use world::Value;
use world::project::{FormatVersions, MANIFEST_FILE, ProjectManifest, check_relative};

/// Chave das configurações do projeto que fixa o identificador do jogo.
const CONFIG_ID: &str = "id_jogo";

/// Apaga o que ficou pela metade quando a exportação falha ou é cancelada.
struct Limpeza {
    caminhos: Vec<PathBuf>,
    /// Pastas criadas por esta exportação, da mais funda para a mais rasa: saem se ficarem vazias.
    criadas: Vec<PathBuf>,
}

impl Drop for Limpeza {
    fn drop(&mut self) {
        for p in &self.caminhos {
            let _ = if p.is_dir() {
                std::fs::remove_dir_all(p)
            } else {
                std::fs::remove_file(p)
            };
        }
        for p in &self.criadas {
            if std::fs::remove_dir(p).is_err() {
                break;
            }
        }
    }
}

fn texto_curto(campo: &str, valor: &str) -> Result<String, ErroExportar> {
    let v = valor.trim();
    if v.chars().any(char::is_control) {
        return Err(ErroExportar::Opcao(format!(
            "{campo}: quebra de linha ou caractere de controle"
        )));
    }
    if v.chars().count() > 200 {
        return Err(ErroExportar::Opcao(format!(
            "{campo}: no máximo 200 caracteres"
        )));
    }
    Ok(v.into())
}

fn ler_projeto(projeto: &Path) -> Result<ProjectManifest, ErroExportar> {
    let caminho = projeto.join(MANIFEST_FILE);
    if !caminho.is_file() {
        return Err(ErroExportar::Projeto(format!(
            "{} não é um projeto Evengia (falta {MANIFEST_FILE})",
            projeto.display()
        )));
    }
    let texto = std::fs::read_to_string(&caminho).map_err(io(&caminho))?;
    let m =
        ProjectManifest::from_ron_str(&texto).map_err(|e| ErroExportar::Projeto(e.to_string()))?;
    let cena = check_relative(&m.cena_inicial).map_err(|e| ErroExportar::Projeto(e.to_string()))?;
    if !projeto.join(&cena).is_file() {
        return Err(ErroExportar::Projeto(format!(
            "a cena inicial `{cena}` não existe"
        )));
    }
    let atuais = FormatVersions::current();
    for ((nome, v), (_, a)) in m.formatos.entries().into_iter().zip(atuais.entries()) {
        if v > a {
            return Err(ErroExportar::Projeto(format!(
                "formato `{nome}` é v{v}, mais novo que o desta engine (v{a})"
            )));
        }
    }
    Ok(m)
}

fn id_do_jogo(m: &ProjectManifest, empresa: &str) -> Result<String, ErroExportar> {
    match m.configuracoes.get(CONFIG_ID) {
        Some(Value::Text(id)) if nomes::id_valido(id) => Ok(id.clone()),
        Some(_) => Err(ErroExportar::Projeto(format!(
            "configuração `{CONFIG_ID}` inválida: use letras, números, ponto e hífen"
        ))),
        None => Ok(identificador(empresa, &m.nome)),
    }
}

/// Runtime com nome, versão, empresa e ícone do jogo.
fn montar_executavel(
    op: &Opcoes,
    nome: &str,
    versao: &str,
    empresa: &str,
    destino: &Path,
    autor: &Autor,
    avisos: &mut Vec<String>,
) -> Result<(), ErroExportar> {
    let origem = &op.instalacao.runtime;
    let mut b = std::fs::read(origem).map_err(io(origem))?;
    autor.cobrir(&mut b);
    let imagens = match &op.icone {
        Some(p) if p.is_relative() && op.projeto.join(p).is_file() => {
            icone::carregar(&op.projeto.join(p))?
        }
        Some(p) => icone::carregar(p)?,
        None => icone::padrao()?,
    };
    let mut recursos = pe::ler_recursos(&b)?;
    recursos.retain(|r| {
        ![RT_ICON, RT_GROUP_ICON, RT_VERSION]
            .iter()
            .any(|t| r.tipo == Id::Numero(*t))
    });
    recursos.extend(icone::recursos(&imagens));
    let arquivo = destino
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    recursos.push(pe::recurso_de_versao(
        versao,
        &[
            ("CompanyName", empresa),
            ("FileDescription", nome),
            ("FileVersion", versao),
            ("InternalName", nome),
            ("LegalCopyright", empresa),
            ("OriginalFilename", &arquivo),
            ("ProductName", nome),
            ("ProductVersion", versao),
        ],
    ));
    pe::gravar_recursos(&mut b, &recursos)?;
    pe::sem_console(&mut b)?;
    let vc: Vec<String> = pe::importacoes(&b)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| pe::dll_do_vc(d))
        .collect();
    if !vc.is_empty() {
        avisos.push(format!(
            "o runtime desta instalação precisa do redistribuível do Visual C++ na máquina do \
             jogador ({}); o do portátil não precisa",
            vc.join(", ")
        ));
    }
    std::fs::write(destino, b).map_err(io(destino))
}

/// Biblioteca padrão da engine, sem as amostras.
fn copiar_biblioteca(
    assets: &Path,
    destino: &Path,
    ac: &Acompanhar<'_>,
) -> Result<(), ErroExportar> {
    let it = walkdir::WalkDir::new(assets)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !(n.starts_with('.') || (e.depth() == 1 && n == "samples"))
        });
    for e in it {
        let e = e.map_err(|e| io(assets)(e.into()))?;
        if e.file_type().is_file() {
            let rel = e.path().strip_prefix(assets).unwrap_or(e.path());
            copiar(e.path(), &destino.join(rel), ac.cancelar)?;
        }
    }
    Ok(())
}

fn medir(pasta: &Path) -> Result<(usize, u64), ErroExportar> {
    let mut r = (0, 0);
    for e in walkdir::WalkDir::new(pasta) {
        let e = e.map_err(|e| io(pasta)(e.into()))?;
        if e.file_type().is_file() {
            r.0 += 1;
            r.1 += e.metadata().map_err(|e| io(pasta)(e.into()))?.len();
        }
    }
    Ok(r)
}

/// Compacta `pasta` com `raiz` como primeira pasta do zip.
fn compactar(
    pasta: &Path,
    raiz: &str,
    zip: &Path,
    total: u64,
    ac: &Acompanhar<'_>,
    (de, ate): (f32, f32),
) -> Result<(), ErroExportar> {
    let f = std::fs::File::create(zip).map_err(io(zip))?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(f));
    let mut feito = 0u64;
    for e in walkdir::WalkDir::new(pasta)
        .min_depth(1)
        .sort_by_file_name()
    {
        let e = e.map_err(|e| io(pasta)(e.into()))?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(pasta)
            .unwrap_or(e.path())
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = e.metadata().map_err(|e| io(pasta)(e.into()))?.len();
        z.start_file(format!("{raiz}/{rel}"), pacote::opcoes_do_zip(&rel, bytes))
            .map_err(pacote::erro_zip(zip))?;
        let mut r = std::fs::File::open(e.path()).map_err(io(e.path()))?;
        let mut b = vec![0u8; 1 << 20];
        loop {
            let fracao = (feito as f64 / total.max(1) as f64).min(1.0) as f32;
            avancar(ac, de + (ate - de) * fracao, "Compactando")?;
            let n = std::io::Read::read(&mut r, &mut b).map_err(io(e.path()))?;
            if n == 0 {
                break;
            }
            z.write_all(&b[..n]).map_err(io(zip))?;
            feito += n as u64;
        }
    }
    z.finish()
        .map_err(pacote::erro_zip(zip))?
        .flush()
        .map_err(io(zip))
}

/// O que já existe no destino pode ser trocado?
fn conferir_destino(
    pasta: &Path,
    zip: Option<&Path>,
    substituir: bool,
) -> Result<(), ErroExportar> {
    if pasta.exists() {
        if let Some(porque) = marca::impedimento(pasta)? {
            return Err(ErroExportar::Opcao(format!(
                "{} já existe e {porque}, então não foi tocada; mova ou renomeie a pasta, ou escolha \
                 outro destino",
                pasta.display()
            )));
        }
        if !substituir {
            return Err(ErroExportar::Opcao(format!(
                "{} já existe; peça para substituir ou escolha outro destino",
                pasta.display()
            )));
        }
    }
    if let Some(z) = zip.filter(|z| z.exists())
        && !(substituir && marca::zip_do_exportador(z))
    {
        return Err(ErroExportar::Opcao(format!(
            "{} já existe{}, então não foi tocado; mova o arquivo ou escolha outro destino",
            z.display(),
            if substituir {
                " e não é de uma exportação"
            } else {
                ""
            }
        )));
    }
    Ok(())
}

/// Troca a exportação anterior pela nova. Se algo falhar, a anterior volta.
fn trocar(
    nova: &Path,
    pasta: &Path,
    zip: Option<(&Path, &Path)>,
    anterior: &Path,
) -> Result<(), ErroExportar> {
    let havia = pasta.exists();
    if havia {
        std::fs::rename(pasta, anterior).map_err(|e| {
            ErroExportar::Opcao(format!(
                "não foi possível trocar {} (o jogo está aberto?): {e}",
                pasta.display()
            ))
        })?;
    }
    let voltar = || {
        if havia {
            let _ = std::fs::rename(anterior, pasta);
        }
    };
    if let Err(e) = std::fs::rename(nova, pasta) {
        voltar();
        return Err(io(pasta)(e));
    }
    if let Some((de, para)) = zip
        && let Err(e) = std::fs::rename(de, para)
    {
        // a pasta nova volta ao lugar temporário, onde a limpeza a apaga
        let _ = std::fs::rename(pasta, nova);
        voltar();
        return Err(io(para)(e));
    }
    if havia {
        let _ = std::fs::remove_dir_all(anterior);
    }
    Ok(())
}

/// Como um executável do runtime foi compilado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerfilRuntime {
    /// Otimizado: o que vai no jogo.
    Lancamento,
    /// De desenvolvimento, mais de duas vezes mais lento.
    Desenvolvimento,
    /// Sem a marca: compilado antes de ela existir.
    Desconhecido,
}

/// Lê a marca que o runtime grava em si (`PERFIL`, em `runtime/src/main.rs`).
pub fn perfil_do_runtime(runtime: &Path) -> Result<PerfilRuntime, ErroExportar> {
    let b = std::fs::read(runtime).map_err(io(runtime))?;
    // esta biblioteca também entra no runtime: com a primeira letra trocada aqui, só a marca dele é achada
    let mut marca = *b"_vengia-runtime:perfil:";
    marca[0] = std::hint::black_box(b'e');
    let mut resto = &b[..];
    while let Some(i) = resto.windows(marca.len()).position(|w| w == marca) {
        resto = &resto[i + marca.len()..];
        if resto.starts_with(b"desenvolvimento;") {
            return Ok(PerfilRuntime::Desenvolvimento);
        }
        if resto.starts_with(b"lancamento;") {
            return Ok(PerfilRuntime::Lancamento);
        }
    }
    Ok(PerfilRuntime::Desconhecido)
}

/// Um campo de material que esta engine não conhece fica sem efeito, e quem joga não teria como saber.
fn conferir_materiais(projeto: &Path) -> Result<(), ErroExportar> {
    use world::ext::materiais::{CAMPO_DESCONHECIDO, library_diagnostics, load_library};
    let campos: Vec<String> =
        library_diagnostics(&load_library(Some(projeto), None), Some(projeto))
            .into_iter()
            .filter(|d| d.codigo == CAMPO_DESCONHECIDO)
            .map(|d| format!("{}, linha {}: {}", d.arquivo, d.linha, d.mensagem))
            .collect();
    if campos.is_empty() {
        return Ok(());
    }
    Err(ErroExportar::Projeto(format!(
        "há material com campo que esta engine não conhece, e o jogo sairia diferente do que o arquivo pede.\n{}\n\
         Para exportar, abra cada arquivo na linha indicada e corrija o nome do campo ou apague-o; se o material \
         veio de uma versão mais nova da engine, atualize a engine.",
        campos.join("\n")
    )))
}

/// Exporta o jogo. Cancelar ou falhar não deixa restos nem toca na exportação anterior.
pub fn exportar(op: &Opcoes, ac: &Acompanhar<'_>) -> Result<Relatorio, ErroExportar> {
    avancar(ac, 0.0, "Conferindo o projeto")?;
    let mut projeto = ler_projeto(&op.projeto)?;
    conferir_materiais(&op.projeto)?;
    let nome = match texto_curto("nome", &op.nome)? {
        n if n.is_empty() => texto_curto("nome do projeto", &projeto.nome)?,
        n => n,
    };
    let versao = match texto_curto("versão", &op.versao)? {
        v if v.is_empty() => "1.0.0".to_string(),
        v => v,
    };
    let empresa = texto_curto("empresa", &op.empresa)?;
    let id = id_do_jogo(&projeto, &empresa)?;
    let arquivo = higienizar_nome(&nome);
    if !op.instalacao.runtime.is_file() {
        return Err(ErroExportar::Opcao(format!(
            "runtime não encontrado: {}",
            op.instalacao.runtime.display()
        )));
    }
    let perfil = perfil_do_runtime(&op.instalacao.runtime)?;
    if perfil == PerfilRuntime::Desenvolvimento {
        return Err(ErroExportar::Opcao(format!(
            "{} é um runtime de desenvolvimento, e o jogo sairia mais de duas vezes mais lento: use o da \
             instalação do Studio (tools/portatil.ps1) ou um compilado com `cargo build --release -p runtime`",
            op.instalacao.runtime.display()
        )));
    }
    if !op.instalacao.assets.is_dir() {
        return Err(ErroExportar::Opcao(format!(
            "biblioteca padrão não encontrada: {}",
            op.instalacao.assets.display()
        )));
    }
    let com_scripts = scripts::tem_scripts(&op.projeto);
    let host = match (com_scripts, &op.instalacao.host) {
        (false, _) => None,
        (true, Some(h)) => Some(h.as_path()),
        (true, None) => {
            return Err(ErroExportar::Opcao(
                "o jogo tem scripts C#, mas o host de scripts (evengia-scripthost) não está nesta \
                 instalação"
                    .into(),
            ));
        }
    };

    let destino = std::path::absolute(&op.destino).map_err(io(&op.destino))?;
    if crate::destino_no_projeto(&op.projeto, &destino) {
        return Err(ErroExportar::Opcao(format!(
            "{} fica dentro do projeto, e uma exportação entraria na seguinte; escolha uma pasta fora dele",
            destino.display()
        )));
    }
    let pasta = destino.join(&arquivo);
    let zip = op.zip.then(|| destino.join(format!("{arquivo}.zip")));
    conferir_destino(&pasta, zip.as_deref(), op.substituir)?;
    let marca = std::process::id();
    let nova = destino.join(format!(".{arquivo}.exportando-{marca}"));
    let zip_novo = destino.join(format!(".{arquivo}.zip.exportando-{marca}"));
    let anterior = destino.join(format!(".{arquivo}.anterior-{marca}"));
    // de um processo antigo com o mesmo número, ou de outra exportação em andamento neste
    if nova.exists() || anterior.exists() {
        return Err(ErroExportar::Opcao(format!(
            "já há uma exportação de {arquivo} em andamento em {}",
            destino.display()
        )));
    }
    let criadas = destino
        .ancestors()
        .take_while(|p| !p.exists())
        .map(Path::to_path_buf)
        .collect();
    let mut limpeza = Limpeza {
        caminhos: Vec::new(),
        criadas,
    };
    std::fs::create_dir_all(&destino).map_err(io(&destino))?;
    std::fs::create_dir(&nova).map_err(io(&nova))?;
    limpeza.caminhos.push(nova.clone());

    let autor = Autor::novo(&op.projeto);
    let mut avisos = Vec::new();
    if perfil == PerfilRuntime::Desconhecido {
        avisos.push(format!(
            "não dá para saber se {} é de lançamento ou de desenvolvimento, que é bem mais lento: ele é \
             anterior a esta conferência. Na dúvida, use o da instalação do Studio",
            op.instalacao.runtime.display()
        ));
    }

    if let Some(host) = host {
        avancar(ac, 0.02, "Compilando os scripts C#")?;
        let saida = nova.join(PASTA_SCRIPTS);
        std::fs::create_dir(&saida).map_err(io(&saida))?;
        scripts::compilar(host, &op.projeto, &saida, &autor, ac.cancelar)?;
        avancar(ac, 0.15, "Copiando o host de scripts")?;
        avisos.extend(scripts::copiar_host(host, &saida, &autor, ac.cancelar)?);
    }

    avancar(ac, 0.25, "Escolhendo os arquivos")?;
    let mut evitar = vec![nova.clone(), pasta.clone()];
    evitar.push(destino.join(format!("{arquivo}.zip")));
    let selecao = pacote::selecionar(&op.projeto, &evitar)?;
    let cena =
        check_relative(&projeto.cena_inicial).map_err(|e| ErroExportar::Projeto(e.to_string()))?;
    if !selecao
        .itens
        .iter()
        .any(|i| i.nome.eq_ignore_ascii_case(&cena))
    {
        return Err(ErroExportar::Projeto(format!(
            "a cena inicial `{cena}` fica numa pasta que não vai para o jogo"
        )));
    }
    avisos.extend(selecao.avisos.iter().cloned());
    projeto.nome.clone_from(&nome);
    // ferramentas do autor não interessam ao jogador
    projeto.dependencias_externas.clear();
    let dados = nova.join(DADOS);
    avisos.extend(pacote::escrever(
        &selecao,
        &projeto,
        &dados,
        &autor,
        ac,
        (0.25, 0.6),
    )?);
    if !selecao.fora.is_empty() {
        avisos.push(format!(
            "ficaram fora do jogo (fontes e documentos do autor): {}",
            pacote::resumir(&selecao.fora)
        ));
    }

    avancar(ac, 0.6, "Conferindo os dados")?;
    let manifesto = ManifestoJogo {
        formato: VERSAO_MANIFESTO,
        nome: nome.clone(),
        versao: versao.clone(),
        id,
        dados_blake3: pacote::resumo_do_arquivo(&dados, ac.cancelar)?,
        scripts: com_scripts,
    };
    let texto = ron::ser::to_string_pretty(&manifesto, ron::ser::PrettyConfig::new())
        .map_err(|e| ErroExportar::Projeto(e.to_string()))?;
    let caminho = nova.join(MANIFESTO_JOGO);
    std::fs::write(&caminho, texto).map_err(io(&caminho))?;

    avancar(ac, 0.68, "Montando o executável")?;
    let exe = if cfg!(windows) {
        format!("{arquivo}.exe")
    } else {
        arquivo.clone()
    };
    montar_executavel(
        op,
        &nome,
        &versao,
        &empresa,
        &nova.join(&exe),
        &autor,
        &mut avisos,
    )?;

    avancar(ac, 0.75, "Copiando a biblioteca padrão")?;
    copiar_biblioteca(&op.instalacao.assets, &nova.join("assets"), ac)?;

    avancar(ac, 0.78, "Juntando as licenças")?;
    let procedencia = match Procedencia::ler(&op.projeto) {
        Ok(p) => {
            avisos.extend(juntar_sem_registro(p.avisos(&op.projeto)));
            p
        }
        Err(e) => {
            avisos.push(format!(
                "procedência dos assets ilegível, sem conferir licenças: {e}"
            ));
            Procedencia::default()
        }
    };
    let texto = montar(&Fontes {
        nome: &nome,
        empresa: &empresa,
        projeto: &op.projeto,
        assets: &op.instalacao.assets,
        host,
        procedencia: &procedencia,
    })?;
    let texto = autor.limpar_texto(&texto).unwrap_or(texto);
    let caminho = nova.join("LICENCAS.txt");
    // com BOM e CRLF, o Bloco de Notas de qualquer Windows mostra os acentos e as linhas
    std::fs::write(
        &caminho,
        format!(
            "\u{feff}{}",
            texto.replace("\r\n", "\n").replace('\n', "\r\n")
        ),
    )
    .map_err(io(&caminho))?;

    if op.dados_na_pasta {
        let caminho = nova.join(pastas::ARQUIVO_PORTATIL);
        std::fs::write(
            &caminho,
            "\u{feff}Com este arquivo aqui, saves e opções ficam na pasta dados.\r\n",
        )
        .map_err(io(&caminho))?;
    }

    marca::escrever(&nova)?;
    let (arquivos, bytes) = medir(&nova)?;
    if zip.is_some() {
        limpeza.caminhos.push(zip_novo.clone());
        compactar(&nova, &arquivo, &zip_novo, bytes, ac, (0.8, 0.99))?;
    }
    avancar(ac, 0.99, "Finalizando")?;
    // a última chance de cancelar: daqui em diante a troca vai até o fim
    cancelada(ac.cancelar)?;
    conferir_destino(&pasta, zip.as_deref(), op.substituir)?;
    trocar(
        &nova,
        &pasta,
        zip.as_deref().map(|z| (zip_novo.as_path(), z)),
        &anterior,
    )?;
    limpeza.caminhos.clear();
    limpeza.criadas.clear();
    if anterior.exists() {
        avisos.push(format!(
            "sobrou a exportação anterior em {}: apague quando puder",
            anterior.display()
        ));
    }
    let zip_velho = destino.join(format!("{arquivo}.zip"));
    if zip.is_none() && zip_velho.is_file() {
        avisos.push(format!(
            "{} é de uma exportação anterior",
            zip_velho.display()
        ));
    }
    (ac.progresso)(crate::Progresso {
        fracao: 1.0,
        etapa: "Pronto".into(),
    });
    Ok(Relatorio {
        executavel: pasta.join(exe),
        pasta,
        zip,
        arquivos,
        bytes,
        avisos,
    })
}

/// Muitos assets sem registro viram um aviso só.
fn juntar_sem_registro(avisos: Vec<String>) -> Vec<String> {
    let (sem, mut outros): (Vec<String>, Vec<String>) = avisos
        .into_iter()
        .partition(|a| a.ends_with("sem procedência registrada"));
    if sem.len() <= 5 {
        outros.extend(sem);
    } else {
        let nomes: Vec<String> = sem
            .iter()
            .map(|a| a.split(": ").next().unwrap_or(a).to_string())
            .collect();
        outros.push(format!(
            "{} assets sem procedência registrada: {}",
            nomes.len(),
            pacote::resumir(&nomes)
        ));
    }
    outros
}
