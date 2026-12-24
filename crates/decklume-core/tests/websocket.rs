//! Testes de integração WebSocket v2: pareamento, autenticação, sessões, revogação e limites.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use decklume_core::{
    AcaoBotao, Atalho, BotaoConfig, ChaveAparelho, CodigoErroAcao, CodigoErroProtocolo,
    ConfigLayout, ConfigSeguranca, ConfigServidor, ControleAcesso, ControleSessoesServidor,
    ErroAcao, ErroTeclado, EventoPainel, ExecutorAcoes, ExecutorFalso, ExecutorSistema,
    GerenciadorLayout, Grade, InjetorFalso, InjetorTeclas, LIMITE_CONEXOES_WS,
    LIMITE_MENSAGENS_POR_SEGUNDO, LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO, LayoutPublico,
    MensagemServidor, ModificadorTecla, PaginaConfig, TAMANHO_MAXIMO_MENSAGEM, TeclaAtalho,
    VERSAO_PROTOCOLO, calcular_mac_pressionar, calcular_prova_autenticacao, vincular_servidor,
};
use futures_util::{SinkExt, StreamExt};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

type ClienteWs = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct ServidorTeste {
    porta: u16,
    eventos: mpsc::Receiver<EventoPainel>,
    acesso: Arc<ControleAcesso>,
    layout: Arc<GerenciadorLayout>,
    executor: Arc<ExecutorFalso>,
    controle_sessoes: ControleSessoesServidor,
    parar: Option<oneshot::Sender<()>>,
    tarefa: JoinHandle<()>,
    _dir: TempDir,
}

fn layout_teste_padrao() -> ConfigLayout {
    ConfigLayout {
        grade: Grade {
            linhas: 3,
            colunas: 5,
        },
        paginas: vec![PaginaConfig {
            id: "principal".to_owned(),
            nome: "Principal".to_owned(),
            botoes: vec![
                BotaoConfig {
                    id: "teste".to_owned(),
                    linha: 0,
                    coluna: 0,
                    rotulo: "Teste".to_owned(),
                    cor: "#0ea5e9".to_owned(),
                    acao: AcaoBotao::Site {
                        url: "https://example.com/teste".to_owned(),
                    },
                },
                BotaoConfig {
                    id: "ok".to_owned(),
                    linha: 0,
                    coluna: 1,
                    rotulo: "OK".to_owned(),
                    cor: "#22c55e".to_owned(),
                    acao: AcaoBotao::Site {
                        url: "https://example.com/ok".to_owned(),
                    },
                },
            ],
        }],
    }
}

impl ServidorTeste {
    async fn iniciar() -> Self {
        Self::iniciar_com(64, ConfigSeguranca::default()).await
    }

    async fn iniciar_com_capacidade(capacidade: usize) -> Self {
        Self::iniciar_com(capacidade, ConfigSeguranca::default()).await
    }

    async fn iniciar_com_seguranca(seguranca: ConfigSeguranca) -> Self {
        Self::iniciar_com(64, seguranca).await
    }

    async fn iniciar_com(capacidade: usize, seguranca: ConfigSeguranca) -> Self {
        let dir = TempDir::new().expect("criar pasta temporária");
        let config = ConfigServidor::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0, dir.path());
        let (tx, rx) = mpsc::channel(capacidade);
        let acesso = Arc::new(
            ControleAcesso::com_config(dir.path().join("aparelhos.json"), seguranca)
                .expect("criar controle de acesso"),
        );
        let layout = Arc::new(
            GerenciadorLayout::carregar(dir.path().join("config.json")).expect("criar layout"),
        );
        layout
            .salvar(layout_teste_padrao())
            .expect("salvar layout inicial de teste");
        let executor = Arc::new(ExecutorFalso::novo());
        let servidor = vincular_servidor(
            config,
            tx,
            Arc::clone(&acesso),
            Arc::clone(&layout),
            executor.clone(),
        )
        .await
        .expect("vincular servidor em 127.0.0.1:0");
        let porta = servidor.endereco_local().port();
        let controle_sessoes = servidor.controle_sessoes();
        let (parar_tx, parar_rx) = oneshot::channel();

        let tarefa = tokio::spawn(async move {
            let _ = servidor
                .servir_ate(async move {
                    let _ = parar_rx.await;
                })
                .await;
        });

        Self {
            porta,
            eventos: rx,
            acesso,
            layout,
            executor,
            controle_sessoes,
            parar: Some(parar_tx),
            tarefa,
            _dir: dir,
        }
    }

    async fn encerrar(mut self) {
        if let Some(tx) = self.parar.take() {
            let _ = tx.send(());
        }
        let _ = self.tarefa.await;
    }
}

async fn conectar_ws(porta: u16) -> Result<ClienteWs, WsError> {
    conectar_ws_com_origin(porta, &format!("http://127.0.0.1:{porta}")).await
}

async fn conectar_ws_com_origin(porta: u16, origin: &str) -> Result<ClienteWs, WsError> {
    let url = format!("ws://127.0.0.1:{porta}/ws");
    let mut req = url.into_client_request().expect("request WS válida");
    req.headers_mut()
        .insert("Origin", origin.parse().expect("Origin válido"));

    let (ws, _) = connect_async(req).await?;
    Ok(ws)
}

async fn ler_texto_servidor(ws: &mut ClienteWs) -> String {
    while let Some(item) = ws.next().await {
        match item.expect("mensagem WS válida do servidor") {
            Message::Text(texto) => return texto.to_string(),
            Message::Ping(_) | Message::Pong(_) => continue,
            outro => panic!("quadro inesperado do servidor: {outro:?}"),
        }
    }
    panic!("conexão fechada antes da mensagem esperada");
}

async fn ler_mensagem_servidor(ws: &mut ClienteWs) -> MensagemServidor {
    let texto = ler_texto_servidor(ws).await;
    serde_json::from_str(&texto).expect("JSON válido do servidor")
}

async fn ler_ola(ws: &mut ClienteWs) -> String {
    match ler_mensagem_servidor(ws).await {
        MensagemServidor::Ola {
            versao_protocolo,
            desafio,
        } => {
            assert_eq!(versao_protocolo, VERSAO_PROTOCOLO);
            assert!(!desafio.is_empty());
            desafio
        }
        outro => panic!("esperava ola, recebeu {outro:?}"),
    }
}

async fn esperar_fechamento(ws: &mut ClienteWs) {
    let fechamento = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando fechamento da conexão");
    match fechamento {
        None | Some(Ok(Message::Close(_))) | Some(Err(_)) => {}
        Some(Ok(outro)) => panic!("esperava fechamento da conexão, recebeu: {outro:?}"),
    }
}

async fn parear_aparelho_com_segredo(
    srv: &mut ServidorTeste,
    ws: &mut ClienteWs,
    nome: &str,
) -> (String, ChaveAparelho, String) {
    let desafio = ler_ola(ws).await;
    let (convite, _) = srv.acesso.criar_convite().expect("criar convite");

    let msg_parear = serde_json::json!({
        "tipo": "parear",
        "segredo": convite.segredo(),
        "nome": nome,
    });
    ws.send(Message::text(msg_parear.to_string()))
        .await
        .expect("enviar parear");

    assert!(matches!(
        ler_mensagem_servidor(ws).await,
        MensagemServidor::AguardandoConfirmacao
    ));

    let pedido_id = match tokio::time::timeout(Duration::from_secs(1), srv.eventos.recv())
        .await
        .expect("timeout aguardando pedido")
        .expect("evento pedido")
    {
        EventoPainel::PedidoPareamento { pedido_id, nome: n } => {
            assert_eq!(n, nome);
            pedido_id
        }
        outro => panic!("esperava PedidoPareamento, recebeu {outro:?}"),
    };

    srv.acesso
        .responder_pedido(&pedido_id, true)
        .expect("aceitar pedido");

    let (aparelho_id, chave_b64) = match ler_mensagem_servidor(ws).await {
        MensagemServidor::Pareado { aparelho_id, chave } => (aparelho_id, chave),
        outro => panic!("esperava pareado, recebeu {outro:?}"),
    };
    let chave = ChaveAparelho::de_base64url(&chave_b64).expect("chave válida");
    (aparelho_id, chave, desafio)
}

