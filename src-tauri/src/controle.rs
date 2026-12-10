//! Liga e desliga os servidores local (USB) e de Wi-Fi, e coordena o pareamento.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;

use decklume_core::usb::{self, ExecutorAdb};
use decklume_core::{
    ConfigLayout, ConfigServidor, ControleAcesso, ENDERECO_PADRAO, ErroLayout, ErroPareamento,
    ErroServidor, EventoPainel, ExecutorAcoes, ExecutorSistema, GerenciadorLayout, ResumoAparelho,
    caminho_arquivo_padrao, caminho_config_padrao, vincular_servidor,
};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Serialize;
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::rede::Rede;

struct ServidorAtivo {
    url: String,
    porta: u16,
    parar: oneshot::Sender<()>,
    tarefa: JoinHandle<Result<(), ErroServidor>>,
}

impl ServidorAtivo {
    async fn encerrar(self) {
        let _ = self.parar.send(());
        let _ = self.tarefa.await;
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estado {
    pub local_ativo: bool,
    pub erro_local: Option<String>,
    pub url_wifi: Option<String>,
}

/// Dados do convite devolvidos apenas para a janela local do PC (nunca em evento global).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConviteResposta {
    pub url: String,
    pub codigo: String,
    pub qr_svg: String,
    pub validade_segundos: u64,
}

impl fmt::Debug for ConviteResposta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConviteResposta")
            .field("url", &"[oculta]")
            .field("codigo", &"[oculto]")
            .field("qr_svg", &"[oculto]")
            .field("validade_segundos", &self.validade_segundos)
            .finish()
    }
}

/// Erro estruturado devolvido à janela do PC ao validar ou gravar o layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErroComandoLayout {
    pub campo: Option<String>,
    pub mensagem: String,
}

pub struct Controle {
    painel_dir: PathBuf,
    porta: u16,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    local: Mutex<Result<ServidorAtivo, String>>,
    wifi: Mutex<Option<ServidorAtivo>>,
}

