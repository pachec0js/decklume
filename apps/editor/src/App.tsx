import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type AparelhoPareado, type Estado, type PedidoPareamento } from './api';
import { ConectarCelular } from './ConectarCelular';
import { EditorLayout } from './EditorLayout';
import { textoDoErro } from './textoDoErro';
import { usarVisibilidade } from './usarVisibilidade';

interface Toque {
  id: number;
  botaoId: string;
  hora: string;
}

const MAXIMO_TOQUES = 8;

type MotivoAvisoTeclado = 'sem_sessao_grafica' | 'portal_negado';

const AVISO_TECLADO: Record<MotivoAvisoTeclado, { titulo: string; mensagem: string }> = {
  sem_sessao_grafica: {
    titulo: 'Atalhos de teclado indisponíveis',
    mensagem:
      'O Decklume foi aberto fora da sessão gráfica (por exemplo, por tmux, ssh ou serviço). Feche e abra pelo terminal da área de trabalho para usar atalhos de teclado.',
  },
  portal_negado: {
    titulo: 'Permissão de teclado negada',
    mensagem:
      'O sistema negou a permissão para enviar atalhos de teclado. Ao tentar novamente, aceite o diálogo de permissão do sistema (ou revise as permissões de controle remoto nas configurações).',
  },
};

function interpretarAvisoTeclado(motivo: string | null): MotivoAvisoTeclado | null {
  if (motivo === 'sem_sessao_grafica' || motivo === 'portal_negado') {
    return motivo;
  }
  return null;
}

const formatarDataHora = (segundosUnix: number) =>
  new Date(segundosUnix * 1000).toLocaleString('pt-BR');