async fn autenticar_em_ws(
    ws: &mut ClienteWs,
    desafio: &str,
    aparelho_id: &str,
    chave: &ChaveAparelho,
) -> LayoutPublico {
    let prova = calcular_prova_autenticacao(chave, desafio);
    let msg = serde_json::json!({
        "tipo": "autenticar",
        "aparelhoId": aparelho_id,
        "prova": prova,
    });
    ws.send(Message::text(msg.to_string()))
        .await
        .expect("enviar autenticar");

    assert!(matches!(
        ler_mensagem_servidor(ws).await,
        MensagemServidor::Autenticado
    ));

    let texto_layout = ler_texto_servidor(ws).await;
    assert!(
        !texto_layout.contains("acao"),
        "layout enviado ao celular não pode conter campo acao"
    );
    match serde_json::from_str::<MensagemServidor>(&texto_layout).expect("layout válido") {
        MensagemServidor::Layout {
            revisao,
            grade,
            paginas,
        } => LayoutPublico {
            revisao,
            grade,
            paginas,
        },
        outro => panic!("esperava layout logo após autenticado, recebeu {outro:?}"),
    }
}

async fn conectar_e_autenticar(
    srv: &mut ServidorTeste,
) -> (ClienteWs, String, ChaveAparelho, String) {
    let mut ws = conectar_ws(srv.porta).await.expect("conectar WS");
    let (aparelho_id, chave, desafio) = parear_aparelho_com_segredo(srv, &mut ws, "Celular").await;
    autenticar_em_ws(&mut ws, &desafio, &aparelho_id, &chave).await;
    (ws, aparelho_id, chave, desafio)
}

fn montar_pressionar(
    chave: &ChaveAparelho,
    desafio: &str,
    botao_id: &str,
    seq: u32,
    contador: u64,
) -> String {
    let mac = calcular_mac_pressionar(chave, desafio, botao_id, seq, contador);
    serde_json::json!({
        "tipo": "pressionar",
        "botaoId": botao_id,
        "seq": seq,
        "contador": contador,
        "mac": mac,
    })
    .to_string()
}

#[tokio::test]
async fn recebe_ola_com_desafio_unico_pareia_autentica_e_processa_toque() {
    let mut srv = ServidorTeste::iniciar().await;

    let mut ws1 = conectar_ws(srv.porta).await.expect("conectar WS 1");
    let (aparelho_id, chave, desafio_1) =
        parear_aparelho_com_segredo(&mut srv, &mut ws1, "Pixel 8").await;
    autenticar_em_ws(&mut ws1, &desafio_1, &aparelho_id, &chave).await;

    ws1.send(Message::text(montar_pressionar(
        &chave, &desafio_1, "teste", 1, 1,
    )))
    .await
    .expect("enviar pressionar");

    assert_eq!(
        ler_mensagem_servidor(&mut ws1).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );

    let evento = tokio::time::timeout(Duration::from_secs(1), srv.eventos.recv())
        .await
        .expect("timeout aguardando evento")
        .expect("evento no canal");
    assert_eq!(
        evento,
        EventoPainel::Toque {
            aparelho_id: aparelho_id.clone(),
            botao_id: "teste".to_owned(),
            seq: 1,
        }
    );

    // Segunda conexão recebe desafio distinto e se autentica sem parear de novo.
    let mut ws2 = conectar_ws(srv.porta).await.expect("conectar WS 2");
    let desafio_2 = ler_ola(&mut ws2).await;
    assert_ne!(desafio_1, desafio_2);
    autenticar_em_ws(&mut ws2, &desafio_2, &aparelho_id, &chave).await;

    let _ = ws1.close(None).await;
    let _ = ws2.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn pareamento_por_codigo_sem_hifen_e_minusculo_funciona() {
    let mut srv = ServidorTeste::iniciar().await;
    let mut ws = conectar_ws(srv.porta).await.expect("conectar");
    let desafio = ler_ola(&mut ws).await;

    let (convite, _) = srv.acesso.criar_convite().expect("convite");
    let codigo_sujo = convite.codigo().replace('-', "").to_lowercase();

    let msg = serde_json::json!({
        "tipo": "parear",
        "codigo": codigo_sujo,
        "nome": "iPhone",
    });
    ws.send(Message::text(msg.to_string())).await.unwrap();

    assert!(matches!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::AguardandoConfirmacao
    ));

    let pedido_id = match srv.eventos.recv().await.expect("pedido") {
        EventoPainel::PedidoPareamento { pedido_id, .. } => pedido_id,
        outro => panic!("inesperado: {outro:?}"),
    };
    srv.acesso.responder_pedido(&pedido_id, true).unwrap();

    let (aparelho_id, chave_b64) = match ler_mensagem_servidor(&mut ws).await {
        MensagemServidor::Pareado { aparelho_id, chave } => (aparelho_id, chave),
        outro => panic!("inesperado: {outro:?}"),
    };
    let chave = ChaveAparelho::de_base64url(&chave_b64).unwrap();
    autenticar_em_ws(&mut ws, &desafio, &aparelho_id, &chave).await;

    let _ = ws.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn toque_sem_parear_ou_mensagem_antes_de_autenticar_sao_recusados_e_fecham() {
    let mut srv = ServidorTeste::iniciar().await;

    let mut ws = conectar_ws(srv.porta).await.expect("conectar");
    let _ = ler_ola(&mut ws).await;

    ws.send(Message::text(
        r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":"falso"}"#,
    ))
    .await
    .unwrap();

    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::NaoAutenticado,
        }
    );
    esperar_fechamento(&mut ws).await;
    assert!(srv.eventos.try_recv().is_err());

    // Quadro binário antes de autenticar também retorna nao_autenticado e fecha.
    let mut ws_bin = conectar_ws(srv.porta).await.expect("conectar");
    let _ = ler_ola(&mut ws_bin).await;
    ws_bin.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_bin).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::NaoAutenticado,
        }
    );
    esperar_fechamento(&mut ws_bin).await;

    srv.encerrar().await;
}

#[tokio::test]
async fn convite_expirado_substituido_usado_e_cinco_erros_falham_com_mesmo_codigo() {
    let srv = ServidorTeste::iniciar_com_seguranca(ConfigSeguranca {
        validade_convite: Duration::from_millis(80),
        prazo_confirmacao: Duration::from_secs(5),
        prazo_autenticacao: Duration::from_secs(5),
    })
    .await;

    // 1) Convite expirado
    let mut ws = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws).await;
    let (expirado, _) = srv.acesso.criar_convite().unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;

    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": expirado.segredo(),
            "nome": "Celular"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    // 2) Convite substituído
    let (antigo, _) = srv.acesso.criar_convite().unwrap();
    let (_novo, _) = srv.acesso.criar_convite().unwrap();
    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": antigo.segredo(),
            "nome": "Celular"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    // 3) 5 erros invalidam o convite (6ª tentativa mesmo com segredo certo falha)
    let (vitima, _) = srv.acesso.criar_convite().unwrap();
    for _ in 0..5 {
        ws.send(Message::text(
            r#"{"tipo":"parear","codigo":"000000000000","nome":"Celular"}"#,
        ))
        .await
        .unwrap();
        assert_eq!(
            ler_mensagem_servidor(&mut ws).await,
            MensagemServidor::Erro {
                codigo: CodigoErroProtocolo::PareamentoInvalido,
            }
        );
    }
    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": vitima.segredo(),
            "nome": "Celular"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );
    let _ = ws.close(None).await;

    // 4) Convite já usado não pode ser reutilizado
    let srv_longo = ServidorTeste::iniciar().await;
    let mut srv_longo = srv_longo;
    let (usado, _) = srv_longo.acesso.criar_convite().unwrap();
    let mut ws_a = conectar_ws(srv_longo.porta).await.unwrap();
    let _ = ler_ola(&mut ws_a).await;
    ws_a.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": usado.segredo(),
            "nome": "A"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws_a).await,
        MensagemServidor::AguardandoConfirmacao
    ));
    let pedido_id = match srv_longo.eventos.recv().await.unwrap() {
        EventoPainel::PedidoPareamento { pedido_id, .. } => pedido_id,
        outro => panic!("inesperado: {outro:?}"),
    };
    srv_longo.acesso.responder_pedido(&pedido_id, true).unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws_a).await,
        MensagemServidor::Pareado { .. }
    ));

    let mut ws_b = conectar_ws(srv_longo.porta).await.unwrap();
    let _ = ler_ola(&mut ws_b).await;
    ws_b.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": usado.segredo(),
            "nome": "B"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_b).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    let _ = ws_a.close(None).await;
    let _ = ws_b.close(None).await;
    srv.encerrar().await;
    srv_longo.encerrar().await;
}

