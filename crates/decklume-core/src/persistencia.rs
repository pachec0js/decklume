//! Utilitários compartilhados de persistência atômica em `<config_dir>/decklume/`.

#[cfg(unix)]
use std::fs::File;
use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::aparelhos::ErroArmazenamento;

pub(crate) const NOME_PASTA_CONFIG: &str = "decklume";

/// Retorna `<config_dir>/decklume/<nome_arquivo>`.
pub(crate) fn caminho_em_config_dir(nome_arquivo: &str) -> Result<PathBuf, ErroArmazenamento> {
    let base = dirs::config_dir().ok_or(ErroArmazenamento::PastaConfiguracaoIndisponivel)?;
    Ok(base.join(NOME_PASTA_CONFIG).join(nome_arquivo))
}

/// Retorna o timestamp Unix atual em segundos.
pub(crate) fn agora_unix_segundos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Grava `conteudo` atomicamente em `caminho` com permissões `0700`/`0600` no Unix.
pub(crate) fn gravar_atomico(caminho: &Path, conteudo: &str) -> Result<(), ErroArmazenamento> {
    let pasta = caminho
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    garantir_pasta_segura(pasta)?;

    let mut sufixo = [0_u8; 8];
    getrandom::fill(&mut sufixo).map_err(|_| ErroArmazenamento::FalhaAleatoriedade)?;
    let nome_base = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("arquivo.json");
    let caminho_temp = pasta.join(format!(
        ".{nome_base}.tmp-{}",
        URL_SAFE_NO_PAD.encode(sufixo)
    ));

    let resultado = (|| -> Result<(), ErroArmazenamento> {
        let mut opcoes = OpenOptions::new();
        opcoes.write(true).create_new(true);
        #[cfg(unix)]
        opcoes.mode(0o600);

        let mut arquivo = opcoes.open(&caminho_temp)?;
        arquivo.write_all(conteudo.as_bytes())?;
        arquivo.sync_all()?;
        drop(arquivo);

        std::fs::rename(&caminho_temp, caminho)?;
        sincronizar_pasta(pasta);
        Ok(())
    })();

    if resultado.is_err() {
        let _ = std::fs::remove_file(&caminho_temp);
    }

    resultado
}

/// Renomeia um arquivo corrompido ou com versão desconhecida para `<nome>.invalido-<ts>`.
pub(crate) fn preservar_arquivo_invalido(
    caminho: &Path,
    descricao: &str,
) -> Result<(), ErroArmazenamento> {
    let pasta = caminho
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let nome_base = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("arquivo.json");
    let ts = agora_unix_segundos();

    let mut destino = pasta.join(format!("{nome_base}.invalido-{ts}"));
    let mut tentativa = 1_u32;
    while destino.exists() {
        destino = pasta.join(format!("{nome_base}.invalido-{ts}-{tentativa}"));
        tentativa += 1;
    }

    std::fs::rename(caminho, &destino)?;
    tracing::warn!(
        arquivo_preservado = %destino.display(),
        "{descricao} corrompido ou com versão desconhecida; preservado sem sobrescrever"
    );
    Ok(())
}

fn garantir_pasta_segura(pasta: &Path) -> Result<(), std::io::Error> {
    if pasta.exists() {
        return Ok(());
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(pasta)
}

#[cfg(unix)]
fn sincronizar_pasta(pasta: &Path) {
    if let Ok(dir) = File::open(pasta) {
        let _ = dir.sync_all();
    }
}

#[cfg(not(unix))]
fn sincronizar_pasta(_pasta: &Path) {}
