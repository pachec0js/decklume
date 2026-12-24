//! Liga e desliga os servidores local (USB) e de Wi-Fi, e coordena o pareamento.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use decklume_core::usb::{self, Aparelho, ErroUsb, EstadoAparelho, ExecutorAdb};
use decklume_core::{
    ConfigLayout, ConfigServidor, ControleAcesso, ControleSessoesServidor, ENDERECO_PADRAO,
    ErroLayout, ErroPareamento, ErroServidor, EstadoFalhaTeclado, EventoPainel, ExecutorAcoes,
    ExecutorSistema, GerenciadorLayout, InjetorSistema, ResumoAparelho, caminho_arquivo_padrao,
    caminho_config_padrao, vincular_servidor,
};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::Serialize;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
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
    pub eh_wayland: bool,
    pub ultimo_motivo_falha_teclado: Option<String>,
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

/// Aparelho USB listado pelo `adb`, enriquecido com o estado de conexão do painel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AparelhoUsb {
    pub serial: String,
    pub modelo: Option<String>,
    pub estado: EstadoAparelho,
    pub conectado: bool,
}

#[derive(Debug, Clone)]
struct EstadoConexaoUsb {
    sessoes_ativas: HashSet<u64>,
    ja_conectou_ws: bool,
    ordem: u64,
}

#[derive(Debug, Default)]
struct RastreadorUsb {
    conectados: HashMap<String, EstadoConexaoUsb>,
    sessoes_conhecidas: HashSet<u64>,
    proxima_ordem: u64,
}

impl RastreadorUsb {
    fn marcar_conectado(&mut self, serial: &str) -> Option<EstadoConexaoUsb> {
        let ordem = self.proxima_ordem;
        self.proxima_ordem = self.proxima_ordem.wrapping_add(1);
        self.conectados.insert(
            serial.to_owned(),
            EstadoConexaoUsb {
                sessoes_ativas: HashSet::new(),
                ja_conectou_ws: false,
                ordem,
            },
        )
    }

    fn restaurar_ou_remover(&mut self, serial: &str, anterior: Option<EstadoConexaoUsb>) {
        match anterior {
            Some(estado) => {
                self.conectados.insert(serial.to_owned(), estado);
            }
            None => {
                self.conectados.remove(serial);
            }
        }
    }

    /// Remove o serial do rastreador e devolve `(sessoes_de_outros, deve_cancelar_convite, removeu)`.
    fn desconectar_serial(&mut self, serial: &str) -> (HashSet<u64>, bool, bool) {
        let sessoes_de_outros: HashSet<u64> = self
            .conectados
            .iter()
            .filter(|(outro_serial, _)| outro_serial.as_str() != serial)
            .flat_map(|(_, estado)| estado.sessoes_ativas.iter().copied())
            .collect();
        let removido = self.conectados.remove(serial);
        let deve_cancelar_convite = removido
            .as_ref()
            .is_some_and(|estado| !estado.ja_conectou_ws);
        let removeu = removido.is_some();
        (sessoes_de_outros, deve_cancelar_convite, removeu)
    }

    fn reconciliar_adb(&mut self, aparelhos: &[Aparelho]) -> (Vec<AparelhoUsb>, bool) {
        let prontos: HashSet<&str> = aparelhos
            .iter()
            .filter(|a| a.estado == EstadoAparelho::Pronto)
            .map(|a| a.serial.as_str())
            .collect();

        let antes = self.conectados.len();
        self.conectados
            .retain(|serial, _| prontos.contains(serial.as_str()));
        let removeu = self.conectados.len() != antes;

        let lista = aparelhos
            .iter()
            .map(|aparelho| AparelhoUsb {
                serial: aparelho.serial.clone(),
                modelo: aparelho.modelo.clone(),
                estado: aparelho.estado,
                conectado: aparelho.estado == EstadoAparelho::Pronto
                    && self.conectados.contains_key(&aparelho.serial),
            })
            .collect();

        (lista, removeu)
    }

    fn atualizar_sessoes_locais(&mut self, ativas_agora: &[u64]) -> bool {
        let conjunto_agora: HashSet<u64> = ativas_agora.iter().copied().collect();
        let mut novas: Vec<u64> = conjunto_agora
            .difference(&self.sessoes_conhecidas)
            .copied()
            .collect();
        novas.sort_unstable();
        let encerradas: Vec<u64> = self
            .sessoes_conhecidas
            .difference(&conjunto_agora)
            .copied()
            .collect();
        self.sessoes_conhecidas = conjunto_agora;

        for sid in novas {
            let alvo = self
                .conectados
                .iter()
                .filter(|(_, estado)| !estado.ja_conectou_ws)
                .min_by_key(|(_, estado)| estado.ordem)
                .map(|(serial, _)| serial.clone())
                .or_else(|| {
                    if self.conectados.len() == 1 {
                        self.conectados.keys().next().cloned()
                    } else {
                        None
                    }
                });

            if let Some(serial) = alvo
                && let Some(estado) = self.conectados.get_mut(&serial)
            {
                estado.sessoes_ativas.insert(sid);
                estado.ja_conectou_ws = true;
            }
        }

        for sid in encerradas {
            for estado in self.conectados.values_mut() {
                estado.sessoes_ativas.remove(&sid);
            }
        }

        let antes = self.conectados.len();
        self.conectados
            .retain(|_, estado| !(estado.ja_conectou_ws && estado.sessoes_ativas.is_empty()));
        self.conectados.len() != antes
    }
}

