//! Servidor HTTP e WebSocket baseado em Axum e Tower HTTP.

use std::future::{Future, IntoFuture};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tower_http::services::ServeDir;

use crate::acoes::ExecutorAcoes;
use crate::config::{ConfigServidor, ErroConfiguracao};
use crate::layout::{GerenciadorLayout, LayoutPublico};
use crate::limitador::LimitadorTaxa;
use crate::pareamento::{
    ControleAcesso, DecisaoPareamento, RegistroSessaoAtiva, ResultadoInicioPareamento,
    TentativaPareamento,
};
use crate::protocolo::{
    CodigoErroAcao, CodigoErroProtocolo, EventoPainel, MensagemCliente, MensagemServidor,
    TAMANHO_MAXIMO_MENSAGEM, TAMANHO_MAXIMO_MENSAGEM_SERVIDOR, VERSAO_PROTOCOLO,
    interpretar_mensagem_texto, serializar_mensagem_servidor,
};
use crate::sessao::{SessaoAutenticada, gerar_desafio};

/// Quantidade máxima de conexões WebSocket simultâneas aceitas pelo servidor.
pub const LIMITE_CONEXOES_WS: usize = 8;

/// Tempo máximo para as conexões HTTP pendentes terminarem ao encerrar o servidor.
const PRAZO_ENCERRAMENTO: Duration = Duration::from_secs(2);

/// Tempo máximo para avisar um celular de que a conexão será fechada.
const PRAZO_AVISO_FECHAMENTO: Duration = Duration::from_millis(500);

const NOME_APLICACAO: &str = "decklume";
const VERSAO_CRATE: &str = env!("CARGO_PKG_VERSION");

static HEADER_X_FRAME_OPTIONS: HeaderName = HeaderName::from_static("x-frame-options");
static VALOR_NOSNIFF: HeaderValue = HeaderValue::from_static("nosniff");
static VALOR_NO_REFERRER: HeaderValue = HeaderValue::from_static("no-referrer");
static VALOR_DENY: HeaderValue = HeaderValue::from_static("DENY");