#[tokio::test]
async fn limite_global_de_pareamento_retorna_pareamento_limite_e_fecha() {
    let srv = ServidorTeste::iniciar().await;
    let _ = srv.acesso.criar_convite().unwrap();

    let mut ws = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws).await;

    for i in 0..LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO {
        if i == 4 {
            let _ = srv.acesso.criar_convite().unwrap();
        }
        ws.send(Message::text(
            r#"{"tipo":"parear","codigo":"000000000000","nome":"Celular"}"#,
        ))
        .await
        .unwrap();
        assert_eq!(
            ler_mensagem_servidor(&mut ws).await,
            MensagemServidor::Erro {
                codigo: CodigoErroProtocolo::PareamentoInvalido,
            }
        );
    }

    ws.send(Message::text(
        r#"{"tipo":"parear","codigo":"000000000000","nome":"Celular"}"#,
    ))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoLimite,
        }
    );
    esperar_fechamento(&mut ws).await;

    srv.encerrar().await;
}

#[tokio::test]
async fn recusa_e_prazo_confirmacao_retornam_pareamento_recusado_e_invalidam_convite() {
    let mut srv = ServidorTeste::iniciar_com_seguranca(ConfigSeguranca {
        validade_convite: Duration::from_secs(30),
        prazo_confirmacao: Duration::from_millis(120),
        prazo_autenticacao: Duration::from_secs(10),
    })
    .await;

    // 1) Recusa explícita
    let (c1, _) = srv.acesso.criar_convite().unwrap();
    let mut ws1 = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws1).await;
    ws1.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": c1.segredo(),
            "nome": "Recusado"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws1).await,
        MensagemServidor::AguardandoConfirmacao
    ));
    let p1 = match srv.eventos.recv().await.unwrap() {
        EventoPainel::PedidoPareamento { pedido_id, .. } => pedido_id,
        outro => panic!("inesperado: {outro:?}"),
    };
    srv.acesso.responder_pedido(&p1, false).unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws1).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoRecusado,
        }
    );
    esperar_fechamento(&mut ws1).await;

    // Convite recusado não funciona mais.
    let mut ws_check = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws_check).await;
    ws_check
        .send(Message::text(
            serde_json::json!({
                "tipo": "parear",
                "segredo": c1.segredo(),
                "nome": "Outro"
            })
            .to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_check).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );
    let _ = ws_check.close(None).await;

    // 2) Prazo de confirmação esgotado
    let (c2, _) = srv.acesso.criar_convite().unwrap();
    let mut ws2 = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws2).await;
    ws2.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": c2.segredo(),
            "nome": "Lento"
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws2).await,
        MensagemServidor::AguardandoConfirmacao
    ));

    let _ = srv.eventos.recv().await.unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws2).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoRecusado,
        }
    );
    esperar_fechamento(&mut ws2).await;

    srv.encerrar().await;
}

#[tokio::test]
async fn prova_errada_desconhecido_e_revogado_respondem_igual_nao_autorizado_e_fecham() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, aparelho_id, chave, _desafio) = conectar_e_autenticar(&mut srv).await;
    let _ = ws.close(None).await;

    // 1) Prova errada
    let mut ws_errado = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws_errado).await;
    ws_errado
        .send(Message::text(
            serde_json::json!({
                "tipo": "autenticar",
                "aparelhoId": aparelho_id,
                "prova": "prova-errada",
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let resp_errada = ler_mensagem_servidor(&mut ws_errado).await;
    esperar_fechamento(&mut ws_errado).await;

    // 2) Aparelho desconhecido
    let mut ws_desconhecido = conectar_ws(srv.porta).await.unwrap();
    let desafio_desc = ler_ola(&mut ws_desconhecido).await;
    let prova_desc = calcular_prova_autenticacao(&chave, &desafio_desc);
    ws_desconhecido
        .send(Message::text(
            serde_json::json!({
                "tipo": "autenticar",
                "aparelhoId": "nao-existe",
                "prova": prova_desc,
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let resp_desconhecido = ler_mensagem_servidor(&mut ws_desconhecido).await;
    esperar_fechamento(&mut ws_desconhecido).await;

    // 3) Aparelho revogado
    assert!(srv.acesso.revogar_aparelho(&aparelho_id).unwrap());
    let mut ws_revogado = conectar_ws(srv.porta).await.unwrap();
    let desafio_rev = ler_ola(&mut ws_revogado).await;
    let prova_rev = calcular_prova_autenticacao(&chave, &desafio_rev);
    ws_revogado
        .send(Message::text(
            serde_json::json!({
                "tipo": "autenticar",
                "aparelhoId": aparelho_id,
                "prova": prova_rev,
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let resp_revogado = ler_mensagem_servidor(&mut ws_revogado).await;
    esperar_fechamento(&mut ws_revogado).await;

    let esperado = MensagemServidor::Erro {
        codigo: CodigoErroProtocolo::NaoAutorizado,
    };
    assert_eq!(resp_errada, esperado);
    assert_eq!(resp_desconhecido, esperado);
    assert_eq!(resp_revogado, esperado);

    srv.encerrar().await;
}

#[tokio::test]
async fn prazo_de_autenticacao_fecha_conexao_nao_autenticada() {
    let srv = ServidorTeste::iniciar_com_seguranca(ConfigSeguranca {
        validade_convite: Duration::from_secs(30),
        prazo_confirmacao: Duration::from_secs(30),
        prazo_autenticacao: Duration::from_millis(100),
    })
    .await;

    let mut ws = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws).await;

    esperar_fechamento(&mut ws).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn contador_zero_repetido_menor_e_mac_errado_rejeitam_e_fecham() {
    let mut srv = ServidorTeste::iniciar().await;

    // Contador 0
    let (mut ws0, _id, chave, desafio) = conectar_e_autenticar(&mut srv).await;
    ws0.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 1, 0,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws0).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemRejeitada,
        }
    );
    esperar_fechamento(&mut ws0).await;

    // Contador repetido (2 depois 2)
    let mut ws_rep = conectar_ws(srv.porta).await.unwrap();
    let d_rep = ler_ola(&mut ws_rep).await;
    autenticar_em_ws(&mut ws_rep, &d_rep, &_id, &chave).await;
    ws_rep
        .send(Message::text(montar_pressionar(
            &chave, &d_rep, "teste", 1, 2,
        )))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_rep).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );
    let _ = srv.eventos.recv().await.unwrap();

    ws_rep
        .send(Message::text(montar_pressionar(
            &chave, &d_rep, "teste", 2, 2,
        )))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_rep).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemRejeitada,
        }
    );
    esperar_fechamento(&mut ws_rep).await;

    // Contador menor (5 depois 4)
    let mut ws_men = conectar_ws(srv.porta).await.unwrap();
    let d_men = ler_ola(&mut ws_men).await;
    autenticar_em_ws(&mut ws_men, &d_men, &_id, &chave).await;
    ws_men
        .send(Message::text(montar_pressionar(
            &chave, &d_men, "teste", 1, 5,
        )))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_men).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );
    let _ = srv.eventos.recv().await.unwrap();

    ws_men
        .send(Message::text(montar_pressionar(
            &chave, &d_men, "teste", 2, 4,
        )))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_men).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemRejeitada,
        }
    );
    esperar_fechamento(&mut ws_men).await;

    // MAC errado
    let mut ws_mac = conectar_ws(srv.porta).await.unwrap();
    let d_mac = ler_ola(&mut ws_mac).await;
    autenticar_em_ws(&mut ws_mac, &d_mac, &_id, &chave).await;
    ws_mac
        .send(Message::text(
            r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":"mac_adulterado"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_mac).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemRejeitada,
        }
    );
    esperar_fechamento(&mut ws_mac).await;

    srv.encerrar().await;
}

