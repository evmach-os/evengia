//! Captura contínua do som (`media.audio`): lê a mistura final que a sessão toca
//! ([`EngineHandle::ler_audio`]) e a publica na memória compartilhada `Local\\ModBridge.Audio`, no
//! layout do contrato do ModBridge (CONTRACTS §8.2): cabeçalho de 64 bytes (`MBAU`, versão 1, taxa,
//! canais, formato 1 = f32le, capacidade, `write_pos`, horário da última escrita) e um anel de bytes
//! com ao menos 4 s de som.
//!
//! Mudo, saem as amostras de silêncio que a sessão tocar. Se a taxa ou os canais mudarem, o fluxo
//! recomeça no formato novo, avisado no cabeçalho e no `MediaStatus`.
//!
//! É só o som da engine: o áudio do sistema ou de outro processo não passa por aqui. Ler consome as
//! amostras, então só o laço da captura lê enquanto ela está ativa.

use super::conv;
use super::memoria::Memoria;
use super::proto as mb;
use crate::handle::EngineHandle;
use parking_lot::Mutex;
use std::sync::Arc;
use std::time::Duration;
use tonic::Status;

/// Nome do mapeamento.
pub(crate) const MAPEAMENTO: &str = "Local\\ModBridge.Audio";
const CABECALHO: usize = 64;
/// Intervalo entre leituras.
const PERIODO: Duration = Duration::from_millis(20);

/// Escritor do anel de áudio.
struct Som {
    m: Memoria,
    taxa: u32,
    canais: u16,
    capacidade: usize,
    /// Bytes já escritos.
    escritos: u64,
}

/// Capacidade do anel: 4 s arredondados para a potência de 2 seguinte.
fn capacidade(taxa: u32, canais: u16) -> usize {
    (taxa as usize * canais as usize * 4 * 4).next_power_of_two()
}

impl Som {
    fn criar(nome: &str, taxa: u32, canais: u16, capacidade: usize) -> Result<Self, String> {
        let m = Memoria::criar(nome, CABECALHO + capacidade)?;
        m.gravar(4, &1u32.to_le_bytes());
        m.gravar(8, &taxa.to_le_bytes());
        m.gravar(12, &canais.to_le_bytes());
        m.gravar(14, &1u16.to_le_bytes());
        m.gravar(16, &(capacidade as u32).to_le_bytes());
        // a assinatura por último: quem abrir antes vê um cabeçalho vazio
        m.gravar(0, b"MBAU");
        Ok(Self {
            m,
            taxa,
            canais,
            capacidade,
            escritos: 0,
        })
    }

    /// Recomeça o fluxo em outro formato, na mesma memória: recriá-la falharia com um leitor aberto.
    /// O leitor vê a taxa e os canais novos no cabeçalho antes da primeira amostra deles; `write_pos`
    /// continua de onde estava (é monotônico), alinhado ao quadro novo.
    fn trocar_formato(&mut self, taxa: u32, canais: u16) {
        if (self.taxa, self.canais) == (taxa, canais) {
            return;
        }
        tracing::info!(
            "ModBridge: o som mudou de {} Hz x{} para {taxa} Hz x{canais}",
            self.taxa,
            self.canais
        );
        (self.taxa, self.canais) = (taxa, canais);
        self.m.gravar(8, &taxa.to_le_bytes());
        self.m.gravar(12, &canais.to_le_bytes());
        let alinhado = self.escritos.next_multiple_of(u64::from(canais) * 4);
        let folga = (alinhado - self.escritos) as usize;
        self.anexar(&vec![0; folga]);
    }

    /// Escreve amostras intercaladas (só quadros inteiros).
    fn escrever(&mut self, amostras: &[f32], us: i64) {
        let inteiras = amostras.len() - amostras.len() % self.canais as usize;
        if inteiras == 0 {
            return;
        }
        let bytes: Vec<u8> = amostras[..inteiras]
            .iter()
            .flat_map(|a| if a.is_finite() { *a } else { 0.0 }.to_le_bytes())
            .collect();
        self.m.gravar(32, &us.to_le_bytes());
        self.anexar(&bytes);
    }

