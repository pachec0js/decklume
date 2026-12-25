//! Armazenamento seguro de redes confiáveis em `redes-confiaveis.json`.

use std::collections::HashSet;
use std::fmt;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::aparelhos::{ErroArmazenamento, limpar_nome_aparelho};
use crate::persistencia::{
    agora_unix_segundos, caminho_em_config_dir, gravar_atomico,
    preservar_arquivo_invalido as preservar_arquivo,
};

/// Versão atual do formato de `redes-confiaveis.json`.
pub const VERSAO_ARQUIVO_REDES_CONFIAVEIS: u32 = 1;

/// Quantidade máxima de redes confiáveis armazenadas; ao exceder, remove a mais antiga.
pub const LIMITE_REDES_CONFIAVEIS: usize = 50;

const NOME_ARQUIVO_REDES_CONFIAVEIS: &str = "redes-confiaveis.json";

/// Endereço MAC do gateway IPv4 (nunca todo zero, nunca exposto em logs, erros ou `Debug`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MacGateway([u8; 6]);

impl MacGateway {
    /// Constrói a partir de 6 bytes, retornando `None` se todos forem zero.
    pub fn de_bytes(bytes: [u8; 6]) -> Option<Self> {
        if bytes == [0; 6] {
            None
        } else {
            Some(Self(bytes))
        }
    }

    /// Interpreta uma string no formato `xx:xx:xx:xx:xx:xx` (hex ASCII), rejeitando `00:00:00:00:00:00`.
    pub fn de_texto(texto: &str) -> Option<Self> {
        let partes: Vec<&str> = texto.split(':').collect();
        if partes.len() != 6 {
            return None;
        }
        let mut bytes = [0_u8; 6];
        for (destino, parte) in bytes.iter_mut().zip(partes) {
            if parte.len() != 2 || !parte.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            *destino = u8::from_str_radix(parte, 16).ok()?;
        }
        Self::de_bytes(bytes)
    }

    fn como_texto_armazenamento(&self) -> String {
        let [a, b, c, d, e, f] = self.0;
        format!("{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}")
    }
}

impl fmt::Debug for MacGateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MacGateway([oculto])")
    }
}

/// Valida e normaliza uma sub-rede IPv4 em formato canônico `<endereco_rede>/<prefixo>` (0..=32).
pub fn validar_sub_rede_ipv4(sub_rede: &str) -> Option<String> {
    let (ip_str, prefixo_str) = sub_rede.split_once('/')?;
    if prefixo_str.is_empty() || !prefixo_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ip: Ipv4Addr = ip_str.parse().ok()?;
    let prefixo: u8 = prefixo_str.parse().ok()?;
    if prefixo > 32 {
        return None;
    }
    let mascara = if prefixo == 0 {
        0_u32
    } else {
        u32::MAX << (32 - prefixo)
    };
    let bruto = u32::from(ip);
    if (bruto & mascara) != bruto {
        return None;
    }
    Some(format!("{}/{prefixo}", Ipv4Addr::from(bruto)))
}

/// Identidade de uma rede local: MAC do gateway combinado com a sub-rede IPv4 canônica.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct IdentidadeRede {
    mac_gateway: MacGateway,
    sub_rede: String,
}

impl IdentidadeRede {
    /// Cria uma identidade validando que a sub-rede esteja no formato canônico `<rede>/<prefixo>`.
    pub fn nova(mac_gateway: MacGateway, sub_rede: impl AsRef<str>) -> Option<Self> {
        let sub_rede_valida = validar_sub_rede_ipv4(sub_rede.as_ref())?;
        Some(Self {
            mac_gateway,
            sub_rede: sub_rede_valida,
        })
    }

    /// Retorna o MAC do gateway associado a esta identidade.
    pub fn mac_gateway(&self) -> MacGateway {
        self.mac_gateway
    }

    /// Retorna a sub-rede IPv4 canônica (ex.: `192.168.1.0/24`).
    pub fn sub_rede(&self) -> &str {
        &self.sub_rede
    }
}

impl fmt::Debug for IdentidadeRede {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentidadeRede")
            .field("mac_gateway", &"[oculto]")
            .field("sub_rede", &self.sub_rede)
            .finish()
    }
}