export function App() {
  const [estado, setEstado] = useState<Estado | null>(null);
  const [pareados, setPareados] = useState<AparelhoPareado[]>([]);
  const [pedidoPendente, setPedidoPendente] = useState<PedidoPareamento | null>(null);
  const [confirmandoRevogacaoId, setConfirmandoRevogacaoId] = useState<string | null>(null);
  const [toques, setToques] = useState<Toque[]>([]);
  const [ocupado, setOcupado] = useState(false);
  const [erroGeral, setErroGeral] = useState<string | null>(null);
  const [erroPareamento, setErroPareamento] = useState<string | null>(null);
  const [avisoTeclado, setAvisoTeclado] = useState<MotivoAvisoTeclado | null>(null);
  const proximoToque = useRef(0);
  const ultimaLeitura = useRef(0);
  const ultimaAplicada = useRef(0);
  const escutando = useRef(false);
  const visivel = usarVisibilidade();

  // Respostas fora de ordem não podem trazer de volta uma situação antiga.
  const atualizarEstado = useCallback(async () => {
    ultimaLeitura.current += 1;
    const leitura = ultimaLeitura.current;
    const valor = await api.estado();
    if (leitura > ultimaAplicada.current) {
      ultimaAplicada.current = leitura;
      setEstado(valor);
    }
    return valor;
  }, []);

  const atualizarPareados = useCallback(async () => {
    const lista = await api.listarAparelhos();
    setPareados(lista);
  }, []);

  useEffect(() => {
    let ativo = true;
    const falhar = (erro: unknown) => {
      if (ativo) setErroGeral(textoDoErro(erro));
    };
    const pararToque = api.aoTocar((botaoId) => {
      if (!ativo) return;
      proximoToque.current += 1;
      const toque = {
        id: proximoToque.current,
        botaoId,
        hora: new Date().toLocaleTimeString('pt-BR'),
      };
      setToques((atuais) => [toque, ...atuais].slice(0, MAXIMO_TOQUES));
    });
    const pararPedido = api.aoPedirPareamento((pedido) => {
      if (!ativo) return;
      setErroPareamento(null);
      setPedidoPendente(pedido);
    });
    const pararEncerramento = api.aoEncerrarPedidoPareamento((pedidoId) => {
      if (!ativo) return;
      setPedidoPendente((atual) => (atual?.pedidoId === pedidoId ? null : atual));
    });
    const pararAparelhoPareado = api.aoParearAparelho(() => {
      if (!ativo) return;
      atualizarPareados().catch((erro: unknown) => ativo && setErroPareamento(textoDoErro(erro)));
    });
    const pararWifiAlterado = api.aoAlterarWifi(() => {
      if (!ativo) return;
      atualizarEstado().catch(falhar);
    });
    const pararFalhaTeclado = api.aoFalharTeclado((motivo) => {
      if (!ativo) return;
      setAvisoTeclado(interpretarAvisoTeclado(motivo));
    });

    pararToque.catch(falhar);
    pararPedido.catch(falhar);
    pararEncerramento.catch(falhar);
    pararAparelhoPareado.catch(falhar);
    pararWifiAlterado.catch(falhar);
    pararFalhaTeclado.catch(falhar);

    // Lê o estado só com a escuta pronta: uma mudança do Wi-Fi na abertura não se perde.
    pararWifiAlterado
      .catch(() => undefined)
      .then(async () => {
        if (!ativo) return;
        escutando.current = true;
        const valor = await atualizarEstado();
        if (!ativo) return;
        setAvisoTeclado(
          (atual) => atual ?? interpretarAvisoTeclado(valor.ultimoMotivoFalhaTeclado),
        );
      })
      .catch(falhar);
    atualizarPareados().catch((erro: unknown) => ativo && setErroPareamento(textoDoErro(erro)));
    return () => {
      ativo = false;
      pararToque.then((cancelar) => cancelar()).catch(() => undefined);
      pararPedido.then((cancelar) => cancelar()).catch(() => undefined);
      pararEncerramento.then((cancelar) => cancelar()).catch(() => undefined);
      pararAparelhoPareado.then((cancelar) => cancelar()).catch(() => undefined);
      pararWifiAlterado.then((cancelar) => cancelar()).catch(() => undefined);
      pararFalhaTeclado.then((cancelar) => cancelar()).catch(() => undefined);
    };
  }, [atualizarEstado, atualizarPareados]);

  // Com a janela oculta, o sistema pode atrasar ou descartar avisos; ao voltar, confere de novo.
  useEffect(() => {
    if (!visivel || !escutando.current) return;
    atualizarEstado().catch((erro: unknown) => setErroGeral(textoDoErro(erro)));
  }, [atualizarEstado, visivel]);

  const executar = async (acao: () => Promise<void>, aoFalhar: (erro: string) => void) => {
    setOcupado(true);
    try {
      await acao();
    } catch (erro) {
      aoFalhar(textoDoErro(erro));
    } finally {
      try {
        await atualizarEstado();
      } catch (erro) {
        setErroGeral(textoDoErro(erro));
      }
      setOcupado(false);
    }
  };

  const executarPareamento = (acao: () => Promise<void>) => {
    setErroPareamento(null);
    return executar(acao, setErroPareamento);
  };

  const responderPedido = (aceitar: boolean) => {
    if (pedidoPendente === null) return;
    const id = pedidoPendente.pedidoId;
    return executarPareamento(async () => {
      await api.responderPareamento(id, aceitar);
      setPedidoPendente(null);
      if (aceitar) {
        await atualizarPareados();
      }
    });
  };

  const confirmarRevogacao = (aparelhoId: string) =>
    executarPareamento(async () => {
      await api.revogarAparelho(aparelhoId);
      setConfirmandoRevogacaoId(null);
      await atualizarPareados();
    });

  const semServidor = estado?.localAtivo !== true;

  return (
    <main>
      <header>
        <h1>Decklume</h1>
        <span className={semServidor ? 'selo' : 'selo ativo'}>
          {estado === null ? 'Iniciando' : semServidor ? 'Servidor parado' : 'Servidor ativo'}
        </span>
      </header>
      {estado?.erroLocal && <p role="alert">{estado.erroLocal}</p>}
      {erroGeral && <p role="alert">{erroGeral}</p>}
      {avisoTeclado !== null && (
        <section className="aviso-teclado" role="alert" data-testid="aviso-teclado">
          <div className="aviso-teclado-texto">
            <strong>{AVISO_TECLADO[avisoTeclado].titulo}</strong>
            <p>{AVISO_TECLADO[avisoTeclado].mensagem}</p>
          </div>
          <button
            type="button"
            className="discreto"
            onClick={() => setAvisoTeclado(null)}
          >
            Entendi
          </button>
        </section>
      )}

      {pedidoPendente && (
        <section
          className="dialogo-pareamento"
          role="dialog"
          aria-modal="true"
          aria-labelledby="titulo-confirmar-pareamento"
        >
          <h2 id="titulo-confirmar-pareamento">
            {`Permitir o aparelho '${pedidoPendente.nome}'?`}
          </h2>
          <p>Só permita se você acabou de escanear o QR code ou digitar o código neste celular.</p>
          <div className="acoes">
            <button
              type="button"
              disabled={ocupado}
              onClick={() => responderPedido(true)}
            >
              Permitir
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => responderPedido(false)}
            >
              Recusar
            </button>
          </div>
        </section>
      )}

      <ConectarCelular
        estado={estado}
        ocupado={ocupado}
        semServidor={semServidor}
        visivel={visivel}
        pedidoId={pedidoPendente?.pedidoId ?? null}
        executar={executar}
        atualizarEstado={atualizarEstado}
      />
      {erroPareamento && <p role="alert">{erroPareamento}</p>}

      <EditorLayout ehWayland={estado?.ehWayland ?? false} />

      <section aria-labelledby="titulo-pareados">
        <h2 id="titulo-pareados">Aparelhos pareados</h2>
        {pareados.length === 0 ? (
          <p>Nenhum aparelho pareado.</p>
        ) : (
          <ul>
            {pareados.map((aparelho) => (
              <li key={aparelho.aparelhoId}>
                <div>
                  <strong>{aparelho.nome}</strong>
                  <small>Criado em {formatarDataHora(aparelho.criadoEm)}</small>
                  <small>Último uso em {formatarDataHora(aparelho.ultimoUsoEm)}</small>
                </div>
                {confirmandoRevogacaoId === aparelho.aparelhoId ? (
                  <div className="acoes">
                    <button
                      type="button"
                      disabled={ocupado}
                      onClick={() => confirmarRevogacao(aparelho.aparelhoId)}
                    >
                      Confirmar revogação
                    </button>
                    <button
                      type="button"
                      className="discreto"
                      disabled={ocupado}
                      onClick={() => setConfirmandoRevogacaoId(null)}
                    >
                      Cancelar
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="discreto"
                    disabled={ocupado}
                    onClick={() => setConfirmandoRevogacaoId(aparelho.aparelhoId)}
                  >
                    Revogar
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section aria-labelledby="titulo-toques">
        <h2 id="titulo-toques">Últimos toques</h2>
        {toques.length === 0 ? (
          <p>Toque no painel do celular para testar.</p>
        ) : (
          <ul aria-live="polite">
            {toques.map((toque) => (
              <li key={toque.id}>
                <strong>{toque.botaoId}</strong>
                <small>{toque.hora}</small>
              </li>
            ))}
          </ul>
        )}
      </section>
    </main>
  );
}
