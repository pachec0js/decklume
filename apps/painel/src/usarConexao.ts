import { useCallback, useEffect, useRef, useState } from 'react';
import {
  calcularProvaAutenticacao,
  decodificarBase64Url,
} from './cripto';
import type { CredencialAparelho } from './credenciais';
import {
  interpretarMensagemServidor,
  montarUrlWebSocket,
  serializarAutenticar,
  serializarParearComCodigo,
  serializarParearComSegredo,
  serializarPressionarAssinado,
} from './protocolo';

export type EstadoConexao = 'conectando' | 'conectado' | 'sem_conexao';
export type EstadoPareamento = 'nenhum' | 'enviando' | 'aguardando_confirmacao';
export type ResultadoToque = 'nenhum' | 'recebido' | 'nao_recebido';

export const ESPERAS_RECONEXAO_MS = [1000, 2000, 4000, 8000, 15000] as const;

export interface PedidoPareamentoCliente {
  id: number;
  modo: 'segredo' | 'codigo';
  valor: string;
  nome: string;
}

export interface ParametrosConexao {
  credencialInicial: CredencialAparelho | null;
  pareamentoPendente: PedidoPareamentoCliente | null;
  aoParear: (credencial: CredencialAparelho) => void;
  aoPerderAutorizacao: (mensagem: string) => void;
  aoFalharPareamento: (mensagem: string) => void;
}

export interface EstadoUsoConexao {
  estado: EstadoConexao;
  estadoPareamento: EstadoPareamento;
  resultadoToque: ResultadoToque;
  ultimoErroProtocolo: string | null;
  enviarToque: (botaoId?: string) => boolean;
}

