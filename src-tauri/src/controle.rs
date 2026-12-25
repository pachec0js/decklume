//! Liga e desliga os servidores local (USB) e de Wi-Fi, e coordena o pareamento.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use decklume_core::usb::{self, Aparelho, ErroUsb, EstadoAparelho, ExecutorAdb};
use decklume_core::{
    ArmazenamentoRedesConfiaveis, ConfigLayout, ConfigServidor, ControleAcesso,
    ControleSessoesServidor, ConviteCriado, ENDERECO_PADRAO, ErroLayout, ErroPareamento,
    ErroServidor, EstadoFalhaTeclado, EventoPainel, ExecutorAcoes, ExecutorSistema,
    GerenciadorLayout, IdentidadeRede, InjetorSistema, ResumoAparelho, caminho_arquivo_padrao,
    caminho_config_padrao, caminho_redes_confiaveis_padrao, vincular_servidor,
};
use qrcode::QrCode;
use qrcode::render::svg;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::rede::{self, LeitorRedes, Rede, RedePublica, TipoRede};

const INTERVALO_MONITOR_WIFI: Duration = Duration::from_secs(5);
const MENSAGEM_NAO_FOI_POSSIVEL_LEMBRAR: &str =
    "Não foi possível lembrar esta rede. O Wi-Fi foi ligado só desta vez.";
const MENSAGEM_REDE_MUDOU: &str = "A rede mudou desde a pergunta. Confira e responda de novo.";
const MENSAGEM_REDE_NAO_CONFERIDA: &str =
    "Não foi possível conferir a rede. O Wi-Fi foi desligado por segurança.";
/// Leituras seguidas com falha ou fora do prazo até desligar o Wi-Fi.
const LIMITE_FALHAS_LEITURA: u8 = 3;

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

/// Situação atual do servidor Wi-Fi exibida na janela do PC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SituacaoWifi {
    SemRede,
    Perguntar,
    Desligado,
    Ligado,
    Erro,
}

/// Rede selecionada enviada à janela do PC (nunca contém MAC do gateway).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeEscolhida {
    pub nome_amigavel: String,
    pub ip: Ipv4Addr,
    pub tipo: TipoRede,
    pub confiavel: bool,
    /// Pode ligar sem perguntar: confiável ou já liberada pelo usuário nesta sessão.
    pub liberada: bool,
    /// Identificador opaco desta rede, válido só nesta execução do app.
    pub rede_id: u64,
}

/// O que o usuário pediu ao clicar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntencaoLigar {
    /// Ligar sem responder pergunta: só vale se a rede atual estiver confiável ou liberada.
    Ligar,
    SoDestaVez,
    Confiar,
}

/// Resposta de `ligar_wifi`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultadoLigarWifi {
    pub lembrou_rede: bool,
    pub aviso: Option<String>,
    /// Preenchida quando nada foi ligado porque esta rede precisa da resposta do usuário.
    pub pergunta: Option<RedeEscolhida>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estado {
    pub local_ativo: bool,
    pub erro_local: Option<String>,
    pub url_wifi: Option<String>,
    pub situacao_wifi: SituacaoWifi,
    pub rede_wifi: Option<RedeEscolhida>,
    pub erro_wifi: Option<String>,
    /// Muda sempre que o convite QR mostrado na janela deixa de valer.
    pub versao_convite: u64,
    /// Sessões autenticadas abertas agora no servidor Wi-Fi.
    pub celulares_wifi: usize,
    pub eh_wayland: bool,
    pub ultimo_motivo_falha_teclado: Option<String>,
}

/// Diz se as duas leituras são da mesma interface, IP, sub-rede e gateway, sem olhar o MAC.
fn mesma_conexao(a: &Rede, b: &Rede) -> bool {
    a.nome == b.nome && a.ip == b.ip && a.sub_rede == b.sub_rede && a.gateway_ip == b.gateway_ip
}

/// Acha a rede do servidor já ligado, ou `None` se ela sumiu ou mudou.
///
/// É o único lugar que tolera MAC ausente. Para ligar, liberar ou confiar, use `pode_ligar` e
/// `autorizar_clique`, que comparam a rede inteira.
fn continua_em_uso<'a>(em_uso: &Rede, redes: &'a [Rede]) -> Option<&'a Rede> {
    redes.iter().find(|atual| {
        mesma_conexao(em_uso, atual)
            && (em_uso.identidade.is_none()
                || atual.identidade.is_none()
                || em_uso.identidade == atual.identidade)
    })
}

