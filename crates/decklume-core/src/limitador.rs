//! Limitador de taxa puro com janela deslizante para conexões WebSocket.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Limite padrão de mensagens por segundo em uma conexão WebSocket.
pub const LIMITE_MENSAGENS_POR_SEGUNDO: usize = 20;

/// Limitador de taxa por janela deslizante que recebe o instante atual por parâmetro.
#[derive(Debug, Clone)]
pub struct LimitadorTaxa {
    limite: usize,
    janela: Duration,
    instantes: VecDeque<Instant>,
}

impl LimitadorTaxa {
    /// Cria um limitador com quantidade máxima e janela configuráveis.
    pub fn new(limite: usize, janela: Duration) -> Self {
        Self {
            limite,
            janela,
            instantes: VecDeque::with_capacity(limite),
        }
    }

    /// Cria o limitador padrão de 20 mensagens por segundo.
    pub fn padrao() -> Self {
        Self::new(LIMITE_MENSAGENS_POR_SEGUNDO, Duration::from_secs(1))
    }

    /// Registra uma nova tentativa no instante `agora`.
    ///
    /// Retorna `true` se estiver dentro do limite ou `false` se o limite tiver sido excedido.
    pub fn registrar(&mut self, agora: Instant) -> bool {
        while let Some(&mais_antigo) = self.instantes.front() {
            if agora.saturating_duration_since(mais_antigo) >= self.janela {
                self.instantes.pop_front();
            } else {
                break;
            }
        }

        if self.instantes.len() >= self.limite {
            return false;
        }

        self.instantes.push_back(agora);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permite_ate_20_mensagens_na_janela_e_recusa_a_21a() {
        let mut limitador = LimitadorTaxa::padrao();
        let inicio = Instant::now();

        for i in 0..LIMITE_MENSAGENS_POR_SEGUNDO {
            assert!(
                limitador.registrar(inicio + Duration::from_millis(i as u64 * 10)),
                "mensagem {i} deveria ser aceita"
            );
        }

        // Ainda dentro de 1 segundo da primeira mensagem: deve recusar.
        assert!(!limitador.registrar(inicio + Duration::from_millis(999)));

        // Exatamente 1 segundo após a primeira mensagem: libera 1 vaga.
        assert!(limitador.registrar(inicio + Duration::from_millis(1000)));
        // A segunda mensagem só expira em 1010ms, então em 1005ms ainda está cheio.
        assert!(!limitador.registrar(inicio + Duration::from_millis(1005)));
        // Em 1010ms a segunda mensagem expira e libera outra vaga.
        assert!(limitador.registrar(inicio + Duration::from_millis(1010)));
    }

    #[test]
    fn recupera_capacidade_total_apos_passar_a_janela_inteira() {
        let mut limitador = LimitadorTaxa::padrao();
        let t0 = Instant::now();

        for _ in 0..LIMITE_MENSAGENS_POR_SEGUNDO {
            assert!(limitador.registrar(t0));
        }
        assert!(!limitador.registrar(t0));

        let t1 = t0 + Duration::from_secs(1);
        for _ in 0..LIMITE_MENSAGENS_POR_SEGUNDO {
            assert!(limitador.registrar(t1));
        }
        assert!(!limitador.registrar(t1));
    }
}
