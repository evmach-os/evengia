//! Gera as falas dos projetos de exemplo por síntese de formantes (nenhuma voz gravada): cada
//! fala vira `exemplos/<projeto>/audio/falas/<nome>.wav` (22,05 kHz, mono, 16 bits). A geração
//! é determinística (semente pelo nome da fala): rodar de novo reproduz os mesmos arquivos.
//!
//! `cargo run -p exemplos-verif --example gerar_falas`

use audio::{FormatoWav, SampleBuffer, analise};
use exemplos_verif::fala::{falar, fonemas_desconhecidos, normalizar, semente_de};

const TAXA: u32 = 22_050;

/// Voz: frequência fundamental (Hz) e escala dos formantes (1 = adulto; maior = trato mais curto).
#[derive(Clone, Copy)]
struct Voz {
    f0: f32,
    escala: f32,
}

const TOME: Voz = Voz {
    f0: 102.0,
    escala: 1.0,
};
const LIA: Voz = Voz {
    f0: 205.0,
    escala: 1.15,
};
const NINA: Voz = Voz {
    f0: 265.0,
    escala: 1.27,
};
const IARA: Voz = Voz {
    f0: 190.0,
    escala: 1.13,
};
const BENTO: Voz = Voz {
    f0: 125.0,
    escala: 1.03,
};

/// (projeto, nome do arquivo, voz, exclamação, texto escrito, fonemas).
type Linha = (
    &'static str,
    &'static str,
    Voz,
    bool,
    &'static str,
    &'static str,
);

const FALAS: &[Linha] = &[
    // ------------------------------------------------------------------ fase-2d (Enseada do Farol)
    (
        "fase-2d",
        "tome_perto",
        TOME,
        true,
        "Aqui! Venha cá!",
        "a 'k i: _ 'v e~ n i a 'k a:",
    ),
    (
        "fase-2d",
        "tome_chegou",
        TOME,
        true,
        "Ei, você aí! Ainda bem que chegou.",
        "'e i _ v o 's e: a 'i: _ _ a 'i~ d a 'b e~ i~ k i S e 'g o u",
    ),
    (
        "fase-2d",
        "tome_nina",
        TOME,
        true,
        "A Nina ficou presa no farol. A maré vai subir!",
        "a 'n i: n a f i 'k o u 'p r e z a n u f a 'r O u _ _ a m a 'r E: 'v a i s u 'b i: r",
    ),
    (
        "fase-2d",
        "tome_gracas",
        TOME,
        true,
        "Graças aos céus, você veio!",
        "'g r a: s a z a u s 's E: u s _ v o 's e: 'v e: i u",
    ),
    (
        "fase-2d",
        "tome_pedido",
        TOME,
        false,
        "O poço desabou e há lava no caminho. Pode ajudar?",
        "u 'p o: s u d e z a 'b o u _ i 'a: 'l a: v a n u k a 'm i: n u _ _ 'p O d Z i a Z u 'd a: r",
    ),
    (
        "fase-2d",
        "tome_dica",
        TOME,
        false,
        "Tem uma tábua no barracão. Ela cobre o poço.",
        "t e~ i~ 'u: m a 't a: b u a n u b a h a 'k a~ u~ _ _ 'E: l a 'k O b r i u 'p o: s u",
    ),
    (
        "fase-2d",
        "tome_instrucoes",
        TOME,
        true,
        "A chave do farol caiu na outra margem. Cuidado com o fogo!",
        "a 'S a: v i d u f a 'r O u k a 'i u n a 'o u t r a 'm a r Z e~ i~ _ _ k u i 'd a: d u 'k o~ u 'f o: g u",
    ),
    (
        "fase-2d",
        "tome_mare",
        TOME,
        true,
        "A maré está subindo! Depressa!",
        "a m a 'r E: i s 't a: s u 'b i~ d u _ _ d e 'p r E: s a",
    ),
    ("fase-2d", "lia_ai", LIA, true, "Aaah!", "'a: a: a: _"),
    (
        "fase-2d",
        "lia_ponte",
        LIA,
        false,
        "Pronto, agora dá para passar.",
        "'p r o~ t u _ a 'g O r a 'd a: 'p a r a p a 's a: r",
    ),
    (
        "fase-2d",
        "nina_veio",
        NINA,
        true,
        "Você veio! Vamos para o barco!",
        "v o 's e: 'v e: i u _ _ 'v a~ m u s 'p a r a u 'b a r k u",
    ),
    (
        "fase-2d",
        "nina_obrigada",
        NINA,
        true,
        "Obrigada! O farol vai brilhar de novo.",
        "o b r i 'g a: d a _ _ u f a 'r O u 'v a i b r i 'l i a: r d Z i 'n o: v u",
    ),
    // ------------------------------------------------------------------ fase-3d (Vale da Nascente)
    (
        "fase-3d",
        "iara_bemvindo",
        IARA,
        true,
        "Bento! Que bom que você veio.",
        "'b e~ t u _ _ k i 'b o~ k i v o 's e: 'v e: i u",
    ),
    (
        "fase-3d",
        "iara_chuva",
        IARA,
        false,
        "A chuva está engrossando e a ponte do rio caiu.",
        "a 'S u: v a i s 't a: e~ g r o 's a~ d u _ i a 'p o~ t S i d u 'h i: u k a 'i u",
    ),
    (
        "fase-3d",
        "iara_pedido",
        IARA,
        false,
        "Preciso das três sementes do viveiro antes que o rio suba. Vem comigo?",
        "p r e 's i: z u d a s 't r e: i s s e 'm e~ t S i s d u v i 'v e i r u _ _ 'v e~ i~ k o 'm i: g u",
    ),
    (
        "fase-3d",
        "iara_ponte",
        IARA,
        true,
        "Atravesse pelo vau, onde a água é rasa. Fique longe do remanso!",
        "a t r a 'v E s i p e l u 'v a u _ 'o~ d Z i a 'a: g u a 'E: 'h a: z a _ _ 'f i k i 'l o~ Z i d u h e 'm a~ s u",
    ),
    (
        "fase-3d",
        "iara_cuidado",
        IARA,
        true,
        "Cuidado! A água está subindo!",
        "k u i 'd a: d u _ _ a 'a: g u a i s 't a: s u 'b i~ d u",
    ),
    (
        "fase-3d",
        "iara_obrigada",
        IARA,
        true,
        "Conseguimos! O viveiro está salvo.",
        "k o~ s e 'g i~ m u s _ _ u v i 'v e i r u i s 't a: 's a: u v u",
    ),
    (
        "fase-3d",
        "bento_achei",
        BENTO,
        false,
        "Achei mais uma semente.",
        "a 'S e i 'm a i s 'u: m a s e 'm e~ t S i",
    ),
    (
        "fase-3d",
        "bento_frio",
        BENTO,
        true,
        "Que água gelada!",
        "k i 'a: g u a Z e 'l a: d a",
    ),
];