pub struct Controle {
    painel_dir: PathBuf,
    porta: u16,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    local: Mutex<Result<ServidorAtivo, String>>,
    sessoes_local: Option<ControleSessoesServidor>,
    wifi: Mutex<Option<ServidorAtivo>>,
    usb_rastreador: Arc<StdMutex<RastreadorUsb>>,
    usb_alterado: Arc<watch::Sender<u64>>,
    _falhas_teclado_tx_padrao: Option<watch::Sender<EstadoFalhaTeclado>>,
    falhas_teclado_rx: watch::Receiver<EstadoFalhaTeclado>,
    monitor_sessoes_local: Option<JoinHandle<()>>,
}

impl Drop for Controle {
    fn drop(&mut self) {
        if let Some(tarefa) = self.monitor_sessoes_local.take() {
            tarefa.abort();
        }
    }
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
        let injetor = Arc::new(InjetorSistema::novo());
        let falhas_teclado_rx = injetor.assinar_falhas();
        let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorSistema::com_injetor(injetor));
        Ok(Self::iniciar_interno(
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            None,
            falhas_teclado_rx,
        )
        .await)
    }

    /// Sobe o servidor local usando dependências injetadas (útil em testes).
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn iniciar_com_dependencias(
        painel_dir: PathBuf,
        porta: u16,
        emissor: mpsc::Sender<EventoPainel>,
        acesso: Arc<ControleAcesso>,
        layout: Arc<GerenciadorLayout>,
        executor: Arc<dyn ExecutorAcoes>,
    ) -> Self {
        let (tx, rx) = watch::channel(EstadoFalhaTeclado::default());
        Self::iniciar_interno(
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            Some(tx),
            rx,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn iniciar_interno(
        painel_dir: PathBuf,
        porta: u16,
        emissor: mpsc::Sender<EventoPainel>,
        acesso: Arc<ControleAcesso>,
        layout: Arc<GerenciadorLayout>,
        executor: Arc<dyn ExecutorAcoes>,
        falhas_teclado_tx_padrao: Option<watch::Sender<EstadoFalhaTeclado>>,
        falhas_teclado_rx: watch::Receiver<EstadoFalhaTeclado>,
    ) -> Self {
        let usb_rastreador = Arc::new(StdMutex::new(RastreadorUsb::default()));
        let usb_alterado = Arc::new(watch::Sender::new(0_u64));
        let (local, sessoes_local, monitor_sessoes_local) = match subir(
            ENDERECO_PADRAO,
            porta,
            &painel_dir,
            &emissor,
            &acesso,
            &layout,
            &executor,
        )
        .await
        {
            Ok((servidor, mut sessoes_rx, controle_sessoes)) => {
                let rastreador = Arc::clone(&usb_rastreador);
                let alterado = Arc::clone(&usb_alterado);
                let tarefa = tokio::spawn(async move {
                    while sessoes_rx.changed().await.is_ok() {
                        let ativas = sessoes_rx.borrow_and_update().clone();
                        let removeu = rastreador
                            .lock()
                            .expect("mutex de rastreador USB não envenenado")
                            .atualizar_sessoes_locais(&ativas);
                        if removeu {
                            alterado.send_modify(|v| *v = v.wrapping_add(1));
                        }
                    }
                });
                (Ok(servidor), Some(controle_sessoes), Some(tarefa))
            }
            Err(erro) => (Err(erro), None, None),
        };
        Self {
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            local: Mutex::new(local),
            sessoes_local,
            wifi: Mutex::new(None),
            usb_rastreador,
            usb_alterado,
            _falhas_teclado_tx_padrao: falhas_teclado_tx_padrao,
            falhas_teclado_rx,
            monitor_sessoes_local,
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
        let ultimo_motivo_falha_teclado = self
            .falhas_teclado_rx
            .borrow()
            .motivo
            .map(|m| m.como_str().to_owned());
        Estado {
            local_ativo,
            erro_local,
            url_wifi,
            eh_wayland: decklume_core::sessao_wayland(),
            ultimo_motivo_falha_teclado,
        }
    }

    /// Assina notificações reativas da última falha do injetor de teclado.
    pub fn assinar_falhas_teclado(&self) -> watch::Receiver<EstadoFalhaTeclado> {
        self.falhas_teclado_rx.clone()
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
        let (servidor, _sessoes_rx, _controle_sessoes) = subir(
            ip.into(),
            self.porta,
            &self.painel_dir,
            &self.emissor,
            &self.acesso,
            &self.layout,
            &self.executor,
        )
        .await?;
        *wifi = Some(servidor);
        Ok(())
    }

    /// Assina notificações de alteração no estado dos aparelhos USB conectados.
    pub fn assinar_usb_alterado(&self) -> watch::Receiver<u64> {
        self.usb_alterado.subscribe()
    }

    /// Lista aparelhos USB reconciliando com os seriais que continuam no `adb`.
    pub async fn listar_usb(&self, adb: &impl ExecutorAdb) -> Result<Vec<AparelhoUsb>, String> {
        let aparelhos = usb::listar(adb).await.map_err(|erro| erro.to_string())?;
        let (lista, removeu) = self
            .usb_rastreador
            .lock()
            .expect("mutex de rastreador USB não envenenado")
            .reconciliar_adb(&aparelhos);
        if removeu {
            self.usb_alterado.send_modify(|v| *v = v.wrapping_add(1));
        }
        Ok(lista)
    }

    /// Conecta ao celular pelo cabo USB criando convite automático e abrindo `#p=<segredo>`.
    pub async fn conectar_usb(&self, adb: &impl ExecutorAdb, serial: &str) -> Result<(), String> {
        let porta = self.porta_local().await?;
        let anterior = self
            .usb_rastreador
            .lock()
            .expect("mutex de rastreador USB não envenenado")
            .marcar_conectado(serial);
        if let Err(erro) = usb::conectar(adb, serial, porta, &self.acesso).await {
            self.usb_rastreador
                .lock()
                .expect("mutex de rastreador USB não envenenado")
                .restaurar_ou_remover(serial, anterior);
            return Err(erro.to_string());
        }
        self.usb_alterado.send_modify(|v| *v = v.wrapping_add(1));
        Ok(())
    }

    /// Remove o redirecionamento USB, fecha as sessões locais do celular e limpa o estado `conectado`.
    pub async fn desconectar_usb(
        &self,
        adb: &impl ExecutorAdb,
        serial: &str,
    ) -> Result<(), String> {
        let resultado = usb::desconectar(adb, serial).await;
        let (sessoes_de_outros, deve_cancelar_convite, removeu) = self
            .usb_rastreador
            .lock()
            .expect("mutex de rastreador USB não envenenado")
            .desconectar_serial(serial);
        if deve_cancelar_convite {
            self.acesso.cancelar_convite_usb();
        }
        if let Some(sessoes_local) = &self.sessoes_local {
            sessoes_local.desconectar_exceto(&self.acesso, &sessoes_de_outros);
        }
        if removeu {
            self.usb_alterado.send_modify(|v| *v = v.wrapping_add(1));
        }
        resultado.map_err(|erro| match erro {
            ErroUsb::Falha(_) | ErroUsb::TempoEsgotado => {
                "O celular foi desconectado, mas não foi possível remover o caminho do cabo. Retire o cabo para garantir.".into()
            }
            outro => outro.to_string(),
        })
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
) -> Result<
    (
        ServidorAtivo,
        watch::Receiver<Vec<u64>>,
        ControleSessoesServidor,
    ),
    String,
> {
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
    let sessoes_rx = servidor.assinante_sessoes();
    let controle_sessoes = servidor.controle_sessoes();
    let (parar, sinal) = oneshot::channel();
    let tarefa = tokio::spawn(servidor.servir_ate(async move {
        let _ = sinal.await;
    }));
    Ok((
        ServidorAtivo {
            url,
            porta,
            parar,
            tarefa,
        },
        sessoes_rx,
        controle_sessoes,
    ))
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

    #[tokio::test]
    async fn estado_conectado_usb_acompanha_conectar_desconectar_sumico_e_queda_ws() {
        use decklume_core::calcular_prova_autenticacao;
        use futures_util::SinkExt;

        fn extrair_campo_json<'a>(texto: &'a str, campo: &str) -> &'a str {
            let chave = format!("\"{campo}\":\"");
            let inicio = texto.find(&chave).expect("campo JSON ausente") + chave.len();
            let resto = &texto[inicio..];
            let fim = resto.find('"').expect("fim da string JSON ausente");
            &resto[..fim]
        }

        struct AdbLista {
            saida_devices: StdMutex<String>,
            chamadas: StdMutex<Vec<String>>,
        }

        impl AdbLista {
            fn com_aparelho() -> Self {
                Self {
                    saida_devices: StdMutex::new(
                        "List of devices attached\nABC123 device model:Pixel_8\n".to_owned(),
                    ),
                    chamadas: StdMutex::new(Vec::new()),
                }
            }

            fn definir_devices(&self, saida: &str) {
                *self.saida_devices.lock().unwrap() = saida.to_owned();
            }
        }

        impl ExecutorAdb for AdbLista {
            async fn executar(&self, args: &[&str]) -> Result<String, ErroUsb> {
                self.chamadas.lock().unwrap().push(args.join(" "));
                if args[0] == "devices" {
                    return Ok(self.saida_devices.lock().unwrap().clone());
                }
                if args.contains(&"getprop") {
                    return Ok("Pixel 8\n".to_owned());
                }
                Ok(String::new())
            }
        }

        let (_dir, controle, _rx) = controle().await;
        let adb = AdbLista::com_aparelho();
        let mut usb_rx = controle.assinar_usb_alterado();

        // Inicialmente não conectado.
        let inicial = controle.listar_usb(&adb).await.unwrap();
        assert_eq!(inicial.len(), 1);
        assert!(!inicial[0].conectado);

        // Conectar marca como conectado.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let conectado = controle.listar_usb(&adb).await.unwrap();
        assert!(conectado[0].conectado);

        // Desconectar remove o estado conectado.
        controle.desconectar_usb(&adb, "ABC123").await.unwrap();
        let desconectado = controle.listar_usb(&adb).await.unwrap();
        assert!(!desconectado[0].conectado);

        // Se o serial sumir do adb e voltar, não está mais conectado.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        assert!(controle.listar_usb(&adb).await.unwrap()[0].conectado);
        adb.definir_devices("List of devices attached\n\n");
        assert!(controle.listar_usb(&adb).await.unwrap().is_empty());
        adb.definir_devices("List of devices attached\nABC123 device model:Pixel_8\n");
        assert!(!controle.listar_usb(&adb).await.unwrap()[0].conectado);

        // Queda da sessão WebSocket autenticada do cabo desmarca e notifica.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let segredo = {
            let chamadas = adb.chamadas.lock().unwrap();
            let ultima_start = chamadas
                .iter()
                .rev()
                .find(|c| c.contains("#p="))
                .expect("am start com #p=");
            ultima_start.split("#p=").nth(1).unwrap().to_owned()
        };
        let porta = controle.porta_local().await.unwrap();
        let url_http = format!("http://127.0.0.1:{porta}");
        let mut req = format!("ws://127.0.0.1:{porta}/ws")
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("Origin", url_http.parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();

        let texto_ola = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(texto_ola.contains(r#""tipo":"ola""#));
        let desafio = extrair_campo_json(&texto_ola, "desafio");

        ws.send(Message::text(format!(
            r#"{{"tipo":"parear","segredo":"{segredo}","nome":"Celular"}}"#
        )))
        .await
        .unwrap();

        let texto_pareado = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(texto_pareado.contains(r#""tipo":"pareado""#));
        let aparelho_id = extrair_campo_json(&texto_pareado, "aparelhoId");
        let chave =
            decklume_core::ChaveAparelho::de_base64url(extrair_campo_json(&texto_pareado, "chave"))
                .unwrap();

        let prova = calcular_prova_autenticacao(&chave, desafio);
        ws.send(Message::text(format!(
            r#"{{"tipo":"autenticar","aparelhoId":"{aparelho_id}","prova":"{prova}"}}"#
        )))
        .await
        .unwrap();
        let texto_auth = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(texto_auth.contains(r#""tipo":"autenticado""#));
        let _layout = ws.next().await.unwrap().unwrap();

        assert!(controle.listar_usb(&adb).await.unwrap()[0].conectado);

        // Consome notificações anteriores e fecha o WS.
        usb_rx.borrow_and_update();
        let _ = ws.close(None).await;
        drop(ws);

        tokio::time::timeout(Duration::from_secs(2), usb_rx.changed())
            .await
            .expect("deveria notificar alteração USB ao cair o WS")
            .unwrap();
        assert!(!controle.listar_usb(&adb).await.unwrap()[0].conectado);
    }

    #[tokio::test]
    async fn estado_e_canal_expoem_motivo_nao_sensivel_da_falha_de_teclado() {
        use decklume_core::MotivoFalhaTeclado;

        let dir = TempDir::new().unwrap();
        let (tx, _rx) = mpsc::channel(4);
        let acesso = Arc::new(ControleAcesso::novo(dir.path().join("aparelhos.json")).unwrap());
        let layout = Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).unwrap());
        let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorFalso::novo());
        let (falha_tx, falha_rx) = watch::channel(EstadoFalhaTeclado::default());

        let controle = Controle::iniciar_interno(
            dir.path().to_path_buf(),
            0,
            tx,
            acesso,
            layout,
            executor,
            None,
            falha_rx,
        )
        .await;

        assert_eq!(controle.estado().await.ultimo_motivo_falha_teclado, None);
        let mut assinante = controle.assinar_falhas_teclado();

        falha_tx.send_replace(EstadoFalhaTeclado {
            sequencia: 1,
            motivo: Some(MotivoFalhaTeclado::SemSessaoGrafica),
        });
        assinante.changed().await.unwrap();
        assert_eq!(
            assinante.borrow_and_update().motivo,
            Some(MotivoFalhaTeclado::SemSessaoGrafica)
        );
        assert_eq!(
            controle
                .estado()
                .await
                .ultimo_motivo_falha_teclado
                .as_deref(),
            Some("sem_sessao_grafica")
        );

        falha_tx.send_replace(EstadoFalhaTeclado {
            sequencia: 2,
            motivo: Some(MotivoFalhaTeclado::PortalNegado),
        });
        assinante.changed().await.unwrap();
        assert_eq!(
            controle
                .estado()
                .await
                .ultimo_motivo_falha_teclado
                .as_deref(),
            Some("portal_negado")
        );

        falha_tx.send_replace(EstadoFalhaTeclado {
            sequencia: 3,
            motivo: None,
        });
        assinante.changed().await.unwrap();
        assert_eq!(controle.estado().await.ultimo_motivo_falha_teclado, None);
    }

    struct AdbTesteDesconectar {
        saida_devices: String,
        erro_reverse_remove: Option<fn() -> ErroUsb>,
        sessoes_no_remove: StdMutex<Option<Vec<u64>>>,
        controle_sessoes: Option<ControleSessoesServidor>,
        chamadas: StdMutex<Vec<String>>,
    }

    impl AdbTesteDesconectar {
        fn novo(saida_devices: &str) -> Self {
            Self {
                saida_devices: saida_devices.to_owned(),
                erro_reverse_remove: None,
                sessoes_no_remove: StdMutex::new(None),
                controle_sessoes: None,
                chamadas: StdMutex::new(Vec::new()),
            }
        }
    }

    impl ExecutorAdb for AdbTesteDesconectar {
        async fn executar(&self, args: &[&str]) -> Result<String, ErroUsb> {
            let linha = args.join(" ");
            self.chamadas.lock().unwrap().push(linha);
            if args[0] == "devices" {
                return Ok(self.saida_devices.clone());
            }
            if args.contains(&"getprop") {
                return Ok("Pixel 8\n".to_owned());
            }
            if args.contains(&"--remove") {
                if let Some(cs) = &self.controle_sessoes {
                    *self.sessoes_no_remove.lock().unwrap() = Some(cs.sessoes_ativas());
                }
                if let Some(fabrica) = self.erro_reverse_remove {
                    return Err(fabrica());
                }
            }
            Ok(String::new())
        }
    }

    fn extrair_campo_json<'a>(texto: &'a str, campo: &str) -> &'a str {
        let chave = format!("\"{campo}\":\"");
        let inicio = texto.find(&chave).expect("campo JSON ausente") + chave.len();
        let resto = &texto[inicio..];
        let fim = resto.find('"').expect("fim da string JSON ausente");
        &resto[..fim]
    }

    fn salvar_botao_teste(controle: &Controle) -> String {
        let salvo = controle
            .salvar_layout(ConfigLayout {
                grade: Grade {
                    linhas: 1,
                    colunas: 1,
                },
                paginas: vec![PaginaConfig {
                    id: String::new(),
                    nome: "Principal".to_owned(),
                    botoes: vec![BotaoConfig {
                        id: String::new(),
                        linha: 0,
                        coluna: 0,
                        rotulo: "Teste".to_owned(),
                        cor: "#0ea5e9".to_owned(),
                        acao: AcaoBotao::Site {
                            url: "https://example.com".to_owned(),
                        },
                    }],
                }],
            })
            .unwrap();
        salvo.paginas[0].botoes[0].id.clone()
    }

    async fn abrir_ws_url(
        url_http: &str,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
    {
        let mut req = format!("{}/ws", url_http.replace("http://", "ws://"))
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("Origin", url_http.parse().unwrap());
        let (ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        ws
    }

    async fn parear_e_autenticar_ws(
        url_http: &str,
        segredo: &str,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        String,
        decklume_core::ChaveAparelho,
        String,
    ) {
        use decklume_core::calcular_prova_autenticacao;
        use futures_util::SinkExt;

        let mut ws = abrir_ws_url(url_http).await;
        let ola = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        let desafio = extrair_campo_json(&ola, "desafio").to_owned();

        ws.send(Message::text(format!(
            r#"{{"tipo":"parear","segredo":"{segredo}","nome":"Celular"}}"#
        )))
        .await
        .unwrap();
        let pareado = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(pareado.contains(r#""tipo":"pareado""#));
        let aparelho_id = extrair_campo_json(&pareado, "aparelhoId").to_owned();
        let chave =
            decklume_core::ChaveAparelho::de_base64url(extrair_campo_json(&pareado, "chave"))
                .unwrap();

        let prova = calcular_prova_autenticacao(&chave, &desafio);
        ws.send(Message::text(format!(
            r#"{{"tipo":"autenticar","aparelhoId":"{aparelho_id}","prova":"{prova}"}}"#
        )))
        .await
        .unwrap();
        let auth = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(auth.contains(r#""tipo":"autenticado""#));
        let _layout = ws.next().await.unwrap().unwrap();
        (ws, aparelho_id, chave, desafio)
    }

    async fn autenticar_ws_existente(
        url_http: &str,
        aparelho_id: &str,
        chave: &decklume_core::ChaveAparelho,
    ) -> (
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        String,
    ) {
        use decklume_core::calcular_prova_autenticacao;
        use futures_util::SinkExt;

        let mut ws = abrir_ws_url(url_http).await;
        let ola = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        let desafio = extrair_campo_json(&ola, "desafio").to_owned();
        let prova = calcular_prova_autenticacao(chave, &desafio);
        ws.send(Message::text(format!(
            r#"{{"tipo":"autenticar","aparelhoId":"{aparelho_id}","prova":"{prova}"}}"#
        )))
        .await
        .unwrap();
        let auth = ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(auth.contains(r#""tipo":"autenticado""#));
        let _layout = ws.next().await.unwrap().unwrap();
        (ws, desafio)
    }

    fn montar_pressionar(
        chave: &decklume_core::ChaveAparelho,
        desafio: &str,
        botao_id: &str,
        seq: u32,
        contador: u64,
    ) -> Message {
        let mac = decklume_core::calcular_mac_pressionar(chave, desafio, botao_id, seq, contador);
        Message::text(format!(
            r#"{{"tipo":"pressionar","botaoId":"{botao_id}","seq":{seq},"contador":{contador},"mac":"{mac}"}}"#
        ))
    }

    fn ultimo_segredo(adb: &AdbTesteDesconectar) -> String {
        adb.chamadas
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|c| c.contains("#p="))
            .expect("am start com #p=")
            .split("#p=")
            .nth(1)
            .unwrap()
            .to_owned()
    }

    async fn esperar_desconectado_pelo_pc(
        ws: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("timeout aguardando desconectado_pelo_pc")
            .expect("stream terminou antes do erro")
            .expect("erro WS");
        let texto = msg.to_text().unwrap();
        assert_eq!(texto, r#"{"tipo":"erro","codigo":"desconectado_pelo_pc"}"#);
        let fim = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("timeout aguardando fechamento do socket");
        assert!(matches!(
            fim,
            None | Some(Ok(Message::Close(_))) | Some(Err(_))
        ));
    }

    async fn esperar_serial_com_sessao(controle: &Controle, serial: &str) {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let pronto = controle
                    .usb_rastreador
                    .lock()
                    .unwrap()
                    .conectados
                    .get(serial)
                    .is_some_and(|e| !e.sessoes_ativas.is_empty());
                if pronto {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("serial deveria receber sessão atribuída");
    }

    #[tokio::test]
    async fn desconectar_usb_fecha_ws_bloqueia_toque_mantem_pareamento_e_permite_reconectar() {
        use futures_util::SinkExt;

        let (_dir, controle, _rx, executor) = controle_com_executor().await;
        let botao_id = salvar_botao_teste(&controle);
        let adb =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        let porta = controle.porta_local().await.unwrap();
        let url_local = format!("http://127.0.0.1:{porta}");

        // Ciclo 1: conectar, parear, autenticar, executar 1 toque e desconectar.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let segredo = ultimo_segredo(&adb);
        let (mut ws1, aparelho_id, chave, desafio1) =
            parear_e_autenticar_ws(&url_local, &segredo).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;

        ws1.send(montar_pressionar(&chave, &desafio1, &botao_id, 1, 1))
            .await
            .unwrap();
        let res1 = ws1
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(res1.contains(r#""ok":true"#));
        assert_eq!(executor.chamadas().len(), 1);

        controle.desconectar_usb(&adb, "ABC123").await.unwrap();
        let _ = ws1
            .send(montar_pressionar(&chave, &desafio1, &botao_id, 2, 2))
            .await;
        esperar_desconectado_pelo_pc(&mut ws1).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(executor.chamadas().len(), 1);
        assert_eq!(controle.listar_aparelhos().len(), 1);
        assert!(!controle.listar_usb(&adb).await.unwrap()[0].conectado);

        // Ciclo 2: conectar novamente sem reiniciar o app, autenticar direto e desconectar.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let (mut ws2, desafio2) = autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;
        ws2.send(montar_pressionar(&chave, &desafio2, &botao_id, 1, 1))
            .await
            .unwrap();
        let res2 = ws2
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(res2.contains(r#""ok":true"#));
        assert_eq!(executor.chamadas().len(), 2);

        controle.desconectar_usb(&adb, "ABC123").await.unwrap();
        esperar_desconectado_pelo_pc(&mut ws2).await;

        // Ciclo 3: volta a conectar de novo.
        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let (mut ws3, desafio3) = autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        ws3.send(montar_pressionar(&chave, &desafio3, &botao_id, 1, 1))
            .await
            .unwrap();
        let res3 = ws3
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(res3.contains(r#""ok":true"#));
        assert_eq!(executor.chamadas().len(), 3);
        let _ = ws3.close(None).await;
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn desconectar_usb_preserva_sessao_wifi_do_mesmo_aparelho() {
        use futures_util::SinkExt;

        let (_dir, controle, _rx, executor) = controle_com_executor().await;
        let botao_id = salvar_botao_teste(&controle);
        let adb =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        let porta = controle.porta_local().await.unwrap();
        let url_local = format!("http://127.0.0.1:{porta}");

        let ip_wifi = Ipv4Addr::new(127, 0, 0, 2);
        controle
            .ligar_wifi(
                ip_wifi,
                &[Rede {
                    nome: "teste".into(),
                    ip: ip_wifi,
                }],
            )
            .await
            .unwrap();
        let url_wifi = controle.estado().await.url_wifi.unwrap();

        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let segredo = ultimo_segredo(&adb);
        let (mut ws_usb, aparelho_id, chave, _d_usb) =
            parear_e_autenticar_ws(&url_local, &segredo).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;
        let (mut ws_wifi, d_wifi) = autenticar_ws_existente(&url_wifi, &aparelho_id, &chave).await;

        controle.desconectar_usb(&adb, "ABC123").await.unwrap();
        esperar_desconectado_pelo_pc(&mut ws_usb).await;

        // Sessão Wi-Fi do mesmo aparelho sobrevive e executa ações normalmente.
        ws_wifi
            .send(montar_pressionar(&chave, &d_wifi, &botao_id, 1, 1))
            .await
            .unwrap();
        let res_wifi = ws_wifi
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(res_wifi.contains(r#""ok":true"#));
        assert_eq!(executor.chamadas().len(), 1);

        let _ = ws_wifi.close(None).await;
        controle.desligar_wifi().await;
    }

    #[tokio::test]
    async fn desconectar_usb_preserva_sessao_de_outro_serial_e_fecha_aba_antiga() {
        use futures_util::SinkExt;

        let (_dir, controle, _rx, executor) = controle_com_executor().await;
        let botao_id = salvar_botao_teste(&controle);
        let adb = AdbTesteDesconectar::novo(
            "List of devices attached\nSERIAL_A device model:Cel_A\nSERIAL_B device model:Cel_B\n",
        );
        let porta = controle.porta_local().await.unwrap();
        let url_local = format!("http://127.0.0.1:{porta}");

        // Conecta SERIAL_A e atribui ws_a.
        controle.conectar_usb(&adb, "SERIAL_A").await.unwrap();
        let segredo_a = ultimo_segredo(&adb);
        let (mut ws_a, aparelho_id, chave, _da) =
            parear_e_autenticar_ws(&url_local, &segredo_a).await;
        esperar_serial_com_sessao(&controle, "SERIAL_A").await;

        // Conecta SERIAL_B e atribui ws_b.
        controle.conectar_usb(&adb, "SERIAL_B").await.unwrap();
        let (mut ws_b, db) = autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        esperar_serial_com_sessao(&controle, "SERIAL_B").await;

        // Abre uma aba antiga sem serial atribuído (há 2 seriais conectados com WS já aberto).
        let (mut ws_aba_antiga, _d_antiga) =
            autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        controle.desconectar_usb(&adb, "SERIAL_A").await.unwrap();
        esperar_desconectado_pelo_pc(&mut ws_a).await;
        esperar_desconectado_pelo_pc(&mut ws_aba_antiga).await;

        // Sessão atribuída a SERIAL_B continua viva.
        ws_b.send(montar_pressionar(&chave, &db, &botao_id, 1, 1))
            .await
            .unwrap();
        let res_b = ws_b
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(res_b.contains(r#""ok":true"#));
        assert_eq!(executor.chamadas().len(), 1);

        let lista = controle.listar_usb(&adb).await.unwrap();
        let a = lista.iter().find(|item| item.serial == "SERIAL_A").unwrap();
        let b = lista.iter().find(|item| item.serial == "SERIAL_B").unwrap();
        assert!(!a.conectado);
        assert!(b.conectado);

        let _ = ws_b.close(None).await;
    }

    #[tokio::test]
    async fn desconectar_usb_fecha_conexao_nao_autenticada_e_cancela_convite_pendente() {
        use futures_util::SinkExt;

        let (_dir, controle, _rx) = controle().await;
        let adb =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        let porta = controle.porta_local().await.unwrap();
        let url_local = format!("http://127.0.0.1:{porta}");

        controle.conectar_usb(&adb, "ABC123").await.unwrap();
        let segredo = ultimo_segredo(&adb);

        let mut ws_pre = abrir_ws_url(&url_local).await;
        let ola = ws_pre
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert!(ola.contains(r#""tipo":"ola""#));

        controle.desconectar_usb(&adb, "ABC123").await.unwrap();

        let fechamento = tokio::time::timeout(Duration::from_secs(2), ws_pre.next())
            .await
            .expect("timeout aguardando fechamento da conexão não autenticada");
        assert!(matches!(
            fechamento,
            None | Some(Ok(Message::Close(_))) | Some(Err(_))
        ));

        // O convite USB pendente foi cancelado.
        let mut ws_novo = abrir_ws_url(&url_local).await;
        let _ola_novo = ws_novo.next().await.unwrap().unwrap();
        ws_novo
            .send(Message::text(format!(
                r#"{{"tipo":"parear","segredo":"{segredo}","nome":"Celular"}}"#
            )))
            .await
            .unwrap();
        let resp = ws_novo
            .next()
            .await
            .unwrap()
            .unwrap()
            .to_text()
            .unwrap()
            .to_owned();
        assert_eq!(resp, r#"{"tipo":"erro","codigo":"pareamento_invalido"}"#);
        let _ = ws_novo.close(None).await;
    }

    #[tokio::test]
    async fn desconectar_usb_remove_reverse_antes_e_fecha_sessao_mesmo_se_adb_falhar() {
        let (_dir, controle, _rx) = controle().await;
        let porta = controle.porta_local().await.unwrap();
        let url_local = format!("http://127.0.0.1:{porta}");
        let msg_falha = "O celular foi desconectado, mas não foi possível remover o caminho do cabo. Retire o cabo para garantir.";

        // 1) ErroUsb::Falha
        let mut adb_falha =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        adb_falha.erro_reverse_remove = Some(|| ErroUsb::Falha("falha adb".into()));
        adb_falha.controle_sessoes = controle.sessoes_local.clone();

        controle.conectar_usb(&adb_falha, "ABC123").await.unwrap();
        let segredo = ultimo_segredo(&adb_falha);
        let (mut ws1, aparelho_id, chave, _d1) = parear_e_autenticar_ws(&url_local, &segredo).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;

        let erro1 = controle
            .desconectar_usb(&adb_falha, "ABC123")
            .await
            .expect_err("esperava erro de adb");
        assert_eq!(erro1, msg_falha);
        // Durante `reverse --remove`, a sessão ainda estava aberta (ordem correta: reverse antes de fechar).
        assert_eq!(
            adb_falha
                .sessoes_no_remove
                .lock()
                .unwrap()
                .as_ref()
                .map(Vec::len),
            Some(1)
        );
        esperar_desconectado_pelo_pc(&mut ws1).await;
        assert!(!controle.listar_usb(&adb_falha).await.unwrap()[0].conectado);

        // 2) ErroUsb::TempoEsgotado
        let mut adb_timeout =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        adb_timeout.erro_reverse_remove = Some(|| ErroUsb::TempoEsgotado);
        controle.conectar_usb(&adb_timeout, "ABC123").await.unwrap();
        let (mut ws2, _d2) = autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;

        let erro2 = controle
            .desconectar_usb(&adb_timeout, "ABC123")
            .await
            .expect_err("esperava timeout");
        assert_eq!(erro2, msg_falha);
        esperar_desconectado_pelo_pc(&mut ws2).await;
        assert!(!controle.listar_usb(&adb_timeout).await.unwrap()[0].conectado);

        // 3) Outro erro mantém mensagem atual e ainda fecha a sessão.
        let adb_sumiu = AdbTesteDesconectar::novo("List of devices attached\n\n");
        let adb_presente =
            AdbTesteDesconectar::novo("List of devices attached\nABC123 device model:Pixel_8\n");
        controle
            .conectar_usb(&adb_presente, "ABC123")
            .await
            .unwrap();
        let (mut ws3, _d3) = autenticar_ws_existente(&url_local, &aparelho_id, &chave).await;
        esperar_serial_com_sessao(&controle, "ABC123").await;

        let erro3 = controle
            .desconectar_usb(&adb_sumiu, "ABC123")
            .await
            .expect_err("esperava AparelhoDesconhecido");
        assert_eq!(erro3, ErroUsb::AparelhoDesconhecido.to_string());
        esperar_desconectado_pelo_pc(&mut ws3).await;
        assert!(!controle.listar_usb(&adb_presente).await.unwrap()[0].conectado);
    }
}