/// Erros ao vincular ou executar o servidor.
#[derive(Debug, Error)]
pub enum ErroServidor {
    #[error(transparent)]
    Configuracao(#[from] ErroConfiguracao),
    #[error("falha ao abrir a porta em {endereco}: {fonte}")]
    Bind {
        endereco: SocketAddr,
        #[source]
        fonte: std::io::Error,
    },
    #[error("falha ao consultar endereço local da porta aberta: {0}")]
    EnderecoLocal(#[source] std::io::Error),
    #[error("erro durante a execução do servidor: {0}")]
    Execucao(#[source] std::io::Error),
}

#[derive(Clone)]
struct EstadoServidor {
    config: Arc<ConfigServidor>,
    csp: HeaderValue,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    semaforo_ws: Arc<Semaphore>,
    encerramento: Arc<watch::Sender<bool>>,
}

#[derive(Serialize)]
struct RespostaSaude {
    nome: &'static str,
    versao: &'static str,
}

/// Servidor já validado e com a porta TCP aberta, pronto para atender conexões.
pub struct ServidorVinculado {
    listener: TcpListener,
    endereco_local: SocketAddr,
    config: ConfigServidor,
    router: Router,
    encerramento: Arc<watch::Sender<bool>>,
}

impl ServidorVinculado {
    /// Endereço e porta efetivamente vinculados no sistema operacional.
    pub fn endereco_local(&self) -> SocketAddr {
        self.endereco_local
    }

    /// Configuração efetiva (já com a porta real quando vinculada com porta 0).
    pub fn config(&self) -> &ConfigServidor {
        &self.config
    }

    /// Executa o servidor até que o futuro `sinal` finalize.
    ///
    /// Ao encerrar, fecha também os WebSockets abertos, que o encerramento do Axum não
    /// acompanha, e não espera clientes travados além de um prazo curto.
    pub async fn servir_ate<F>(self, sinal: F) -> Result<(), ErroServidor>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut encerrado = self.encerramento.subscribe();
        let encerramento = self.encerramento;
        let servir = axum::serve(self.listener, self.router)
            .with_graceful_shutdown(async move {
                sinal.await;
                encerramento.send_replace(true);
            })
            .into_future();

        tokio::select! {
            resultado = servir => resultado.map_err(ErroServidor::Execucao),
            () = async {
                aguardar_encerramento(&mut encerrado).await;
                tokio::time::sleep(PRAZO_ENCERRAMENTO).await;
            } => Ok(()),
        }
    }
}

async fn aguardar_encerramento(encerrado: &mut watch::Receiver<bool>) {
    let _ = encerrado.wait_for(|valor| *valor).await;
}

/// Cria o `Router` do servidor sem abrir porta de rede, facilitando testes unitários.
pub fn criar_router(
    config: ConfigServidor,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
) -> Router {
    criar_router_com_encerramento(
        config,
        emissor,
        acesso,
        layout,
        executor,
        Arc::new(watch::Sender::new(false)),
    )
}

fn criar_router_com_encerramento(
    config: ConfigServidor,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
    encerramento: Arc<watch::Sender<bool>>,
) -> Router {
    let csp_texto = config.cabecalho_csp();
    let csp = HeaderValue::from_str(&csp_texto)
        .expect("cabeçalho CSP gerado pelo ConfigServidor deve ser ASCII válido");

    let estado = EstadoServidor {
        config: Arc::new(config),
        csp,
        emissor,
        acesso,
        layout,
        executor,
        semaforo_ws: Arc::new(Semaphore::new(LIMITE_CONEXOES_WS)),
        encerramento,
    };

    let arquivos = ServeDir::new(&estado.config.painel_dir);

    Router::new()
        .route("/api/saude", get(rota_saude))
        .route("/ws", get(rota_ws))
        .fallback_service(arquivos)
        .with_state(estado.clone())
        .layer(middleware::from_fn_with_state(estado.clone(), validar_host))
        .layer(middleware::from_fn_with_state(
            estado,
            aplicar_cabecalhos_seguranca,
        ))
}

/// Valida a configuração, abre a porta TCP e monta o `Router` com a porta resolvida.
pub async fn vincular_servidor(
    mut config: ConfigServidor,
    emissor: mpsc::Sender<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<dyn ExecutorAcoes>,
) -> Result<ServidorVinculado, ErroServidor> {
    config.validar()?;

    let endereco_desejado = SocketAddr::new(config.endereco, config.porta);
    let listener = TcpListener::bind(endereco_desejado)
        .await
        .map_err(|fonte| ErroServidor::Bind {
            endereco: endereco_desejado,
            fonte,
        })?;

    let endereco_local = listener.local_addr().map_err(ErroServidor::EnderecoLocal)?;
    config.porta = endereco_local.port();

    let encerramento = Arc::new(watch::Sender::new(false));
    let router = criar_router_com_encerramento(
        config.clone(),
        emissor,
        acesso,
        layout,
        executor,
        encerramento.clone(),
    );

    Ok(ServidorVinculado {
        listener,
        endereco_local,
        config,
        router,
        encerramento,
    })
}

async fn aplicar_cabecalhos_seguranca(
    State(estado): State<EstadoServidor>,
    req: Request,
    next: Next,
) -> Response {
    let mut resposta = next.run(req).await;
    let headers = resposta.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, VALOR_NOSNIFF.clone());
    headers.insert(header::REFERRER_POLICY, VALOR_NO_REFERRER.clone());
    headers.insert(HEADER_X_FRAME_OPTIONS.clone(), VALOR_DENY.clone());
    headers.insert(header::CONTENT_SECURITY_POLICY, estado.csp.clone());
    resposta
}

async fn validar_host(State(estado): State<EstadoServidor>, req: Request, next: Next) -> Response {
    let Some(host) = extrair_header_unico(req.headers(), header::HOST) else {
        return (StatusCode::FORBIDDEN, "Host ausente ou inválido").into_response();
    };

    if !estado.config.host_aceito(host) {
        return (StatusCode::FORBIDDEN, "Host não permitido").into_response();
    }

    next.run(req).await
}

async fn rota_saude() -> Json<RespostaSaude> {
    Json(RespostaSaude {
        nome: NOME_APLICACAO,
        versao: VERSAO_CRATE,
    })
}

async fn rota_ws(
    State(estado): State<EstadoServidor>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(host) = extrair_header_unico(&headers, header::HOST) else {
        return (StatusCode::FORBIDDEN, "Host ausente ou inválido").into_response();
    };

    let Some(origin) = extrair_header_unico(&headers, header::ORIGIN) else {
        return (StatusCode::FORBIDDEN, "Origin obrigatório").into_response();
    };

    let origin_esperado = format!("http://{host}");
    if origin != origin_esperado {
        return (StatusCode::FORBIDDEN, "Origin não permitido").into_response();
    }

    let ws = match ws {
        Ok(upgrade) => upgrade,
        Err(rejeicao) => return rejeicao.into_response(),
    };

    let Ok(permissao) = estado.semaforo_ws.clone().try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "Limite de conexões WebSocket atingido",
        )
            .into_response();
    };

    ws.max_message_size(TAMANHO_MAXIMO_MENSAGEM)
        .max_frame_size(TAMANHO_MAXIMO_MENSAGEM)
        .on_upgrade(move |socket| tratar_websocket(socket, estado, permissao))
}