#[tokio::test]
async fn parear_depois_de_autenticar_e_recusado() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, _id, _chave, _desafio) = conectar_e_autenticar(&mut srv).await;
    let (convite, _) = srv.acesso.criar_convite().unwrap();

    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": convite.segredo(),
            "nome": "Outro"
        })
        .to_string(),
    ))
    .await
    .unwrap();

    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    let _ = ws.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn revogacao_fecha_sessao_autenticada_ativa_na_hora() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, aparelho_id, _chave, _desafio) = conectar_e_autenticar(&mut srv).await;

    assert!(srv.acesso.revogar_aparelho(&aparelho_id).unwrap());

    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::NaoAutorizado,
        }
    );
    let fechamento = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando fechamento da revogação");
    match fechamento {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), 1008);
            assert_eq!(frame.reason.as_str(), "aparelho_revogado");
        }
        outro => panic!("esperava close 1008 aparelho_revogado, recebeu {outro:?}"),
    }

    srv.encerrar().await;
}

#[tokio::test]
async fn origin_falso_no_parear_retorna_403() {
    let srv = ServidorTeste::iniciar().await;
    match conectar_ws_com_origin(srv.porta, "http://evil.example").await {
        Err(WsError::Http(resp)) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        outro => panic!("esperava HTTP 403 com Origin falso, recebeu {outro:?}"),
    }
    srv.encerrar().await;
}

#[tokio::test]
async fn mensagem_invalida_e_binario_apos_autenticar_respondem_erro_e_mantem_conexao() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, aparelho_id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    ws.send(Message::text(
        r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":"m","extra":1}"#,
    ))
    .await
    .expect("enviar mensagem com campo desconhecido");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemInvalida,
        }
    );

    ws.send(Message::binary(vec![1_u8, 2, 3]))
        .await
        .expect("enviar quadro binário");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::MensagemInvalida,
        }
    );

    // A conexão continua funcional após os erros de formato.
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "ok", 2, 1,
    )))
    .await
    .expect("enviar toque válido após erros");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 2,
            ok: true,
            erro: None,
        }
    );
    assert_eq!(
        srv.eventos.recv().await,
        Some(EventoPainel::Toque {
            aparelho_id,
            botao_id: "ok".to_owned(),
            seq: 2,
        })
    );

    let _ = ws.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn limite_de_tamanho_recusa_mensagem_maior_que_4096_bytes() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, _id, _chave, _desafio) = conectar_e_autenticar(&mut srv).await;

    let payload_grande = "x".repeat(TAMANHO_MAXIMO_MENSAGEM + 64);
    let _ = ws.send(Message::text(payload_grande)).await;

    let proximo = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando encerramento por tamanho");

    match proximo {
        None | Some(Err(_)) | Some(Ok(Message::Close(_))) => {}
        Some(Ok(outro)) => panic!("esperava erro ou fechamento por tamanho, recebeu: {outro:?}"),
    }

    srv.encerrar().await;
}

#[tokio::test]
async fn limite_de_taxa_encerra_na_21a_mensagem() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, _id, chave, _desafio) = conectar_e_autenticar(&mut srv).await;

    // A 1ª mensagem da conexão foi `autenticar`, ou 1..=20 se contar depois; vamos enviar até atingir 20 na janela.
    // Como `autenticar` foi a 1ª mensagem na janela (ou `parear` + `autenticar` foram 2), reconectamos e fazemos apenas `autenticar` (1ª) + 19 `pressionar` = 20, e a 21ª excede.
    let _ = ws.close(None).await;

    let mut ws2 = conectar_ws(srv.porta).await.unwrap();
    let d2 = ler_ola(&mut ws2).await;
    autenticar_em_ws(&mut ws2, &d2, &_id, &chave).await;

    for seq in 1..=(LIMITE_MENSAGENS_POR_SEGUNDO as u32 - 1) {
        let msg = montar_pressionar(&chave, &d2, "teste", seq, u64::from(seq));
        ws2.send(Message::text(msg))
            .await
            .expect("enviar dentro do limite");
        assert_eq!(
            ler_mensagem_servidor(&mut ws2).await,
            MensagemServidor::Resultado {
                seq,
                ok: true,
                erro: None,
            }
        );
    }

    let msg_21 = montar_pressionar(&chave, &d2, "teste", 20, 20);
    ws2.send(Message::text(msg_21))
        .await
        .expect("enviar 21ª mensagem");

    assert_eq!(
        ler_mensagem_servidor(&mut ws2).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::LimiteExcedido,
        }
    );

    esperar_fechamento(&mut ws2).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn limite_de_oito_conexoes_retorna_503_e_libera_vaga_ao_desconectar() {
    let srv = ServidorTeste::iniciar().await;
    let mut conexoes = Vec::with_capacity(LIMITE_CONEXOES_WS);

    for _ in 0..LIMITE_CONEXOES_WS {
        let mut ws = conectar_ws(srv.porta)
            .await
            .expect("abrir uma das 8 conexões permitidas");
        let _ = ler_ola(&mut ws).await;
        conexoes.push(ws);
    }

    match conectar_ws(srv.porta).await {
        Err(WsError::Http(resposta)) => {
            assert_eq!(resposta.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        Err(outro) => panic!("esperava HTTP 503 na 9ª conexão, recebeu erro: {outro:?}"),
        Ok(_) => panic!("a 9ª conexão deveria ser recusada com 503"),
    }

    let mut primeira = conexoes.remove(0);
    let _ = primeira.close(None).await;
    drop(primeira);

    let mut reconectada = None;
    for _ in 0..20 {
        if let Ok(ws) = conectar_ws(srv.porta).await {
            reconectada = Some(ws);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let mut nova_ws = reconectada.expect("vaga deveria ter sido liberada após desconexão");
    let _ = ler_ola(&mut nova_ws).await;

    let _ = nova_ws.close(None).await;
    for mut ws in conexoes {
        let _ = ws.close(None).await;
    }
    srv.encerrar().await;
}

#[tokio::test]
async fn canal_de_eventos_cheio_ou_fechado_nao_impede_execucao_da_acao() {
    let mut srv = ServidorTeste::iniciar_com_capacidade(1).await;
    let (mut ws, _aparelho_id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 1, 1,
    )))
    .await
    .expect("enviar 1º toque para encher o canal");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );

    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 2, 2,
    )))
    .await
    .expect("enviar 2º toque com canal cheio");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 2,
            ok: true,
            erro: None,
        }
    );

    srv.eventos.close();
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 3, 3,
    )))
    .await
    .expect("enviar 3º toque com canal fechado");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 3,
            ok: true,
            erro: None,
        }
    );
    assert_eq!(srv.executor.chamadas().len(), 3);

    let _ = ws.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn encerrar_fecha_websocket_aberto_em_tempo_limitado() {
    let servidor = ServidorTeste::iniciar().await;
    let mut ws = conectar_ws(servidor.porta).await.expect("conectar");
    let _ = ler_ola(&mut ws).await;

    let mut travado = TcpStream::connect(("127.0.0.1", servidor.porta))
        .await
        .expect("conectar TCP");
    tokio::io::AsyncWriteExt::write_all(&mut travado, b"GET / HTTP/1.1\r\n")
        .await
        .expect("enviar requisição parcial");

    let porta = servidor.porta;
    tokio::time::timeout(Duration::from_secs(5), servidor.encerrar())
        .await
        .expect("encerramento deve ter prazo");

    let fim = tokio::time::timeout(Duration::from_secs(1), ws.next())
        .await
        .expect("WebSocket deve ser fechado");
    match fim {
        Some(Ok(Message::Close(Some(quadro)))) => assert_eq!(u16::from(quadro.code), 1001),
        outro => panic!("esperado fechamento 1001, recebido {outro:?}"),
    }
    assert!(conectar_ws(porta).await.is_err());
}