#[derive(Clone)]
struct RedeConfiavel {
    identidade: IdentidadeRede,
    nome_amigavel: String,
    criada_em: u64,
}

impl fmt::Debug for RedeConfiavel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedeConfiavel")
            .field("identidade", &self.identidade)
            .field("nome_amigavel", &self.nome_amigavel)
            .field("criada_em", &self.criada_em)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArquivoRedesConfiaveisJson {
    versao: u32,
    redes: Vec<RegistroRedeConfiavelJson>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistroRedeConfiavelJson {
    mac_gateway: String,
    sub_rede: String,
    nome_amigavel: String,
    criada_em: u64,
}

/// Retorna o caminho padrão `<config_dir>/decklume/redes-confiaveis.json`.
pub fn caminho_redes_confiaveis_padrao() -> Result<PathBuf, ErroArmazenamento> {
    caminho_em_config_dir(NOME_ARQUIVO_REDES_CONFIAVEIS)
}

/// Repositório em memória sincronizado com `redes-confiaveis.json` (falha sempre fechada).
pub struct ArmazenamentoRedesConfiaveis {
    caminho: Option<PathBuf>,
    redes: Vec<RedeConfiavel>,
}

impl fmt::Debug for ArmazenamentoRedesConfiaveis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArmazenamentoRedesConfiaveis")
            .field("caminho", &self.caminho)
            .field("quantidade", &self.redes.len())
            .finish()
    }
}

impl ArmazenamentoRedesConfiaveis {
    /// Cria um armazenamento vazio em memória (usado quando `config_dir` está indisponível).
    pub fn vazio_em_memoria() -> Self {
        Self {
            caminho: None,
            redes: Vec::new(),
        }
    }

    /// Carrega `redes-confiaveis.json`.
    ///
    /// Em qualquer erro de leitura, conteúdo inválido ou versão desconhecida, trata como nenhuma
    /// rede confiável (falha fechada) e preserva arquivos inválidos em `.invalido-<ts>`.
    /// Se o arquivo não pôde ser lido nem preservado, nada é gravado por cima dele nesta execução.
    pub fn carregar(caminho: PathBuf) -> Self {
        let conteudo = match std::fs::read_to_string(&caminho) {
            Ok(texto) => Some(texto),
            Err(erro) if erro.kind() == ErrorKind::NotFound => {
                return Self {
                    caminho: Some(caminho),
                    redes: Vec::new(),
                };
            }
            Err(erro) if erro.kind() == ErrorKind::InvalidData => None,
            Err(_) => {
                tracing::warn!(
                    "não foi possível ler redes confiáveis; tratando como nenhuma rede confiável"
                );
                return Self::vazio_em_memoria();
            }
        };

        if let Some(redes) = conteudo.as_deref().and_then(interpretar_arquivo_json) {
            return Self {
                caminho: Some(caminho),
                redes,
            };
        }
        if let Err(erro) = preservar_arquivo(&caminho, "arquivo de redes confiáveis") {
            tracing::warn!(
                erro = %erro,
                "não foi possível preservar arquivo inválido de redes confiáveis"
            );
            return Self::vazio_em_memoria();
        }
        Self {
            caminho: Some(caminho),
            redes: Vec::new(),
        }
    }

    /// Retorna `true` apenas quando MAC do gateway e sub-rede coincidem exatamente.
    pub fn eh_confiavel(&self, identidade: &IdentidadeRede) -> bool {
        self.redes.iter().any(|rede| rede.identidade == *identidade)
    }

    /// Retorna um snapshot das identidades confiáveis para a função pura de decisão.
    pub fn identidades(&self) -> HashSet<IdentidadeRede> {
        self.redes
            .iter()
            .map(|rede| rede.identidade.clone())
            .collect()
    }

    /// Quantidade de redes confiáveis atualmente carregadas.
    pub fn quantidade(&self) -> usize {
        self.redes.len()
    }

    /// Adiciona ou atualiza uma rede confiável e grava atomicamente.
    ///
    /// Ao ultrapassar `LIMITE_REDES_CONFIAVEIS`, remove a entrada mais antiga (`criada_em`).
    pub fn confiar(
        &mut self,
        identidade: IdentidadeRede,
        nome_amigavel: &str,
    ) -> Result<(), ErroArmazenamento> {
        self.confiar_em(identidade, nome_amigavel, agora_unix_segundos())
    }