async fn tratar_websocket(
    mut socket: WebSocket,
    estado: EstadoServidor,
    _permissao: OwnedSemaphorePermit,
) {
    let mut encerrado = estado.encerramento.subscribe();
    tokio::select! {
        biased;
        () = aguardar_encerramento(&mut encerrado) => {}
        () = atender_mensagens(&mut socket, &estado) => return,
    }

    fechar_com_motivo(&mut socket, 1001, "servidor_encerrado").await;
}

struct GuardaPedido<'a> {
    acesso: &'a ControleAcesso,
    emissor: &'a mpsc::Sender<EventoPainel>,
    pedido_id: &'a str,
    ativo: bool,
}

impl GuardaPedido<'_> {
    fn desarmar(&mut self) {
        self.ativo = false;
    }
}

impl Drop for GuardaPedido<'_> {
    fn drop(&mut self) {
        if self.ativo {
            self.acesso.expirar_ou_cancelar_pedido(self.pedido_id);
            let _ = self
                .emissor
                .try_send(EventoPainel::PedidoPareamentoEncerrado {
                    pedido_id: self.pedido_id.to_owned(),
                });
        }
    }
}

enum EstadoSessaoWs {
    NaoAutenticado,
    Autenticado {
        sessao: SessaoAutenticada,
        _registro: RegistroSessaoAtiva,
        revogacao_rx: oneshot::Receiver<()>,
        layout_rx: watch::Receiver<LayoutPublico>,
    },
}

enum AcaoMensagem {
    Continuar,
    Encerrar,
}

async fn atender_mensagens(socket: &mut WebSocket, estado: &EstadoServidor) {
    let Ok(desafio) = gerar_desafio() else {
        tracing::error!("falha ao gerar desafio aleatório");
        fechar_com_motivo(socket, 1011, "erro_interno").await;
        return;
    };

    let ola = MensagemServidor::Ola {
        versao_protocolo: VERSAO_PROTOCOLO,
        desafio: desafio.clone(),
    };
    if !enviar(socket, &ola).await {
        return;
    }

    let mut limitador = LimitadorTaxa::padrao();
    let mut sessao_ws = EstadoSessaoWs::NaoAutenticado;
    let prazo_auth = tokio::time::sleep(estado.acesso.prazo_autenticacao());
    tokio::pin!(prazo_auth);

    loop {
        match &mut sessao_ws {
            EstadoSessaoWs::Autenticado {
                sessao,
                revogacao_rx,
                layout_rx,
                ..
            } => {
                let mensagem = tokio::select! {
                    biased;
                    _ = revogacao_rx => {
                        let _ = enviar_com_prazo(
                            socket,
                            &MensagemServidor::Erro {
                                codigo: CodigoErroProtocolo::NaoAutorizado,
                            },
                        ).await;
                        fechar_com_motivo(socket, 1008, "aparelho_revogado").await;
                        return;
                    }
                    alteracao = layout_rx.changed() => {
                        if alteracao.is_ok() {
                            let novo = layout_rx.borrow_and_update().clone();
                            if !enviar(socket, &MensagemServidor::from(novo)).await {
                                return;
                            }
                        }
                        continue;
                    }
                    msg = socket.recv() => msg,
                };

                let Some(mensagem) = ler_proximo_quadro(mensagem) else {
                    return;
                };

                if !verificar_limite_taxa(socket, &mut limitador).await {
                    return;
                }

                match tratar_mensagem_autenticada(socket, estado, sessao, mensagem).await {
                    AcaoMensagem::Continuar => {}
                    AcaoMensagem::Encerrar => return,
                }
            }
            EstadoSessaoWs::NaoAutenticado => {
                let resultado = tokio::select! {
                    biased;
                    () = &mut prazo_auth => {
                        fechar_com_motivo(socket, 1008, "prazo_autenticacao").await;
                        return;
                    }
                    msg = socket.recv() => msg,
                };

                let Some(mensagem) = ler_proximo_quadro(resultado) else {
                    return;
                };

                if !verificar_limite_taxa(socket, &mut limitador).await {
                    return;
                }

                match tratar_mensagem_nao_autenticada(
                    socket,
                    estado,
                    &desafio,
                    &mut limitador,
                    mensagem,
                )
                .await
                {
                    ResultadoPreAuth::Continuar { resetar_prazo } => {
                        if resetar_prazo {
                            prazo_auth.as_mut().reset(
                                tokio::time::Instant::now() + estado.acesso.prazo_autenticacao(),
                            );
                        }
                    }
                    ResultadoPreAuth::Autenticado(nova) => {
                        sessao_ws = nova;
                    }
                    ResultadoPreAuth::Encerrar => return,
                }
            }
        }
    }
}