export function usarConexao({
  credencialInicial,
  pareamentoPendente,
  aoParear,
  aoPerderAutorizacao,
  aoFalharPareamento,
}: ParametrosConexao): EstadoUsoConexao {
  const [estado, setEstado] = useState<EstadoConexao>(() =>
    credencialInicial !== null || pareamentoPendente !== null
      ? 'conectando'
      : 'sem_conexao',
  );
  const [estadoPareamento, setEstadoPareamento] = useState<EstadoPareamento>('nenhum');
  const [resultadoToque, setResultadoToque] = useState<ResultadoToque>('nenhum');
  const [ultimoErroProtocolo, setUltimoErroProtocolo] = useState<string | null>(null);

  const socketRef = useRef<WebSocket | null>(null);
  const seqAtualRef = useRef(0);
  const seqPendenteRef = useRef<number | null>(null);
  const desafioAtualRef = useRef<string | null>(null);
  const chaveBytesRef = useRef<Uint8Array | null>(null);
  const contadorSessaoRef = useRef(0);

  const aoParearRef = useRef(aoParear);
  const aoPerderAutorizacaoRef = useRef(aoPerderAutorizacao);
  const aoFalharPareamentoRef = useRef(aoFalharPareamento);
  const pareamentoRef = useRef(pareamentoPendente);
  const credencialInicialRef = useRef(credencialInicial);

  aoParearRef.current = aoParear;
  aoPerderAutorizacaoRef.current = aoPerderAutorizacao;
  aoFalharPareamentoRef.current = aoFalharPareamento;
  pareamentoRef.current = pareamentoPendente;
  credencialInicialRef.current = credencialInicial;

  const chaveSessao =
    credencialInicial !== null
      ? `cred:${credencialInicial.aparelhoId}:${credencialInicial.chave}`
      : pareamentoPendente !== null
        ? `par:${pareamentoPendente.id}`
        : 'ocioso';

  useEffect(() => {
    const credencialInicialAtual = credencialInicialRef.current;
    const pareamentoInicial = pareamentoRef.current;

    if (credencialInicialAtual === null && pareamentoInicial === null) {
      setEstado('sem_conexao');
      setEstadoPareamento('nenhum');
      desafioAtualRef.current = null;
      chaveBytesRef.current = null;
      contadorSessaoRef.current = 0;
      return;
    }

    let cancelado = false;
    let bloquearReconexao = false;
    let credencialAtiva = credencialInicialAtual;
    let pareamentoAtivo = pareamentoInicial;
    let timerReconexao: ReturnType<typeof setTimeout> | null = null;
    let tentativa = 0;
    let socketAtual: WebSocket | null = null;
    let removerListenersAtual: (() => void) | null = null;

    if (pareamentoAtivo !== null) {
      setEstadoPareamento('enviando');
    } else {
      setEstadoPareamento('nenhum');
    }

    const limparTimer = () => {
      if (timerReconexao !== null) {
        clearTimeout(timerReconexao);
        timerReconexao = null;
      }
    };

    const agendarReconexao = () => {
      if (cancelado || bloquearReconexao || timerReconexao !== null) {
        return;
      }

      const indice = Math.min(tentativa, ESPERAS_RECONEXAO_MS.length - 1);
      const espera = ESPERAS_RECONEXAO_MS[indice] ?? 15000;
      tentativa += 1;

      timerReconexao = setTimeout(() => {
        timerReconexao = null;
        if (!cancelado && !bloquearReconexao) {
          conectar();
        }
      }, espera);
    };

    const conectar = () => {
      if (cancelado || bloquearReconexao) {
        return;
      }

      limparTimer();
      setEstado('conectando');

      const url = montarUrlWebSocket(window.location);
      const ws = new WebSocket(url);
      socketAtual = ws;
      socketRef.current = ws;

      const aoAbrir = () => {
        // Aguarda `ola` + desafio para autenticar ou parear.
      };

      const aoReceberMensagem = (evento: MessageEvent) => {
        if (cancelado || socketAtual !== ws || socketRef.current !== ws) {
          return;
        }
        if (typeof evento.data !== 'string') {
          return;
        }

        let bruto: unknown;
        try {
          bruto = JSON.parse(evento.data);
        } catch {
          return;
        }

        const msg = interpretarMensagemServidor(bruto);
        if (msg === null) {
          return;
        }

        if (msg.tipo === 'ola') {
          desafioAtualRef.current = msg.desafio;
          contadorSessaoRef.current = 0;

          if (credencialAtiva !== null) {
            const bytes = decodificarBase64Url(credencialAtiva.chave);
            if (bytes === null || bytes.length !== 32) {
              bloquearReconexao = true;
              credencialAtiva = null;
              chaveBytesRef.current = null;
              aoPerderAutorizacaoRef.current(
                'Este aparelho não está mais autorizado. Pareie de novo',
              );
              ws.close();
              return;
            }
            chaveBytesRef.current = bytes;
            const prova = calcularProvaAutenticacao(bytes, msg.desafio);
            ws.send(serializarAutenticar(credencialAtiva.aparelhoId, prova));
            return;
          }

          if (pareamentoAtivo !== null) {
            setEstadoPareamento('enviando');
            const payload =
              pareamentoAtivo.modo === 'segredo'
                ? serializarParearComSegredo(
                    pareamentoAtivo.valor,
                    pareamentoAtivo.nome,
                  )
                : serializarParearComCodigo(
                    pareamentoAtivo.valor,
                    pareamentoAtivo.nome,
                  );
            ws.send(payload);
          }
          return;
        }

        if (msg.tipo === 'aguardando_confirmacao') {
          setEstadoPareamento('aguardando_confirmacao');
          return;
        }

        if (msg.tipo === 'pareado') {
          const bytes = decodificarBase64Url(msg.chave);
          if (bytes === null || bytes.length !== 32) {
            bloquearReconexao = true;
            pareamentoAtivo = null;
            setEstadoPareamento('nenhum');
            aoFalharPareamentoRef.current('Resposta de pareamento inválida.');
            ws.close();
            return;
          }

          const novaCredencial: CredencialAparelho = {
            aparelhoId: msg.aparelhoId,
            chave: msg.chave,
          };
          credencialAtiva = novaCredencial;
          pareamentoAtivo = null;
          chaveBytesRef.current = bytes;
          setEstadoPareamento('nenhum');
          aoParearRef.current(novaCredencial);

          const desafio = desafioAtualRef.current;
          if (desafio !== null) {
            const prova = calcularProvaAutenticacao(bytes, desafio);
            ws.send(serializarAutenticar(novaCredencial.aparelhoId, prova));
          }
          return;
        }

        if (msg.tipo === 'autenticado') {
          tentativa = 0;
          contadorSessaoRef.current = 0;
          setUltimoErroProtocolo(null);
          setEstadoPareamento('nenhum');
          setEstado('conectado');
          return;
        }

        if (msg.tipo === 'resultado') {
          if (msg.seq === seqPendenteRef.current) {
            setResultadoToque(msg.ok ? 'recebido' : 'nao_recebido');
          }
          return;
        }

        if (msg.tipo === 'erro') {
          if (msg.codigo === 'nao_autorizado') {
            bloquearReconexao = true;
            credencialAtiva = null;
            pareamentoAtivo = null;
            chaveBytesRef.current = null;
            setEstadoPareamento('nenhum');
            aoPerderAutorizacaoRef.current(
              'Este aparelho não está mais autorizado. Pareie de novo',
            );
            ws.close();
            return;
          }

          if (msg.codigo === 'pareamento_recusado') {
            bloquearReconexao = true;
            pareamentoAtivo = null;
            setEstadoPareamento('nenhum');
            aoFalharPareamentoRef.current('Pareamento recusado no PC.');
            ws.close();
            return;
          }

          if (msg.codigo === 'pareamento_invalido') {
            bloquearReconexao = true;
            pareamentoAtivo = null;
            setEstadoPareamento('nenhum');
            aoFalharPareamentoRef.current(
              'Convite ou código inválido ou expirado.',
            );
            ws.close();
            return;
          }

          if (msg.codigo === 'pareamento_limite') {
            bloquearReconexao = true;
            pareamentoAtivo = null;
            setEstadoPareamento('nenhum');
            aoFalharPareamentoRef.current(
              'Muitas tentativas de pareamento. Aguarde um minuto.',
            );
            ws.close();
            return;
          }

          if (msg.codigo === 'limite_excedido') {
            setUltimoErroProtocolo('Limite de toques por segundo excedido.');
          } else if (msg.codigo === 'mensagem_rejeitada') {
            setUltimoErroProtocolo('Mensagem rejeitada pelo PC.');
          } else {
            setUltimoErroProtocolo('Mensagem recusada pelo PC.');
          }
        }
      };

      const aoErro = () => {
        if (cancelado || socketAtual !== ws) {
          return;
        }
        if (
          ws.readyState === WebSocket.CONNECTING ||
          ws.readyState === WebSocket.OPEN
        ) {
          ws.close();
        }
      };

      const removerListeners = () => {
        ws.removeEventListener('open', aoAbrir);
        ws.removeEventListener('message', aoReceberMensagem);
        ws.removeEventListener('error', aoErro);
        ws.removeEventListener('close', aoFechar);
      };

      const aoFechar = () => {
        removerListeners();
        if (removerListenersAtual === removerListeners) {
          removerListenersAtual = null;
        }

        const ehSocketAtual = socketAtual === ws;
        if (ehSocketAtual) {
          socketAtual = null;
        }
        if (socketRef.current === ws) {
          socketRef.current = null;
        }

        if (cancelado || !ehSocketAtual) {
          return;
        }

        desafioAtualRef.current = null;
        seqPendenteRef.current = null;
        setResultadoToque('nenhum');
        setEstado('sem_conexao');
        agendarReconexao();
      };

      removerListenersAtual = removerListeners;
      ws.addEventListener('open', aoAbrir);
      ws.addEventListener('message', aoReceberMensagem);
      ws.addEventListener('error', aoErro);
      ws.addEventListener('close', aoFechar);
    };

    conectar();

    return () => {
      cancelado = true;
      limparTimer();
      if (removerListenersAtual !== null) {
        removerListenersAtual();
        removerListenersAtual = null;
      }
      const ws = socketAtual;
      socketAtual = null;
      if (ws !== null) {
        if (socketRef.current === ws) {
          socketRef.current = null;
        }
        ws.close();
      }
      desafioAtualRef.current = null;
      chaveBytesRef.current = null;
      contadorSessaoRef.current = 0;
    };
  }, [chaveSessao]);

  const enviarToque = useCallback(
    (botaoId = 'teste'): boolean => {
      const ws = socketRef.current;
      const desafio = desafioAtualRef.current;
      const chaveBytes = chaveBytesRef.current;
      if (
        estado !== 'conectado' ||
        ws === null ||
        ws.readyState !== WebSocket.OPEN ||
        desafio === null ||
        chaveBytes === null
      ) {
        return false;
      }

      seqAtualRef.current += 1;
      contadorSessaoRef.current += 1;
      const proximoSeq = seqAtualRef.current;
      const proximoContador = contadorSessaoRef.current;
      seqPendenteRef.current = proximoSeq;
      setResultadoToque('nenhum');
      setUltimoErroProtocolo(null);

      ws.send(
        serializarPressionarAssinado(
          chaveBytes,
          desafio,
          botaoId,
          proximoSeq,
          proximoContador,
        ),
      );
      return true;
    },
    [estado],
  );

  return {
    estado,
    estadoPareamento,
    resultadoToque,
    ultimoErroProtocolo,
    enviarToque,
  };
}