impl Controle {
    /// Sobe o servidor local carregando aparelhos e configuração da pasta padrão.
    pub async fn iniciar(
        painel_dir: PathBuf,
        porta: u16,
        emissor: mpsc::Sender<EventoPainel>,
    ) -> Result<Self, String> {
        let caminho_aparelhos = caminho_arquivo_padrao().map_err(|erro| {
            format!("Não foi possível localizar a pasta de configuração: {erro}")
        })?;
        let acesso =
            Arc::new(ControleAcesso::novo(caminho_aparelhos).map_err(|erro| {
                format!("Não foi possível carregar os aparelhos pareados: {erro}")
            })?);
        let caminho_config = caminho_config_padrao().map_err(|erro| {
            format!("Não foi possível localizar o arquivo de configuração: {erro}")
        })?;
        let layout = Arc::new(GerenciadorLayout::carregar(caminho_config).map_err(|erro| {
            format!("Não foi possível carregar a configuração do painel: {erro}")
        })?);
        let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorSistema);
        Ok(
            Self::iniciar_com_dependencias(painel_dir, porta, emissor, acesso, layout, executor)
                .await,
        )
    }

    /// Sobe o servidor local usando dependências injetadas (útil em testes).
    pub async fn iniciar_com_dependencias(
        painel_dir: PathBuf,
        porta: u16,
        emissor: mpsc::Sender<EventoPainel>,
        acesso: Arc<ControleAcesso>,
        layout: Arc<GerenciadorLayout>,
        executor: Arc<dyn ExecutorAcoes>,
    ) -> Self {
        let local = subir(
            ENDERECO_PADRAO,
            porta,
            &painel_dir,
            &emissor,
            &acesso,
            &layout,
            &executor,
        )
        .await;
        Self {
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            local: Mutex::new(local),
            wifi: Mutex::new(None),
        }
    }

    pub async fn estado(&self) -> Estado {
        let (local_ativo, erro_local) = match &*self.local.lock().await {
            Ok(servidor) if servidor.tarefa.is_finished() => (
                false,
                Some("O servidor local parou. Reabra o Decklume.".into()),
            ),
            Ok(_) => (true, None),
            Err(erro) => (false, Some(erro.clone())),
        };
        let url_wifi = self
            .wifi
            .lock()
            .await
            .as_ref()
            .filter(|servidor| !servidor.tarefa.is_finished())
            .map(|servidor| servidor.url.clone());
        Estado {
            local_ativo,
            erro_local,
            url_wifi,
        }
    }

    /// Porta do servidor local, usada pelo USB.
    pub async fn porta_local(&self) -> Result<u16, String> {
        match &*self.local.lock().await {
            Ok(servidor) if !servidor.tarefa.is_finished() => Ok(servidor.porta),
            Ok(_) => Err("O servidor local parou. Reabra o Decklume.".into()),
            Err(erro) => Err(erro.clone()),
        }
    }

    /// Escuta só no IP escolhido, que precisa pertencer às redes atuais desta máquina.
    pub async fn ligar_wifi(&self, ip: Ipv4Addr, redes: &[Rede]) -> Result<(), String> {
        if !redes.iter().any(|rede| rede.ip == ip) {
            return Err("Essa rede não está mais disponível. Atualize a lista.".into());
        }
        let mut wifi = self.wifi.lock().await;
        if let Some(anterior) = wifi.take() {
            anterior.encerrar().await;
        }
        *wifi = Some(
            subir(
                ip.into(),
                self.porta,
                &self.painel_dir,
                &self.emissor,
                &self.acesso,
                &self.layout,
                &self.executor,
            )
            .await?,
        );
        Ok(())
    }

    /// Conecta ao celular pelo cabo USB criando convite automático e abrindo `#p=<segredo>`.
    pub async fn conectar_usb(&self, adb: &impl ExecutorAdb, serial: &str) -> Result<(), String> {
        let porta = self.porta_local().await?;
        usb::conectar(adb, serial, porta, &self.acesso)
            .await
            .map_err(|erro| erro.to_string())
    }

    pub async fn desligar_wifi(&self) {
        self.cancelar_convite();
        if let Some(servidor) = self.wifi.lock().await.take() {
            servidor.encerrar().await;
        }
    }

    /// Gera um novo convite de pareamento usando exclusivamente o endereço do Wi-Fi ativo.
    pub async fn criar_convite(&self) -> Result<ConviteResposta, String> {
        let url_base = self.url_wifi_ativa().await?;
        let (convite, pedido_cancelado) = self
            .acesso
            .criar_convite()
            .map_err(|erro| format!("Não foi possível criar o convite de pareamento: {erro}"))?;

        if let Some(pedido_id) = pedido_cancelado {
            let _ = self
                .emissor
                .try_send(EventoPainel::PedidoPareamentoEncerrado { pedido_id });
        }

        let url = format!("{url_base}/#p={}", convite.segredo());
        let qr = QrCode::new(url.as_bytes())
            .map_err(|erro| format!("Não foi possível gerar o QR code: {erro}"))?;
        let qr_svg = qr
            .render::<svg::Color<'_>>()
            .min_dimensions(220, 220)
            .dark_color(svg::Color("#0b0f17"))
            .light_color(svg::Color("#ffffff"))
            .build();

        Ok(ConviteResposta {
            url,
            codigo: convite.codigo().to_owned(),
            qr_svg,
            validade_segundos: convite.validade_segundos(),
        })
    }

    /// Cancela o convite de pareamento ativo.
    pub fn cancelar_convite(&self) {
        if let Some(pedido_id) = self.acesso.cancelar_convite() {
            let _ = self
                .emissor
                .try_send(EventoPainel::PedidoPareamentoEncerrado { pedido_id });
        }
    }

    /// Aceita ou recusa um pedido de pareamento recebido do celular.
    pub fn responder_pareamento(
        &self,
        pedido_id: &str,
        aceitar: bool,
    ) -> Result<Option<ResumoAparelho>, String> {
        self.acesso
            .responder_pedido(pedido_id, aceitar)
            .map_err(|erro| match erro {
                ErroPareamento::PedidoNaoEncontrado => {
                    "Esse pedido de pareamento não está mais ativo.".into()
                }
                ErroPareamento::PedidoExpirado => {
                    "O prazo para confirmar o pareamento expirou.".into()
                }
                outro => format!("Não foi possível concluir o pareamento: {outro}"),
            })
    }

    /// Lista os aparelhos pareados sem chaves secretas.
    pub fn listar_aparelhos(&self) -> Vec<ResumoAparelho> {
        self.acesso.listar_aparelhos()
    }

    /// Revoga um aparelho e encerra imediatamente suas conexões ativas.
    pub fn revogar_aparelho(&self, aparelho_id: &str) -> Result<(), String> {
        self.acesso
            .revogar_aparelho(aparelho_id)
            .map(|_| ())
            .map_err(|erro| format!("Não foi possível revogar o aparelho: {erro}"))
    }

    /// Retorna a configuração atual de grade, páginas e botões.
    pub fn obter_layout(&self) -> ConfigLayout {
        self.layout.obter()
    }

    /// Valida, grava atomicamente e difunde o novo layout aos celulares autenticados.
    pub fn salvar_layout(&self, nova: ConfigLayout) -> Result<ConfigLayout, ErroComandoLayout> {
        self.layout.salvar(nova).map_err(|erro| match erro {
            ErroLayout::Validacao(validacao) => ErroComandoLayout {
                campo: Some(validacao.campo),
                mensagem: validacao.mensagem,
            },
            ErroLayout::Armazenamento(arm) => ErroComandoLayout {
                campo: None,
                mensagem: format!("Não foi possível salvar a configuração: {arm}"),
            },
        })
    }

    /// Executa diretamente no PC a ação do botão informado (sem passar pelo celular).
    pub async fn testar_botao(&self, botao_id: &str) -> Result<(), String> {
        let Some(botao) = self.layout.buscar_botao(botao_id) else {
            return Err("Botão não encontrado na configuração salva.".into());
        };
        let executor = Arc::clone(&self.executor);
        let acao = botao.acao;
        let resultado = tokio::task::spawn_blocking(move || executor.executar(&acao))
            .await
            .map_err(|_| "Não foi possível executar o teste do botão.".to_owned())?;
        resultado.map_err(|erro| erro.to_string())
    }

    async fn url_wifi_ativa(&self) -> Result<String, String> {
        self.wifi
            .lock()
            .await
            .as_ref()
            .filter(|servidor| !servidor.tarefa.is_finished())
            .map(|servidor| servidor.url.clone())
            .ok_or_else(|| "Ligue o Wi-Fi para parear pelo QR. Pelo cabo, use Conectar.".into())
    }
}