enum ResultadoPreAuth {
    Continuar { resetar_prazo: bool },
    Autenticado(EstadoSessaoWs),
    Encerrar,
}

fn ler_proximo_quadro(resultado: Option<Result<Message, axum::Error>>) -> Option<Message> {
    match resultado? {
        Ok(Message::Close(_)) => None,
        Ok(msg) => Some(msg),
        Err(erro) => {
            tracing::debug!(?erro, "conexão WebSocket encerrada por erro de leitura");
            None
        }
    }
}

async fn verificar_limite_taxa(socket: &mut WebSocket, limitador: &mut LimitadorTaxa) -> bool {
    if limitador.registrar(Instant::now()) {
        return true;
    }
    let erro = MensagemServidor::Erro {
        codigo: CodigoErroProtocolo::LimiteExcedido,
    };
    enviar(socket, &erro).await;
    fechar_com_motivo(socket, 1008, "limite_excedido").await;
    false
}

async fn tratar_mensagem_nao_autenticada(
    socket: &mut WebSocket,
    estado: &EstadoServidor,
    desafio: &str,
    limitador: &mut LimitadorTaxa,
    mensagem: Message,
) -> ResultadoPreAuth {
    let texto = match mensagem {
        Message::Ping(_) | Message::Pong(_) => {
            return ResultadoPreAuth::Continuar {
                resetar_prazo: false,
            };
        }
        Message::Binary(_) => {
            enviar(
                socket,
                &MensagemServidor::Erro {
                    codigo: CodigoErroProtocolo::NaoAutenticado,
                },
            )
            .await;
            fechar_com_motivo(socket, 1008, "nao_autenticado").await;
            return ResultadoPreAuth::Encerrar;
        }
        Message::Text(texto) => texto,
        Message::Close(_) => return ResultadoPreAuth::Encerrar,
    };

    let interpretada = match interpretar_mensagem_texto(texto.as_str()) {
        Ok(msg) => msg,
        Err(_) => {
            enviar(
                socket,
                &MensagemServidor::Erro {
                    codigo: CodigoErroProtocolo::NaoAutenticado,
                },
            )
            .await;
            fechar_com_motivo(socket, 1008, "nao_autenticado").await;
            return ResultadoPreAuth::Encerrar;
        }
    };

    match interpretada {
        MensagemCliente::Pressionar { .. } => {
            enviar(
                socket,
                &MensagemServidor::Erro {
                    codigo: CodigoErroProtocolo::NaoAutenticado,
                },
            )
            .await;
            fechar_com_motivo(socket, 1008, "nao_autenticado").await;
            ResultadoPreAuth::Encerrar
        }
        MensagemCliente::Autenticar { aparelho_id, prova } => {
            match estado
                .acesso
                .autenticar_e_registrar(&aparelho_id, desafio, &prova)
            {
                Some((sessao, registro, revogacao_rx)) => {
                    let mut layout_rx = estado.layout.assinar();
                    if !enviar(socket, &MensagemServidor::Autenticado).await {
                        return ResultadoPreAuth::Encerrar;
                    }
                    let inicial = layout_rx.borrow_and_update().clone();
                    if !enviar(socket, &MensagemServidor::from(inicial)).await {
                        return ResultadoPreAuth::Encerrar;
                    }
                    ResultadoPreAuth::Autenticado(EstadoSessaoWs::Autenticado {
                        sessao,
                        _registro: registro,
                        revogacao_rx,
                        layout_rx,
                    })
                }
                None => {
                    enviar(
                        socket,
                        &MensagemServidor::Erro {
                            codigo: CodigoErroProtocolo::NaoAutorizado,
                        },
                    )
                    .await;
                    fechar_com_motivo(socket, 1008, "nao_autorizado").await;
                    ResultadoPreAuth::Encerrar
                }
            }
        }
        MensagemCliente::Parear {
            segredo,
            codigo,
            nome,
        } => {
            let tentativa = match (segredo, codigo) {
                (Some(s), None) => TentativaPareamento::Segredo(s),
                (None, Some(c)) => TentativaPareamento::Codigo(c),
                _ => {
                    enviar(
                        socket,
                        &MensagemServidor::Erro {
                            codigo: CodigoErroProtocolo::PareamentoInvalido,
                        },
                    )
                    .await;
                    return ResultadoPreAuth::Continuar {
                        resetar_prazo: false,
                    };
                }
            };

            match estado
                .acesso
                .iniciar_pareamento(tentativa, nome, Instant::now())
            {
                ResultadoInicioPareamento::LimiteExcedido => {
                    enviar(
                        socket,
                        &MensagemServidor::Erro {
                            codigo: CodigoErroProtocolo::PareamentoLimite,
                        },
                    )
                    .await;
                    fechar_com_motivo(socket, 1008, "pareamento_limite").await;
                    ResultadoPreAuth::Encerrar
                }
                ResultadoInicioPareamento::Invalido => {
                    enviar(
                        socket,
                        &MensagemServidor::Erro {
                            codigo: CodigoErroProtocolo::PareamentoInvalido,
                        },
                    )
                    .await;
                    ResultadoPreAuth::Continuar {
                        resetar_prazo: false,
                    }
                }
                ResultadoInicioPareamento::PareadoDireto { resumo, chave } => {
                    let _ = estado.emissor.try_send(EventoPainel::AparelhoPareado {
                        aparelho_id: resumo.aparelho_id.clone(),
                        nome: resumo.nome,
                    });
                    let ok = enviar(
                        socket,
                        &MensagemServidor::Pareado {
                            aparelho_id: resumo.aparelho_id,
                            chave: chave.como_base64url(),
                        },
                    )
                    .await;
                    if ok {
                        ResultadoPreAuth::Continuar {
                            resetar_prazo: true,
                        }
                    } else {
                        ResultadoPreAuth::Encerrar
                    }
                }
                ResultadoInicioPareamento::AguardandoConfirmacao {
                    pedido_id,
                    nome,
                    mut decisao_rx,
                    prazo,
                } => {
                    let mut guarda = GuardaPedido {
                        acesso: &estado.acesso,
                        emissor: &estado.emissor,
                        pedido_id: &pedido_id,
                        ativo: true,
                    };

                    if estado
                        .emissor
                        .try_send(EventoPainel::PedidoPareamento {
                            pedido_id: pedido_id.clone(),
                            nome,
                        })
                        .is_err()
                    {
                        guarda.desarmar();
                        estado.acesso.expirar_ou_cancelar_pedido(&pedido_id);
                        enviar(
                            socket,
                            &MensagemServidor::Erro {
                                codigo: CodigoErroProtocolo::PareamentoRecusado,
                            },
                        )
                        .await;
                        fechar_com_motivo(socket, 1008, "pareamento_recusado").await;
                        return ResultadoPreAuth::Encerrar;
                    }

                    if !enviar(socket, &MensagemServidor::AguardandoConfirmacao).await {
                        return ResultadoPreAuth::Encerrar;
                    }

                    let espera = tokio::time::sleep(prazo);
                    tokio::pin!(espera);

                    let decisao = loop {
                        tokio::select! {
                            biased;
                            res = &mut decisao_rx => {
                                guarda.desarmar();
                                break res.unwrap_or(DecisaoPareamento::Recusado);
                            }
                            () = &mut espera => {
                                guarda.desarmar();
                                estado.acesso.expirar_ou_cancelar_pedido(&pedido_id);
                                let _ = estado.emissor.try_send(EventoPainel::PedidoPareamentoEncerrado {
                                    pedido_id: pedido_id.clone(),
                                });
                                break DecisaoPareamento::Recusado;
                            }
                            msg = socket.recv() => {
                                match msg {
                                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                                        if !verificar_limite_taxa(socket, limitador).await {
                                            guarda.desarmar();
                                            estado.acesso.expirar_ou_cancelar_pedido(&pedido_id);
                                            let _ = estado.emissor.try_send(EventoPainel::PedidoPareamentoEncerrado {
                                                pedido_id: pedido_id.clone(),
                                            });
                                            return ResultadoPreAuth::Encerrar;
                                        }
                                    }
                                    _ => {
                                        guarda.desarmar();
                                        estado.acesso.expirar_ou_cancelar_pedido(&pedido_id);
                                        let _ = estado.emissor.try_send(EventoPainel::PedidoPareamentoEncerrado {
                                            pedido_id: pedido_id.clone(),
                                        });
                                        return ResultadoPreAuth::Encerrar;
                                    }
                                }
                            }
                        }
                    };

                    match decisao {
                        DecisaoPareamento::Aceito { aparelho_id, chave } => {
                            let ok = enviar(
                                socket,
                                &MensagemServidor::Pareado {
                                    aparelho_id,
                                    chave: chave.como_base64url(),
                                },
                            )
                            .await;
                            if ok {
                                ResultadoPreAuth::Continuar {
                                    resetar_prazo: true,
                                }
                            } else {
                                ResultadoPreAuth::Encerrar
                            }
                        }
                        DecisaoPareamento::Recusado => {
                            enviar(
                                socket,
                                &MensagemServidor::Erro {
                                    codigo: CodigoErroProtocolo::PareamentoRecusado,
                                },
                            )
                            .await;
                            fechar_com_motivo(socket, 1008, "pareamento_recusado").await;
                            ResultadoPreAuth::Encerrar
                        }
                    }
                }
            }
        }
    }
}

