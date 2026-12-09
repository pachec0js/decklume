//! Conexão por cabo USB com aparelhos Android, usando o `adb` ao lado do executável ou do sistema.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use thiserror::Error;
use tokio::process::Command;

use crate::aparelhos::limpar_nome_aparelho;
use crate::pareamento::{ControleAcesso, NOME_PADRAO_USB};

/// Porta aberta no `localhost` do celular.
pub const PORTA_NO_CELULAR: u16 = crate::PORTA_PADRAO;

const PRAZO_ADB: Duration = Duration::from_secs(15);

#[cfg(windows)]
const NOME_ADB_LOCAL: &str = "adb.exe";
#[cfg(not(windows))]
const NOME_ADB_LOCAL: &str = "adb";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoAparelho {
    Pronto,
    NaoAutorizado,
    Offline,
    Outro,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Aparelho {
    pub serial: String,
    pub modelo: Option<String>,
    pub estado: EstadoAparelho,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ErroUsb {
    #[error("O adb não foi encontrado. Instale o Android Platform Tools e tente de novo.")]
    AdbAusente,
    #[error("O adb demorou demais para responder. Reconecte o cabo e tente de novo.")]
    TempoEsgotado,
    #[error("Aparelho não encontrado. Confira o cabo e atualize a lista.")]
    AparelhoDesconhecido,
    #[error("Autorize a depuração USB na tela do celular e tente de novo.")]
    NaoAutorizado,
    #[error("O celular não está respondendo. Reconecte o cabo e tente de novo.")]
    Indisponivel,
    #[error("O adb falhou: {0}")]
    Falha(String),
}

/// Executa o `adb` com argumentos separados. Existe como trait para os testes.
pub trait ExecutorAdb: Sync {
    fn executar(&self, args: &[&str]) -> impl Future<Output = Result<String, ErroUsb>> + Send;
}

/// Resolve o caminho do `adb`: usa o executável ao lado do app quando existir
/// em uma pasta absoluta; caso contrário, recorre ao `adb` do `PATH`.
pub fn caminho_adb(pasta_do_exe: Option<&Path>, existe: impl Fn(&Path) -> bool) -> PathBuf {
    if let Some(pasta) = pasta_do_exe.filter(|pasta| pasta.is_absolute()) {
        let local = pasta.join(NOME_ADB_LOCAL);
        if existe(&local) {
            return local;
        }
    }
    PathBuf::from("adb")
}

/// Usa o `adb` ao lado do executável, se existir, ou o encontrado no `PATH`.
pub struct AdbDoSistema;

impl ExecutorAdb for AdbDoSistema {
    async fn executar(&self, args: &[&str]) -> Result<String, ErroUsb> {
        let pasta_exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let programa = caminho_adb(pasta_exe.as_deref(), Path::is_file);
        executar_programa(&programa, args, PRAZO_ADB).await
    }
}

async fn executar_programa(
    programa: &Path,
    args: &[&str],
    prazo: Duration,
) -> Result<String, ErroUsb> {
    let mut comando = Command::new(programa);
    comando.args(args).stdin(Stdio::null()).kill_on_drop(true);
    // CREATE_NO_WINDOW: evita piscar um console no Windows.
    #[cfg(windows)]
    comando.creation_flags(0x0800_0000);

    let saida = tokio::time::timeout(prazo, comando.output())
        .await
        .map_err(|_| ErroUsb::TempoEsgotado)?
        .map_err(|erro| match erro.kind() {
            std::io::ErrorKind::NotFound => ErroUsb::AdbAusente,
            _ => ErroUsb::Falha(erro.to_string()),
        })?;

    let texto = String::from_utf8_lossy(&saida.stdout).into_owned();
    let erros = String::from_utf8_lossy(&saida.stderr);
    if !saida.status.success() {
        return Err(ErroUsb::Falha(resumir(&erros)));
    }
    // O `am start` pode falhar no celular e ainda assim terminar com código 0.
    if let Some(linha) = erros
        .lines()
        .chain(texto.lines())
        .find(|linha| linha.trim_start().starts_with("Error:"))
    {
        return Err(ErroUsb::Falha(resumir(linha)));
    }
    Ok(texto)
}

fn resumir(texto: &str) -> String {
    let sanitizado = mascarar_fragmento_pareamento(texto.trim());
    if sanitizado.is_empty() {
        return "sem detalhes".into();
    }
    sanitizado.chars().take(200).collect()
}

fn mascarar_fragmento_pareamento(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(pos) = resto.find("#p=") {
        saida.push_str(&resto[..pos]);
        saida.push_str("#p=[oculto]");
        let apos_prefixo = &resto[pos + 3..];
        let fim = apos_prefixo
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(apos_prefixo.len());
        resto = &apos_prefixo[fim..];
    }
    saida.push_str(resto);
    saida
}

fn sanitizar_erro(erro: ErroUsb, segredo: &str) -> ErroUsb {
    match erro {
        ErroUsb::Falha(msg) => {
            let sem_fragmento = mascarar_fragmento_pareamento(&msg);
            let sem_segredo = if segredo.is_empty() {
                sem_fragmento
            } else {
                sem_fragmento.replace(segredo, "[oculto]")
            };
            ErroUsb::Falha(sem_segredo)
        }
        outro => outro,
    }
}

/// Interpreta a saída de `adb devices -l`.
pub fn interpretar_lista(saida: &str) -> Vec<Aparelho> {
    saida
        .lines()
        .skip_while(|linha| !linha.starts_with("List of devices"))
        .skip(1)
        .filter_map(|linha| {
            let mut partes = linha.split_whitespace();
            let serial = partes.next()?;
            let estado = match partes.next()? {
                "device" => EstadoAparelho::Pronto,
                "unauthorized" => EstadoAparelho::NaoAutorizado,
                "offline" => EstadoAparelho::Offline,
                _ => EstadoAparelho::Outro,
            };
            let modelo = partes
                .find_map(|parte| parte.strip_prefix("model:"))
                .map(|modelo| modelo.replace('_', " "));
            Some(Aparelho {
                serial: serial.to_owned(),
                modelo,
                estado,
            })
        })
        .collect()
}

pub async fn listar(adb: &impl ExecutorAdb) -> Result<Vec<Aparelho>, ErroUsb> {
    Ok(interpretar_lista(&adb.executar(&["devices", "-l"]).await?))
}

async fn exigir_pronto(adb: &impl ExecutorAdb, serial: &str) -> Result<(), ErroUsb> {
    let aparelhos = listar(adb).await?;
    let aparelho = aparelhos
        .iter()
        .find(|aparelho| aparelho.serial == serial)
        .ok_or(ErroUsb::AparelhoDesconhecido)?;
    match aparelho.estado {
        EstadoAparelho::Pronto => Ok(()),
        EstadoAparelho::NaoAutorizado => Err(ErroUsb::NaoAutorizado),
        EstadoAparelho::Offline | EstadoAparelho::Outro => Err(ErroUsb::Indisponivel),
    }
}

/// Lê `ro.product.model` do aparelho via `adb` e limpa pelos limites de nome; usa `"Celular USB"` se falhar.
pub async fn ler_modelo(adb: &impl ExecutorAdb, serial: &str) -> String {
    match adb
        .executar(&["-s", serial, "shell", "getprop", "ro.product.model"])
        .await
    {
        Ok(saida) => limpar_nome_aparelho(&saida).unwrap_or_else(|| NOME_PADRAO_USB.to_owned()),
        Err(_) => NOME_PADRAO_USB.to_owned(),
    }
}

/// Leva a porta do PC ao `localhost` do celular, cria um convite USB e abre o painel já com `#p=<segredo>`.
pub async fn conectar(
    adb: &impl ExecutorAdb,
    serial: &str,
    porta_pc: u16,
    acesso: &ControleAcesso,
) -> Result<(), ErroUsb> {
    exigir_pronto(adb, serial).await?;
    let modelo = ler_modelo(adb, serial).await;
    let no_celular = format!("tcp:{PORTA_NO_CELULAR}");
    let no_pc = format!("tcp:{porta_pc}");
    adb.executar(&["-s", serial, "reverse", &no_celular, &no_pc])
        .await?;
    let convite = acesso
        .criar_convite_usb(&modelo)
        .map_err(|_| ErroUsb::Falha("não foi possível criar o convite de pareamento USB".into()))?;
    let url = format!(
        "http://localhost:{PORTA_NO_CELULAR}/#p={}",
        convite.segredo()
    );
    if let Err(erro) = adb
        .executar(&[
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "-a",
            "android.intent.action.VIEW",
            "-d",
            &url,
        ])
        .await
    {
        acesso.cancelar_convite_usb();
        return Err(sanitizar_erro(erro, convite.segredo()));
    }
    Ok(())
}

/// Remove só o redirecionamento criado pelo Decklume.
pub async fn desconectar(adb: &impl ExecutorAdb, serial: &str) -> Result<(), ErroUsb> {
    exigir_pronto(adb, serial).await?;
    let no_celular = format!("tcp:{PORTA_NO_CELULAR}");
    adb.executar(&["-s", serial, "reverse", "--remove", &no_celular])
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pareamento::{ResultadoInicioPareamento, TentativaPareamento};
    use std::sync::Mutex;
    use std::time::Instant;
    use tempfile::TempDir;

    const LISTA: &str = "* daemon started successfully\nList of devices attached\n\
        ABC123                 device usb:1-2 product:a15 model:SM_A155M device:a15 transport_id:1\n\
        DEF456                 unauthorized usb:1-3 transport_id:2\n\
        GHI789                 offline transport_id:3\n\n";

    #[derive(Default)]
    struct AdbFalso {
        chamadas: Mutex<Vec<String>>,
        resposta_getprop: Option<Result<String, String>>,
        erro_am_start: Option<String>,
    }

    impl AdbFalso {
        fn com_modelo(modelo: &str) -> Self {
            Self {
                chamadas: Mutex::new(Vec::new()),
                resposta_getprop: Some(Ok(modelo.to_owned())),
                erro_am_start: None,
            }
        }
    }

    impl ExecutorAdb for AdbFalso {
        async fn executar(&self, args: &[&str]) -> Result<String, ErroUsb> {
            let linha = args.join(" ");
            self.chamadas.lock().unwrap().push(linha);
            if args[0] == "devices" {
                return Ok(LISTA.to_owned());
            }
            if args.contains(&"getprop")
                && let Some(resp) = &self.resposta_getprop
            {
                return resp.clone().map_err(ErroUsb::Falha);
            }
            if args.contains(&"start")
                && let Some(erro) = &self.erro_am_start
            {
                let url = args.last().copied().unwrap_or_default();
                return Err(ErroUsb::Falha(format!("{erro} {url}")));
            }
            Ok(String::new())
        }
    }

    fn acesso_teste() -> (TempDir, ControleAcesso) {
        let dir = TempDir::new().expect("tempdir");
        let acesso =
            ControleAcesso::novo(dir.path().join("aparelhos.json")).expect("controle acesso");
        (dir, acesso)
    }

    #[test]
    fn interpreta_estados_e_modelo() {
        let lista = interpretar_lista(LISTA);
        assert_eq!(lista.len(), 3);
        assert_eq!(lista[0].modelo.as_deref(), Some("SM A155M"));
        assert_eq!(lista[0].estado, EstadoAparelho::Pronto);
        assert_eq!(lista[1].estado, EstadoAparelho::NaoAutorizado);
        assert_eq!(lista[2].estado, EstadoAparelho::Offline);
        assert!(interpretar_lista("List of devices attached\n\n").is_empty());
    }

    #[tokio::test]
    async fn conectar_e_desconectar_usam_argumentos_exatos() {
        let (_dir, acesso) = acesso_teste();
        let adb = AdbFalso::com_modelo("  SM-A155M \n");
        conectar(&adb, "ABC123", 50000, &acesso).await.unwrap();
        desconectar(&adb, "ABC123").await.unwrap();

        let chamadas = adb.chamadas.lock().unwrap().clone();
        assert_eq!(chamadas.len(), 6);
        assert_eq!(chamadas[0], "devices -l");
        assert_eq!(chamadas[1], "-s ABC123 shell getprop ro.product.model");
        assert_eq!(chamadas[2], "-s ABC123 reverse tcp:47800 tcp:50000");
        assert!(chamadas[3].starts_with(
            "-s ABC123 shell am start -a android.intent.action.VIEW -d http://localhost:47800/#p="
        ));
        assert_eq!(chamadas[4], "devices -l");
        assert_eq!(chamadas[5], "-s ABC123 reverse --remove tcp:47800");

        let segredo = chamadas[3]
            .split("#p=")
            .nth(1)
            .expect("url deve conter #p=<segredo>");
        assert!(segredo.len() >= 32);

        // O segredo gerado abre um convite USB que pareia direto com o modelo lido no PC.
        match acesso.iniciar_pareamento(
            TentativaPareamento::Segredo(segredo.to_owned()),
            "Nome enviado pelo celular".to_owned(),
            Instant::now(),
        ) {
            ResultadoInicioPareamento::PareadoDireto { resumo, .. } => {
                assert_eq!(resumo.nome, "SM-A155M");
            }
            outro => panic!("esperava PareadoDireto, recebeu {outro:?}"),
        }
    }

    #[tokio::test]
    async fn ler_modelo_usa_fallback_quando_getprop_falha_ou_vazio() {
        let adb_falha = AdbFalso {
            resposta_getprop: Some(Err("erro".into())),
            ..Default::default()
        };
        assert_eq!(ler_modelo(&adb_falha, "ABC123").await, NOME_PADRAO_USB);

        let adb_vazio = AdbFalso::com_modelo(" \n\t\x07 ");
        assert_eq!(ler_modelo(&adb_vazio, "ABC123").await, NOME_PADRAO_USB);
    }

    #[tokio::test]
    async fn erro_no_am_start_cancela_convite_usb_e_nao_vaza_segredo() {
        let (_dir, acesso) = acesso_teste();
        let adb = AdbFalso {
            resposta_getprop: Some(Ok("Pixel 8".into())),
            erro_am_start: Some("Error: Activity not started for".into()),
            ..Default::default()
        };

        let erro = conectar(&adb, "ABC123", 47800, &acesso)
            .await
            .expect_err("deveria falhar no am start");
        let msg = erro.to_string();
        assert!(!msg.contains("#p=") || msg.contains("#p=[oculto]"));

        let chamadas = adb.chamadas.lock().unwrap();
        let segredo = chamadas[3].split("#p=").nth(1).unwrap();
        assert!(!msg.contains(segredo));

        // O convite USB criado deve ter sido cancelado após a falha do am start.
        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Segredo(segredo.to_owned()),
                "Celular".to_owned(),
                Instant::now(),
            ),
            ResultadoInicioPareamento::Invalido
        ));
    }

    #[tokio::test]
    async fn recusa_aparelho_desconhecido_ou_sem_autorizacao() {
        let (_dir, acesso) = acesso_teste();
        for (serial, esperado) in [
            ("ABC123; reboot", ErroUsb::AparelhoDesconhecido),
            ("DEF456", ErroUsb::NaoAutorizado),
            ("GHI789", ErroUsb::Indisponivel),
        ] {
            let adb = AdbFalso::default();
            assert_eq!(conectar(&adb, serial, 47800, &acesso).await, Err(esperado));
            assert_eq!(*adb.chamadas.lock().unwrap(), ["devices -l"]);
        }
    }

    #[tokio::test]
    async fn programa_ausente_vira_mensagem_clara() {
        let resultado = executar_programa(Path::new("adb-que-nao-existe"), &[], PRAZO_ADB).await;
        assert_eq!(resultado, Err(ErroUsb::AdbAusente));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn programa_travado_respeita_o_prazo() {
        let resultado =
            executar_programa(Path::new("sleep"), &["5"], Duration::from_millis(50)).await;
        assert_eq!(resultado, Err(ErroUsb::TempoEsgotado));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn erro_do_am_start_com_codigo_zero_e_detectado() {
        let resultado = executar_programa(
            Path::new("echo"),
            &["Error: Activity not started"],
            PRAZO_ADB,
        )
        .await;
        assert!(matches!(resultado, Err(ErroUsb::Falha(_))));
    }

    fn pasta_teste() -> &'static Path {
        #[cfg(windows)]
        {
            Path::new(r"C:\Decklume")
        }
        #[cfg(not(windows))]
        {
            Path::new("/opt/decklume")
        }
    }

    #[test]
    fn caminho_adb_usa_executavel_ao_lado_quando_existe() {
        let pasta = pasta_teste();
        let esperado = pasta.join(NOME_ADB_LOCAL);
        let encontrado = caminho_adb(Some(pasta), |caminho| caminho == esperado);
        assert_eq!(encontrado, esperado);
    }

    #[test]
    fn caminho_adb_usa_path_quando_arquivo_ao_lado_nao_existe() {
        let pasta = pasta_teste();
        let encontrado = caminho_adb(Some(pasta), |_| false);
        assert_eq!(encontrado, PathBuf::from("adb"));
    }

    #[test]
    fn caminho_adb_usa_path_sem_pasta_do_executavel() {
        let encontrado = caminho_adb(None, |_| {
            panic!("não deveria consultar o disco sem pasta do exe")
        });
        assert_eq!(encontrado, PathBuf::from("adb"));
    }

    #[test]
    fn caminho_adb_ignora_pasta_relativa() {
        let encontrado = caminho_adb(Some(Path::new(".")), |_| true);
        assert_eq!(encontrado, PathBuf::from("adb"));
    }
}