fn main() -> anyhow::Result<()> {
    let raiz = exemplos_verif::pasta_exemplos();
    let filtro: Option<String> = std::env::args().nth(1);
    let mut total = 0;
    for (projeto, nome, voz, exclamacao, escrito, fonemas) in FALAS {
        if filtro.as_deref().is_some_and(|f| f != *projeto) {
            continue;
        }
        let ruins = fonemas_desconhecidos(fonemas);
        if !ruins.is_empty() {
            anyhow::bail!("{projeto}/{nome}: fonemas desconhecidos {ruins:?}");
        }
        let mut a = falar(
            fonemas,
            voz.f0,
            voz.escala,
            *exclamacao,
            TAXA as f32,
            semente_de(nome),
        );
        normalizar(&mut a, 0.8);
        let buf = SampleBuffer::mono(TAXA, a)?;
        let pasta = raiz.join(projeto).join("audio/falas");
        std::fs::create_dir_all(&pasta)?;
        let arquivo = pasta.join(format!("{nome}.wav"));
        buf.salvar_wav(&arquivo, FormatoWav::Pcm16)?;
        let est = analise::medir(buf.dados());
        println!(
            "{projeto:<8} {nome:<16} {:>4.2} s  f0 {:>3.0} Hz  pico {:>6.2} dBFS  RMS {:>6.2} dBFS  \"{escrito}\"",
            buf.duracao_s(),
            voz.f0,
            est.pico_db(),
            est.rms_db()
        );
        total += 1;
    }
    println!("{total} falas geradas em {}", raiz.display());
    Ok(())
}