#[tokio::test]
async fn pings_contam_no_limite_de_taxa() {
    let servidor = ServidorTeste::iniciar().await;
    let mut ws = conectar_ws(servidor.porta).await.expect("conectar");
    let _ = ler_ola(&mut ws).await;
    for _ in 0..=LIMITE_MENSAGENS_POR_SEGUNDO {
        ws.send(Message::Ping(Vec::new().into()))
            .await
            .expect("enviar ping");
    }
    let excedeu = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(msg)) = ws.next().await {
            if matches!(&msg, Message::Text(t) if t.as_str().contains("limite_excedido")) {
                return true;
            }
        }
        false
    })
    .await
    .expect("resposta ao excesso de pings");
    assert!(excedeu);
    servidor.encerrar().await;
}

#[tokio::test]
async fn convite_usb_pareia_direto_sem_confirmacao_com_nome_do_pc_e_uso_unico() {
    let mut srv = ServidorTeste::iniciar().await;
    let convite = srv
        .acesso
        .criar_convite_usb("SM A155M")
        .expect("criar convite usb");

    let mut ws = conectar_ws(srv.porta).await.expect("conectar WS");
    let desafio = ler_ola(&mut ws).await;

    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": convite.segredo(),
            "nome": "Nome Do Celular Ignorado",
        })
        .to_string(),
    ))
    .await
    .expect("enviar parear usb");

    // Deve responder diretamente com `pareado`, sem `aguardando_confirmacao`.
    let (aparelho_id, chave_b64) = match ler_mensagem_servidor(&mut ws).await {
        MensagemServidor::Pareado { aparelho_id, chave } => (aparelho_id, chave),
        outro => panic!("esperava Pareado direto no USB, recebeu {outro:?}"),
    };
    let chave = ChaveAparelho::de_base64url(&chave_b64).expect("chave válida");

    // Evento emitido deve ser AparelhoPareado (sem PedidoPareamento) com o nome lido no PC.
    let evento = tokio::time::timeout(Duration::from_secs(1), srv.eventos.recv())
        .await
        .expect("timeout aguardando AparelhoPareado")
        .expect("evento no canal");
    assert_eq!(
        evento,
        EventoPainel::AparelhoPareado {
            aparelho_id: aparelho_id.clone(),
            nome: "SM A155M".to_owned(),
        }
    );

    let lista = srv.acesso.listar_aparelhos();
    assert_eq!(lista.len(), 1);
    assert_eq!(lista[0].aparelho_id, aparelho_id);
    assert_eq!(lista[0].nome, "SM A155M");

    // Autentica na mesma conexão e processa toque normalmente.
    autenticar_em_ws(&mut ws, &desafio, &aparelho_id, &chave).await;
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 1, 1,
    )))
    .await
    .expect("enviar toque após pareamento USB");
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );

    // Reuso do mesmo segredo USB em outra conexão deve ser recusado.
    let mut ws_reuso = conectar_ws(srv.porta).await.expect("conectar WS 2");
    let _ = ler_ola(&mut ws_reuso).await;
    ws_reuso
        .send(Message::text(
            serde_json::json!({
                "tipo": "parear",
                "segredo": convite.segredo(),
                "nome": "Outro",
            })
            .to_string(),
        ))
        .await
        .expect("enviar reuso");
    assert_eq!(
        ler_mensagem_servidor(&mut ws_reuso).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    let _ = ws.close(None).await;
    let _ = ws_reuso.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn convite_usb_recusa_codigo_expira_e_nao_invalida_convite_qr_ativo() {
    let srv = ServidorTeste::iniciar_com_seguranca(ConfigSeguranca {
        validade_convite: Duration::from_millis(80),
        prazo_confirmacao: Duration::from_secs(5),
        prazo_autenticacao: Duration::from_secs(5),
    })
    .await;

    // 1) Convite USB expirado falha com PareamentoInvalido.
    let expirado = srv.acesso.criar_convite_usb("Pixel 8").unwrap();
    tokio::time::sleep(Duration::from_millis(120)).await;
    let mut ws_exp = conectar_ws(srv.porta).await.unwrap();
    let _ = ler_ola(&mut ws_exp).await;
    ws_exp
        .send(Message::text(
            serde_json::json!({
                "tipo": "parear",
                "segredo": expirado.segredo(),
                "nome": "Celular",
            })
            .to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_exp).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );

    // 2) Tentativa por código não pareia quando apenas convite USB existe.
    let _usb = srv.acesso.criar_convite_usb("Pixel 8").unwrap();
    ws_exp
        .send(Message::text(
            r#"{"tipo":"parear","codigo":"000000000000","nome":"Celular"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws_exp).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::PareamentoInvalido,
        }
    );
    let _ = ws_exp.close(None).await;

    // 3) Convite QR criado antes do convite USB continua exigindo confirmação no PC.
    let srv_longo = ServidorTeste::iniciar().await;
    let mut srv_longo = srv_longo;
    let (convite_qr, _) = srv_longo.acesso.criar_convite().unwrap();
    let _convite_usb = srv_longo.acesso.criar_convite_usb("Galaxy").unwrap();

    let mut ws_qr = conectar_ws(srv_longo.porta).await.unwrap();
    let _ = ler_ola(&mut ws_qr).await;
    ws_qr
        .send(Message::text(
            serde_json::json!({
                "tipo": "parear",
                "segredo": convite_qr.segredo(),
                "nome": "iPhone",
            })
            .to_string(),
        ))
        .await
        .unwrap();

    assert!(matches!(
        ler_mensagem_servidor(&mut ws_qr).await,
        MensagemServidor::AguardandoConfirmacao
    ));
    let pedido_id = match srv_longo.eventos.recv().await.unwrap() {
        EventoPainel::PedidoPareamento { pedido_id, nome } => {
            assert_eq!(nome, "iPhone");
            pedido_id
        }
        outro => panic!("esperava PedidoPareamento para convite QR, recebeu {outro:?}"),
    };
    srv_longo.acesso.responder_pedido(&pedido_id, true).unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws_qr).await,
        MensagemServidor::Pareado { .. }
    ));

    let _ = ws_qr.close(None).await;
    srv.encerrar().await;
    srv_longo.encerrar().await;
}

