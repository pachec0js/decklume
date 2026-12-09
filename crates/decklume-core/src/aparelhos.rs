//! Armazenamento seguro de aparelhos pareados em `aparelhos.json`.

use std::collections::HashSet;
use std::fmt;
#[cfg(unix)]
use std::fs::File;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use thiserror::Error;

/// Versão atual do formato de `aparelhos.json`.
pub const VERSAO_ARQUIVO_APARELHOS: u32 = 1;

/// Tamanho da chave secreta de cada aparelho (256 bits).
pub const TAMANHO_CHAVE: usize = 32;

/// Tamanho do identificador aleatório de cada aparelho (128 bits).
pub const TAMANHO_ID_APARELHO: usize = 16;

/// Tamanho máximo permitido para o nome de um aparelho (em caracteres Unicode).
pub const TAMANHO_MAXIMO_NOME_APARELHO: usize = 40;

const NOME_PASTA_CONFIG: &str = "decklume";
const NOME_ARQUIVO_APARELHOS: &str = "aparelhos.json";

/// Chave secreta de 32 bytes associada a um aparelho pareado.
#[derive(Clone)]
pub struct ChaveAparelho([u8; TAMANHO_CHAVE]);

impl ChaveAparelho {
    /// Gera uma nova chave aleatória usando o CSPRNG do sistema.
    pub fn gerar() -> Result<Self, ErroArmazenamento> {
        let mut bytes = [0_u8; TAMANHO_CHAVE];
        getrandom::fill(&mut bytes).map_err(|_| ErroArmazenamento::FalhaAleatoriedade)?;
        Ok(Self(bytes))
    }

    /// Constrói uma chave a partir de 32 bytes já validados.
    pub fn de_bytes(bytes: [u8; TAMANHO_CHAVE]) -> Self {
        Self(bytes)
    }

    /// Retorna a referência para os 32 bytes da chave.
    pub fn como_bytes(&self) -> &[u8; TAMANHO_CHAVE] {
        &self.0
    }

    /// Codifica a chave em base64url sem padding.
    pub fn como_base64url(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }

    /// Decodifica uma chave em base64url sem padding, exigindo exatamente 32 bytes.
    pub fn de_base64url(texto: &str) -> Option<Self> {
        let bytes = URL_SAFE_NO_PAD.decode(texto).ok()?;
        let arr: [u8; TAMANHO_CHAVE] = bytes.try_into().ok()?;
        Some(Self(arr))
    }
}

impl PartialEq for ChaveAparelho {
    fn eq(&self, other: &Self) -> bool {
        bool::from(self.0.ct_eq(&other.0))
    }
}

impl Eq for ChaveAparelho {}

impl fmt::Debug for ChaveAparelho {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChaveAparelho([oculta])")
    }
}

/// Dados públicos de um aparelho pareado (sem chave secreta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumoAparelho {
    pub aparelho_id: String,
    pub nome: String,
    pub criado_em: u64,
    pub ultimo_uso_em: u64,
}

#[derive(Clone)]
struct AparelhoArmazenado {
    aparelho_id: String,
    nome: String,
    chave: ChaveAparelho,
    criado_em: u64,
    ultimo_uso_em: u64,
}

impl AparelhoArmazenado {
    fn resumo(&self) -> ResumoAparelho {
        ResumoAparelho {
            aparelho_id: self.aparelho_id.clone(),
            nome: self.nome.clone(),
            criado_em: self.criado_em,
            ultimo_uso_em: self.ultimo_uso_em,
        }
    }
}