async fn tratar_mensagem_autenticada(
    socket: &mut WebSocket,
    estado: &EstadoServidor,
    sessao: &mut SessaoAutenticada,
    mensagem: Message,
) -> AcaoMensagem {
    let resposta = match mensagem {
        Message::Ping(_) | Message::Pong(_) | Message::Close(_) => return AcaoMensagem::Continuar,
        Message::Binary(_) => MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemInvalida,
        },
        Message::Text(texto) => match interpretar_mensagem_texto(texto.as_str()) {
            Ok(MensagemCliente::Pressionar {
                botao_id,
                seq,
                contador,
                mac,
            }) => {
                if !sessao.validar_pressionar(&botao_id, seq, contador, &mac) {
                    enviar(
                        socket,
                        &MensagemServidor::Erro {
                            codigo: CodigoErroProtocolo::MensagemRejeitada,
                        },
                    )
                    .await;
                    fechar_com_motivo(socket, 1008, "mensagem_rejeitada").await;
                    return AcaoMensagem::Encerrar;
                }
                executar_pressionar(estado, sessao.aparelho_id(), botao_id, seq).await
            }
            Ok(MensagemCliente::Parear { .. }) => MensagemServidor::Erro {
                codigo: CodigoErroProtocolo::PareamentoInvalido,
            },
            Ok(MensagemCliente::Autenticar { .. }) | Err(_) => MensagemServidor::Erro {
                codigo: CodigoErroProtocolo::MensagemInvalida,
            },
        },
    };

    if enviar(socket, &resposta).await {
        AcaoMensagem::Continuar
    } else {
        AcaoMensagem::Encerrar
    }
}