    /// Põe bytes no anel e publica a posição nova.
    fn anexar(&mut self, bytes: &[u8]) {
        // um bloco maior que o anel só deixa nele o fim
        let pulo = bytes.len().saturating_sub(self.capacidade);
        let inicio = ((self.escritos + pulo as u64) % self.capacidade as u64) as usize;
        let util = &bytes[pulo..];
        let ate_o_fim = util.len().min(self.capacidade - inicio);
        self.m.gravar(CABECALHO + inicio, &util[..ate_o_fim]);
        self.m.gravar(CABECALHO, &util[ate_o_fim..]);
        self.escritos += bytes.len() as u64;
        self.m.publicar64(24, self.escritos);
    }
}

/// Captura de áudio do adaptador.
#[derive(Default)]
pub(crate) struct Audio {
    tarefa: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Fica aberta enquanto o adaptador vive: recriá-la falharia com um leitor ainda na antiga.
    som: Arc<Mutex<Option<Som>>>,
}

/// Taxa e canais do som da sessão (`None` = ninguém toca). Descarta o que houver para ler.
fn formato(h: &EngineHandle) -> Option<(u32, u16)> {
    h.ler_audio(&mut Vec::new())
        .filter(|(taxa, canais)| *taxa > 0 && *canais > 0)
}

impl Audio {
    fn ativa(&self) -> bool {
        self.tarefa
            .lock()
            .as_ref()
            .is_some_and(|t| !t.is_finished())
    }

    /// A sessão toca som que dá para capturar.
    pub(crate) fn disponivel(&self, h: &EngineHandle) -> bool {
        // com a captura ativa, perguntar roubaria amostras dela
        cfg!(windows) && (self.ativa() || formato(h).is_some())
    }

    /// Começa (já ativa: continua).
    pub(crate) fn iniciar(
        &self,
        h: &EngineHandle,
        r: &mb::StartAudioCaptureRequest,
    ) -> Result<(), Status> {
        if r.process_id != 0 && r.process_id != std::process::id() {
            return Err(Status::invalid_argument(
                "o adaptador só captura o som da própria engine (deixe process_id vazio)",
            ));
        }
        let mut tarefa = self.tarefa.lock();
        if tarefa.as_ref().is_some_and(|t| !t.is_finished()) {
            return Ok(());
        }
        let (taxa, canais) = formato(h).ok_or_else(|| {
            Status::unavailable("esta sessão não toca som (abra pelo runtime ou pelo editor)")
        })?;
        preparar(&mut self.som.lock(), taxa, canais).map_err(Status::failed_precondition)?;
        *tarefa = Some(tokio::spawn(laco(h.clone(), self.som.clone())));
        Ok(())
    }

    /// Para a captura.
    pub(crate) fn parar(&self) {
        if let Some(t) = self.tarefa.lock().take() {
            t.abort();
        }
    }

    /// Preenche a parte de áudio do estado.
    pub(crate) fn estado(&self, s: &mut mb::MediaStatus) {
        if !self.ativa() {
            return;
        }
        if let Some(x) = self.som.lock().as_ref() {
            s.audio_active = true;
            s.sample_rate = x.taxa;
            s.channels = u32::from(x.canais);
            s.audio_bytes_written = x.escritos;
            s.audio_mapping = MAPEAMENTO.into();
            s.audio_format = "f32le".into();
        }
    }
}

/// Garante a memória no formato dado.
fn preparar(som: &mut Option<Som>, taxa: u32, canais: u16) -> Result<(), String> {
    match som {
        Some(s) => s.trocar_formato(taxa, canais),
        None => {
            let c = capacidade(taxa, canais);
            *som = Some(Som::criar(MAPEAMENTO, taxa, canais, c)?);
        }
    }
    Ok(())
}

