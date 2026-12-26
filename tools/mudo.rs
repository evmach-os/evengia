//! Lançador de testes: abre o runtime de verdade (EVENGIA_RUNTIME_REAL) sempre com `--audio-offline`, para
//! o som não sair na caixa de quem usa a máquina. O WAV é apagado no fim. Compilado por `isolado.py`.
use std::path::PathBuf;
use std::process::{Child, Command, exit};
use std::time::Duration;

/// Quem abriu o jogo confere o número do processo no anúncio do canal: põe o deste, que é o filho dele.
fn assumir(anuncio: &PathBuf, filho: &Child) -> bool {
    let Ok(t) = std::fs::read_to_string(anuncio) else {
        return false;
    };
    let (dele, meu) = (format!("\"pid\":{}", filho.id()), format!("\"pid\":{}", std::process::id()));
    if !t.contains(&dele) {
        return false;
    }
    let novo = anuncio.with_extension("mudo");
    std::fs::write(&novo, t.replace(&dele, &meu)).is_ok() && std::fs::rename(&novo, anuncio).is_ok()
}

fn main() {
    let Some(real) = std::env::var_os("EVENGIA_RUNTIME_REAL") else {
        eprintln!("falta EVENGIA_RUNTIME: diga o runtime antes de chamar isolado.py");
        exit(3);
    };
    // EVENGIA_SOM_GRAVADO guarda a mixagem nesse arquivo, para provar que um som tocou sem ninguém ouvir.
    let guardar = std::env::var_os("EVENGIA_SOM_GRAVADO").map(PathBuf::from);
    let wav = guardar.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("evengia-mudo-{}.wav", std::process::id()))
    });
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    let anuncio = args.iter().position(|a| a == "--controle").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if !args.iter().any(|a| a == "--audio-offline") {
        args.push("--audio-offline".into());
        args.push(wav.clone().into());
    }
    let mut filho = match Command::new(&real).args(args).spawn() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{}: {e}", real.to_string_lossy());
            exit(3);
        }
    };
    let mut falta = anuncio.is_some();
    let codigo = loop {
        if let Ok(Some(s)) = filho.try_wait() {
            break s.code().unwrap_or(1);
        }
        if falta && let Some(a) = &anuncio {
            falta = !assumir(a, &filho);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if guardar.is_none() {
        let _ = std::fs::remove_file(&wav);
    }
    exit(codigo);
}