/// Diz se a rede atual pode ligar sem perguntar: com MAC presente e confiável ou liberada.
fn pode_ligar(atual: &Rede, liberada: Option<&Rede>, confiaveis: &HashSet<IdentidadeRede>) -> bool {
    atual
        .identidade
        .as_ref()
        .is_some_and(|identidade| confiaveis.contains(identidade) || liberada == Some(atual))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Autorizacao {
    Perguntar,
    Ligar,
    LigarELembrar(IdentidadeRede),
}

/// Decide o que o clique do usuário permite na rede atual. Função pura.
///
/// `mostrada` é a rede do identificador que a janela devolveu, se ele ainda vale.
fn autorizar_clique(
    intencao: IntencaoLigar,
    atual: &Rede,
    mostrada: Option<&Rede>,
    liberada: Option<&Rede>,
    confiaveis: &HashSet<IdentidadeRede>,
) -> Autorizacao {
    let permitido = match intencao {
        IntencaoLigar::Ligar => pode_ligar(atual, liberada, confiaveis),
        IntencaoLigar::SoDestaVez | IntencaoLigar::Confiar => mostrada == Some(atual),
    };
    match (&atual.identidade, intencao) {
        _ if !permitido => Autorizacao::Perguntar,
        (Some(identidade), IntencaoLigar::Confiar) => {
            Autorizacao::LigarELembrar(identidade.clone())
        }
        _ => Autorizacao::Ligar,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DecisaoWifi {
    Manter,
    SemRede,
    Perguntar(Rede),
    Ligar(Rede),
}

/// Decide o que fazer com o Wi-Fi enquanto o usuário o quer ligado. Função pura.
///
/// Se `em_uso` existe e o resultado não é `Manter`, o servidor atual precisa ser encerrado antes.
/// `liberada` é a rede que o usuário mandou ligar nesta sessão ("Só desta vez" ou confiança).
/// `perguntada` é a conexão que ele escolheu e que ainda não ligou.
fn decidir_wifi(
    em_uso: Option<&Rede>,
    liberada: Option<&Rede>,
    perguntada: Option<&Rede>,
    redes: &[Rede],
    confiaveis: &HashSet<IdentidadeRede>,
) -> DecisaoWifi {
    if em_uso.is_some_and(|em_uso| continua_em_uso(em_uso, redes).is_some()) {
        return DecisaoWifi::Manter;
    }
    let Some(candidata) = perguntada
        .and_then(|rede| redes.iter().find(|atual| mesma_conexao(rede, atual)))
        .or_else(|| liberada.and_then(|rede| redes.iter().find(|atual| *atual == rede)))
        .or_else(|| rede::escolher_automatica(redes))
        .cloned()
    else {
        return DecisaoWifi::SemRede;
    };
    if pode_ligar(&candidata, liberada, confiaveis) {
        DecisaoWifi::Ligar(candidata)
    } else {
        DecisaoWifi::Perguntar(candidata)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResumoEstadoWifi {
    situacao: SituacaoWifi,
    url_wifi: Option<String>,
    rede: Option<RedeEscolhida>,
    erro_wifi: Option<String>,
    versao_convite: u64,
}

/// Celulares do servidor Wi-Fi ligado.
struct CelularesWifi {
    sessoes: watch::Receiver<Vec<u64>>,
    /// Avisa a janela quando alguém entra ou sai.
    vigia: JoinHandle<()>,
}

impl Drop for CelularesWifi {
    fn drop(&mut self) {
        self.vigia.abort();
    }
}

struct EstadoWifiInterno {
    servidor: Option<ServidorAtivo>,
    celulares: Option<CelularesWifi>,
    /// Rede do servidor ligado, com o último MAC visto nela.
    em_uso: Option<Rede>,
    liberada: Option<Rede>,
    perguntada: Option<Rede>,
    /// Última leitura boa, com o identificador opaco de cada rede. Rede que saiu daqui ou mudou
    /// (inclusive MAC que apareceu ou sumiu) perde o identificador para sempre.
    leitura: Vec<(u64, Rede)>,
    proximo_id_rede: u64,
    /// Rede mostrada na janela, como estava na última avaliação.
    rede_candidata: Option<Rede>,
    situacao: SituacaoWifi,
    erro_wifi: Option<String>,
    ultimo_erro_logado: Option<String>,
    /// `false` só entre o usuário pedir o Wi-Fi e Desligar, Esquecer, Cancelar ou trocar para o
    /// cabo. O app abre em `true`: sem pedido nada é lido, perguntado nem ligado.
    desligado_pelo_usuario: bool,
    /// Muda a cada clique do usuário; invalida avaliações de fundo iniciadas antes dele.
    geracao: u64,
    falhas_leitura: u8,
    versao_convite: u64,
    confiaveis: ArmazenamentoRedesConfiaveis,
    ultimo_resumo: ResumoEstadoWifi,
}

impl EstadoWifiInterno {
    fn novo(confiaveis: ArmazenamentoRedesConfiaveis) -> Self {
        Self {
            servidor: None,
            celulares: None,
            em_uso: None,
            liberada: None,
            perguntada: None,
            leitura: Vec::new(),
            proximo_id_rede: 1,
            rede_candidata: None,
            situacao: SituacaoWifi::Desligado,
            erro_wifi: None,
            ultimo_erro_logado: None,
            desligado_pelo_usuario: true,
            geracao: 0,
            falhas_leitura: 0,
            versao_convite: 0,
            confiaveis,
            ultimo_resumo: ResumoEstadoWifi {
                situacao: SituacaoWifi::Desligado,
                url_wifi: None,
                rede: None,
                erro_wifi: None,
                versao_convite: 0,
            },
        }
    }

    fn url_wifi_ativa(&self) -> Option<String> {
        self.servidor
            .as_ref()
            .filter(|servidor| !servidor.tarefa.is_finished())
            .map(|servidor| servidor.url.clone())
    }

    fn celulares_conectados(&self) -> usize {
        match &self.celulares {
            Some(celulares) if self.url_wifi_ativa().is_some() => celulares.sessoes.borrow().len(),
            _ => 0,
        }
    }

    /// Rede mostrada na janela com o MAC conhecido, se for a do servidor ligado.
    fn rede_conhecida(&self) -> Option<&Rede> {
        self.em_uso.as_ref().or(self.rede_candidata.as_ref())
    }

    /// Registra uma leitura boa: mantém o identificador só das redes idênticas à leitura anterior.
    fn registrar_leitura(&mut self, redes: &[Rede]) {
        let anterior = std::mem::take(&mut self.leitura);
        for rede in redes {
            let id = anterior
                .iter()
                .find(|(_, vista)| vista == rede)
                .map_or(self.proximo_id_rede, |(id, _)| *id);
            self.proximo_id_rede = self.proximo_id_rede.max(id + 1);
            self.leitura.push((id, rede.clone()));
        }
    }

    /// Identificador opaco: um contador, sem nada derivado do MAC. Zero nunca é aceito.
    fn id_da_rede(&self, rede: &Rede) -> u64 {
        self.leitura
            .iter()
            .find(|(_, vista)| vista == rede)
            .map_or(0, |(id, _)| *id)
    }

    /// Projeta `atual` para a janela, avaliando a confiança pela rede `conhecida`.
    fn escolhida(&self, atual: &Rede, conhecida: &Rede) -> RedeEscolhida {
        let confiaveis = self.confiaveis.identidades();
        RedeEscolhida {
            nome_amigavel: atual.nome_amigavel().to_owned(),
            ip: atual.ip,
            tipo: atual.tipo,
            confiavel: pode_ligar(conhecida, None, &confiaveis),
            liberada: pode_ligar(conhecida, self.liberada.as_ref(), &confiaveis),
            rede_id: self.id_da_rede(atual),
        }
    }

    fn rede_escolhida_publica(&self) -> Option<RedeEscolhida> {
        Some(self.escolhida(self.rede_candidata.as_ref()?, self.rede_conhecida()?))
    }

    fn definir_situacao(&mut self, situacao: SituacaoWifi, rede: Option<Rede>) {
        self.situacao = situacao;
        self.rede_candidata = rede;
        self.erro_wifi = None;
        self.ultimo_erro_logado = None;
    }

    /// Guarda o erro para a janela e registra no log só quando ele muda.
    fn definir_erro(&mut self, erro: String, rede: Option<Rede>) {
        if self.ultimo_erro_logado.as_ref() != Some(&erro) {
            decklume_core::registrar_aviso_wifi(&erro);
            self.ultimo_erro_logado = Some(erro.clone());
        }
        self.situacao = SituacaoWifi::Erro;
        self.rede_candidata = rede;
        self.erro_wifi = Some(erro);
    }

    fn resumo(&self) -> ResumoEstadoWifi {
        ResumoEstadoWifi {
            situacao: self.situacao,
            url_wifi: self.url_wifi_ativa(),
            rede: self.rede_escolhida_publica(),
            erro_wifi: self.erro_wifi.clone(),
            versao_convite: self.versao_convite,
        }
    }
}

struct GerenciadorWifi {
    painel_dir: PathBuf,
    porta: u16,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    estado: Mutex<EstadoWifiInterno>,
    alterado: watch::Sender<u64>,
    leitor: LeitorRedes,
}

impl GerenciadorWifi {
    #[allow(clippy::too_many_arguments)]
    fn novo(
        painel_dir: PathBuf,
        porta: u16,
        emissor: mpsc::Sender<EventoPainel>,
        acesso: Arc<ControleAcesso>,
        layout: Arc<GerenciadorLayout>,
        executor: Arc<dyn ExecutorAcoes>,
        confiaveis: ArmazenamentoRedesConfiaveis,
        leitor: LeitorRedes,
    ) -> Self {
        let (alterado, _) = watch::channel(0_u64);
        Self {
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            estado: Mutex::new(EstadoWifiInterno::novo(confiaveis)),
            alterado,
            leitor,
        }
    }

    fn cancelar_convite_qr(&self) {
        if let Some(pedido_id) = self.acesso.cancelar_convite() {
            let _ = self
                .emissor
                .try_send(EventoPainel::PedidoPareamentoEncerrado { pedido_id });
        }
    }

    fn notificar_se_mudou(&self, st: &mut EstadoWifiInterno) {
        let atual = st.resumo();
        if atual != st.ultimo_resumo {
            st.ultimo_resumo = atual;
            self.alterado.send_modify(|v| *v = v.wrapping_add(1));
        }
    }

    async fn encerrar_servidor_e_convite(&self, st: &mut EstadoWifiInterno) {
        self.cancelar_convite_qr();
        st.em_uso = None;
        st.celulares = None;
        if let Some(servidor) = st.servidor.take() {
            servidor.encerrar().await;
        }
    }

    /// Único ponto que abre a porta do Wi-Fi. Sempre com a trava na mão e o anterior encerrado.
    async fn subir_em(&self, st: &mut EstadoWifiInterno, rede: Rede) -> Result<(), String> {
        self.encerrar_servidor_e_convite(st).await;
        match subir(
            rede.ip.into(),
            self.porta,
            &self.painel_dir,
            &self.emissor,
            &self.acesso,
            &self.layout,
            &self.executor,
        )
        .await
        {
            Ok((servidor, sessoes, _controle_sessoes)) => {
                st.celulares = Some(self.vigiar_celulares(sessoes));
                // Servidor novo, convite novo: a janela troca o QR mesmo com o mesmo endereço.
                st.versao_convite += 1;
                st.servidor = Some(servidor);
                st.em_uso = Some(rede.clone());
                st.perguntada = None;
                st.definir_situacao(SituacaoWifi::Ligado, Some(rede));
                Ok(())
            }
            Err(erro) => {
                st.definir_erro(erro.clone(), Some(rede));
                Err(erro)
            }
        }
    }

    fn vigiar_celulares(&self, sessoes: watch::Receiver<Vec<u64>>) -> CelularesWifi {
        let mut mudancas = sessoes.clone();
        let alterado = self.alterado.clone();
        let vigia = tokio::spawn(async move {
            while mudancas.changed().await.is_ok() {
                alterado.send_modify(|v| *v = v.wrapping_add(1));
            }
        });
        CelularesWifi { sessoes, vigia }
    }

    /// Começa (ou renova) o pedido do usuário e invalida avaliações iniciadas antes dele.
    async fn registrar_pedido(&self) -> u64 {
        let mut st = self.estado.lock().await;
        st.geracao = st.geracao.wrapping_add(1);
        st.desligado_pelo_usuario = false;
        st.geracao
    }

    /// O usuário escolheu o Wi-Fi: lê as redes agora e liga, pergunta ou mostra o motivo.
    ///
    /// O resultado sai em `Estado`. Se o Wi-Fi já estiver ligado e a rede for a mesma, nada muda.
    async fn pedir(&self) {
        let geracao = self.registrar_pedido().await;
        match self.leitor.ler().await {
            Ok(redes) => self.aplicar_avaliacao(geracao, Ok(redes)).await,
            // Não soma na contagem de falhas; a tarefa de fundo continua tentando.
            Err(erro) => {
                let mut st = self.estado.lock().await;
                if st.geracao == geracao && st.servidor.is_none() {
                    let rede = st.rede_candidata.take();
                    st.definir_erro(erro, rede);
                    self.notificar_se_mudou(&mut st);
                }
            }
        }
    }

    /// Lista as redes sem segurar a trava (no Windows pode demorar) e só aplica o resultado se o
    /// usuário não clicou em nada enquanto isso. Sem pedido do usuário, nem lê.
    async fn avaliar_sistema(&self) {
        let geracao = {
            let st = self.estado.lock().await;
            if st.desligado_pelo_usuario {
                return;
            }
            st.geracao
        };
        let redes = self.leitor.ler().await;
        self.aplicar_avaliacao(geracao, redes).await;
    }

    async fn aplicar_avaliacao(&self, geracao: u64, redes: Result<Vec<Rede>, String>) {
        let mut st = self.estado.lock().await;
        match redes {
            Ok(redes) => {
                st.falhas_leitura = 0;
                st.registrar_leitura(&redes);
                if st.geracao == geracao && !st.desligado_pelo_usuario {
                    self.avaliar_com_trava(&mut st, &redes).await;
                }
            }
            // A falha conta mesmo se houve clique no meio: a rede continua sem conferência.
            Err(_) => self.registrar_falha_de_leitura(&mut st).await,
        }
        self.notificar_se_mudou(&mut st);
    }

    /// Sem conseguir conferir a rede, falha fechada depois de `LIMITE_FALHAS_LEITURA` seguidas.
    ///
    /// A liberação e a confiança ficam: a próxima leitura boa decide se religa.
    async fn registrar_falha_de_leitura(&self, st: &mut EstadoWifiInterno) {
        if st.desligado_pelo_usuario {
            return;
        }
        st.falhas_leitura = st.falhas_leitura.saturating_add(1);
        if st.falhas_leitura < LIMITE_FALHAS_LEITURA {
            return;
        }
        self.encerrar_servidor_e_convite(st).await;
        let rede = st.rede_candidata.take();
        st.definir_erro(MENSAGEM_REDE_NAO_CONFERIDA.to_owned(), rede);
    }

    /// O convite do QR foi invalidado por tentativas erradas; a janela precisa criar outro.
    async fn registrar_convite_invalidado(&self) {
        let mut st = self.estado.lock().await;
        if st.servidor.is_some() {
            st.versao_convite += 1;
            self.notificar_se_mudou(&mut st);
        }
    }

    async fn avaliar_com_trava(&self, st: &mut EstadoWifiInterno, redes: &[Rede]) {
        if st
            .servidor
            .as_ref()
            .is_some_and(|servidor| servidor.tarefa.is_finished())
        {
            self.encerrar_servidor_e_convite(st).await;
        }

        let decisao = decidir_wifi(
            st.em_uso.as_ref(),
            st.liberada.as_ref(),
            st.perguntada.as_ref(),
            redes,
            &st.confiaveis.identidades(),
        );

        if decisao != DecisaoWifi::Manter {
            // Se a rede liberada mudou uma vez, a liberação acaba, mesmo que ela volte depois.
            st.liberada.take_if(|liberada| !redes.contains(liberada));
            st.perguntada
                .take_if(|perguntada| !redes.iter().any(|rede| mesma_conexao(perguntada, rede)));
            self.encerrar_servidor_e_convite(st).await;
        }
        match decisao {
            DecisaoWifi::Manter => {
                if let Some(em_uso) = st.em_uso.as_mut()
                    && let Some(atual) = continua_em_uso(em_uso, redes)
                {
                    // MAC que aparece com o servidor ligado passa a ser vigiado.
                    if em_uso.identidade.is_none() {
                        em_uso.identidade = atual.identidade.clone();
                    }
                    st.rede_candidata = Some(atual.clone());
                }
            }
            DecisaoWifi::SemRede => st.definir_situacao(SituacaoWifi::SemRede, None),
            DecisaoWifi::Perguntar(rede) => {
                st.definir_situacao(SituacaoWifi::Perguntar, Some(rede));
            }
            DecisaoWifi::Ligar(rede) => {
                // O erro já ficou guardado para a janela; a próxima volta tenta de novo.
                let _ = self.subir_em(st, rede).await;
            }
        }
    }

    /// Atende o clique do usuário. Quem decide se a rede atual pode ligar é aqui, não a janela.
    ///
    /// `rede_id` é a rede que a janela mostrou; `SoDestaVez` e `Confiar` só valem para ela, e só
    /// enquanto nenhuma leitura mostrar outra coisa.
    async fn ligar(
        &self,
        ip: Ipv4Addr,
        intencao: IntencaoLigar,
        rede_id: u64,
        redes: &[Rede],
    ) -> Result<ResultadoLigarWifi, String> {
        let mut st = self.estado.lock().await;
        st.geracao = st.geracao.wrapping_add(1);
        st.falhas_leitura = 0;
        st.registrar_leitura(redes);
        let Some(atual) = redes.iter().find(|rede| rede.ip == ip).cloned() else {
            return Err("Essa rede não está mais disponível. Atualize a lista.".into());
        };

        let mostrada = st.leitura.iter().find(|(id, _)| *id == rede_id);
        let autorizacao = autorizar_clique(
            intencao,
            &atual,
            mostrada.map(|(_, rede)| rede),
            st.liberada.as_ref(),
            &st.confiaveis.identidades(),
        );
        let lembrou_rede = match autorizacao {
            Autorizacao::Perguntar => {
                let aviso =
                    (intencao != IntencaoLigar::Ligar).then(|| MENSAGEM_REDE_MUDOU.to_owned());
                return Ok(self.perguntar_antes(&mut st, atual, redes, aviso).await);
            }
            Autorizacao::Ligar => false,
            Autorizacao::LigarELembrar(identidade) => {
                let gravou = st.confiaveis.confiar(identidade, atual.nome_amigavel());
                if gravou.is_err() {
                    decklume_core::registrar_aviso_wifi("não foi possível salvar a rede confiável");
                }
                gravou.is_ok()
            }
        };

        st.desligado_pelo_usuario = false;
        st.liberada = Some(atual.clone());
        // Se a porta falhar, a próxima volta continua nesta rede, e não na escolha automática.
        st.perguntada = Some(atual.clone());
        let resultado = self.subir_em(&mut st, atual).await;
        self.notificar_se_mudou(&mut st);
        resultado.map(|()| ResultadoLigarWifi {
            lembrou_rede,
            aviso: (intencao == IntencaoLigar::Confiar && !lembrou_rede)
                .then(|| MENSAGEM_NAO_FOI_POSSIVEL_LEMBRAR.to_owned()),
            pergunta: None,
        })
    }

    /// Recusa o clique sem abrir porta nem liberar a rede, e pede a resposta do usuário.
    ///
    /// Se o Wi-Fi já está ligado em outra rede que continua válida, ele fica como está.
    async fn perguntar_antes(
        &self,
        st: &mut EstadoWifiInterno,
        rede: Rede,
        redes: &[Rede],
        aviso: Option<String>,
    ) -> ResultadoLigarWifi {
        let em_uso_valida = st
            .em_uso
            .as_ref()
            .is_some_and(|em_uso| continua_em_uso(em_uso, redes).is_some());
        if !em_uso_valida {
            self.encerrar_servidor_e_convite(st).await;
            // O usuário voltou a pedir o Wi-Fi; sem isto a pergunta sumiria na próxima volta.
            st.desligado_pelo_usuario = false;
            st.perguntada = Some(rede.clone());
            st.definir_situacao(SituacaoWifi::Perguntar, Some(rede.clone()));
        }
        self.notificar_se_mudou(st);
        ResultadoLigarWifi {
            lembrou_rede: false,
            aviso,
            pergunta: Some(st.escolhida(&rede, &rede)),
        }
    }

    async fn desligar_com_trava(&self, st: &mut EstadoWifiInterno) {
        st.geracao = st.geracao.wrapping_add(1);
        st.desligado_pelo_usuario = true;
        st.falhas_leitura = 0;
        st.perguntada = None;
        self.encerrar_servidor_e_convite(st).await;
        let rede = st.rede_candidata.take();
        st.definir_situacao(SituacaoWifi::Desligado, rede);
        self.notificar_se_mudou(st);
    }

    async fn desligar(&self) {
        let mut st = self.estado.lock().await;
        self.desligar_com_trava(&mut st).await;
    }

    /// Remove a confiança da rede atual e desliga, mesmo que a gravação do arquivo falhe.
    async fn esquecer_rede_atual(&self) -> Result<(), String> {
        let mut st = self.estado.lock().await;
        let identidade = st.rede_conhecida().and_then(|rede| rede.identidade.clone());
        let resultado = match identidade {
            Some(identidade) => st.confiaveis.esquecer(&identidade).map(|_| ()),
            None => Ok(()),
        };
        st.liberada = None;
        self.desligar_com_trava(&mut st).await;
        resultado.map_err(|_| {
            "O Wi-Fi foi desligado, mas não foi possível esquecer esta rede. Tente de novo.".into()
        })
    }

    /// Projeta as redes para a janela, marcando as que podem ligar sem perguntar.
    async fn redes_publicas(&self, redes: &[Rede]) -> Vec<RedePublica> {
        let mut st = self.estado.lock().await;
        st.registrar_leitura(redes);
        redes
            .iter()
            .map(|rede| {
                let escolhida = st.escolhida(rede, rede);
                rede.publica(escolhida.confiavel, escolhida.liberada, escolhida.rede_id)
            })
            .collect()
    }

    /// Cria o convite do QR com a trava na mão: depois de Desligar não nasce convite novo.
    async fn criar_convite_qr(&self) -> Result<(String, ConviteCriado), String> {
        let st = self.estado.lock().await;
        let url_base = st
            .url_wifi_ativa()
            .ok_or("Ligue o Wi-Fi para parear pelo QR. Pelo cabo, use Conectar.")?;
        let (convite, pedido_cancelado) = self
            .acesso
            .criar_convite()
            .map_err(|erro| format!("Não foi possível criar o convite de pareamento: {erro}"))?;
        if let Some(pedido_id) = pedido_cancelado {
            let _ = self
                .emissor
                .try_send(EventoPainel::PedidoPareamentoEncerrado { pedido_id });
        }
        Ok((url_base, convite))
    }

    async fn cancelar_convite(&self) {
        let _st = self.estado.lock().await;
        self.cancelar_convite_qr();
    }

    async fn resumo(&self) -> (ResumoEstadoWifi, usize) {
        let st = self.estado.lock().await;
        (st.resumo(), st.celulares_conectados())
    }
}

/// Tarefa de fundo que confere a rede enquanto o usuário quer o Wi-Fi ligado.
///
/// O intervalo conta do fim de cada volta: uma leitura lenta não encosta na seguinte.
fn vigiar_wifi(wifi: Arc<GerenciadorWifi>, intervalo: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(intervalo).await;
            wifi.avaliar_sistema().await;
        }
    })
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
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    local: Mutex<Result<ServidorAtivo, String>>,
    sessoes_local: Option<ControleSessoesServidor>,
    wifi: Arc<GerenciadorWifi>,
    usb_rastreador: Arc<StdMutex<RastreadorUsb>>,
    usb_alterado: Arc<watch::Sender<u64>>,
    _falhas_teclado_tx_padrao: Option<watch::Sender<EstadoFalhaTeclado>>,
    falhas_teclado_rx: watch::Receiver<EstadoFalhaTeclado>,
    monitor_sessoes_local: Option<JoinHandle<()>>,
    monitor_wifi: Option<JoinHandle<()>>,
    monitor_convite: JoinHandle<()>,
}

impl Drop for Controle {
    fn drop(&mut self) {
        if let Some(tarefa) = self.monitor_sessoes_local.take() {
            tarefa.abort();
        }
        if let Some(tarefa) = self.monitor_wifi.take() {
            tarefa.abort();
        }
        self.monitor_convite.abort();
    }
}

impl Controle {
    /// Sobe só o servidor local. O Wi-Fi espera o usuário pedir, mesmo em rede confiável.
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
        let confiaveis = match caminho_redes_confiaveis_padrao() {
            Ok(caminho) => ArmazenamentoRedesConfiaveis::carregar(caminho),
            Err(_) => {
                decklume_core::registrar_aviso_wifi(
                    "pasta de configuração indisponível; nenhuma rede confiável carregada",
                );
                ArmazenamentoRedesConfiaveis::vazio_em_memoria()
            }
        };
        let injetor = Arc::new(InjetorSistema::novo());
        let falhas_teclado_rx = injetor.assinar_falhas();
        let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorSistema::com_injetor(injetor));
        let mut controle = Self::iniciar_interno(
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            confiaveis,
            LeitorRedes::do_sistema(),
            None,
            falhas_teclado_rx,
        )
        .await;

        controle.monitor_wifi = Some(vigiar_wifi(
            Arc::clone(&controle.wifi),
            INTERVALO_MONITOR_WIFI,
        ));

        Ok(controle)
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
        let confiaveis =
            ArmazenamentoRedesConfiaveis::carregar(painel_dir.join("redes-confiaveis.json"));
        let (tx, rx) = watch::channel(EstadoFalhaTeclado::default());
        Self::iniciar_interno(
            painel_dir,
            porta,
            emissor,
            acesso,
            layout,
            executor,
            confiaveis,
            LeitorRedes::do_sistema(),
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
        confiaveis: ArmazenamentoRedesConfiaveis,
        leitor: LeitorRedes,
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
        let wifi = Arc::new(GerenciadorWifi::novo(
            painel_dir,
            porta,
            emissor,
            Arc::clone(&acesso),
            Arc::clone(&layout),
            Arc::clone(&executor),
            confiaveis,
            leitor,
        ));
        let mut convite_invalidado = acesso.assinar_convite_qr_invalidado();
        let wifi_convite = Arc::clone(&wifi);
        let monitor_convite = tokio::spawn(async move {
            while convite_invalidado.changed().await.is_ok() {
                wifi_convite.registrar_convite_invalidado().await;
            }
        });
        Self {
            acesso,
            layout,
            executor,
            local: Mutex::new(local),
            sessoes_local,
            wifi,
            usb_rastreador,
            usb_alterado,
            _falhas_teclado_tx_padrao: falhas_teclado_tx_padrao,
            falhas_teclado_rx,
            monitor_sessoes_local,
            monitor_wifi: None,
            monitor_convite,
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
        let (resumo_wifi, celulares_wifi) = self.wifi.resumo().await;
        let ultimo_motivo_falha_teclado = self
            .falhas_teclado_rx
            .borrow()
            .motivo
            .map(|m| m.como_str().to_owned());
        Estado {
            local_ativo,
            erro_local,
            url_wifi: resumo_wifi.url_wifi,
            situacao_wifi: resumo_wifi.situacao,
            rede_wifi: resumo_wifi.rede,
            erro_wifi: resumo_wifi.erro_wifi,
            versao_convite: resumo_wifi.versao_convite,
            celulares_wifi,
            eh_wayland: decklume_core::sessao_wayland(),
            ultimo_motivo_falha_teclado,
        }
    }

    /// Assina notificações de mudança de situação, rede, erro ou celulares do Wi-Fi.
    pub fn assinar_wifi_alterado(&self) -> watch::Receiver<u64> {
        self.wifi.alterado.subscribe()
    }

    /// Avalia o estado do Wi-Fi com um snapshot explícito de redes (usado em testes).
    #[cfg(test)]
    pub async fn avaliar_wifi_com_redes(&self, redes: &[Rede]) {
        let geracao = self.wifi.estado.lock().await.geracao;
        self.wifi
            .aplicar_avaliacao(geracao, Ok(redes.to_vec()))
            .await;
    }

    /// Pede o Wi-Fi com um snapshot explícito de redes (usado em testes).
    #[cfg(test)]
    pub async fn pedir_wifi_com_redes(&self, redes: &[Rede]) {
        let geracao = self.wifi.registrar_pedido().await;
        self.wifi
            .aplicar_avaliacao(geracao, Ok(redes.to_vec()))
            .await;
    }

    /// O usuário escolheu conectar pelo Wi-Fi.
    pub async fn pedir_wifi(&self) {
        self.wifi.pedir().await;
    }

    /// Invalida o convite do QR que saiu da tela.
    pub async fn cancelar_convite(&self) {
        self.wifi.cancelar_convite().await;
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
    pub async fn ligar_wifi(
        &self,
        ip: Ipv4Addr,
        intencao: IntencaoLigar,
        rede_id: u64,
        redes: &[Rede],
    ) -> Result<ResultadoLigarWifi, String> {
        self.wifi.ligar(ip, intencao, rede_id, redes).await
    }

    /// Lê as redes atuais do sistema, com prazo e uma leitura por vez.
    pub async fn ler_redes(&self) -> Result<Vec<Rede>, String> {
        self.wifi.leitor.ler().await
    }

    /// Projeta as redes atuais para a janela, sem o MAC do gateway.
    pub async fn redes_publicas(&self, redes: &[Rede]) -> Vec<RedePublica> {
        self.wifi.redes_publicas(redes).await
    }

    /// Remove a confiança da rede atual (quando houver) e desliga o servidor Wi-Fi.
    pub async fn esquecer_rede_atual(&self) -> Result<(), String> {
        self.wifi.esquecer_rede_atual().await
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
        self.wifi.desligar().await;
    }

    /// Gera um novo convite de pareamento usando exclusivamente o endereço do Wi-Fi ativo.
    pub async fn criar_convite(&self) -> Result<ConviteResposta, String> {
        let (url_base, convite) = self.wifi.criar_convite_qr().await?;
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

/// JSON exatamente como o Tauri entrega à janela, para conferir o que ela recebe.
#[cfg(test)]
pub(crate) fn json_para_janela(valor: impl tauri::ipc::IpcResponse) -> String {
    match valor.body().expect("resposta serializável") {
        tauri::ipc::InvokeResponseBody::Json(json) => json,
        tauri::ipc::InvokeResponseBody::Raw(_) => panic!("esperava JSON"),
    }
}

#[cfg(test)]
mod tests {
    use super::IntencaoLigar::{Confiar, Ligar, SoDestaVez};
    use super::*;
    use decklume_core::MacGateway;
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

    /// Clica como a janela: usa o identificador da rede que ela acabou de receber.
    async fn clicar(
        controle: &Controle,
        ip: Ipv4Addr,
        intencao: IntencaoLigar,
        redes: &[Rede],
    ) -> Result<ResultadoLigarWifi, String> {
        let publicas = controle.redes_publicas(redes).await;
        let rede_id = publicas.iter().find(|rede| rede.ip == ip).unwrap().rede_id;
        controle.ligar_wifi(ip, intencao, rede_id, redes).await
    }

    fn rede_teste(
        nome: &str,
        ip: Ipv4Addr,
        sub_rede: &str,
        tipo: TipoRede,
        gateway_ip: Option<Ipv4Addr>,
        mac: Option<[u8; 6]>,
    ) -> Rede {
        let identidade = gateway_ip
            .and(mac)
            .and_then(MacGateway::de_bytes)
            .and_then(|m| IdentidadeRede::nova(m, sub_rede));
        Rede {
            nome: nome.into(),
            ip,
            sub_rede: sub_rede.into(),
            tipo,
            gateway_ip,
            identidade,
        }
    }

    #[tokio::test]
    async fn wifi_comeca_desligado_e_recusa_ip_fora_da_lista() {
        let (_dir, controle, _rx) = controle().await;
        let estado = controle.estado().await;
        assert!(estado.local_ativo);
        assert!(estado.url_wifi.is_none());
        assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);

        let rede = rede_teste(
            "wlan0",
            Ipv4Addr::new(192, 168, 0, 5),
            "192.168.0.0/24",
            TipoRede::Wifi,
            Some(Ipv4Addr::new(192, 168, 0, 1)),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]),
        );
        for ip in [Ipv4Addr::UNSPECIFIED, Ipv4Addr::new(192, 168, 0, 6)] {
            assert!(
                controle
                    .ligar_wifi(ip, SoDestaVez, 1, std::slice::from_ref(&rede))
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
        let redes = [rede_teste(
            "teste",
            ip,
            "127.0.0.0/8",
            TipoRede::Wifi,
            Some(Ipv4Addr::new(127, 0, 0, 1)),
            None,
        )];
        clicar(&controle, ip, SoDestaVez, &redes).await.unwrap();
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
        assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);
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
            let redes = [rede_teste(
                "teste",
                ip,
                "127.0.0.0/8",
                TipoRede::Wifi,
                Some(Ipv4Addr::new(127, 0, 0, 1)),
                None,
            )];
            clicar(&controle, ip, SoDestaVez, &redes).await.unwrap();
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
            ArmazenamentoRedesConfiaveis::vazio_em_memoria(),
            LeitorRedes::do_sistema(),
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
        clicar(
            &controle,
            ip_wifi,
            SoDestaVez,
            &[rede_teste(
                "teste",
                ip_wifi,
                "127.0.0.0/8",
                TipoRede::Wifi,
                Some(Ipv4Addr::new(127, 0, 0, 1)),
                None,
            )],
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

    const MAC_CASA: [u8; 6] = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01];
    const MAC_OUTRO: [u8; 6] = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x02];

    fn wifi_casa(ip_final: u8, sub: u8, gateway_final: u8, mac: Option<[u8; 6]>) -> Rede {
        rede_teste(
            "wlo1",
            Ipv4Addr::new(192, 168, sub, ip_final),
            &format!("192.168.{sub}.0/24"),
            TipoRede::Wifi,
            Some(Ipv4Addr::new(192, 168, sub, gateway_final)),
            mac,
        )
    }

    fn confiar_em(rede: &Rede) -> HashSet<IdentidadeRede> {
        [rede.identidade.clone().unwrap()].into()
    }

    #[test]
    fn decisao_sem_servidor_so_liga_com_mac_e_sub_rede_confiaveis() {
        let casa = wifi_casa(15, 1, 1, Some(MAC_CASA));
        let confiaveis = confiar_em(&casa);
        let decidir = |rede: &Rede, confiaveis: &HashSet<IdentidadeRede>| {
            decidir_wifi(None, None, None, std::slice::from_ref(rede), confiaveis)
        };

        assert_eq!(
            decidir(&casa, &confiaveis),
            DecisaoWifi::Ligar(casa.clone())
        );
        assert_eq!(
            decidir(&casa, &HashSet::new()),
            DecisaoWifi::Perguntar(casa.clone())
        );
        for diferente in [
            wifi_casa(15, 1, 1, Some(MAC_OUTRO)),
            wifi_casa(15, 2, 1, Some(MAC_CASA)),
            wifi_casa(15, 1, 1, None),
        ] {
            assert_eq!(
                decidir(&diferente, &confiaveis),
                DecisaoWifi::Perguntar(diferente.clone())
            );
        }
        assert_eq!(
            decidir_wifi(None, None, None, &[], &confiaveis),
            DecisaoWifi::SemRede
        );
    }

    /// Tabela completa da regra: o que a rede guardada (A) permite para cada leitura atual.
    #[test]
    fn tabela_de_ligar_so_desta_vez_e_confiar_por_mac() {
        use Autorizacao::{LigarELembrar, Perguntar};

        let com_a = wifi_casa(15, 1, 1, Some(MAC_CASA));
        let com_b = wifi_casa(15, 1, 1, Some(MAC_OUTRO));
        let sem = wifi_casa(15, 1, 1, None);
        let lembrar = |rede: &Rede| LigarELembrar(rede.identidade.clone().unwrap());
        let liga = Autorizacao::Ligar;

        // (caso, rede guardada, rede atual, ligar, só desta vez, confiar)
        let tabela = [
            ("mesmo MAC", &com_a, &com_a, &liga, &liga, lembrar(&com_a)),
            (
                "outro MAC",
                &com_a,
                &com_b,
                &Perguntar,
                &Perguntar,
                Perguntar,
            ),
            ("MAC some", &com_a, &sem, &Perguntar, &Perguntar, Perguntar),
            (
                "MAC aparece",
                &sem,
                &com_a,
                &Perguntar,
                &Perguntar,
                Perguntar,
            ),
            (
                "sem MAC nas duas",
                &sem,
                &sem,
                &Perguntar,
                &liga,
                liga.clone(),
            ),
        ];
        for (caso, guardada, atual, ligar, so_desta_vez, confiar) in tabela {
            let vazio = HashSet::new();
            let confiaveis: HashSet<_> = guardada.identidade.clone().into_iter().collect();
            // Guardada só como liberada, só como confiável e como as duas.
            for (liberada, confiaveis) in [
                (Some(guardada), &vazio),
                (None, &confiaveis),
                (Some(guardada), &confiaveis),
            ] {
                let clicar = |intencao| {
                    autorizar_clique(intencao, atual, Some(guardada), liberada, confiaveis)
                };
                assert_eq!(clicar(Ligar), *ligar, "ligar: {caso}");
                assert_eq!(clicar(SoDestaVez), *so_desta_vez, "só desta vez: {caso}");
                assert_eq!(clicar(Confiar), confiar, "confiar: {caso}");

                // A tarefa de fundo segue a mesma regra do "ligar".
                let esperada = if *ligar == liga {
                    DecisaoWifi::Ligar(atual.clone())
                } else {
                    DecisaoWifi::Perguntar(atual.clone())
                };
                let redes = std::slice::from_ref(atual);
                let decisao = decidir_wifi(None, liberada, None, redes, confiaveis);
                assert_eq!(decisao, esperada, "fundo: {caso}");
            }
        }

        // Nem liberada nem confiável; e identificador vencido.
        let vazio = HashSet::new();
        assert_eq!(
            autorizar_clique(Ligar, &com_a, Some(&com_a), None, &vazio),
            Perguntar
        );
        for intencao in [SoDestaVez, Confiar] {
            assert_eq!(
                autorizar_clique(intencao, &com_a, None, Some(&com_a), &confiar_em(&com_a)),
                Perguntar
            );
        }
    }

    #[test]
    fn decisao_com_servidor_mantem_a_mesma_rede_e_larga_quando_ela_muda() {
        let casa = wifi_casa(15, 1, 1, Some(MAC_CASA));
        let sem_mac = wifi_casa(15, 1, 1, None);
        let confiaveis = confiar_em(&casa);
        let decidir = |em_uso: &Rede, redes: &[Rede]| {
            decidir_wifi(Some(em_uso), None, None, redes, &confiaveis)
        };

        // Igual, com o MAC sumindo ou aparecendo, ou com outra rede melhor aparecendo.
        let outra = rede_teste(
            "aaa0",
            Ipv4Addr::new(10, 0, 1, 5),
            "10.0.1.0/24",
            TipoRede::Wifi,
            Some(Ipv4Addr::new(10, 0, 1, 1)),
            Some(MAC_OUTRO),
        );
        for (em_uso, redes) in [
            (&casa, vec![casa.clone()]),
            (&casa, vec![sem_mac.clone()]),
            (&sem_mac, vec![casa.clone()]),
            (&sem_mac, vec![sem_mac.clone()]),
            (&casa, vec![outra.clone(), casa.clone()]),
        ] {
            assert_eq!(decidir(em_uso, &redes), DecisaoWifi::Manter);
        }

        // MAC do gateway trocado: larga e pergunta.
        let mac_trocado = wifi_casa(15, 1, 1, Some(MAC_OUTRO));
        assert_eq!(
            decidir(&casa, std::slice::from_ref(&mac_trocado)),
            DecisaoWifi::Perguntar(mac_trocado)
        );
        // IP ou gateway trocados na rede confiável: larga e religa no endereço novo.
        for mudou in [
            wifi_casa(99, 1, 1, Some(MAC_CASA)),
            wifi_casa(15, 1, 254, Some(MAC_CASA)),
        ] {
            assert_eq!(
                decidir(&casa, std::slice::from_ref(&mudou)),
                DecisaoWifi::Ligar(mudou)
            );
        }
        // A tolerância não vale se IP ou gateway mudaram junto com o MAC ausente.
        let mudou_sem_mac = wifi_casa(99, 1, 1, None);
        assert_eq!(
            decidir(&casa, std::slice::from_ref(&mudou_sem_mac)),
            DecisaoWifi::Perguntar(mudou_sem_mac)
        );
        // Interface sumiu.
        assert_eq!(
            decidir(&casa, std::slice::from_ref(&outra)),
            DecisaoWifi::Perguntar(outra)
        );
        assert_eq!(decidir(&casa, &[]), DecisaoWifi::SemRede);
    }

    #[test]
    fn rede_perguntada_tem_prioridade_sobre_a_escolha_automatica() {
        let wifi = wifi_casa(15, 1, 1, Some(MAC_CASA));
        let cabo = |mac| {
            rede_teste(
                "enp1s0",
                Ipv4Addr::new(10, 0, 0, 7),
                "10.0.0.0/24",
                TipoRede::Cabo,
                Some(Ipv4Addr::new(10, 0, 0, 1)),
                mac,
            )
        };
        let perguntada = cabo(None);
        let so_wifi = confiar_em(&wifi);
        let decidir = |redes: &[Rede], confiaveis: &HashSet<IdentidadeRede>| {
            decidir_wifi(None, None, Some(&perguntada), redes, confiaveis)
        };

        // A outra rede é confiável e melhor, mas o usuário está respondendo sobre o cabo.
        let redes = [wifi.clone(), cabo(None)];
        assert_eq!(
            decidir(&redes, &so_wifi),
            DecisaoWifi::Perguntar(cabo(None))
        );
        // O MAC que faltava aparece: liga sozinho só se a rede for confiável.
        let com_mac = cabo(Some(MAC_OUTRO));
        let redes = [wifi.clone(), com_mac.clone()];
        assert_eq!(
            decidir(&redes, &so_wifi),
            DecisaoWifi::Perguntar(com_mac.clone())
        );
        assert_eq!(
            decidir(&redes, &confiar_em(&com_mac)),
            DecisaoWifi::Ligar(com_mac)
        );
        // Se ela sumiu, volta a escolha automática.
        assert_eq!(
            decidir(std::slice::from_ref(&wifi), &so_wifi),
            DecisaoWifi::Ligar(wifi)
        );
    }

    #[test]
    fn identificador_vence_com_qualquer_mudanca_e_a_lista_nao_cresce() {
        let com_a = wifi_casa(15, 1, 1, Some(MAC_CASA));
        let com_b = wifi_casa(15, 1, 1, Some(MAC_OUTRO));
        let sem = wifi_casa(15, 1, 1, None);
        let mut st = EstadoWifiInterno::novo(ArmazenamentoRedesConfiaveis::vazio_em_memoria());

        let mut usados = HashSet::new();
        for _ in 0..100 {
            for redes in [
                vec![com_a.clone()],
                vec![com_b.clone()],
                vec![sem.clone()],
                vec![],
                vec![sem.clone()],
            ] {
                st.registrar_leitura(&redes);
                assert_eq!(st.leitura.len(), redes.len());
                for rede in &redes {
                    let id = st.id_da_rede(rede);
                    assert!(usados.insert(id), "identificador reaproveitado");
                    // Leitura idêntica mantém o identificador.
                    st.registrar_leitura(&redes);
                    assert_eq!(st.id_da_rede(rede), id);
                }
            }
        }
        // Rede fora da última leitura não tem identificador válido.
        assert_eq!(st.id_da_rede(&com_a), 0);
        assert!(!usados.contains(&0));
    }

    // 127.0.0.2 faz o papel da rede local; no macOS ele não existe por padrão.
    #[cfg(not(target_os = "macos"))]
    mod wifi_ligado {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};

        const IP: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

        fn rede_loopback(mac: Option<[u8; 6]>) -> Rede {
            rede_teste(
                "wlo1",
                IP,
                "127.0.0.0/8",
                TipoRede::Wifi,
                Some(Ipv4Addr::new(127, 0, 0, 1)),
                mac,
            )
        }

        async fn controle_em(dir: &TempDir, porta: u16) -> Controle {
            controle_com_leitor(dir, porta, LeitorRedes::do_sistema()).await
        }

        async fn controle_com_leitor(dir: &TempDir, porta: u16, leitor: LeitorRedes) -> Controle {
            let (tx, _rx) = mpsc::channel(8);
            let (falhas_tx, falhas_rx) = watch::channel(EstadoFalhaTeclado::default());
            Controle::iniciar_interno(
                dir.path().to_path_buf(),
                porta,
                tx,
                Arc::new(ControleAcesso::novo(dir.path().join("aparelhos.json")).unwrap()),
                Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).unwrap()),
                Arc::new(ExecutorFalso::novo()),
                ArmazenamentoRedesConfiaveis::carregar(dir.path().join("redes-confiaveis.json")),
                leitor,
                Some(falhas_tx),
                falhas_rx,
            )
            .await
        }

        /// Leitor que sempre devolve `redes` e conta quantas vezes o sistema foi consultado.
        fn leitor_contado(redes: Vec<Rede>) -> (LeitorRedes, Arc<AtomicUsize>) {
            let leituras = Arc::new(AtomicUsize::new(0));
            let contador = Arc::clone(&leituras);
            let leitor = LeitorRedes::com_fonte(
                Arc::new(move || {
                    contador.fetch_add(1, Ordering::SeqCst);
                    redes.clone()
                }),
                Duration::from_secs(5),
            );
            (leitor, leituras)
        }

        async fn situacao(controle: &Controle) -> SituacaoWifi {
            controle.estado().await.situacao_wifi
        }

        fn porta_da_url(url: &str) -> u16 {
            url.rsplit(':').next().unwrap().parse().unwrap()
        }

        #[tokio::test]
        async fn confiar_reabrir_desligar_e_esquecer_sem_mac_na_janela() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);

            let sem_mac = |json: String| {
                let json = json.to_lowercase();
                assert!(!json.contains("aa:bb"), "{json}");
                assert!(!json.contains("170,187"), "{json}");
                assert!(!json.contains("mac"), "{json}");
            };

            // Rede nova pergunta.
            let controle = controle_em(&dir, 0).await;
            controle.pedir_wifi_com_redes(redes).await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
            assert!(estado.url_wifi.is_none());
            assert!(!estado.rede_wifi.as_ref().unwrap().liberada);
            sem_mac(json_para_janela(estado));

            // Confiar e ligar grava a rede.
            let resultado = clicar(&controle, IP, Confiar, redes).await.unwrap();
            assert!(resultado.lembrou_rede);
            assert_eq!(resultado.aviso, None);
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Ligado);
            assert!(estado.rede_wifi.as_ref().unwrap().confiavel);
            sem_mac(json_para_janela(estado));
            let publicas = controle.redes_publicas(redes).await;
            assert!(publicas[0].confiavel && publicas[0].liberada);
            sem_mac(json_para_janela(publicas));

            // Desligar vale até reabrir, e não apaga a confiança.
            controle.desligar_wifi().await;
            for _ in 0..3 {
                controle.avaliar_wifi_com_redes(redes).await;
            }
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);
            assert!(estado.url_wifi.is_none());
            assert!(estado.rede_wifi.unwrap().confiavel);
            drop(controle);

            // Ao reabrir, liga sem perguntar assim que o usuário pede.
            let controle = controle_em(&dir, 0).await;
            controle.pedir_wifi_com_redes(redes).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);

            // Esquecer remove a confiança e desliga; a tarefa de fundo não religa.
            controle.esquecer_rede_atual().await.unwrap();
            controle.avaliar_wifi_com_redes(redes).await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);
            assert!(estado.url_wifi.is_none());
            let rede = estado.rede_wifi.unwrap();
            assert!(!rede.confiavel && !rede.liberada);
            drop(controle);

            // E ao reabrir volta a perguntar.
            let controle = controle_em(&dir, 0).await;
            controle.pedir_wifi_com_redes(redes).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
        }

        #[tokio::test]
        async fn confiar_sem_mac_liga_so_desta_vez_e_avisa() {
            let dir = TempDir::new().unwrap();
            let rede = rede_loopback(None);
            let redes = std::slice::from_ref(&rede);
            let controle = controle_em(&dir, 0).await;

            let resultado = clicar(&controle, IP, Confiar, redes).await.unwrap();
            assert!(!resultado.lembrou_rede);
            assert!(resultado.aviso.is_some());
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            drop(controle);

            let controle = controle_em(&dir, 0).await;
            controle.pedir_wifi_com_redes(redes).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
        }

        #[tokio::test]
        async fn so_desta_vez_dura_enquanto_a_rede_nao_muda() {
            let dir = TempDir::new().unwrap();
            let rede = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&rede);
            let controle = controle_em(&dir, 0).await;

            let resultado = clicar(&controle, IP, SoDestaVez, redes).await.unwrap();
            assert!(!resultado.lembrou_rede);
            assert_eq!(resultado.aviso, None);

            // Desligar e ligar de novo na mesma rede não precisa perguntar outra vez.
            controle.desligar_wifi().await;
            controle.avaliar_wifi_com_redes(redes).await;
            let publica = controle.estado().await.rede_wifi.unwrap();
            assert!(!publica.confiavel && publica.liberada);
            clicar(&controle, IP, SoDestaVez, redes).await.unwrap();

            // Sumiu uma vez: ao voltar, pergunta de novo.
            controle.avaliar_wifi_com_redes(&[]).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::SemRede);
            controle.avaliar_wifi_com_redes(redes).await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
            assert!(!estado.rede_wifi.unwrap().liberada);
        }

        #[tokio::test]
        async fn troca_de_mac_fecha_a_porta_e_cancela_o_convite() {
            let dir = TempDir::new().unwrap();
            let controle = controle_em(&dir, 0).await;
            let mut avisos = controle.assinar_wifi_alterado();
            clicar(&controle, IP, Confiar, &[rede_loopback(Some(MAC_CASA))])
                .await
                .unwrap();
            assert!(avisos.has_changed().unwrap());
            avisos.borrow_and_update();

            let url = controle.estado().await.url_wifi.unwrap();
            let convite = controle.criar_convite().await.unwrap();

            // Sem mudança, nenhum evento sai.
            controle
                .avaliar_wifi_com_redes(&[rede_loopback(Some(MAC_CASA))])
                .await;
            assert!(!avisos.has_changed().unwrap());

            // MAC ausente por um instante não derruba o que já está ligado.
            let versao = controle.estado().await.versao_convite;
            controle
                .avaliar_wifi_com_redes(&[rede_loopback(None)])
                .await;
            assert_eq!(controle.estado().await.versao_convite, versao);
            assert_eq!(
                controle.estado().await.url_wifi.as_deref(),
                Some(url.as_str())
            );
            avisos.borrow_and_update();

            controle
                .avaliar_wifi_com_redes(&[rede_loopback(Some(MAC_OUTRO))])
                .await;
            assert!(avisos.has_changed().unwrap());
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
            assert!(controle.criar_convite().await.is_err());
            assert!(
                tokio::net::TcpStream::connect((IP, porta_da_url(&url)))
                    .await
                    .is_err()
            );
            // O código do convite antigo não serve mais nem pelo servidor local.
            assert!(matches!(
                controle.acesso.iniciar_pareamento(
                    decklume_core::TentativaPareamento::Codigo(convite.codigo),
                    "Celular".into(),
                    std::time::Instant::now(),
                ),
                decklume_core::ResultadoInicioPareamento::Invalido
            ));
        }

        #[tokio::test]
        async fn porta_ocupada_vira_erro_e_a_volta_seguinte_tenta_de_novo() {
            for intencao in [Confiar, SoDestaVez] {
                let dir = TempDir::new().unwrap();
                let ocupada = std::net::TcpListener::bind((IP, 0)).unwrap();
                let porta = ocupada.local_addr().unwrap().port();
                let rede = rede_loopback(Some(MAC_CASA));
                let redes = std::slice::from_ref(&rede);
                let controle = controle_em(&dir, porta).await;

                assert!(clicar(&controle, IP, intencao, redes).await.is_err());
                let mut avisos = controle.assinar_wifi_alterado();
                for _ in 0..3 {
                    controle.avaliar_wifi_com_redes(redes).await;
                }
                let estado = controle.estado().await;
                assert_eq!(estado.situacao_wifi, SituacaoWifi::Erro);
                assert!(estado.erro_wifi.unwrap().contains("já está em uso"));
                assert!(!avisos.has_changed().unwrap());

                drop(ocupada);
                controle.avaliar_wifi_com_redes(redes).await;
                let estado = controle.estado().await;
                assert_eq!(estado.situacao_wifi, SituacaoWifi::Ligado);
                assert_eq!(estado.erro_wifi, None);
                assert!(avisos.has_changed().unwrap());
                avisos.borrow_and_update();
            }
        }

        #[tokio::test]
        async fn avaliacao_antiga_nao_desfaz_o_clique_do_usuario() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, redes).await.unwrap();

            // A volta de fundo listou as redes antes do clique e só terminou depois dele.
            let geracao = controle.wifi.estado.lock().await.geracao;
            controle.desligar_wifi().await;
            controle
                .wifi
                .aplicar_avaliacao(geracao, Ok(vec![casa.clone()]))
                .await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Desligado);

            // Lista vazia antiga também não derruba o que o usuário acabou de ligar.
            let geracao = controle.wifi.estado.lock().await.geracao;
            clicar(&controle, IP, SoDestaVez, redes).await.unwrap();
            controle.wifi.aplicar_avaliacao(geracao, Ok(vec![])).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
        }

        async fn falhar_leitura(controle: &Controle) -> SituacaoWifi {
            let geracao = controle.wifi.estado.lock().await.geracao;
            controle
                .wifi
                .aplicar_avaliacao(geracao, Err("falhou".into()))
                .await;
            situacao(controle).await
        }

        async fn porta_fechada(url: &str) -> bool {
            tokio::net::TcpStream::connect((IP, porta_da_url(url)))
                .await
                .is_err()
        }

        #[tokio::test]
        async fn terceira_falha_seguida_ao_ler_redes_desliga_e_leitura_boa_religa() {
            for intencao in [Confiar, SoDestaVez] {
                let dir = TempDir::new().unwrap();
                let casa = rede_loopback(Some(MAC_CASA));
                let redes = std::slice::from_ref(&casa);
                let controle = controle_em(&dir, 0).await;
                clicar(&controle, IP, intencao, redes).await.unwrap();
                let url = controle.estado().await.url_wifi.unwrap();
                let convite = controle.criar_convite().await.unwrap();

                // Duas falhas mantêm, e uma leitura boa zera a contagem.
                for _ in 0..2 {
                    assert_eq!(falhar_leitura(&controle).await, SituacaoWifi::Ligado);
                }
                controle.avaliar_wifi_com_redes(redes).await;
                for _ in 0..2 {
                    assert_eq!(falhar_leitura(&controle).await, SituacaoWifi::Ligado);
                }
                assert!(!porta_fechada(&url).await);

                let mut avisos = controle.assinar_wifi_alterado();
                assert_eq!(falhar_leitura(&controle).await, SituacaoWifi::Erro);
                let estado = controle.estado().await;
                assert_eq!(
                    estado.erro_wifi.as_deref(),
                    Some(MENSAGEM_REDE_NAO_CONFERIDA)
                );
                assert!(estado.url_wifi.is_none());
                assert!(porta_fechada(&url).await);
                assert!(matches!(
                    controle.acesso.iniciar_pareamento(
                        decklume_core::TentativaPareamento::Codigo(convite.codigo),
                        "Celular".into(),
                        std::time::Instant::now(),
                    ),
                    decklume_core::ResultadoInicioPareamento::Invalido
                ));

                // Continuar falhando não muda nada nem gera outro evento para a janela.
                avisos.borrow_and_update();
                assert_eq!(falhar_leitura(&controle).await, SituacaoWifi::Erro);
                assert!(!avisos.has_changed().unwrap());

                controle.avaliar_wifi_com_redes(redes).await;
                assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            }
        }

        #[tokio::test]
        async fn falhas_de_leitura_nao_desfazem_o_desligar() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, redes).await.unwrap();
            controle.desligar_wifi().await;
            for _ in 0..4 {
                assert_eq!(falhar_leitura(&controle).await, SituacaoWifi::Desligado);
            }
            controle.avaliar_wifi_com_redes(redes).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Desligado);
        }

        #[tokio::test]
        async fn leitura_travada_desliga_na_terceira_volta() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let (_soltar, espera) = std::sync::mpsc::channel::<()>();
            let espera = StdMutex::new(espera);
            let leitor = LeitorRedes::com_fonte(
                Arc::new(move || {
                    let _ = espera.lock().unwrap().recv();
                    Vec::new()
                }),
                Duration::ZERO,
            );
            let controle = controle_com_leitor(&dir, 0, leitor).await;
            clicar(&controle, IP, Confiar, &[casa]).await.unwrap();

            // Cliques que esbarram na leitura travada recebem erro, mas não contam como falha.
            for _ in 0..5 {
                assert!(controle.ler_redes().await.is_err());
            }
            for esperada in [
                SituacaoWifi::Ligado,
                SituacaoWifi::Ligado,
                SituacaoWifi::Erro,
            ] {
                controle.wifi.avaliar_sistema().await;
                assert_eq!(situacao(&controle).await, esperada);
            }
        }

        #[tokio::test]
        async fn clique_em_rede_trocada_nao_abre_porta_e_pergunta_de_novo() {
            for intencao in [Ligar, SoDestaVez, Confiar] {
                let dir = TempDir::new().unwrap();
                let casa = rede_loopback(Some(MAC_CASA));
                let trocada = rede_loopback(Some(MAC_OUTRO));
                let controle = controle_em(&dir, 0).await;
                clicar(&controle, IP, Confiar, std::slice::from_ref(&casa))
                    .await
                    .unwrap();
                controle.desligar_wifi().await;
                let mostrada = controle.estado().await.rede_wifi.unwrap();
                assert!(mostrada.liberada);

                // Mesmo IP, outro roteador; a janela ainda mostra a rede antiga.
                let redes = std::slice::from_ref(&trocada);
                let resultado = controle
                    .ligar_wifi(IP, intencao, mostrada.rede_id, redes)
                    .await
                    .unwrap();
                let pergunta = resultado.pergunta.expect("deveria perguntar de novo");
                assert!(!resultado.lembrou_rede);
                assert_eq!(resultado.aviso.is_some(), intencao != Ligar);
                assert!(!pergunta.confiavel && !pergunta.liberada);
                assert_ne!(pergunta.rede_id, mostrada.rede_id);

                // A tarefa de fundo mantém a pergunta e continua sem abrir nada.
                for _ in 0..2 {
                    let estado = controle.estado().await;
                    assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
                    assert!(estado.url_wifi.is_none());
                    assert_eq!(estado.rede_wifi, Some(pergunta.clone()));
                    controle.avaliar_wifi_com_redes(redes).await;
                }

                // Respondendo pela rede certa, liga.
                let resultado = controle
                    .ligar_wifi(IP, SoDestaVez, pergunta.rede_id, redes)
                    .await
                    .unwrap();
                assert_eq!(resultado.pergunta, None);
                assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            }
        }

        #[tokio::test]
        async fn recusa_de_outra_rede_nao_derruba_a_que_esta_ligada() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let outra = rede_teste(
                "enp1s0",
                Ipv4Addr::new(127, 0, 0, 3),
                "127.0.0.0/8",
                TipoRede::Cabo,
                Some(Ipv4Addr::new(127, 0, 0, 1)),
                Some(MAC_OUTRO),
            );
            let redes = [casa, outra.clone()];
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, SoDestaVez, &redes).await.unwrap();
            let antes = controle.estado().await;

            let resultado = clicar(&controle, outra.ip, Ligar, &redes).await.unwrap();
            assert_eq!(resultado.pergunta.unwrap().ip, outra.ip);
            let depois = controle.estado().await;
            assert_eq!(depois.situacao_wifi, SituacaoWifi::Ligado);
            assert_eq!(depois.url_wifi, antes.url_wifi);
            assert_eq!(depois.versao_convite, antes.versao_convite);
        }

        #[tokio::test]
        async fn confiar_nunca_grava_o_mac_de_outra_leitura() {
            for sem_rede_no_meio in [false, true] {
                let dir = TempDir::new().unwrap();
                let cafe = rede_loopback(Some(MAC_OUTRO));
                let casa_sem_mac = [rede_loopback(None)];
                let controle = controle_em(&dir, 0).await;

                // O café pergunta e ninguém responde; em casa, o endereço é igual e falta o MAC.
                controle
                    .pedir_wifi_com_redes(std::slice::from_ref(&cafe))
                    .await;
                let do_cafe = controle.estado().await.rede_wifi.unwrap().rede_id;
                if sem_rede_no_meio {
                    controle.avaliar_wifi_com_redes(&[]).await;
                }
                let resultado = controle
                    .ligar_wifi(IP, Confiar, do_cafe, &casa_sem_mac)
                    .await
                    .unwrap();
                let pergunta = resultado.pergunta.expect("identificador do café venceu");
                assert!(controle.estado().await.url_wifi.is_none());

                // Respondendo pela rede certa, liga só desta vez, avisa e não grava nada.
                let resultado = controle
                    .ligar_wifi(IP, Confiar, pergunta.rede_id, &casa_sem_mac)
                    .await
                    .unwrap();
                assert_eq!(resultado.pergunta, None);
                assert!(!resultado.lembrou_rede && resultado.aviso.is_some());
                assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
                assert!(!dir.path().join("redes-confiaveis.json").exists());
                drop(controle);

                let controle = controle_em(&dir, 0).await;
                controle.pedir_wifi_com_redes(&[cafe]).await;
                assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
            }
        }

        #[tokio::test]
        async fn mac_que_aparece_ou_some_depois_da_pergunta_exige_nova_resposta() {
            let sem_mac = rede_loopback(None);
            let com_mac = rede_loopback(Some(MAC_CASA));
            for (vista, atual) in [(&sem_mac, &com_mac), (&com_mac, &sem_mac)] {
                for intencao in [SoDestaVez, Confiar] {
                    let dir = TempDir::new().unwrap();
                    let controle = controle_em(&dir, 0).await;
                    controle
                        .pedir_wifi_com_redes(std::slice::from_ref(vista))
                        .await;
                    let antigo = controle.estado().await.rede_wifi.unwrap().rede_id;
                    let resultado = controle
                        .ligar_wifi(IP, intencao, antigo, std::slice::from_ref(atual))
                        .await
                        .unwrap();
                    assert_ne!(resultado.pergunta.unwrap().rede_id, antigo);
                    let estado = controle.estado().await;
                    assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
                    assert!(estado.url_wifi.is_none());
                    assert!(!dir.path().join("redes-confiaveis.json").exists());
                }
            }
        }

        #[tokio::test]
        async fn so_desta_vez_sem_mac_vale_so_com_o_servidor_ligado() {
            let dir = TempDir::new().unwrap();
            let sem_mac = [rede_loopback(None)];
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, SoDestaVez, &sem_mac).await.unwrap();
            controle.avaliar_wifi_com_redes(&sem_mac).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);

            // Desligou: ligar de novo pergunta.
            controle.desligar_wifi().await;
            assert!(!controle.estado().await.rede_wifi.unwrap().liberada);
            let resultado = clicar(&controle, IP, Ligar, &sem_mac).await.unwrap();
            assert!(resultado.pergunta.is_some());

            // Caiu: também pergunta, em vez de religar.
            clicar(&controle, IP, SoDestaVez, &sem_mac).await.unwrap();
            {
                let st = controle.wifi.estado.lock().await;
                st.servidor.as_ref().unwrap().tarefa.abort();
            }
            while controle.estado().await.url_wifi.is_some() {
                tokio::task::yield_now().await;
            }
            controle.avaliar_wifi_com_redes(&sem_mac).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
        }

        #[tokio::test]
        async fn mac_que_faltava_em_rede_confiavel_liga_sozinho_depois_do_clique() {
            let dir = TempDir::new().unwrap();
            let casa = [rede_loopback(Some(MAC_CASA))];
            let sem_mac = [rede_loopback(None)];
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, &casa).await.unwrap();
            controle.desligar_wifi().await;

            // Sem clique, o MAC sumir e voltar não desfaz o Desligar.
            controle.avaliar_wifi_com_redes(&sem_mac).await;
            controle.avaliar_wifi_com_redes(&casa).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Desligado);

            let resultado = clicar(&controle, IP, Ligar, &sem_mac).await.unwrap();
            assert!(resultado.pergunta.is_some());
            controle.avaliar_wifi_com_redes(&sem_mac).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
            controle.avaliar_wifi_com_redes(&casa).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
        }

        #[tokio::test]
        async fn rede_perguntada_no_clique_segura_a_escolha_automatica() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let cabo = rede_teste(
                "enp1s0",
                Ipv4Addr::new(127, 0, 0, 3),
                "127.0.0.0/8",
                TipoRede::Cabo,
                Some(Ipv4Addr::new(127, 0, 0, 1)),
                None,
            );
            let redes = [casa, cabo.clone()];
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, &redes).await.unwrap();
            controle.desligar_wifi().await;

            // Pediu o cabo: a rede confiável, que seria a automática, não liga no lugar dele.
            let resultado = clicar(&controle, cabo.ip, Ligar, &redes).await.unwrap();
            assert!(resultado.pergunta.is_some());
            controle.avaliar_wifi_com_redes(&redes).await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
            assert_eq!(estado.rede_wifi.unwrap().ip, cabo.ip);

            // Cancelar volta para desligado e nada liga sozinho.
            controle.desligar_wifi().await;
            controle.avaliar_wifi_com_redes(&redes).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Desligado);
        }

        #[tokio::test]
        async fn mac_visto_com_o_servidor_ligado_passa_a_ser_vigiado() {
            let dir = TempDir::new().unwrap();
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, SoDestaVez, &[rede_loopback(None)])
                .await
                .unwrap();
            for mac in [Some(MAC_CASA), None] {
                controle.avaliar_wifi_com_redes(&[rede_loopback(mac)]).await;
                assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            }
            controle
                .avaliar_wifi_com_redes(&[rede_loopback(Some(MAC_OUTRO))])
                .await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
        }

        #[tokio::test]
        async fn confiar_e_esquecer_na_mesma_sessao_tira_a_liberacao() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, redes).await.unwrap();
            controle.esquecer_rede_atual().await.unwrap();

            let rede = controle.estado().await.rede_wifi.unwrap();
            assert!(!rede.confiavel && !rede.liberada);
            let resultado = clicar(&controle, IP, Ligar, redes).await.unwrap();
            assert!(resultado.pergunta.is_some());
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Perguntar);
            assert!(estado.url_wifi.is_none());
        }

        #[tokio::test]
        async fn janela_e_avisada_quando_o_convite_morre_sem_mudar_a_situacao() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);
            // Porta fixa, para o endereço também ser o mesmo depois de reiniciar.
            let porta = {
                let livre = std::net::TcpListener::bind((IP, 0)).unwrap();
                livre.local_addr().unwrap().port()
            };
            let controle = controle_em(&dir, porta).await;
            clicar(&controle, IP, Confiar, redes).await.unwrap();
            let mut avisos = controle.assinar_wifi_alterado();
            let inicial = controle.estado().await;

            // Servidor reiniciado pelo clique.
            clicar(&controle, IP, Ligar, redes).await.unwrap();
            assert!(avisos.has_changed().unwrap());
            avisos.borrow_and_update();
            let religado = controle.estado().await;
            assert_eq!(religado.url_wifi, inicial.url_wifi);
            assert_eq!(religado.situacao_wifi, inicial.situacao_wifi);
            assert_ne!(religado.versao_convite, inicial.versao_convite);

            // Servidor que caiu e foi religado pela tarefa de fundo.
            {
                let st = controle.wifi.estado.lock().await;
                st.servidor.as_ref().unwrap().tarefa.abort();
            }
            tokio::time::timeout(Duration::from_secs(2), async {
                while controle.estado().await.url_wifi.is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            controle.avaliar_wifi_com_redes(redes).await;
            assert!(avisos.has_changed().unwrap());
            avisos.borrow_and_update();
            let retomado = controle.estado().await;
            assert_eq!(retomado.url_wifi, inicial.url_wifi);
            assert_ne!(retomado.versao_convite, religado.versao_convite);

            // Convite invalidado por excesso de códigos errados.
            controle.criar_convite().await.unwrap();
            for _ in 0..decklume_core::MAX_TENTATIVAS_ERRADAS_CONVITE {
                controle.acesso.iniciar_pareamento(
                    decklume_core::TentativaPareamento::Codigo("0000-0000-0000".into()),
                    "Celular".into(),
                    std::time::Instant::now(),
                );
            }
            tokio::time::timeout(Duration::from_secs(2), avisos.changed())
                .await
                .expect("a janela deveria ser avisada")
                .unwrap();
            let ultimo = controle.estado().await;
            assert_eq!(ultimo.situacao_wifi, SituacaoWifi::Ligado);
            assert_ne!(ultimo.versao_convite, retomado.versao_convite);
        }

        fn convite_vale(controle: &Controle, codigo: &str) -> bool {
            !matches!(
                controle.acesso.iniciar_pareamento(
                    decklume_core::TentativaPareamento::Codigo(codigo.into()),
                    "Celular".into(),
                    std::time::Instant::now(),
                ),
                decklume_core::ResultadoInicioPareamento::Invalido
            )
        }

        #[tokio::test]
        async fn abrir_em_rede_confiavel_nao_le_redes_nem_liga_ate_o_usuario_pedir() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            {
                let controle = controle_em(&dir, 0).await;
                clicar(&controle, IP, Confiar, std::slice::from_ref(&casa))
                    .await
                    .unwrap();
            }

            let (leitor, leituras) = leitor_contado(vec![casa]);
            let mut controle = controle_com_leitor(&dir, 0, leitor).await;
            controle.monitor_wifi = Some(vigiar_wifi(
                Arc::clone(&controle.wifi),
                Duration::from_millis(1),
            ));
            let nada_aberto = async |controle: &Controle| {
                let estado = controle.estado().await;
                assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);
                assert!(estado.url_wifi.is_none());
                assert!(controle.criar_convite().await.is_err());
            };
            tokio::time::sleep(Duration::from_millis(50)).await;
            nada_aberto(&controle).await;
            assert_eq!(leituras.load(Ordering::SeqCst), 0);

            // Um clique liga, porque a rede é confiável.
            controle.pedir_wifi().await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            assert!(controle.criar_convite().await.is_ok());

            // Desligar encerra o pedido: a tarefa de fundo para de ler.
            controle.desligar_wifi().await;
            tokio::time::sleep(Duration::from_millis(20)).await;
            let antes = leituras.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(leituras.load(Ordering::SeqCst), antes);
            nada_aberto(&controle).await;
        }

        #[tokio::test]
        async fn pedir_de_novo_com_o_wifi_ligado_nao_reinicia_nada() {
            let dir = TempDir::new().unwrap();
            let (leitor, _) = leitor_contado(vec![rede_loopback(None)]);
            let controle = controle_com_leitor(&dir, 0, leitor).await;
            controle.pedir_wifi().await;
            let pergunta = controle.estado().await;
            assert_eq!(pergunta.situacao_wifi, SituacaoWifi::Perguntar);
            let redes = [rede_loopback(None)];
            controle
                .ligar_wifi(IP, SoDestaVez, pergunta.rede_wifi.unwrap().rede_id, &redes)
                .await
                .unwrap();
            let antes = controle.estado().await;
            controle.pedir_wifi().await;
            let depois = controle.estado().await;
            assert_eq!(depois.situacao_wifi, SituacaoWifi::Ligado);
            assert_eq!(depois.url_wifi, antes.url_wifi);
            assert_eq!(depois.versao_convite, antes.versao_convite);
        }

        #[tokio::test]
        async fn pedido_que_nao_consegue_ler_a_rede_mostra_erro_e_segue_tentando() {
            let dir = TempDir::new().unwrap();
            let falhou = std::sync::atomic::AtomicBool::new(false);
            let casa = rede_loopback(Some(MAC_CASA));
            let leitor = LeitorRedes::com_fonte(
                Arc::new(move || {
                    if !falhou.swap(true, Ordering::SeqCst) {
                        panic!("falha simulada");
                    }
                    vec![casa.clone()]
                }),
                Duration::from_secs(5),
            );
            let controle = controle_com_leitor(&dir, 0, leitor).await;
            controle.pedir_wifi().await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Erro);
            assert!(estado.erro_wifi.is_some());
            controle.wifi.avaliar_sistema().await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Perguntar);
        }

        #[tokio::test]
        async fn desligar_durante_a_leitura_do_pedido_vence() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, std::slice::from_ref(&casa))
                .await
                .unwrap();
            controle.desligar_wifi().await;

            let geracao = controle.wifi.registrar_pedido().await;
            controle.desligar_wifi().await;
            controle
                .wifi
                .aplicar_avaliacao(geracao, Ok(vec![casa]))
                .await;
            let estado = controle.estado().await;
            assert_eq!(estado.situacao_wifi, SituacaoWifi::Desligado);
            assert!(estado.url_wifi.is_none());
        }

        #[tokio::test]
        async fn pedir_invalida_a_avaliacao_de_fundo_ainda_em_andamento() {
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let redes = std::slice::from_ref(&casa);
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, redes).await.unwrap();
            controle.desligar_wifi().await;
            controle.pedir_wifi_com_redes(&[]).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::SemRede);

            // A volta de fundo não viu rede nenhuma e só terminou depois de "Tentar de novo".
            let geracao = controle.wifi.estado.lock().await.geracao;
            controle.pedir_wifi_com_redes(redes).await;
            controle.wifi.aplicar_avaliacao(geracao, Ok(vec![])).await;
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
        }

        #[tokio::test]
        async fn celulares_do_wifi_sobem_descem_e_zeram_avisando_a_janela() {
            async fn esperar(controle: &Controle, avisos: &mut watch::Receiver<u64>, total: usize) {
                tokio::time::timeout(Duration::from_secs(3), async {
                    while controle.estado().await.celulares_wifi != total {
                        // Só relê depois de um aviso, como a janela faz.
                        avisos.changed().await.unwrap();
                    }
                })
                .await
                .expect("a contagem deveria mudar com aviso");
            }

            let dir = TempDir::new().unwrap();
            let redes = [rede_loopback(Some(MAC_CASA))];
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, Confiar, &redes).await.unwrap();
            let mut avisos = controle.assinar_wifi_alterado();
            let url = controle.estado().await.url_wifi.unwrap();
            assert_eq!(controle.estado().await.celulares_wifi, 0);

            // O celular do cabo não conta no Wi-Fi; e quem só abriu a página também não.
            let porta = controle.porta_local().await.unwrap();
            let segredo = controle.acesso.criar_convite_usb("Celular").unwrap();
            let (_ws_usb, id, chave, _) =
                parear_e_autenticar_ws(&format!("http://127.0.0.1:{porta}"), segredo.segredo())
                    .await;
            let _so_abriu = abrir_ws_url(&url).await;
            assert_eq!(controle.estado().await.celulares_wifi, 0);

            let (ws_a, _) = autenticar_ws_existente(&url, &id, &chave).await;
            esperar(&controle, &mut avisos, 1).await;
            let (_ws_b, _) = autenticar_ws_existente(&url, &id, &chave).await;
            esperar(&controle, &mut avisos, 2).await;
            drop(ws_a);
            esperar(&controle, &mut avisos, 1).await;

            // Servidor que cai sozinho zera na hora; a volta seguinte religa e avisa a janela.
            {
                let st = controle.wifi.estado.lock().await;
                st.servidor.as_ref().unwrap().tarefa.abort();
            }
            tokio::time::timeout(Duration::from_secs(3), async {
                while controle.estado().await.url_wifi.is_some() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(controle.estado().await.celulares_wifi, 0);
            avisos.borrow_and_update();
            controle.avaliar_wifi_com_redes(&redes).await;
            assert!(avisos.has_changed().unwrap());
            let url = controle.estado().await.url_wifi.unwrap();
            assert_eq!(controle.estado().await.celulares_wifi, 0);
            let (_ws_c, _) = autenticar_ws_existente(&url, &id, &chave).await;
            esperar(&controle, &mut avisos, 1).await;
            controle.desligar_wifi().await;
            assert_eq!(controle.estado().await.celulares_wifi, 0);
        }

        #[tokio::test]
        async fn cancelar_convite_invalida_o_codigo_sem_desligar_o_wifi() {
            let dir = TempDir::new().unwrap();
            let controle = controle_em(&dir, 0).await;
            clicar(&controle, IP, SoDestaVez, &[rede_loopback(None)])
                .await
                .unwrap();
            let convite = controle.criar_convite().await.unwrap();
            controle.cancelar_convite().await;
            assert!(!convite_vale(&controle, &convite.codigo));
            assert_eq!(situacao(&controle).await, SituacaoWifi::Ligado);
            let convite = controle.criar_convite().await.unwrap();
            assert!(convite_vale(&controle, &convite.codigo));
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn cliques_e_tarefa_de_fundo_simultaneos_nunca_deixam_servidor_sobrando() {
            // Porta fixa: um segundo servidor simultâneo falharia ao abrir e viraria erro.
            let porta = {
                let livre = std::net::TcpListener::bind((IP, 0)).unwrap();
                livre.local_addr().unwrap().port()
            };
            let dir = TempDir::new().unwrap();
            let casa = rede_loopback(Some(MAC_CASA));
            let controle = Arc::new(controle_em(&dir, porta).await);
            clicar(&controle, IP, Confiar, std::slice::from_ref(&casa))
                .await
                .unwrap();

            let mut tarefas = Vec::new();
            for i in 0..24 {
                let controle = Arc::clone(&controle);
                let casa = casa.clone();
                tarefas.push(tokio::spawn(async move {
                    match i % 4 {
                        0 => clicar(&controle, IP, SoDestaVez, &[casa]).await.map(|_| ()),
                        1 => {
                            controle.desligar_wifi().await;
                            Ok(())
                        }
                        2 => {
                            controle.avaliar_wifi_com_redes(&[]).await;
                            Ok(())
                        }
                        _ => {
                            controle.avaliar_wifi_com_redes(&[casa]).await;
                            Ok(())
                        }
                    }
                }));
            }
            for tarefa in tarefas {
                tarefa.await.unwrap().unwrap();
            }

            controle.desligar_wifi().await;
            for _ in 0..5 {
                controle
                    .avaliar_wifi_com_redes(std::slice::from_ref(&casa))
                    .await;
            }
            assert_eq!(situacao(&controle).await, SituacaoWifi::Desligado);
            assert!(tokio::net::TcpStream::connect((IP, porta)).await.is_err());
        }
    }
}
