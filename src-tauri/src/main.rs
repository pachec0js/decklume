#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Aplicativo do PC.

mod controle;
mod rede;

use std::net::Ipv4Addr;

use controle::{Controle, ConviteResposta, ErroComandoLayout, Estado};
use decklume_core::usb::{self, AdbDoSistema, Aparelho};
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

#[tauri::command]
async fn estado(controle: State<'_, Controle>) -> Result<Estado, String> {
    Ok(controle.estado().await)
}

#[tauri::command]
async fn listar_redes() -> Result<Vec<rede::Rede>, String> {
    rede::listar()
}

#[tauri::command]
async fn ligar_wifi(ip: Ipv4Addr, controle: State<'_, Controle>) -> Result<(), String> {
    controle.ligar_wifi(ip, &rede::listar()?).await
}

#[tauri::command]
async fn desligar_wifi(controle: State<'_, Controle>) -> Result<(), String> {
    controle.desligar_wifi().await;
    Ok(())
}

#[tauri::command]
async fn listar_usb() -> Result<Vec<Aparelho>, String> {
    usb::listar(&AdbDoSistema).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn conectar_usb(serial: String, controle: State<'_, Controle>) -> Result<(), String> {
    controle.conectar_usb(&AdbDoSistema, &serial).await
}

#[tauri::command]
async fn desconectar_usb(serial: String) -> Result<(), String> {
    usb::desconectar(&AdbDoSistema, &serial)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn criar_convite(controle: State<'_, Controle>) -> Result<ConviteResposta, String> {
    controle.criar_convite().await
}

#[tauri::command]
async fn cancelar_convite(controle: State<'_, Controle>) -> Result<(), String> {
    controle.cancelar_convite();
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

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let painel = app.path().resource_dir()?.join("painel");
            let (emissor, mut eventos) = mpsc::channel(64);
            let controle =
                tauri::async_runtime::block_on(Controle::iniciar(painel, PORTA_PADRAO, emissor))
                    .map_err(std::io::Error::other)?;
            app.manage(controle);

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
            ligar_wifi,
            desligar_wifi,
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
            testar_botao
        ])
        .run(tauri::generate_context!())
        .expect("falha ao iniciar o Decklume");
}
