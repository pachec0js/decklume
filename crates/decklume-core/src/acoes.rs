//! Execução segura de ações no PC (programa, site e pasta) sem uso de shell.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use thiserror::Error;

use crate::layout::{
    AcaoBotao, validar_argumentos_programa, validar_caminho_absoluto, validar_url_site,
};

/// Erro genérico de execução de ação (nunca armazena caminhos, URLs ou argumentos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ErroAcao {
    #[error("Endereço do site inválido.")]
    UrlInvalida,
    #[error("Caminho inválido.")]
    CaminhoInvalido,
    #[error("A pasta informada não existe ou não é uma pasta.")]
    PastaInexistente,
    #[error("Não foi possível iniciar a ação.")]
    FalhaAoIniciar,
}

/// Abstração para execução de ações no sistema operacional (permite substituição em testes).
pub trait ExecutorAcoes: Send + Sync {
    fn executar(&self, acao: &AcaoBotao) -> Result<(), ErroAcao>;
}

/// Executor real usando `std::process::Command` com argumentos separados e sem shell.
#[derive(Debug, Default, Clone, Copy)]
pub struct ExecutorSistema;

impl ExecutorAcoes for ExecutorSistema {
    fn executar(&self, acao: &AcaoBotao) -> Result<(), ErroAcao> {
        match acao {
            AcaoBotao::Programa {
                caminho,
                argumentos,
            } => {
                validar_caminho_absoluto(caminho).map_err(|_| ErroAcao::CaminhoInvalido)?;
                validar_argumentos_programa(argumentos).map_err(|_| ErroAcao::CaminhoInvalido)?;
                iniciar_sem_esperar(caminho, argumentos.iter().map(String::as_str))
            }
            AcaoBotao::Site { url } => {
                let validada = validar_url_site(url).map_err(|_| ErroAcao::UrlInvalida)?;
                abrir_com_sistema(validada.as_str())
            }
            AcaoBotao::Pasta { caminho } => {
                validar_caminho_absoluto(caminho).map_err(|_| ErroAcao::CaminhoInvalido)?;
                let metadados = std::fs::metadata(Path::new(caminho))
                    .map_err(|_| ErroAcao::PastaInexistente)?;
                if !metadados.is_dir() {
                    return Err(ErroAcao::PastaInexistente);
                }
                abrir_com_sistema(caminho)
            }
        }
    }
}

fn abrir_com_sistema(alvo: &str) -> Result<(), ErroAcao> {
    #[cfg(target_os = "linux")]
    {
        iniciar_sem_esperar("xdg-open", [alvo])
    }
    #[cfg(target_os = "windows")]
    {
        iniciar_sem_esperar("explorer.exe", [alvo])
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = alvo;
        Err(ErroAcao::FalhaAoIniciar)
    }
}

fn iniciar_sem_esperar<'a, I>(executavel: &str, argumentos: I) -> Result<(), ErroAcao>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut comando = Command::new(executavel);
    comando
        .args(argumentos)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    comando
        .spawn()
        .map(|_| ())
        .map_err(|_| ErroAcao::FalhaAoIniciar)
}

/// Executor falso para testes determinísticos que registra todas as chamadas recebidas.
#[derive(Debug, Default)]
pub struct ExecutorFalso {
    estado: Mutex<EstadoFalso>,
}

#[derive(Debug, Default)]
struct EstadoFalso {
    chamadas: Vec<AcaoBotao>,
    erro_configurado: Option<ErroAcao>,
}

impl ExecutorFalso {
    /// Cria um executor falso vazio sem erro configurado.
    pub fn novo() -> Self {
        Self::default()
    }

    /// Configura um erro que será retornado nas próximas chamadas (ou `None` para sucesso).
    pub fn definir_falha(&self, erro: Option<ErroAcao>) {
        self.estado
            .lock()
            .expect("mutex do executor falso não envenenado")
            .erro_configurado = erro;
    }

    /// Retorna cópia das ações registradas até o momento.
    pub fn chamadas(&self) -> Vec<AcaoBotao> {
        self.estado
            .lock()
            .expect("mutex do executor falso não envenenado")
            .chamadas
            .clone()
    }
}

impl ExecutorAcoes for ExecutorFalso {
    fn executar(&self, acao: &AcaoBotao) -> Result<(), ErroAcao> {
        let mut estado = self
            .estado
            .lock()
            .expect("mutex do executor falso não envenenado");
        estado.chamadas.push(acao.clone());
        match estado.erro_configurado {
            Some(erro) => Err(erro),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn executor_falso_registra_chamadas_com_argumentos_separados_e_simula_falha() {
        let exec = ExecutorFalso::novo();
        let acao = AcaoBotao::Programa {
            caminho: "/usr/bin/echo".to_owned(),
            argumentos: vec!["--flag".to_owned(), "com espaco".to_owned()],
        };

        exec.executar(&acao).unwrap();
        assert_eq!(exec.chamadas(), vec![acao.clone()]);

        exec.definir_falha(Some(ErroAcao::FalhaAoIniciar));
        assert_eq!(exec.executar(&acao), Err(ErroAcao::FalhaAoIniciar));
        assert_eq!(exec.chamadas().len(), 2);
    }

    #[test]
    fn executor_sistema_revalida_url_caminho_e_pasta_sem_vazar_detalhes_no_erro() {
        let exec = ExecutorSistema;

        let url_ruim = "javascript:alert(1)";
        let err_url = exec
            .executar(&AcaoBotao::Site {
                url: url_ruim.to_owned(),
            })
            .unwrap_err();
        assert_eq!(err_url, ErroAcao::UrlInvalida);
        assert!(!err_url.to_string().contains("javascript"));

        let err_file = exec
            .executar(&AcaoBotao::Site {
                url: "file:///etc/passwd".to_owned(),
            })
            .unwrap_err();
        assert_eq!(err_file, ErroAcao::UrlInvalida);

        let caminho_rel = "relativo/binario";
        let err_prog = exec
            .executar(&AcaoBotao::Programa {
                caminho: caminho_rel.to_owned(),
                argumentos: Vec::new(),
            })
            .unwrap_err();
        assert_eq!(err_prog, ErroAcao::CaminhoInvalido);
        assert!(!err_prog.to_string().contains(caminho_rel));

        let dir = TempDir::new().unwrap();
        let pasta_inexistente = dir.path().join("nao-existe");
        let err_pasta = exec
            .executar(&AcaoBotao::Pasta {
                caminho: pasta_inexistente.to_string_lossy().into_owned(),
            })
            .unwrap_err();
        assert_eq!(err_pasta, ErroAcao::PastaInexistente);
        assert!(!err_pasta.to_string().contains("nao-existe"));

        let arquivo_comum = dir.path().join("arquivo.txt");
        std::fs::write(&arquivo_comum, "oi").unwrap();
        let err_arquivo = exec
            .executar(&AcaoBotao::Pasta {
                caminho: arquivo_comum.to_string_lossy().into_owned(),
            })
            .unwrap_err();
        assert_eq!(err_arquivo, ErroAcao::PastaInexistente);
        assert!(!err_arquivo.to_string().contains("arquivo.txt"));
    }
}
