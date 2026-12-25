#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Aplicativo do PC.

mod captura;
mod controle;
mod rede;

use std::net::Ipv4Addr;
use std::sync::Arc;

use captura::GerenciadorCaptura;
use controle::{
    AparelhoUsb, Controle, ConviteResposta, ErroComandoLayout, Estado, IntencaoLigar,
    ResultadoLigarWifi,
};
use decklume_core::usb::AdbDoSistema;
use decklume_core::{ConfigLayout, EventoPainel, PORTA_PADRAO, ResumoAparelho};
use serde::Serialize;
use tauri::{Emitter, Manager, State};
use tokio::sync::mpsc;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Toque {
    botao_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PedidoPareamentoEvento {
    pedido_id: String,
    nome: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PedidoPareamentoEncerradoEvento {
    pedido_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AparelhoPareadoEvento {
    aparelho_id: String,
    nome: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FalhaTecladoEvento {
    motivo: Option<String>,
}

#[tauri::command]
async fn estado(controle: State<'_, Controle>) -> Result<Estado, String> {
    Ok(controle.estado().await)
}

#[tauri::command]
async fn listar_redes(controle: State<'_, Controle>) -> Result<Vec<rede::RedePublica>, String> {
    Ok(controle.redes_publicas(&controle.ler_redes().await?).await)
}

#[tauri::command]
async fn pedir_wifi(controle: State<'_, Controle>) -> Result<(), String> {
    controle.pedir_wifi().await;
    Ok(())
}

#[tauri::command]
async fn ligar_wifi(
    ip: Ipv4Addr,
    intencao: IntencaoLigar,
    rede_id: u64,
    controle: State<'_, Controle>,
) -> Result<ResultadoLigarWifi, String> {
    controle
        .ligar_wifi(ip, intencao, rede_id, &controle.ler_redes().await?)
        .await
}

#[tauri::command]
async fn desligar_wifi(controle: State<'_, Controle>) -> Result<(), String> {
    controle.desligar_wifi().await;
    Ok(())
}

#[tauri::command]
async fn esquecer_rede_wifi(controle: State<'_, Controle>) -> Result<(), String> {
    controle.esquecer_rede_atual().await
}

#[tauri::command]
async fn listar_usb(controle: State<'_, Controle>) -> Result<Vec<AparelhoUsb>, String> {
    controle.listar_usb(&AdbDoSistema).await
}

#[tauri::command]
async fn conectar_usb(serial: String, controle: State<'_, Controle>) -> Result<(), String> {
    controle.conectar_usb(&AdbDoSistema, &serial).await
}

#[tauri::command]
async fn desconectar_usb(serial: String, controle: State<'_, Controle>) -> Result<(), String> {
    controle.desconectar_usb(&AdbDoSistema, &serial).await
}

#[tauri::command]
async fn criar_convite(controle: State<'_, Controle>) -> Result<ConviteResposta, String> {
    controle.criar_convite().await
}

#[tauri::command]
async fn cancelar_convite(controle: State<'_, Controle>) -> Result<(), String> {
    controle.cancelar_convite().await;
    Ok(())
}

#[tauri::command]
async fn responder_pareamento(
    pedido_id: String,
    aceitar: bool,
    controle: State<'_, Controle>,
) -> Result<Option<ResumoAparelho>, String> {
    controle.responder_pareamento(&pedido_id, aceitar)
}

#[tauri::command]
async fn listar_aparelhos(controle: State<'_, Controle>) -> Result<Vec<ResumoAparelho>, String> {
    Ok(controle.listar_aparelhos())
}

#[tauri::command]
async fn revogar_aparelho(
    aparelho_id: String,
    controle: State<'_, Controle>,
) -> Result<(), String> {
    controle.revogar_aparelho(&aparelho_id)
}

#[tauri::command]
async fn obter_layout(controle: State<'_, Controle>) -> Result<ConfigLayout, String> {
    Ok(controle.obter_layout())
}

#[tauri::command]
async fn salvar_layout(
    layout: ConfigLayout,
    controle: State<'_, Controle>,
) -> Result<ConfigLayout, ErroComandoLayout> {
    controle.salvar_layout(layout)
}

#[tauri::command]
async fn testar_botao(botao_id: String, controle: State<'_, Controle>) -> Result<(), String> {
    controle.testar_botao(&botao_id).await
}

#[tauri::command]
async fn iniciar_captura_teclado(
    captura: State<'_, Arc<GerenciadorCaptura>>,
) -> Result<(), String> {
    captura.iniciar().await
}

#[tauri::command]
async fn parar_captura_teclado(captura: State<'_, Arc<GerenciadorCaptura>>) -> Result<(), String> {
    captura.parar();
    Ok(())
}

fn main() {
    decklume_core::inicializar_logs();
    tauri::Builder::default()
        .setup(|app| {
            let janela_principal = app
                .get_webview_window("main")
                .ok_or_else(|| std::io::Error::other("janela principal não encontrada"))?;
            let captura = Arc::new(GerenciadorCaptura::para_janela(janela_principal.clone()));
            app.manage(Arc::clone(&captura));
            let captura_evento = Arc::clone(&captura);
            janela_principal.on_window_event(move |evento| {
                if matches!(
                    evento,
                    tauri::WindowEvent::Focused(false)
                        | tauri::WindowEvent::CloseRequested { .. }
                        | tauri::WindowEvent::Destroyed
                ) {
                    captura_evento.parar();
                }
            });

            let painel = app.path().resource_dir()?.join("painel");
            let (emissor, mut eventos) = mpsc::channel(64);
            let controle =
                tauri::async_runtime::block_on(Controle::iniciar(painel, PORTA_PADRAO, emissor))
                    .map_err(std::io::Error::other)?;
            let mut usb_alterado_rx = controle.assinar_usb_alterado();
            let mut wifi_alterado_rx = controle.assinar_wifi_alterado();
            let mut falhas_teclado_rx = controle.assinar_falhas_teclado();
            app.manage(controle);

            let janela_usb = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while usb_alterado_rx.changed().await.is_ok() {
                    let _ = janela_usb.emit("usb_alterado", ());
                }
            });

            let janela_wifi = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while wifi_alterado_rx.changed().await.is_ok() {
                    let _ = janela_wifi.emit("wifi_alterado", ());
                }
            });

            let janela_teclado = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while falhas_teclado_rx.changed().await.is_ok() {
                    let motivo = falhas_teclado_rx
                        .borrow_and_update()
                        .motivo
                        .map(|m| m.como_str().to_owned());
                    let _ = janela_teclado.emit("falha_teclado", FalhaTecladoEvento { motivo });
                }
            });

            let janela = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while let Some(evento) = eventos.recv().await {
                    match evento {
                        EventoPainel::Toque { botao_id, .. } => {
                            let _ = janela.emit("toque", Toque { botao_id });
                        }
                        EventoPainel::PedidoPareamento { pedido_id, nome } => {
                            let _ = janela.emit(
                                "pedido_pareamento",
                                PedidoPareamentoEvento { pedido_id, nome },
                            );
                        }
                        EventoPainel::PedidoPareamentoEncerrado { pedido_id } => {
                            let _ = janela.emit(
                                "pedido_pareamento_encerrado",
                                PedidoPareamentoEncerradoEvento { pedido_id },
                            );
                        }
                        EventoPainel::AparelhoPareado { aparelho_id, nome } => {
                            let _ = janela.emit(
                                "aparelho_pareado",
                                AparelhoPareadoEvento { aparelho_id, nome },
                            );
                        }
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            estado,
            listar_redes,
            pedir_wifi,
            ligar_wifi,
            desligar_wifi,
            esquecer_rede_wifi,
            listar_usb,
            conectar_usb,
            desconectar_usb,
            criar_convite,
            cancelar_convite,
            responder_pareamento,
            listar_aparelhos,
            revogar_aparelho,
            obter_layout,
            salvar_layout,
            testar_botao,
            iniciar_captura_teclado,
            parar_captura_teclado
        ])
        .run(tauri::generate_context!())
        .expect("falha ao iniciar o Decklume");
}