    /// Variante com instante explícito para testes determinísticos.
    pub fn confiar_em(
        &mut self,
        identidade: IdentidadeRede,
        nome_amigavel: &str,
        agora_unix: u64,
    ) -> Result<(), ErroArmazenamento> {
        let nome_limpo = limpar_nome_aparelho(nome_amigavel).unwrap_or_else(|| "Rede local".into());
        let backup = self.redes.clone();

        self.redes.retain(|rede| rede.identidade != identidade);
        // Abre espaço antes de inserir: a rede recém-confiada nunca é a descartada,
        // mesmo que o relógio do PC tenha voltado.
        while self.redes.len() >= LIMITE_REDES_CONFIAVEIS {
            let Some((indice_mais_antigo, _)) = self
                .redes
                .iter()
                .enumerate()
                .min_by_key(|(_, rede)| rede.criada_em)
            else {
                break;
            };
            self.redes.remove(indice_mais_antigo);
        }
        self.redes.push(RedeConfiavel {
            identidade,
            nome_amigavel: nome_limpo,
            criada_em: agora_unix,
        });

        if let Err(erro) = self.salvar() {
            self.redes = backup;
            return Err(erro);
        }
        Ok(())
    }

    /// Remove uma rede confiável e grava atomicamente.
    pub fn esquecer(&mut self, identidade: &IdentidadeRede) -> Result<bool, ErroArmazenamento> {
        let Some(indice) = self
            .redes
            .iter()
            .position(|rede| rede.identidade == *identidade)
        else {
            return Ok(false);
        };

        let removida = self.redes.remove(indice);
        if let Err(erro) = self.salvar() {
            self.redes.insert(indice, removida);
            return Err(erro);
        }
        Ok(true)
    }

    fn salvar(&self) -> Result<(), ErroArmazenamento> {
        let caminho = self
            .caminho
            .as_deref()
            .ok_or(ErroArmazenamento::PastaConfiguracaoIndisponivel)?;
        let arquivo_json = ArquivoRedesConfiaveisJson {
            versao: VERSAO_ARQUIVO_REDES_CONFIAVEIS,
            redes: self
                .redes
                .iter()
                .map(|rede| RegistroRedeConfiavelJson {
                    mac_gateway: rede.identidade.mac_gateway.como_texto_armazenamento(),
                    sub_rede: rede.identidade.sub_rede.clone(),
                    nome_amigavel: rede.nome_amigavel.clone(),
                    criada_em: rede.criada_em,
                })
                .collect(),
        };
        let conteudo = serde_json::to_string_pretty(&arquivo_json)?;
        gravar_atomico(caminho, &conteudo)
    }
}