impl fmt::Debug for AparelhoArmazenado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AparelhoArmazenado")
            .field("aparelho_id", &self.aparelho_id)
            .field("nome", &self.nome)
            .field("chave", &self.chave)
            .field("criado_em", &self.criado_em)
            .field("ultimo_uso_em", &self.ultimo_uso_em)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArquivoAparelhosJson {
    versao: u32,
    aparelhos: Vec<RegistroAparelhoJson>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistroAparelhoJson {
    aparelho_id: String,
    nome: String,
    chave: String,
    criado_em: u64,
    ultimo_uso_em: u64,
}

/// Erros de leitura ou gravação do arquivo de aparelhos.
#[derive(Debug, Error)]
pub enum ErroArmazenamento {
    #[error("pasta de configuração do usuário indisponível")]
    PastaConfiguracaoIndisponivel,
    #[error("falha ao gerar bytes aleatórios do sistema")]
    FalhaAleatoriedade,
    #[error("erro de entrada/saída ao acessar arquivo de aparelhos: {0}")]
    Io(#[from] std::io::Error),
    #[error("erro ao serializar arquivo de aparelhos: {0}")]
    Serializacao(#[from] serde_json::Error),
}

/// Retorna o caminho padrão `<config_dir>/decklume/aparelhos.json`.
pub fn caminho_arquivo_padrao() -> Result<PathBuf, ErroArmazenamento> {
    let base = dirs::config_dir().ok_or(ErroArmazenamento::PastaConfiguracaoIndisponivel)?;
    Ok(base.join(NOME_PASTA_CONFIG).join(NOME_ARQUIVO_APARELHOS))
}

/// Retorna o timestamp Unix atual em segundos.
pub fn agora_unix_segundos() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Limpa o nome enviado pelo celular para conter de 1 a 40 caracteres imprimíveis.
pub fn limpar_nome_aparelho(bruto: &str) -> Option<String> {
    let mut limpo = String::new();
    let mut ultimo_foi_espaco = true;

    for c in bruto.chars() {
        if c.is_control() {
            continue;
        }
        if c.is_whitespace() {
            if !ultimo_foi_espaco {
                limpo.push(' ');
                ultimo_foi_espaco = true;
            }
        } else {
            limpo.push(c);
            ultimo_foi_espaco = false;
        }
    }

    let cortado: String = limpo
        .trim()
        .chars()
        .take(TAMANHO_MAXIMO_NOME_APARELHO)
        .collect();
    let final_limpo = cortado.trim_end().to_owned();
    if final_limpo.is_empty() {
        None
    } else {
        Some(final_limpo)
    }
}

/// Repositório em memória sincronizado com `aparelhos.json`.
pub struct ArmazenamentoAparelhos {
    caminho: PathBuf,
    aparelhos: Vec<AparelhoArmazenado>,
}

impl fmt::Debug for ArmazenamentoAparelhos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArmazenamentoAparelhos")
            .field("caminho", &self.caminho)
            .field("quantidade", &self.aparelhos.len())
            .finish()
    }
}

impl ArmazenamentoAparelhos {
    /// Carrega `aparelhos.json`. Se corrompido ou versão desconhecida, preserva em `.invalido-<ts>`.
    pub fn carregar(caminho: PathBuf) -> Result<Self, ErroArmazenamento> {
        let conteudo = match std::fs::read_to_string(&caminho) {
            Ok(texto) => texto,
            Err(erro) if erro.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    caminho,
                    aparelhos: Vec::new(),
                });
            }
            Err(_) => {
                preservar_arquivo_invalido(&caminho)?;
                return Ok(Self {
                    caminho,
                    aparelhos: Vec::new(),
                });
            }
        };

        match interpretar_arquivo_json(&conteudo) {
            Some(aparelhos) => Ok(Self { caminho, aparelhos }),
            None => {
                preservar_arquivo_invalido(&caminho)?;
                Ok(Self {
                    caminho,
                    aparelhos: Vec::new(),
                })
            }
        }
    }

    /// Lista todos os aparelhos pareados sem expor as chaves secretas.
    pub fn listar(&self) -> Vec<ResumoAparelho> {
        self.aparelhos
            .iter()
            .map(AparelhoArmazenado::resumo)
            .collect()
    }

    /// Busca a chave secreta de um aparelho pelo ID.
    pub fn buscar_chave(&self, aparelho_id: &str) -> Option<ChaveAparelho> {
        self.aparelhos
            .iter()
            .find(|a| a.aparelho_id == aparelho_id)
            .map(|a| a.chave.clone())
    }

    /// Cria e persiste um novo aparelho pareado, devolvendo o resumo e a chave gerada.
    pub fn adicionar(
        &mut self,
        nome: String,
        agora_unix: u64,
    ) -> Result<(ResumoAparelho, ChaveAparelho), ErroArmazenamento> {
        let nome_limpo = limpar_nome_aparelho(&nome).unwrap_or_else(|| "Celular".to_owned());

        let mut id_bytes = [0_u8; TAMANHO_ID_APARELHO];
        getrandom::fill(&mut id_bytes).map_err(|_| ErroArmazenamento::FalhaAleatoriedade)?;
        let aparelho_id = URL_SAFE_NO_PAD.encode(id_bytes);
        let chave = ChaveAparelho::gerar()?;

        let registro = AparelhoArmazenado {
            aparelho_id,
            nome: nome_limpo,
            chave: chave.clone(),
            criado_em: agora_unix,
            ultimo_uso_em: agora_unix,
        };
        let resumo = registro.resumo();
        self.aparelhos.push(registro);

        if let Err(erro) = self.salvar() {
            self.aparelhos.pop();
            return Err(erro);
        }

        Ok((resumo, chave))
    }

    /// Atualiza o instante de último uso de um aparelho existente e persiste no disco.
    pub fn registrar_uso(
        &mut self,
        aparelho_id: &str,
        agora_unix: u64,
    ) -> Result<(), ErroArmazenamento> {
        let Some(indice) = self
            .aparelhos
            .iter()
            .position(|a| a.aparelho_id == aparelho_id)
        else {
            return Ok(());
        };

        let anterior = self.aparelhos[indice].ultimo_uso_em;
        self.aparelhos[indice].ultimo_uso_em = agora_unix;
        if let Err(erro) = self.salvar() {
            self.aparelhos[indice].ultimo_uso_em = anterior;
            return Err(erro);
        }
        Ok(())
    }

    /// Remove um aparelho pareado e persiste atomicamente no disco.
    pub fn revogar(&mut self, aparelho_id: &str) -> Result<bool, ErroArmazenamento> {
        let Some(indice) = self
            .aparelhos
            .iter()
            .position(|a| a.aparelho_id == aparelho_id)
        else {
            return Ok(false);
        };

        let removido = self.aparelhos.remove(indice);
        if let Err(erro) = self.salvar() {
            self.aparelhos.insert(indice, removido);
            return Err(erro);
        }
        Ok(true)
    }

    fn salvar(&self) -> Result<(), ErroArmazenamento> {
        let pasta = self
            .caminho
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        garantir_pasta_segura(pasta)?;

        let arquivo_json = ArquivoAparelhosJson {
            versao: VERSAO_ARQUIVO_APARELHOS,
            aparelhos: self
                .aparelhos
                .iter()
                .map(|a| RegistroAparelhoJson {
                    aparelho_id: a.aparelho_id.clone(),
                    nome: a.nome.clone(),
                    chave: a.chave.como_base64url(),
                    criado_em: a.criado_em,
                    ultimo_uso_em: a.ultimo_uso_em,
                })
                .collect(),
        };
        let conteudo = serde_json::to_string_pretty(&arquivo_json)?;

        let mut sufixo = [0_u8; 8];
        getrandom::fill(&mut sufixo).map_err(|_| ErroArmazenamento::FalhaAleatoriedade)?;
        let nome_base = self
            .caminho
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(NOME_ARQUIVO_APARELHOS);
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

            std::fs::rename(&caminho_temp, &self.caminho)?;
            sincronizar_pasta(pasta);
            Ok(())
        })();

        if resultado.is_err() {
            let _ = std::fs::remove_file(&caminho_temp);
        }

        resultado
    }
}