async fn subir(
    endereco: IpAddr,
    porta: u16,
    painel_dir: &std::path::Path,
    emissor: &mpsc::Sender<EventoPainel>,
    acesso: &Arc<ControleAcesso>,
    layout: &Arc<GerenciadorLayout>,
    executor: &Arc<dyn ExecutorAcoes>,
) -> Result<ServidorAtivo, String> {
    let config = ConfigServidor::new(endereco, porta, painel_dir);
    let servidor = vincular_servidor(
        config,
        emissor.clone(),
        Arc::clone(acesso),
        Arc::clone(layout),
        Arc::clone(executor),
    )
    .await
        .map_err(|erro| match &erro {
            ErroServidor::Bind { fonte, .. } if fonte.kind() == std::io::ErrorKind::AddrInUse => {
                format!(
                    "A porta {porta} já está em uso. Feche o outro programa (ou outro Decklume) e abra de novo."
                )
            }
            _ => format!("Não foi possível iniciar o servidor: {erro}"),
        })?;
    let url = servidor.config().url_http();
    let porta = servidor.config().porta;
    let (parar, sinal) = oneshot::channel();
    let tarefa = tokio::spawn(servidor.servir_ate(async move {
        let _ = sinal.await;
    }));
    Ok(ServidorAtivo {
        url,
        porta,
        parar,
        tarefa,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use decklume_core::{AcaoBotao, BotaoConfig, ExecutorFalso, Grade, PaginaConfig};
    use futures_util::StreamExt;
    use std::time::Duration;
    use tempfile::TempDir;
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

    async fn controle_com_executor() -> (
        TempDir,
        Controle,
        mpsc::Receiver<EventoPainel>,
        Arc<ExecutorFalso>,
    ) {
        let dir = TempDir::new().unwrap();
        let (tx, rx) = mpsc::channel(4);
        let acesso = Arc::new(ControleAcesso::novo(dir.path().join("aparelhos.json")).unwrap());
        let layout = Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).unwrap());
        let executor = Arc::new(ExecutorFalso::novo());
        let executor_dyn: Arc<dyn ExecutorAcoes> = executor.clone();
        let ctrl = Controle::iniciar_com_dependencias(
            dir.path().to_path_buf(),
            0,
            tx,
            acesso,
            layout,
            executor_dyn,
        )
        .await;
        (dir, ctrl, rx, executor)
    }

    async fn controle() -> (TempDir, Controle, mpsc::Receiver<EventoPainel>) {
        let (dir, ctrl, rx, _exec) = controle_com_executor().await;
        (dir, ctrl, rx)
    }

    #[tokio::test]
    async fn wifi_comeca_desligado_e_recusa_ip_fora_da_lista() {
        let (_dir, controle, _rx) = controle().await;
        let estado = controle.estado().await;
        assert!(estado.local_ativo);
        assert!(estado.url_wifi.is_none());

        let rede = Rede {
            nome: "wlan0".into(),
            ip: Ipv4Addr::new(192, 168, 0, 5),
        };
        for ip in [Ipv4Addr::UNSPECIFIED, Ipv4Addr::new(192, 168, 0, 6)] {
            assert!(
                controle
                    .ligar_wifi(ip, std::slice::from_ref(&rede))
                    .await
                    .is_err()
            );
        }
        assert!(controle.estado().await.url_wifi.is_none());
    }

    // 127.0.0.2 faz o papel da rede Wi-Fi sem expor nada; no macOS ele não existe por padrão.
    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn desligar_wifi_derruba_o_celular_conectado() {
        let (_dir, controle, _rx) = controle().await;
        let ip = Ipv4Addr::new(127, 0, 0, 2);
        let redes = [Rede {
            nome: "teste".into(),
            ip,
        }];
        controle.ligar_wifi(ip, &redes).await.unwrap();
        let url = controle.estado().await.url_wifi.unwrap();
        assert!(url.starts_with("http://127.0.0.2:"));

        let mut req = format!("{}/ws", url.replace("http", "ws"))
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("Origin", url.parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        ws.next().await.unwrap().unwrap();

        controle.desligar_wifi().await;
        let fim = tokio::time::timeout(Duration::from_secs(1), ws.next())
            .await
            .unwrap();
        assert!(matches!(fim, Some(Ok(Message::Close(_)))));
        let estado = controle.estado().await;
        assert!(estado.url_wifi.is_none());
        assert!(estado.local_ativo);
    }

    #[tokio::test]
    async fn porta_ocupada_vira_erro_visivel() {
        let dir = TempDir::new().unwrap();
        let ocupada = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let porta = ocupada.local_addr().unwrap().port();
        let (tx, _rx) = mpsc::channel(1);
        let acesso = Arc::new(ControleAcesso::novo(dir.path().join("aparelhos.json")).unwrap());
        let layout = Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).unwrap());
        let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorFalso::novo());
        let controle = Controle::iniciar_com_dependencias(
            dir.path().to_path_buf(),
            porta,
            tx,
            acesso,
            layout,
            executor,
        )
        .await;
        let estado = controle.estado().await;
        assert!(!estado.local_ativo);
        assert!(estado.erro_local.unwrap().contains("já está em uso"));
        assert!(controle.porta_local().await.is_err());
    }

    #[tokio::test]
    async fn convite_exige_wifi_gera_svg_e_nao_vaza_em_debug() {
        let (_dir, controle, _rx) = controle().await;

        let erro_sem_wifi = controle
            .criar_convite()
            .await
            .expect_err("QR deve exigir Wi-Fi ligado");
        assert!(erro_sem_wifi.contains("Ligue o Wi-Fi"));

        #[cfg(not(target_os = "macos"))]
        {
            let ip = Ipv4Addr::new(127, 0, 0, 2);
            let redes = [Rede {
                nome: "teste".into(),
                ip,
            }];
            controle.ligar_wifi(ip, &redes).await.unwrap();
            let convite_wifi = controle.criar_convite().await.unwrap();
            assert!(convite_wifi.url.starts_with("http://127.0.0.2:"));
            assert!(convite_wifi.url.contains("/#p="));
            assert!(convite_wifi.qr_svg.contains("<svg"));
            assert_eq!(convite_wifi.validade_segundos, 120);

            let dbg = format!("{convite_wifi:?}");
            assert!(!dbg.contains(&convite_wifi.url));
            assert!(!dbg.contains(&convite_wifi.codigo));

            controle.desligar_wifi().await;
        }
    }

    #[tokio::test]
    async fn conectar_usb_funciona_sem_wifi_e_abre_url_com_segredo() {
        use decklume_core::usb::ErroUsb;
        use std::sync::Mutex as StdMutex;

        struct AdbFalso {
            chamadas: StdMutex<Vec<String>>,
        }

        impl ExecutorAdb for AdbFalso {
            async fn executar(&self, args: &[&str]) -> Result<String, ErroUsb> {
                self.chamadas.lock().unwrap().push(args.join(" "));
                if args[0] == "devices" {
                    return Ok("List of devices attached\nABC123 device model:Pixel_8\n".to_owned());
                }
                if args.contains(&"getprop") {
                    return Ok("Pixel 8\n".to_owned());
                }
                Ok(String::new())
            }
        }

        let (_dir, controle, _rx) = controle().await;
        assert!(controle.estado().await.url_wifi.is_none());

        let adb = AdbFalso {
            chamadas: StdMutex::new(Vec::new()),
        };
        controle.conectar_usb(&adb, "ABC123").await.unwrap();

        let chamadas = adb.chamadas.lock().unwrap();
        assert!(chamadas.iter().any(|c| {
            c.starts_with(
                "-s ABC123 shell am start -a android.intent.action.VIEW -d http://localhost:47800/#p=",
            )
        }));
    }

    #[tokio::test]
    async fn comandos_de_layout_validam_persistem_e_testam_botao_no_pc() {
        let (dir, controle, _rx, executor) = controle_com_executor().await;
        let inicial = controle.obter_layout();
        assert_eq!(inicial, ConfigLayout::padrao());

        // Salvar inválido retorna erro com o campo e não grava arquivo.
        let mut invalido = inicial.clone();
        invalido.paginas[0].botoes.push(BotaoConfig {
            id: String::new(),
            linha: 0,
            coluna: 0,
            rotulo: "Site ruim".to_owned(),
            cor: "#0ea5e9".to_owned(),
            acao: AcaoBotao::Site {
                url: "javascript:alert(1)".to_owned(),
            },
        });
        let erro = controle.salvar_layout(invalido).unwrap_err();
        assert_eq!(erro.campo.as_deref(), Some("url"));
        assert!(!dir.path().join("config.json").exists());

        // Salvar válido gera ID e permite testar_botao no PC.
        let novo = ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 3,
            },
            paginas: vec![PaginaConfig {
                id: String::new(),
                nome: "Geral".to_owned(),
                botoes: vec![BotaoConfig {
                    id: String::new(),
                    linha: 1,
                    coluna: 2,
                    rotulo: "Docs".to_owned(),
                    cor: "#22c55e".to_owned(),
                    acao: AcaoBotao::Site {
                        url: "https://example.com".to_owned(),
                    },
                }],
            }],
        };
        let salvo = controle.salvar_layout(novo).unwrap();
        let botao_id = salvo.paginas[0].botoes[0].id.clone();
        assert!(!botao_id.is_empty());

        controle.testar_botao(&botao_id).await.unwrap();
        assert_eq!(
            executor.chamadas(),
            vec![AcaoBotao::Site {
                url: "https://example.com".to_owned()
            }]
        );
        assert!(controle.testar_botao("inexistente").await.is_err());
    }
}