/// Laço da captura: termina quando a sessão deixa de tocar som.
async fn laco(h: EngineHandle, som: Arc<Mutex<Option<Som>>>) {
    let mut amostras: Vec<f32> = Vec::new();
    let mut relogio = tokio::time::interval(PERIODO);
    relogio.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        relogio.tick().await;
        amostras.clear();
        let Some((taxa, canais)) = h.ler_audio(&mut amostras) else {
            tracing::info!("ModBridge: a sessão parou de tocar som; captura de áudio encerrada");
            return;
        };
        if h.is_shutdown() {
            return;
        }
        if taxa == 0 || canais == 0 || amostras.is_empty() {
            continue;
        }
        let mut g = som.lock();
        // o dispositivo pode ter trocado de formato
        if let Err(m) = preparar(&mut g, taxa, canais) {
            tracing::warn!("ModBridge: captura de áudio: {m}");
            return;
        }
        if let Some(s) = g.as_mut() {
            s.escrever(&amostras, conv::agora_ms() * 1000);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anel_guarda_quatro_segundos() {
        // 48 kHz estéreo f32 = 384000 bytes por segundo
        assert_eq!(capacidade(48_000, 2), 2 * 1024 * 1024);
        assert!(capacidade(44_100, 1).is_power_of_two());
    }

    #[cfg(windows)]
    #[test]
    fn troca_de_formato_sem_fechar_a_memoria() {
        let nome = format!("Local\\Evengia.TesteTroca.{}", std::process::id());
        let mut s = Som::criar(&nome, 48_000, 1, 32).unwrap();
        s.escrever(&[1.0], 1);
        s.trocar_formato(44_100, 2);
        assert_eq!(s.m.ler(8, 4), 44_100u32.to_le_bytes());
        assert_eq!(s.m.ler(12, 2), 2u16.to_le_bytes());
        // 4 bytes viram 8: o começo de um quadro estéreo
        assert_eq!(s.m.ler(24, 8), 8u64.to_le_bytes());
        s.escrever(&[2.0, 3.0], 2);
        assert_eq!(s.m.ler(24, 8), 16u64.to_le_bytes());
        assert_eq!(s.m.ler(64 + 8, 4), 2.0f32.to_le_bytes());
    }

    #[cfg(windows)]
    #[test]
    fn publica_no_layout_do_modbridge() {
        let nome = format!("Local\\Evengia.TesteAudio.{}", std::process::id());
        let mut s = Som::criar(&nome, 48_000, 2, 32).unwrap();
        assert_eq!(s.m.ler(0, 4), b"MBAU");
        assert_eq!(s.m.ler(8, 4), 48_000u32.to_le_bytes());
        assert_eq!(s.m.ler(12, 4), [2, 0, 1, 0]);
        assert_eq!(s.m.ler(16, 4), 32u32.to_le_bytes());
        let anel = |s: &Som| -> Vec<f32> {
            s.m.ler(64, 32)
                .chunks(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect()
        };
        // a amostra solta no fim não forma um quadro
        s.escrever(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 9.0], 77);
        assert_eq!(anel(&s), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.0, 0.0]);
        assert_eq!(s.m.ler(24, 8), 24u64.to_le_bytes());
        assert_eq!(s.m.ler(32, 8), 77i64.to_le_bytes());
        // dá a volta
        s.escrever(&[7.0, 8.0, 9.0, f32::NAN], 78);
        assert_eq!(anel(&s), [9.0, 0.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
        assert_eq!(s.m.ler(24, 8), 40u64.to_le_bytes());
        // maior que o anel: ficam as últimas 8, cada byte k em k % 32
        let muitas: Vec<f32> = (0..20).map(|x| x as f32).collect();
        s.escrever(&muitas, 79);
        assert_eq!(s.m.ler(24, 8), 120u64.to_le_bytes());
        assert_eq!(anel(&s), [14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 12.0, 13.0]);
    }
}