fn interpretar_arquivo_json(conteudo: &str) -> Option<Vec<RedeConfiavel>> {
    let bruto: ArquivoRedesConfiaveisJson = serde_json::from_str(conteudo).ok()?;
    if bruto.versao != VERSAO_ARQUIVO_REDES_CONFIAVEIS
        || bruto.redes.len() > LIMITE_REDES_CONFIAVEIS
    {
        return None;
    }

    let mut vistas = HashSet::new();
    let mut saida = Vec::with_capacity(bruto.redes.len());

    for item in bruto.redes {
        let mac = MacGateway::de_texto(&item.mac_gateway)?;
        let identidade = IdentidadeRede::nova(mac, &item.sub_rede)?;
        if !vistas.insert(identidade.clone()) {
            return None;
        }
        let nome_limpo = limpar_nome_aparelho(&item.nome_amigavel)?;
        if nome_limpo != item.nome_amigavel {
            return None;
        }
        saida.push(RedeConfiavel {
            identidade,
            nome_amigavel: item.nome_amigavel,
            criada_em: item.criada_em,
        });
    }

    Some(saida)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn id_teste(mac: [u8; 6], sub_rede: &str) -> IdentidadeRede {
        IdentidadeRede::nova(MacGateway::de_bytes(mac).unwrap(), sub_rede).unwrap()
    }

    #[test]
    fn mac_zero_e_sub_rede_nao_canonica_sao_recusados() {
        assert_eq!(MacGateway::de_bytes([0; 6]), None);
        assert_eq!(MacGateway::de_texto("00:00:00:00:00:00"), None);
        assert_eq!(MacGateway::de_texto("aa:bb:cc:dd:ee"), None);
        assert_eq!(MacGateway::de_texto("zz:bb:cc:dd:ee:ff"), None);
        assert!(MacGateway::de_texto("AA:BB:CC:DD:EE:FF").is_some());

        assert_eq!(validar_sub_rede_ipv4("192.168.1.5/24"), None);
        assert_eq!(validar_sub_rede_ipv4("192.168.1.0/33"), None);
        assert_eq!(
            validar_sub_rede_ipv4("192.168.1.0/24"),
            Some("192.168.1.0/24".to_owned())
        );
    }

    #[test]
    fn exige_mac_e_sub_rede_iguais_recarrega_e_esquece() {
        let dir = TempDir::new().expect("tempdir");
        let caminho = dir.path().join("decklume").join("redes-confiaveis.json");
        let mut store = ArmazenamentoRedesConfiaveis::carregar(caminho.clone());

        let casa = id_teste([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01], "192.168.1.0/24");
        let mesmo_mac_outra_subrede =
            id_teste([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01], "192.168.2.0/24");
        let outro_mac_mesma_subrede =
            id_teste([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x02], "192.168.1.0/24");

        store
            .confiar_em(casa.clone(), "Wi-Fi", 1000)
            .expect("confiar");
        assert!(store.eh_confiavel(&casa));
        assert!(!store.eh_confiavel(&mesmo_mac_outra_subrede));
        assert!(!store.eh_confiavel(&outro_mac_mesma_subrede));

        let mut recarregado = ArmazenamentoRedesConfiaveis::carregar(caminho);
        assert!(recarregado.eh_confiavel(&casa));
        assert!(!recarregado.eh_confiavel(&mesmo_mac_outra_subrede));
        assert!(!recarregado.eh_confiavel(&outro_mac_mesma_subrede));

        assert!(recarregado.esquecer(&casa).expect("esquecer"));
        assert!(!recarregado.esquecer(&casa).expect("esquecer repetido"));
        assert!(!recarregado.eh_confiavel(&casa));
        assert_eq!(recarregado.quantidade(), 0);
    }

    #[test]
    fn respeita_limite_de_50_removendo_mais_antiga() {
        let dir = TempDir::new().expect("tempdir");
        let caminho = dir.path().join("redes-confiaveis.json");
        let mut store = ArmazenamentoRedesConfiaveis::carregar(caminho.clone());

        let mais_antiga = id_teste([0x02, 0x00, 0x00, 0x00, 0x00, 0x01], "10.0.0.0/24");
        store
            .confiar_em(mais_antiga.clone(), "Wi-Fi", 10)
            .expect("inserir mais antiga");

        for i in 2..=51_u8 {
            let id = id_teste([0x02, 0x00, 0x00, 0x00, 0x00, i], "10.0.0.0/24");
            let ts = if i == 2 { 500 } else { 100 + u64::from(i) };
            store.confiar_em(id, "Wi-Fi", ts).expect("inserir");
        }

        assert_eq!(store.quantidade(), LIMITE_REDES_CONFIAVEIS);
        assert!(!store.eh_confiavel(&mais_antiga));

        let ultima = id_teste([0x02, 0x00, 0x00, 0x00, 0x00, 51], "10.0.0.0/24");
        let recarregado = ArmazenamentoRedesConfiaveis::carregar(caminho);
        assert_eq!(recarregado.quantidade(), LIMITE_REDES_CONFIAVEIS);
        assert!(recarregado.eh_confiavel(&ultima));
        assert!(!recarregado.eh_confiavel(&mais_antiga));
    }

    #[cfg(unix)]
    #[test]
    fn cria_pasta_0700_arquivo_0600_e_sem_temporarios() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().expect("tempdir");
        let pasta = dir.path().join("subconfig");
        let caminho = pasta.join("redes-confiaveis.json");

        let mut store = ArmazenamentoRedesConfiaveis::carregar(caminho.clone());
        let id = id_teste([0x10, 0x20, 0x30, 0x40, 0x50, 0x60], "192.168.0.0/24");
        store.confiar_em(id, "Wi-Fi", 123).expect("salvar");

        let modo_pasta = std::fs::metadata(&pasta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_pasta, 0o700);
        let modo_arquivo = std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_arquivo, 0o600);

        let entradas: Vec<String> = std::fs::read_dir(&pasta)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entradas, vec!["redes-confiaveis.json".to_owned()]);
    }

    #[test]
    fn preserva_arquivo_corrompido_e_versao_desconhecida_falhando_fechado() {
        let dir = TempDir::new().expect("tempdir");
        let caminho = dir.path().join("redes-confiaveis.json");

        std::fs::write(&caminho, "{json quebrado").unwrap();
        let store = ArmazenamentoRedesConfiaveis::carregar(caminho.clone());
        assert_eq!(store.quantidade(), 0);
        assert!(!caminho.exists());

        let v99 = r#"{"versao":99,"redes":[]}"#;
        std::fs::write(&caminho, v99).unwrap();
        let store_v99 = ArmazenamentoRedesConfiaveis::carregar(caminho.clone());
        assert_eq!(store_v99.quantidade(), 0);
        assert!(!caminho.exists());

        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("redes-confiaveis.json.invalido-")
            })
            .collect();
        assert_eq!(backups.len(), 2);
        assert!(
            backups
                .iter()
                .any(|b| std::fs::read_to_string(b.path()).unwrap() == "{json quebrado")
        );
        assert!(
            backups
                .iter()
                .any(|b| std::fs::read_to_string(b.path()).unwrap() == v99)
        );
    }

    #[test]
    fn erro_de_leitura_falha_fechado_como_nenhuma_rede_confiavel() {
        let dir = TempDir::new().expect("tempdir");
        let caminho_diretorio = dir.path().join("nao-eh-arquivo");
        std::fs::create_dir(&caminho_diretorio).unwrap();

        let mut store = ArmazenamentoRedesConfiaveis::carregar(caminho_diretorio.clone());
        assert_eq!(store.quantidade(), 0);

        // O que não pôde ser lido também não é sobrescrito.
        let id = id_teste([0x10, 0x20, 0x30, 0x40, 0x50, 0x60], "192.168.0.0/24");
        assert!(store.confiar_em(id.clone(), "Wi-Fi", 1).is_err());
        assert!(!store.eh_confiavel(&id));
        assert!(caminho_diretorio.is_dir());
    }

    #[test]
    fn rede_recem_confiada_nao_e_descartada_quando_o_relogio_volta() {
        let dir = TempDir::new().expect("tempdir");
        let mut store =
            ArmazenamentoRedesConfiaveis::carregar(dir.path().join("redes-confiaveis.json"));
        for i in 1..=50_u8 {
            let id = id_teste([0x02, 0, 0, 0, 0, i], "10.0.0.0/24");
            store
                .confiar_em(id, "Wi-Fi", 1000 + u64::from(i))
                .expect("inserir");
        }
        let nova = id_teste([0x02, 0, 0, 0, 0, 51], "10.0.0.0/24");
        store.confiar_em(nova.clone(), "Wi-Fi", 5).expect("inserir");
        assert!(store.eh_confiavel(&nova));
        assert!(!store.eh_confiavel(&id_teste([0x02, 0, 0, 0, 0, 1], "10.0.0.0/24")));
        assert_eq!(store.quantidade(), LIMITE_REDES_CONFIAVEIS);
    }

    #[test]
    fn debug_nunca_expoe_mac_do_gateway() {
        let mac_texto = "aa:bb:cc:dd:ee:ff";
        let mac = MacGateway::de_texto(mac_texto).unwrap();
        let id = IdentidadeRede::nova(mac, "192.168.1.0/24").unwrap();
        let rede = RedeConfiavel {
            identidade: id.clone(),
            nome_amigavel: "Wi-Fi".into(),
            criada_em: 42,
        };
        let store = ArmazenamentoRedesConfiaveis {
            caminho: Some(PathBuf::from("/tmp/redes-confiaveis.json")),
            redes: vec![rede.clone()],
        };

        for saida in [
            format!("{mac:?}"),
            format!("{id:?}"),
            format!("{rede:?}"),
            format!("{store:?}"),
        ] {
            assert!(!saida.to_lowercase().contains(mac_texto));
        }
    }
}