async fn enviar(socket: &mut WebSocket, mensagem: &MensagemServidor) -> bool {
    let texto = serializar_mensagem_servidor(mensagem);
    if texto.len() > TAMANHO_MAXIMO_MENSAGEM_SERVIDOR {
        tracing::error!(
            tamanho = texto.len(),
            limite = TAMANHO_MAXIMO_MENSAGEM_SERVIDOR,
            "mensagem do servidor excedeu limite permitido"
        );
        return false;
    }
    socket.send(Message::Text(texto.into())).await.is_ok()
}

async fn enviar_com_prazo(socket: &mut WebSocket, mensagem: &MensagemServidor) -> bool {
    let texto = serializar_mensagem_servidor(mensagem);
    tokio::time::timeout(
        PRAZO_AVISO_FECHAMENTO,
        socket.send(Message::Text(texto.into())),
    )
    .await
    .is_ok_and(|res| res.is_ok())
}

async fn fechar_com_motivo(socket: &mut WebSocket, codigo: u16, motivo: &'static str) {
    let aviso = Message::Close(Some(CloseFrame {
        code: codigo,
        reason: motivo.into(),
    }));
    let _ = tokio::time::timeout(PRAZO_AVISO_FECHAMENTO, socket.send(aviso)).await;
}

async fn executar_pressionar(
    estado: &EstadoServidor,
    aparelho_id: &str,
    botao_id: String,
    seq: u32,
) -> MensagemServidor {
    let Some(botao) = estado.layout.buscar_botao(&botao_id) else {
        tracing::info!(botao_id = %botao_id, "botão desconhecido acionado pelo painel");
        return MensagemServidor::Resultado {
            seq,
            ok: false,
            erro: Some(CodigoErroAcao::BotaoDesconhecido),
        };
    };

    let tipo_acao = botao.acao.tipo_str();
    tracing::info!(botao_id = %botao.id, tipo_acao, "executando ação do botão");
    let _ = emitir_toque(estado, aparelho_id.to_owned(), botao_id, seq);

    let executor = Arc::clone(&estado.executor);
    let acao = botao.acao;
    let resultado = tokio::task::spawn_blocking(move || executor.executar(&acao)).await;

    match resultado {
        Ok(Ok(())) => MensagemServidor::Resultado {
            seq,
            ok: true,
            erro: None,
        },
        Ok(Err(erro)) => {
            tracing::warn!(botao_id = %botao.id, tipo_acao, ?erro, "falha ao executar ação do botão");
            MensagemServidor::Resultado {
                seq,
                ok: false,
                erro: Some(CodigoErroAcao::AcaoFalhou),
            }
        }
        Err(_) => {
            tracing::warn!(botao_id = %botao.id, tipo_acao, "tarefa de execução da ação foi interrompida");
            MensagemServidor::Resultado {
                seq,
                ok: false,
                erro: Some(CodigoErroAcao::AcaoFalhou),
            }
        }
    }
}