#[tokio::test]
async fn layout_enviado_apos_autenticar_e_apos_salvar_sem_acao_para_todos_autenticados() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws1, aparelho_id, chave, _d1) = conectar_e_autenticar(&mut srv).await;

    let mut ws2 = conectar_ws(srv.porta).await.expect("conectar ws2");
    let d2 = ler_ola(&mut ws2).await;
    let inicial_ws2 = autenticar_em_ws(&mut ws2, &d2, &aparelho_id, &chave).await;
    assert_eq!(inicial_ws2.revisao, 2);
    assert_eq!(inicial_ws2.paginas[0].botoes.len(), 2);

    let caminho_secreto = if cfg!(windows) {
        r"C:\Segredos\app.exe".to_owned()
    } else {
        "/opt/segredos/app-interno".to_owned()
    };

    let novo_layout = ConfigLayout {
        grade: Grade {
            linhas: 2,
            colunas: 4,
        },
        paginas: vec![PaginaConfig {
            id: "pag1".to_owned(),
            nome: "Atalhos".to_owned(),
            botoes: vec![BotaoConfig {
                id: "btn_prog".to_owned(),
                linha: 1,
                coluna: 2,
                rotulo: "Editor".to_owned(),
                cor: "#10b981".to_owned(),
                acao: AcaoBotao::Programa {
                    caminho: caminho_secreto.clone(),
                    argumentos: vec!["--flag-secreta".to_owned()],
                },
            }],
        }],
    };
    srv.layout.salvar(novo_layout).expect("salvar novo layout");

    for ws in [&mut ws1, &mut ws2] {
        let texto = ler_texto_servidor(ws).await;
        assert!(!texto.contains("acao"));
        assert!(!texto.contains(&caminho_secreto));
        assert!(!texto.contains("--flag-secreta"));

        let msg: MensagemServidor = serde_json::from_str(&texto).unwrap();
        match msg {
            MensagemServidor::Layout {
                revisao,
                grade,
                paginas,
            } => {
                assert_eq!(revisao, 3);
                assert_eq!(
                    grade,
                    Grade {
                        linhas: 2,
                        colunas: 4
                    }
                );
                assert_eq!(paginas.len(), 1);
                assert_eq!(paginas[0].botoes[0].id, "btn_prog");
                assert_eq!(paginas[0].botoes[0].rotulo, "Editor");
            }
            outro => panic!("esperava Layout após salvar, recebeu {outro:?}"),
        }
    }

    let _ = ws1.close(None).await;
    let _ = ws2.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn pressionar_executa_com_argumentos_separados_trata_desconhecido_e_falha_sem_vazar_caminho()
{
    let mut srv = ServidorTeste::iniciar().await;

    let caminho_secreto = if cfg!(windows) {
        r"C:\Apps\ferramenta.exe".to_owned()
    } else {
        "/opt/ferramenta/binario-privado".to_owned()
    };

    srv.layout
        .salvar(ConfigLayout {
            grade: Grade::default(),
            paginas: vec![PaginaConfig {
                id: "p1".to_owned(),
                nome: "Principal".to_owned(),
                botoes: vec![BotaoConfig {
                    id: "prog_1".to_owned(),
                    linha: 0,
                    coluna: 0,
                    rotulo: "Abrir".to_owned(),
                    cor: "#0ea5e9".to_owned(),
                    acao: AcaoBotao::Programa {
                        caminho: caminho_secreto.clone(),
                        argumentos: vec!["--usuario".to_owned(), "fabio pacheco".to_owned()],
                    },
                }],
            }],
        })
        .unwrap();

    let (mut ws, _id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    // 1) Botão existente chama executor falso com argumentos separados.
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "prog_1", 1, 1,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );
    assert_eq!(
        srv.executor.chamadas(),
        vec![AcaoBotao::Programa {
            caminho: caminho_secreto.clone(),
            argumentos: vec!["--usuario".to_owned(), "fabio pacheco".to_owned()],
        }]
    );

    // 2) Botão desconhecido não chama executor e responde botao_desconhecido.
    ws.send(Message::text(montar_pressionar(
        &chave,
        &desafio,
        "nao_existe",
        2,
        2,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 2,
            ok: false,
            erro: Some(CodigoErroAcao::BotaoDesconhecido),
        }
    );
    assert_eq!(srv.executor.chamadas().len(), 1);

    // 3) Falha no executor responde acao_falhou sem vazar caminho ou argumentos.
    srv.executor.definir_falha(Some(ErroAcao::FalhaAoIniciar));
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "prog_1", 3, 3,
    )))
    .await
    .unwrap();
    let texto_erro = ler_texto_servidor(&mut ws).await;
    assert!(!texto_erro.contains(&caminho_secreto));
    assert!(!texto_erro.contains("fabio pacheco"));
    assert_eq!(
        serde_json::from_str::<MensagemServidor>(&texto_erro).unwrap(),
        MensagemServidor::Resultado {
            seq: 3,
            ok: false,
            erro: Some(CodigoErroAcao::AcaoFalhou),
        }
    );

    // 4) Tentativa de alterar config via WebSocket é recusada e não altera o layout.
    let antes = srv.layout.obter();
    for tentativa in [
        r#"{"tipo":"layout","grade":{"linhas":1,"colunas":1},"paginas":[]}"#,
        r#"{"tipo":"salvar_layout","grade":{"linhas":1,"colunas":1},"paginas":[]}"#,
    ] {
        ws.send(Message::text(tentativa)).await.unwrap();
        assert_eq!(
            ler_mensagem_servidor(&mut ws).await,
            MensagemServidor::Erro {
                codigo: CodigoErroProtocolo::MensagemInvalida,
            }
        );
    }
    assert_eq!(srv.layout.obter(), antes);

    let _ = ws.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn pressionar_atalho_usa_injetor_nao_expoe_no_layout_e_trata_indisponivel_e_ocupado() {
    let dir = TempDir::new().expect("criar pasta temporária");
    let config = ConfigServidor::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0, dir.path());
    let (tx, _rx) = mpsc::channel(64);
    let acesso = Arc::new(
        ControleAcesso::com_config(
            dir.path().join("aparelhos.json"),
            ConfigSeguranca::default(),
        )
        .expect("criar controle de acesso"),
    );
    let layout = Arc::new(
        GerenciadorLayout::carregar(dir.path().join("config.json")).expect("criar layout"),
    );
    layout
        .salvar(ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 2,
            },
            paginas: vec![PaginaConfig {
                id: "p1".to_owned(),
                nome: "Geral".to_owned(),
                botoes: vec![BotaoConfig {
                    id: "btn_mutar".to_owned(),
                    linha: 0,
                    coluna: 0,
                    rotulo: "Mutar".to_owned(),
                    cor: "#0ea5e9".to_owned(),
                    acao: AcaoBotao::Atalho {
                        modificadores: vec![ModificadorTecla::Shift, ModificadorTecla::Ctrl],
                        tecla: TeclaAtalho::M,
                    },
                }],
            }],
        })
        .expect("salvar layout com atalho");

    let injetor = Arc::new(InjetorFalso::novo());
    let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorSistema::com_injetor(Arc::clone(
        &injetor,
    )
        as Arc<dyn InjetorTeclas>));
    let servidor = vincular_servidor(
        config,
        tx,
        Arc::clone(&acesso),
        Arc::clone(&layout),
        executor,
    )
    .await
    .expect("vincular servidor");
    let porta = servidor.endereco_local().port();
    let (parar_tx, parar_rx) = oneshot::channel();
    let tarefa = tokio::spawn(async move {
        let _ = servidor
            .servir_ate(async move {
                let _ = parar_rx.await;
            })
            .await;
    });

    // Pareia um aparelho e confirma que o `layout` não vaza detalhes do atalho.
    let mut ws = conectar_ws(porta).await.expect("conectar WS");
    let desafio = ler_ola(&mut ws).await;
    let convite = acesso
        .criar_convite_usb("Celular Atalho")
        .expect("convite usb");
    ws.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": convite.segredo(),
            "nome": "Celular Atalho",
        })
        .to_string(),
    ))
    .await
    .unwrap();
    let (aparelho_id, chave_b64) = match ler_mensagem_servidor(&mut ws).await {
        MensagemServidor::Pareado { aparelho_id, chave } => (aparelho_id, chave),
        outro => panic!("esperava Pareado, recebeu {outro:?}"),
    };
    let chave = ChaveAparelho::de_base64url(&chave_b64).unwrap();
    let prova = calcular_prova_autenticacao(&chave, &desafio);
    ws.send(Message::text(
        serde_json::json!({
            "tipo": "autenticar",
            "aparelhoId": aparelho_id,
            "prova": prova,
        })
        .to_string(),
    ))
    .await
    .unwrap();
    assert!(matches!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Autenticado
    ));
    let texto_layout = ler_texto_servidor(&mut ws).await;
    assert!(!texto_layout.contains("acao"));
    assert!(!texto_layout.contains("atalho"));
    assert!(!texto_layout.contains("modificadores"));
    assert!(!texto_layout.contains("tecla"));
    assert!(!texto_layout.contains("ctrl"));
    assert!(!texto_layout.contains("shift"));

    // 1) Sucesso chama injetor com ordem canônica (ctrl, shift).
    ws.send(Message::text(montar_pressionar(
        &chave,
        &desafio,
        "btn_mutar",
        1,
        1,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );
    assert_eq!(
        injetor.chamadas(),
        vec![Atalho {
            modificadores: vec![ModificadorTecla::Ctrl, ModificadorTecla::Shift],
            tecla: TeclaAtalho::M,
        }]
    );

    // 2) Portal negado/ausente devolve código genérico `atalho_indisponivel`.
    injetor.definir_falha(Some(ErroTeclado::Indisponivel));
    ws.send(Message::text(montar_pressionar(
        &chave,
        &desafio,
        "btn_mutar",
        2,
        2,
    )))
    .await
    .unwrap();
    let texto_erro = ler_texto_servidor(&mut ws).await;
    assert!(!texto_erro.contains("ctrl"));
    assert!(!texto_erro.contains("shift"));
    assert_eq!(
        serde_json::from_str::<MensagemServidor>(&texto_erro).unwrap(),
        MensagemServidor::Resultado {
            seq: 2,
            ok: false,
            erro: Some(CodigoErroAcao::AtalhoIndisponivel),
        }
    );

    let _ = ws.close(None).await;
    let _ = parar_tx.send(());
    let _ = tarefa.await;
}

#[tokio::test]
async fn segundo_toque_simultaneo_em_atalho_recebe_ocupado() {
    struct InjetorLento {
        entrou_tx: tokio::sync::Notify,
        liberar_rx: tokio::sync::Notify,
    }
    impl InjetorTeclas for InjetorLento {
        fn enviar(&self, _atalho: &Atalho) -> Result<(), ErroTeclado> {
            self.entrou_tx.notify_one();
            let rt = tokio::runtime::Handle::current();
            rt.block_on(self.liberar_rx.notified());
            Ok(())
        }
    }

    let dir = TempDir::new().expect("tempdir");
    let config = ConfigServidor::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0, dir.path());
    let (tx, _rx) = mpsc::channel(64);
    let acesso = Arc::new(
        ControleAcesso::com_config(
            dir.path().join("aparelhos.json"),
            ConfigSeguranca::default(),
        )
        .unwrap(),
    );
    let layout = Arc::new(GerenciadorLayout::carregar(dir.path().join("config.json")).unwrap());
    layout
        .salvar(ConfigLayout {
            grade: Grade {
                linhas: 1,
                colunas: 1,
            },
            paginas: vec![PaginaConfig {
                id: "p1".to_owned(),
                nome: "Principal".to_owned(),
                botoes: vec![BotaoConfig {
                    id: "at_lento".to_owned(),
                    linha: 0,
                    coluna: 0,
                    rotulo: "Lento".to_owned(),
                    cor: "#0ea5e9".to_owned(),
                    acao: AcaoBotao::Atalho {
                        modificadores: vec![ModificadorTecla::Ctrl],
                        tecla: TeclaAtalho::T,
                    },
                }],
            }],
        })
        .unwrap();

    let injetor = Arc::new(InjetorLento {
        entrou_tx: tokio::sync::Notify::new(),
        liberar_rx: tokio::sync::Notify::new(),
    });
    let executor: Arc<dyn ExecutorAcoes> = Arc::new(ExecutorSistema::com_injetor(Arc::clone(
        &injetor,
    )
        as Arc<dyn InjetorTeclas>));
    let servidor = vincular_servidor(
        config,
        tx,
        Arc::clone(&acesso),
        Arc::clone(&layout),
        executor,
    )
    .await
    .unwrap();
    let porta = servidor.endereco_local().port();
    let (parar_tx, parar_rx) = oneshot::channel();
    let tarefa = tokio::spawn(async move {
        let _ = servidor
            .servir_ate(async move {
                let _ = parar_rx.await;
            })
            .await;
    });

    // Pareia e autentica duas conexões simultâneas.
    let mut ws1 = conectar_ws(porta).await.unwrap();
    let d1 = ler_ola(&mut ws1).await;
    let convite = acesso.criar_convite_usb("Celular 1").unwrap();
    ws1.send(Message::text(
        serde_json::json!({
            "tipo": "parear",
            "segredo": convite.segredo(),
            "nome": "Celular 1",
        })
        .to_string(),
    ))
    .await
    .unwrap();
    let (ap_id, chave_b64) = match ler_mensagem_servidor(&mut ws1).await {
        MensagemServidor::Pareado { aparelho_id, chave } => (aparelho_id, chave),
        outro => panic!("esperava Pareado, recebeu {outro:?}"),
    };
    let chave = ChaveAparelho::de_base64url(&chave_b64).unwrap();
    autenticar_em_ws(&mut ws1, &d1, &ap_id, &chave).await;

    let mut ws2 = conectar_ws(porta).await.unwrap();
    let d2 = ler_ola(&mut ws2).await;
    autenticar_em_ws(&mut ws2, &d2, &ap_id, &chave).await;

    // 1º toque fica retido dentro do injetor.
    ws1.send(Message::text(montar_pressionar(
        &chave, &d1, "at_lento", 1, 1,
    )))
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), injetor.entrou_tx.notified())
        .await
        .expect("1º toque deveria entrar no injetor");

    // 2º toque simultâneo recebe `ocupado` imediatamente.
    ws2.send(Message::text(montar_pressionar(
        &chave, &d2, "at_lento", 2, 1,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws2).await,
        MensagemServidor::Resultado {
            seq: 2,
            ok: false,
            erro: Some(CodigoErroAcao::Ocupado),
        }
    );

    // Libera o 1º toque e confirma conclusão com sucesso.
    injetor.liberar_rx.notify_one();
    assert_eq!(
        ler_mensagem_servidor(&mut ws1).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );

    let _ = ws1.close(None).await;
    let _ = ws2.close(None).await;
    let _ = parar_tx.send(());
    let _ = tarefa.await;
}

