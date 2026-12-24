//! Captura temporária de teclado para gravar atalhos do sistema no Linux Wayland.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::JoinHandle;

/// Tempo máximo que a captura de teclado pode permanecer ativa sem liberação explícita.
pub const PRAZO_CAPTURA_TECLADO: Duration = Duration::from_secs(15);

/// Abstração do backend de captura de teclado (permite testes determinísticos sem GTK).
pub trait BackendCaptura: Send + Sync + 'static {
    /// Inicia a captura. Retorna `Ok(true)` quando um grab real foi ativado (ex.: Wayland),
    /// `Ok(false)` quando é no-op (X11/Windows) e `Err` quando o sistema recusou.
    fn iniciar(&self) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send + '_>>;

    /// Libera a captura (deve ser idempotente e seguro para chamar mesmo se não estiver ativa).
    fn parar(&self);
}

#[derive(Default)]
struct EstadoCaptura {
    ativa: bool,
    geracao: u64,
    temporizador: Option<JoinHandle<()>>,
}

/// Coordena a captura temporária do teclado garantindo liberação em erro, perda de foco e timeout.
pub struct GerenciadorCaptura {
    backend: Arc<dyn BackendCaptura>,
    estado: Arc<Mutex<EstadoCaptura>>,
    prazo: Duration,
}

impl GerenciadorCaptura {
    /// Cria o gerenciador conectado à janela principal do Tauri.
    pub fn para_janela(janela: tauri::WebviewWindow) -> Self {
        #[cfg(target_os = "linux")]
        let backend: Arc<dyn BackendCaptura> = Arc::new(linux::BackendCapturaGtk { janela });
        #[cfg(not(target_os = "linux"))]
        let backend: Arc<dyn BackendCaptura> = {
            let _ = janela;
            Arc::new(BackendCapturaNoop)
        };
        Self::com_backend(backend, PRAZO_CAPTURA_TECLADO)
    }

    /// Cria o gerenciador com backend e prazo customizados (usado em testes).
    pub fn com_backend(backend: Arc<dyn BackendCaptura>, prazo: Duration) -> Self {
        Self {
            backend,
            estado: Arc::new(Mutex::new(EstadoCaptura::default())),
            prazo,
        }
    }

    /// Ativa a captura de teclado. Em caso de erro, garante chamada de `parar()` no backend.
    pub async fn iniciar(&self) -> Result<(), String> {
        let (estava_ativa, geracao_inicio) = {
            let mut estado = self.estado.lock().expect("mutex de captura não envenenado");
            if let Some(anterior) = estado.temporizador.take() {
                anterior.abort();
            }
            let estava_ativa = estado.ativa;
            estado.ativa = false;
            estado.geracao = estado.geracao.wrapping_add(1);
            (estava_ativa, estado.geracao)
        };
        if estava_ativa {
            self.backend.parar();
        }

        let ativo = match self.backend.iniciar().await {
            Ok(valor) => valor,
            Err(erro) => {
                self.backend.parar();
                let mut estado = self.estado.lock().expect("mutex de captura não envenenado");
                if estado.geracao == geracao_inicio {
                    estado.ativa = false;
                    estado.geracao = estado.geracao.wrapping_add(1);
                    if let Some(tarefa) = estado.temporizador.take() {
                        tarefa.abort();
                    }
                }
                return Err(erro);
            }
        };

        if !ativo {
            return Ok(());
        }

        let estado_timer = Arc::clone(&self.estado);
        let backend_timer = Arc::clone(&self.backend);
        let prazo = self.prazo;

        let precisa_soltar = {
            let mut estado = self.estado.lock().expect("mutex de captura não envenenado");
            if estado.geracao != geracao_inicio {
                true
            } else {
                if let Some(anterior) = estado.temporizador.take() {
                    anterior.abort();
                }
                estado.ativa = true;
                let temporizador = tokio::spawn(async move {
                    tokio::time::sleep(prazo).await;
                    let deve_soltar = {
                        let mut est = estado_timer
                            .lock()
                            .expect("mutex de captura não envenenado");
                        if est.ativa && est.geracao == geracao_inicio {
                            est.ativa = false;
                            est.temporizador = None;
                            true
                        } else {
                            false
                        }
                    };
                    if deve_soltar {
                        backend_timer.parar();
                    }
                });
                estado.temporizador = Some(temporizador);
                false
            }
        };
        if precisa_soltar {
            self.backend.parar();
        }
        Ok(())
    }