/// Entrega o toque ao aplicativo. Devolve `false` se o canal estiver cheio ou fechado.
fn emitir_toque(estado: &EstadoServidor, aparelho_id: String, botao_id: String, seq: u32) -> bool {
    match estado.emissor.try_send(EventoPainel::Toque {
        aparelho_id,
        botao_id,
        seq,
    }) {
        Ok(()) => true,
        Err(erro) => {
            tracing::warn!(seq, ?erro, "canal de eventos cheio ou fechado");
            false
        }
    }
}

fn extrair_header_unico(headers: &HeaderMap, nome: HeaderName) -> Option<&str> {
    let mut valores = headers.get_all(nome).iter();
    let primeiro = valores.next()?;
    if valores.next().is_some() {
        return None;
    }
    primeiro.to_str().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use std::net::{IpAddr, Ipv4Addr};
    use tempfile::TempDir;
    use tower::ServiceExt;

    fn criar_router_teste(ip: &str, dir: &TempDir) -> Router {
        use crate::acoes::ExecutorFalso;

        let config = ConfigServidor::new(
            ip.parse::<IpAddr>().expect("IP de teste válido"),
            47800,
            dir.path(),
        );
        let (tx, _rx) = mpsc::channel(16);
        let acesso = Arc::new(
            ControleAcesso::novo(dir.path().join("aparelhos.json")).expect("controle acesso"),
        );
        let layout =
            Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).expect("layout"));
        let executor = Arc::new(ExecutorFalso::novo());
        criar_router(config, tx, acesso, layout, executor)
    }

    fn verificar_cabecalhos_seguranca(headers: &HeaderMap, csp_esperado: &str) {
        assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
        assert_eq!(headers.get("referrer-policy").unwrap(), "no-referrer");
        assert_eq!(headers.get("x-frame-options").unwrap(), "DENY");
        assert_eq!(
            headers.get("content-security-policy").unwrap(),
            csp_esperado
        );
        assert!(headers.get("access-control-allow-origin").is_none());
    }

    #[tokio::test]
    async fn saude_e_arquivos_respondem_200_com_host_valido_e_cabecalhos() {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("index.html"), "<html>ok</html>").expect("write index");
        let app = criar_router_teste("127.0.0.1", &dir);
        let csp = ConfigServidor::default().cabecalho_csp();

        let resp_saude = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/saude")
                    .header("host", "127.0.0.1:47800")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_saude.status(), StatusCode::OK);
        verificar_cabecalhos_seguranca(resp_saude.headers(), &csp);
        let corpo = resp_saude.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&corpo).unwrap();
        assert_eq!(json["nome"], "decklume");
        assert_eq!(json["versao"], env!("CARGO_PKG_VERSION"));

        let resp_index = app
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("host", "localhost:47800")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_index.status(), StatusCode::OK);
        verificar_cabecalhos_seguranca(resp_index.headers(), &csp);
        let html = resp_index.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(html.as_ref(), b"<html>ok</html>");
    }

    #[tokio::test]
    async fn host_ausente_ou_falso_retorna_403_com_cabecalhos_em_todas_as_rotas() {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("index.html"), "<html>ok</html>").expect("write index");
        let app = criar_router_teste("127.0.0.1", &dir);
        let csp = ConfigServidor::default().cabecalho_csp();

        for uri in ["/api/saude", "/ws", "/"] {
            let sem_host = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                sem_host.status(),
                StatusCode::FORBIDDEN,
                "sem host em {uri}"
            );
            verificar_cabecalhos_seguranca(sem_host.headers(), &csp);

            let host_falso = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("host", "atacante.local:47800")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                host_falso.status(),
                StatusCode::FORBIDDEN,
                "host falso em {uri}"
            );
            verificar_cabecalhos_seguranca(host_falso.headers(), &csp);
        }

        // Em IP privado (Wi-Fi), localhost também deve ser recusado.
        let app_wifi = criar_router_teste("192.168.1.10", &dir);
        let csp_wifi = ConfigServidor::new(
            IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)),
            47800,
            dir.path(),
        )
        .cabecalho_csp();
        let localhost_em_wifi = app_wifi
            .oneshot(
                Request::builder()
                    .uri("/api/saude")
                    .header("host", "localhost:47800")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(localhost_em_wifi.status(), StatusCode::FORBIDDEN);
        verificar_cabecalhos_seguranca(localhost_em_wifi.headers(), &csp_wifi);
    }

    #[tokio::test]
    async fn ws_exige_origin_identico_ao_host_e_retorna_403_com_cabecalhos() {
        let dir = TempDir::new().expect("tempdir");
        let app = criar_router_teste("127.0.0.1", &dir);
        let csp = ConfigServidor::default().cabecalho_csp();

        let sem_origin = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ws")
                    .header("host", "127.0.0.1:47800")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(sem_origin.status(), StatusCode::FORBIDDEN);
        verificar_cabecalhos_seguranca(sem_origin.headers(), &csp);

        for origin_falso in [
            "http://malicioso.local",
            "https://127.0.0.1:47800",
            "http://localhost:47800",
            "http://127.0.0.1:47801",
            "null",
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/ws")
                        .header("host", "127.0.0.1:47800")
                        .header("origin", origin_falso)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::FORBIDDEN,
                "origin falso deveria retornar 403: {origin_falso}"
            );
            verificar_cabecalhos_seguranca(resp.headers(), &csp);
        }
    }

    #[tokio::test]
    async fn vincular_servidor_valida_endereco_antes_do_bind() {
        use crate::acoes::ExecutorFalso;

        let dir = TempDir::new().expect("tempdir");
        let config = ConfigServidor::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0, dir.path());
        let (tx, _rx) = mpsc::channel(4);
        let acesso = Arc::new(
            ControleAcesso::novo(dir.path().join("aparelhos.json")).expect("controle acesso"),
        );
        let layout =
            Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).expect("layout"));
        let executor = Arc::new(ExecutorFalso::novo());

        let erro = match vincular_servidor(config, tx, acesso, layout, executor).await {
            Ok(_) => panic!("deveria recusar 0.0.0.0 antes do bind"),
            Err(erro) => erro,
        };
        assert!(matches!(
            erro,
            ErroServidor::Configuracao(ErroConfiguracao::EnderecoNaoEspecificado(_))
        ));
    }
}