#[tokio::test]
async fn desconectar_sessao_envia_desconectado_pelo_pc_fecha_e_bloqueia_toque_posterior() {
    use std::collections::HashSet;

    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, aparelho_id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    // 1º toque antes da desconexão funciona normalmente.
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 1, 1,
    )))
    .await
    .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Resultado {
            seq: 1,
            ok: true,
            erro: None,
        }
    );
    assert!(matches!(
        srv.eventos.recv().await,
        Some(EventoPainel::Toque { seq: 1, .. })
    ));
    assert_eq!(srv.executor.chamadas().len(), 1);

    // Desconecta a sessão e imediatamente envia um `pressionar` válido antes mesmo de ler o erro.
    let (sessoes_encerradas, _) = srv
        .controle_sessoes
        .desconectar_exceto(&srv.acesso, &HashSet::new());
    assert_eq!(sessoes_encerradas, 1);
    let _ = ws
        .send(Message::text(montar_pressionar(
            &chave, &desafio, "teste", 2, 2,
        )))
        .await;

    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::DesconectadoPeloPc,
        }
    );
    let fechamento = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando fechamento após desconectar");
    match fechamento {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), 1000);
            assert_eq!(frame.reason.as_str(), "desconectado_pelo_pc");
        }
        None | Some(Err(_)) => {}
        Some(Ok(outro)) => panic!("esperava close 1000 desconectado_pelo_pc, recebeu {outro:?}"),
    }

    // Dá uma janela curta para garantir que nenhum toque posterior chegue ao executor ou canal.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(srv.executor.chamadas().len(), 1);
    assert!(srv.eventos.try_recv().is_err());

    // O aparelho permanece pareado e autentica novamente com a mesma chave.
    assert_eq!(srv.acesso.listar_aparelhos().len(), 1);
    let mut ws2 = conectar_ws(srv.porta).await.unwrap();
    let d2 = ler_ola(&mut ws2).await;
    autenticar_em_ws(&mut ws2, &d2, &aparelho_id, &chave).await;
    ws2.send(Message::text(montar_pressionar(&chave, &d2, "teste", 3, 1)))
        .await
        .unwrap();
    assert_eq!(
        ler_mensagem_servidor(&mut ws2).await,
        MensagemServidor::Resultado {
            seq: 3,
            ok: true,
            erro: None,
        }
    );
    assert_eq!(srv.executor.chamadas().len(), 2);

    let _ = ws2.close(None).await;
    srv.encerrar().await;
}