    /// Libera imediatamente a captura de teclado (idempotente).
    pub fn parar(&self) {
        let deve_soltar = {
            let mut estado = self.estado.lock().expect("mutex de captura não envenenado");
            if let Some(tarefa) = estado.temporizador.take() {
                tarefa.abort();
            }
            let estava_ativa = estado.ativa;
            estado.ativa = false;
            estado.geracao = estado.geracao.wrapping_add(1);
            estava_ativa
        };
        if deve_soltar {
            self.backend.parar();
        }
    }

    #[cfg(test)]
    fn esta_ativa(&self) -> bool {
        self.estado
            .lock()
            .expect("mutex de captura não envenenado")
            .ativa
    }
}

impl Drop for GerenciadorCaptura {
    fn drop(&mut self) {
        self.parar();
    }
}

#[cfg(not(target_os = "linux"))]
struct BackendCapturaNoop;

#[cfg(not(target_os = "linux"))]
impl BackendCaptura for BackendCapturaNoop {
    fn iniciar(&self) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send + '_>> {
        Box::pin(async { Ok(false) })
    }

    fn parar(&self) {}
}

#[cfg(target_os = "linux")]
mod linux {
    use std::future::Future;
    use std::pin::Pin;
    use std::time::Duration;

    use gtk::gdk;
    use gtk::prelude::*;
    use tokio::sync::oneshot;

    use super::BackendCaptura;

    pub(super) struct BackendCapturaGtk {
        pub(super) janela: tauri::WebviewWindow,
    }

    impl BackendCaptura for BackendCapturaGtk {
        fn iniciar(&self) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send + '_>> {
            Box::pin(async move {
                let (tx, rx) = oneshot::channel::<Result<bool, String>>();
                let janela = self.janela.clone();

                self.janela
                    .run_on_main_thread(move || {
                        if tx.is_closed() {
                            return;
                        }
                        let resultado = (|| -> Result<bool, String> {
                            let gtk_win = janela
                                .gtk_window()
                                .map_err(|_| "Janela principal indisponível.".to_owned())?;
                            let Some(gdk_win) = gtk_win.window() else {
                                return Err(
                                    "Janela não está visível para capturar o teclado.".to_owned()
                                );
                            };
                            let display = gdk_win.display();
                            if !display.backend().is_wayland() {
                                return Ok(false);
                            }
                            let Some(seat) = display.default_seat() else {
                                return Err("Dispositivo de teclado indisponível.".to_owned());
                            };
                            let status = seat.grab(
                                &gdk_win,
                                gdk::SeatCapabilities::KEYBOARD,
                                true,
                                None,
                                None,
                                None,
                            );
                            if status == gdk::GrabStatus::Success {
                                Ok(true)
                            } else {
                                seat.ungrab();
                                Err(format!(
                                    "Não foi possível capturar atalhos do sistema ({status:?})."
                                ))
                            }
                        })();
                        let _ = tx.send(resultado);
                    })
                    .map_err(|_| {
                        "Não foi possível acessar a thread principal da janela.".to_owned()
                    })?;

                match tokio::time::timeout(Duration::from_secs(3), rx).await {
                    Ok(Ok(resultado)) => resultado,
                    Ok(Err(_)) => {
                        self.parar();
                        Err(
                            "A janela foi encerrada antes de iniciar a captura de teclado."
                                .to_owned(),
                        )
                    }
                    Err(_) => {
                        self.parar();
                        Err("Tempo limite excedido ao iniciar captura de teclado.".to_owned())
                    }
                }
            })
        }

