import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type ConvitePareamento } from './api';
import { textoDoErro } from './textoDoErro';

export const ESPERA_APOS_ERRO_CONVITE_MS = 15_000;
/** Folga antes de renovar: um pedido ou uma conexão do último instante ainda chega antes. */
export const FOLGA_RENOVACAO_MS = 1_000;

interface ConviteAtivo {
  servidor: string;
  dados: ConvitePareamento;
  expiraEm: number;
}

/**
 * Mantém um convite de pareamento válido enquanto o Wi-Fi está ligado e a janela visível.
 *
 * Criar um convite cancela o pedido que estiver aguardando Permitir; por isso nada é criado
 * enquanto `pedidoId` existir.
 *
 * `servidor` identifica o servidor Wi-Fi e o convite que ele aceita; `null` quando não há QR para
 * mostrar. Se o QR sai da tela com o Wi-Fi ligado, o convite dele também é cancelado.
 */
export function usarConvite(servidor: string | null, visivel: boolean, pedidoId: string | null) {
  const [convite, setConvite] = useState<ConviteAtivo | null>(null);
  const [agora, setAgora] = useState(0);
  const [erro, setErro] = useState<string | null>(null);
  const [rodada, setRodada] = useState(0);
  const montado = useRef(false);
  const criando = useRef(false);
  const esperarAte = useRef(0);
  const ligacao = useRef(0);
  const servidorAtual = useRef<string | null>(null);
  const conviteVivo = useRef(false);
  const cancelamento = useRef<Promise<unknown>>(Promise.resolve());
  const haviaPedido = useRef(false);

  const cancelar = useCallback(() => {
    conviteVivo.current = false;
    cancelamento.current = cancelamento.current
      .then(() => api.cancelarConvite())
      .catch(() => undefined);
  }, []);

  useEffect(() => {
    montado.current = true;
    return () => {
      montado.current = false;
    };
  }, []);

  // O convite é de uso único: ao virar pedido, o QR some da tela. Depois da resposta, uma folga dá
  // tempo de o celular aceito se conectar, para o QR não piscar. Vem antes do efeito do servidor: se
  // os dois mudam juntos, o convite já virou pedido, e cancelá-lo recusaria o celular.
  useEffect(() => {
    if (pedidoId !== null) {
      conviteVivo.current = false;
      setConvite(null);
    } else if (haviaPedido.current) {
      esperarAte.current = Date.now() + FOLGA_RENOVACAO_MS;
    }
    haviaPedido.current = pedidoId !== null;
  }, [pedidoId]);

  // Quando o servidor liga, desliga, reinicia ou invalida o convite, o QR anterior não vale mais.
  useEffect(() => {
    servidorAtual.current = servidor;
    ligacao.current += 1;
    if (servidor === null && conviteVivo.current) cancelar();
    esperarAte.current = 0;
    setConvite(null);
    setErro(null);
  }, [cancelar, servidor]);

  const criar = useCallback(async () => {
    if (criando.current) return;
    criando.current = true;
    const ligacaoInicial = ligacao.current;
    const servidorInicial = servidorAtual.current;
    let novo: ConviteAtivo | null = null;
    let falha: string | null = null;
    // Um cancelamento atrasado mataria o convite novo.
    await cancelamento.current;
    if (servidorInicial !== null && ligacao.current === ligacaoInicial) {
      try {
        const dados = await api.criarConvite();
        const expiraEm = Date.now() + dados.validadeSegundos * 1000;
        novo = { servidor: servidorInicial, dados, expiraEm };
        conviteVivo.current = true;
      } catch (motivo) {
        falha = textoDoErro(motivo);
      }
    }
    criando.current = false;
    if (!montado.current) return;
    if (ligacao.current === ligacaoInicial) {
      if (falha !== null) esperarAte.current = Date.now() + ESPERA_APOS_ERRO_CONVITE_MS;
      setAgora(Date.now());
      setConvite(novo);
      setErro(falha);
    } else if (novo !== null && servidorAtual.current === null) {
      cancelar();
    }
    setRodada((atual) => atual + 1);
  }, [cancelar]);

  useEffect(() => {
    if (servidor === null || !visivel || pedidoId !== null || convite !== null) return;
    const timer = setTimeout(criar, Math.max(0, esperarAte.current - Date.now()));
    return () => clearTimeout(timer);
  }, [convite, criar, pedidoId, rodada, servidor, visivel]);

  useEffect(() => {
    if (convite === null) return;
    const conferir = () => {
      const instante = Date.now();
      setAgora(instante);
      if (instante >= convite.expiraEm) {
        esperarAte.current = instante + FOLGA_RENOVACAO_MS;
        conviteVivo.current = false;
        setConvite(null);
      }
    };
    conferir();
    const intervalo = setInterval(conferir, 1000);
    return () => clearInterval(intervalo);
  }, [convite, visivel]);

  return {
    dados: convite !== null && convite.servidor === servidor ? convite.dados : null,
    restante: convite === null ? 0 : Math.max(0, Math.ceil((convite.expiraEm - agora) / 1000)),
    erro,
  };
}