#[tokio::test]
async fn desconectar_exceto_fecha_conexao_nao_autenticada_e_impede_autenticacao() {
    use std::collections::HashSet;

    let mut srv = ServidorTeste::iniciar().await;
    let (ws_auth, aparelho_id, chave, _desafio_auth) = conectar_e_autenticar(&mut srv).await;
    let _ = ws_auth;

    let mut ws_pre = conectar_ws(srv.porta).await.unwrap();
    let desafio_pre = ler_ola(&mut ws_pre).await;

    let (_, pre_auth_encerradas) = srv
        .controle_sessoes
        .desconectar_exceto(&srv.acesso, &HashSet::new());
    assert_eq!(pre_auth_encerradas, 1);

    let prova = calcular_prova_autenticacao(&chave, &desafio_pre);
    let _ = ws_pre
        .send(Message::text(
            serde_json::json!({
                "tipo": "autenticar",
                "aparelhoId": aparelho_id,
                "prova": prova,
            })
            .to_string(),
        ))
        .await;

    let resposta = tokio::time::timeout(Duration::from_secs(2), ws_pre.next())
        .await
        .expect("timeout aguardando fechamento da conexão não autenticada");
    match resposta {
        None | Some(Ok(Message::Close(_))) | Some(Err(_)) => {}
        Some(Ok(outro)) => panic!("conexão não autenticada não deveria autenticar: {outro:?}"),
    }

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(srv.controle_sessoes.sessoes_ativas().is_empty());

    srv.encerrar().await;
}

/// Encerra a sessão com toques válidos ainda não lidos pelo servidor e confere que o celular
/// recebe o aviso e o Close, que o TCP termina sem reset e que nenhum toque é executado.
async fn verificar_encerramento_com_toques_pendentes(
    encerrar_sessao: impl FnOnce(&ServidorTeste, &str),
    codigo_erro: CodigoErroProtocolo,
    codigo_close: u16,
    motivo_close: &str,
) {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, aparelho_id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    encerrar_sessao(&srv, &aparelho_id);
    for n in 1..=5_u32 {
        ws.send(Message::text(montar_pressionar(
            &chave,
            &desafio,
            "teste",
            n,
            u64::from(n),
        )))
        .await
        .expect("enviar toque logo após o encerramento");
    }

    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: codigo_erro
        }
    );

    // O cliente ainda não leu o Close: este toque chega com o servidor já descartando.
    ws.send(Message::text(montar_pressionar(
        &chave, &desafio, "teste", 6, 6,
    )))
    .await
    .expect("a conexão deve continuar aberta até o cliente ler o Close");

    let fechamento = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando o Close");
    match fechamento {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), codigo_close);
            assert_eq!(frame.reason.as_str(), motivo_close);
        }
        outro => panic!("esperava close {codigo_close} {motivo_close}, recebeu {outro:?}"),
    }

    // `None` é o fim normal do TCP; um reset apareceria aqui como `Some(Err(_))`.
    let fim = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("timeout aguardando o fim da conexão");
    assert!(
        fim.is_none(),
        "a conexão deveria terminar sem reset: {fim:?}"
    );

    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(srv.executor.chamadas().is_empty());
    assert!(srv.eventos.try_recv().is_err());

    srv.encerrar().await;
}

fn desconectar_todas(srv: &ServidorTeste) {
    let (sessoes, _) = srv
        .controle_sessoes
        .desconectar_exceto(&srv.acesso, &std::collections::HashSet::new());
    assert_eq!(sessoes, 1);
}

#[tokio::test]
async fn desconectar_com_toques_pendentes_entrega_aviso_e_fecha_sem_reset() {
    verificar_encerramento_com_toques_pendentes(
        |srv, _| desconectar_todas(srv),
        CodigoErroProtocolo::DesconectadoPeloPc,
        1000,
        "desconectado_pelo_pc",
    )
    .await;
}

#[tokio::test]
async fn revogar_com_toques_pendentes_entrega_aviso_e_fecha_sem_reset() {
    verificar_encerramento_com_toques_pendentes(
        |srv, aparelho_id| assert!(srv.acesso.revogar_aparelho(aparelho_id).unwrap()),
        CodigoErroProtocolo::NaoAutorizado,
        1008,
        "aparelho_revogado",
    )
    .await;
}

#[tokio::test]
async fn cliente_que_envia_sem_parar_apos_desconectar_e_derrubado_no_prazo() {
    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, _aparelho_id, chave, desafio) = conectar_e_autenticar(&mut srv).await;

    desconectar_todas(&srv);
    let inicio = std::time::Instant::now();

    // Só envia: sem ler, o cliente nunca responde ao Close.
    let envio = async {
        for n in 1..=u32::MAX {
            let toque = montar_pressionar(&chave, &desafio, "teste", n, u64::from(n));
            if ws.send(Message::text(toque)).await.is_err() {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(3), envio)
        .await
        .expect("o servidor deveria derrubar o cliente que não para de enviar");

    let duracao = inicio.elapsed();
    assert!(
        (Duration::from_millis(900)..Duration::from_millis(2000)).contains(&duracao),
        "o prazo total de 1 s não foi respeitado: {duracao:?}"
    );
    assert!(srv.executor.chamadas().is_empty());
    assert!(srv.eventos.try_recv().is_err());

    srv.encerrar().await;
}

#[tokio::test]
async fn desligar_servidor_interrompe_espera_pelo_fechamento_do_cliente() {
    use tokio::io::AsyncReadExt;

    let mut srv = ServidorTeste::iniciar().await;
    let (mut ws, _aparelho_id, _chave, _desafio) = conectar_e_autenticar(&mut srv).await;

    desconectar_todas(&srv);
    let inicio = std::time::Instant::now();
    assert_eq!(
        ler_mensagem_servidor(&mut ws).await,
        MensagemServidor::Erro {
            codigo: CodigoErroProtocolo::DesconectadoPeloPc,
        }
    );

    // Lê o TCP direto, sem passar pelo WebSocket, para o cliente não responder ao Close.
    let mut restante = [0_u8; 256];
    let espera_curta = tokio::time::timeout(Duration::from_millis(100), async {
        while ws.get_mut().read(&mut restante).await.is_ok_and(|n| n > 0) {}
    })
    .await;
    assert!(
        espera_curta.is_err(),
        "o servidor deveria estar esperando o cliente fechar"
    );

    srv.encerrar().await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while ws.get_mut().read(&mut restante).await.is_ok_and(|n| n > 0) {}
    })
    .await
    .expect("a conexão deveria cair ao desligar o servidor");
    assert!(
        inicio.elapsed() < Duration::from_millis(800),
        "desligar deveria interromper a espera de 1 s: {:?}",
        inicio.elapsed()
    );
}