        fn parar(&self) {
            let janela = self.janela.clone();
            let _ = self.janela.run_on_main_thread(move || {
                let Ok(gtk_win) = janela.gtk_window() else {
                    return;
                };
                let Some(gdk_win) = gtk_win.window() else {
                    return;
                };
                let display = gdk_win.display();
                if !display.backend().is_wayland() {
                    return;
                }
                if let Some(seat) = display.default_seat() {
                    seat.ungrab();
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    struct BackendFalso {
        resultado_iniciar: Mutex<Result<bool, String>>,
        inicios: AtomicUsize,
        paradas: AtomicUsize,
    }

    impl BackendFalso {
        fn novo(resultado: Result<bool, String>) -> Arc<Self> {
            Arc::new(Self {
                resultado_iniciar: Mutex::new(resultado),
                inicios: AtomicUsize::new(0),
                paradas: AtomicUsize::new(0),
            })
        }
    }

    impl BackendCaptura for BackendFalso {
        fn iniciar(&self) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send + '_>> {
            self.inicios.fetch_add(1, Ordering::Relaxed);
            let resultado = self.resultado_iniciar.lock().unwrap().clone();
            Box::pin(async move { resultado })
        }

        fn parar(&self) {
            self.paradas.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[tokio::test]
    async fn iniciar_e_parar_fazem_grab_e_ungrab_e_parar_eh_idempotente() {
        let backend = BackendFalso::novo(Ok(true));
        let gerenciador = GerenciadorCaptura::com_backend(backend.clone(), Duration::from_secs(10));

        gerenciador.iniciar().await.unwrap();
        assert!(gerenciador.esta_ativa());
        assert_eq!(backend.inicios.load(Ordering::Relaxed), 1);
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 0);

        gerenciador.parar();
        gerenciador.parar();
        assert!(!gerenciador.esta_ativa());
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn noop_em_x11_ou_windows_retorna_ok_sem_ativar_temporizador() {
        let backend = BackendFalso::novo(Ok(false));
        let gerenciador =
            GerenciadorCaptura::com_backend(backend.clone(), Duration::from_millis(30));

        gerenciador.iniciar().await.unwrap();
        assert!(!gerenciador.esta_ativa());
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn caminho_de_erro_no_grab_tambem_solta_captura() {
        let backend = BackendFalso::novo(Err("grab recusado".to_owned()));
        let gerenciador = GerenciadorCaptura::com_backend(backend.clone(), Duration::from_secs(10));

        assert_eq!(gerenciador.iniciar().await, Err("grab recusado".to_owned()));
        assert!(!gerenciador.esta_ativa());
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn tempo_limite_solta_captura_automaticamente() {
        let backend = BackendFalso::novo(Ok(true));
        let gerenciador =
            GerenciadorCaptura::com_backend(backend.clone(), Duration::from_millis(50));

        gerenciador.iniciar().await.unwrap();
        assert!(gerenciador.esta_ativa());

        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(!gerenciador.esta_ativa());
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn nova_captura_invalida_temporizador_anterior_e_drop_solta() {
        let backend = BackendFalso::novo(Ok(true));
        let gerenciador =
            GerenciadorCaptura::com_backend(backend.clone(), Duration::from_millis(80));

        gerenciador.iniciar().await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        gerenciador.iniciar().await.unwrap();
        assert_eq!(backend.inicios.load(Ordering::Relaxed), 2);
        // Ao reiniciar, a primeira captura foi encerrada.
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 1);

        drop(gerenciador);
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn iniciar_nao_bloqueia_runtime_e_parar_durante_espera_solta_grab() {
        use tokio::sync::{Notify, oneshot};

        struct BackendAssincrono {
            iniciou: Arc<Notify>,
            liberar: Mutex<Option<oneshot::Receiver<Result<bool, String>>>>,
            paradas: AtomicUsize,
        }

        impl BackendCaptura for BackendAssincrono {
            fn iniciar(&self) -> Pin<Box<dyn Future<Output = Result<bool, String>> + Send + '_>> {
                let rx = self.liberar.lock().unwrap().take();
                let iniciou = Arc::clone(&self.iniciou);
                Box::pin(async move {
                    iniciou.notify_one();
                    match rx {
                        Some(rx) => rx.await.map_err(|_| "cancelado".to_owned())?,
                        None => Ok(false),
                    }
                })
            }

            fn parar(&self) {
                self.paradas.fetch_add(1, Ordering::Relaxed);
            }
        }

        let (tx, rx) = oneshot::channel();
        let iniciou = Arc::new(Notify::new());
        let backend = Arc::new(BackendAssincrono {
            iniciou: Arc::clone(&iniciou),
            liberar: Mutex::new(Some(rx)),
            paradas: AtomicUsize::new(0),
        });
        let gerenciador = Arc::new(GerenciadorCaptura::com_backend(
            backend.clone(),
            Duration::from_secs(10),
        ));

        let ger_tarefa = Arc::clone(&gerenciador);
        let tarefa = tokio::spawn(async move { ger_tarefa.iniciar().await });

        iniciou.notified().await;
        // Se `iniciar()` bloqueasse o runtime current_thread, este código nunca executaria.
        gerenciador.parar();
        tx.send(Ok(true)).unwrap();

        tarefa.await.unwrap().unwrap();
        assert!(!gerenciador.esta_ativa());
        assert_eq!(backend.paradas.load(Ordering::Relaxed), 1);
    }
}