fn interpretar_arquivo_json(conteudo: &str) -> Option<Vec<AparelhoArmazenado>> {
    let bruto: ArquivoAparelhosJson = serde_json::from_str(conteudo).ok()?;
    if bruto.versao != VERSAO_ARQUIVO_APARELHOS {
        return None;
    }

    let mut ids_vistos = HashSet::new();
    let mut saida = Vec::with_capacity(bruto.aparelhos.len());

    for item in bruto.aparelhos {
        if item.aparelho_id.is_empty() || !ids_vistos.insert(item.aparelho_id.clone()) {
            return None;
        }
        let nome_limpo = limpar_nome_aparelho(&item.nome)?;
        if nome_limpo != item.nome {
            return None;
        }
        let chave = ChaveAparelho::de_base64url(&item.chave)?;
        saida.push(AparelhoArmazenado {
            aparelho_id: item.aparelho_id,
            nome: item.nome,
            chave,
            criado_em: item.criado_em,
            ultimo_uso_em: item.ultimo_uso_em,
        });
    }

    Some(saida)
}

fn preservar_arquivo_invalido(caminho: &Path) -> Result<(), ErroArmazenamento> {
    let pasta = caminho
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let nome_base = caminho
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(NOME_ARQUIVO_APARELHOS);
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
        "arquivo de aparelhos corrompido ou com versão desconhecida; preservado sem sobrescrever"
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn limpar_nome_aparelho_remove_controles_colapsa_espacos_e_limita_tamanho() {
        assert_eq!(limpar_nome_aparelho("   "), None);
        assert_eq!(limpar_nome_aparelho("\n\t\x07"), None);
        assert_eq!(
            limpar_nome_aparelho("  Pixel \n\t  8  Pro \x1b "),
            Some("Pixel 8 Pro".to_owned())
        );

        let longo = "A".repeat(TAMANHO_MAXIMO_NOME_APARELHO + 15);
        let limpo = limpar_nome_aparelho(&longo).expect("nome longo válido após corte");
        assert_eq!(limpo.chars().count(), TAMANHO_MAXIMO_NOME_APARELHO);
    }

    #[test]
    fn adiciona_atualiza_lista_recarrega_e_revoga_aparelho() {
        let dir = TempDir::new().expect("tempdir");
        let caminho = dir.path().join("decklume").join("aparelhos.json");

        let mut store = ArmazenamentoAparelhos::carregar(caminho.clone()).expect("carregar vazio");
        assert!(store.listar().is_empty());

        let (resumo, chave) = store
            .adicionar("Meu Celular".to_owned(), 1000)
            .expect("adicionar");
        assert_eq!(resumo.nome, "Meu Celular");
        assert_eq!(resumo.criado_em, 1000);
        assert_eq!(resumo.ultimo_uso_em, 1000);
        assert_eq!(store.buscar_chave(&resumo.aparelho_id), Some(chave.clone()));

        store
            .registrar_uso(&resumo.aparelho_id, 2500)
            .expect("registrar uso");

        let recarregado = ArmazenamentoAparelhos::carregar(caminho.clone()).expect("recarregar");
        let lista = recarregado.listar();
        assert_eq!(lista.len(), 1);
        assert_eq!(lista[0].aparelho_id, resumo.aparelho_id);
        assert_eq!(lista[0].ultimo_uso_em, 2500);
        assert_eq!(recarregado.buscar_chave(&resumo.aparelho_id), Some(chave));

        let mut store2 = recarregado;
        assert!(store2.revogar(&resumo.aparelho_id).expect("revogar"));
        assert!(
            !store2
                .revogar(&resumo.aparelho_id)
                .expect("revogar repetido")
        );
        assert!(store2.listar().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn cria_pasta_0700_arquivo_0600_e_sem_temporarios_apos_gravacao() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().expect("tempdir");
        let pasta = dir.path().join("subconfig");
        let caminho = pasta.join("aparelhos.json");

        let mut store = ArmazenamentoAparelhos::carregar(caminho.clone()).expect("carregar");
        store.adicionar("Android".to_owned(), 123).expect("salvar");

        let modo_pasta = std::fs::metadata(&pasta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_pasta, 0o700);

        let modo_arquivo = std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_arquivo, 0o600);

        let entradas: Vec<String> = std::fs::read_dir(&pasta)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entradas, vec!["aparelhos.json".to_owned()]);
    }

    #[test]
    fn preserva_arquivo_corrompido_e_versao_desconhecida_sem_sobrescrever() {
        let dir = TempDir::new().expect("tempdir");

        // Caso 1: JSON corrompido
        let caminho_corrompido = dir.path().join("aparelhos.json");
        std::fs::write(&caminho_corrompido, "{json quebrado!!!").unwrap();

        let store = ArmazenamentoAparelhos::carregar(caminho_corrompido.clone()).unwrap();
        assert!(store.listar().is_empty());
        assert!(!caminho_corrompido.exists());

        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("aparelhos.json.invalido-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].path()).unwrap(),
            "{json quebrado!!!"
        );

        // Caso 2: versão desconhecida
        let conteudo_v99 = r#"{"versao":99,"aparelhos":[]}"#;
        std::fs::write(&caminho_corrompido, conteudo_v99).unwrap();

        let store_v99 = ArmazenamentoAparelhos::carregar(caminho_corrompido.clone()).unwrap();
        assert!(store_v99.listar().is_empty());
        assert!(!caminho_corrompido.exists());

        let backups_total: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("aparelhos.json.invalido-")
            })
            .collect();
        assert_eq!(backups_total.len(), 2);
        assert!(
            backups_total
                .iter()
                .any(|b| { std::fs::read_to_string(b.path()).unwrap() == conteudo_v99 })
        );
    }

    #[test]
    fn debug_nunca_expoe_chave_secreta() {
        let chave = ChaveAparelho::de_bytes([0x42; TAMANHO_CHAVE]);
        let chave_b64 = chave.como_base64url();

        let registro = AparelhoArmazenado {
            aparelho_id: "id-teste".to_owned(),
            nome: "Teste".to_owned(),
            chave: chave.clone(),
            criado_em: 1,
            ultimo_uso_em: 1,
        };
        let store = ArmazenamentoAparelhos {
            caminho: PathBuf::from("/tmp/aparelhos.json"),
            aparelhos: vec![registro.clone()],
        };

        assert!(!format!("{chave:?}").contains(&chave_b64));
        assert!(!format!("{registro:?}").contains(&chave_b64));
        assert!(!format!("{store:?}").contains(&chave_b64));
    }
}
