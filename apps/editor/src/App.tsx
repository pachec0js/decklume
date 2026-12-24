import { useCallback, useEffect, useRef, useState } from 'react';
import {
  api,
  type Aparelho,
  type AparelhoPareado,
  type ConvitePareamento,
  type Estado,
  type PedidoPareamento,
  type Rede,
} from './api';
import { EditorLayout } from './EditorLayout';

interface Toque {
  id: number;
  botaoId: string;
  hora: string;
}

interface ConviteAtivo {
  dados: ConvitePareamento;
  restante: number;
}

const MAXIMO_TOQUES = 8;

const TEXTO_APARELHO: Record<Aparelho['estado'], string> = {
  pronto: 'Pronto para conectar',
  nao_autorizado: 'Autorize a depuração USB na tela do celular',
  offline: 'Sem resposta: reconecte o cabo',
  outro: 'Indisponível',
};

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

const textoDoErro = (erro: unknown) =>
  typeof erro === 'string' ? erro : 'Algo deu errado. Tente de novo.';

const formatarDataHora = (segundosUnix: number) =>
  new Date(segundosUnix * 1000).toLocaleString('pt-BR');

export function App() {
  const [estado, setEstado] = useState<Estado | null>(null);
  const [redes, setRedes] = useState<Rede[]>([]);
  const [ipEscolhido, setIpEscolhido] = useState('');
  const [aparelhos, setAparelhos] = useState<Aparelho[]>([]);
  const [pareados, setPareados] = useState<AparelhoPareado[]>([]);
  const [conviteAtivo, setConviteAtivo] = useState<ConviteAtivo | null>(null);
  const [pedidoPendente, setPedidoPendente] = useState<PedidoPareamento | null>(null);
  const [confirmandoRevogacaoId, setConfirmandoRevogacaoId] = useState<string | null>(null);
  const [toques, setToques] = useState<Toque[]>([]);
  const [ocupado, setOcupado] = useState(false);
  const [erroGeral, setErroGeral] = useState<string | null>(null);
  const [erroUsb, setErroUsb] = useState<string | null>(null);
  const [avisoUsb, setAvisoUsb] = useState<string | null>(null);
  const [erroWifi, setErroWifi] = useState<string | null>(null);
  const [erroPareamento, setErroPareamento] = useState<string | null>(null);
  const [avisoTeclado, setAvisoTeclado] = useState<MotivoAvisoTeclado | null>(null);
  const proximoToque = useRef(0);

  const atualizarRedes = useCallback(async () => {
    const lista = await api.listarRedes();
    setRedes(lista);
    setIpEscolhido((atual) =>
      lista.some((rede) => rede.ip === atual) ? atual : (lista[0]?.ip ?? ''),
    );
  }, []);

  const atualizarPareados = useCallback(async () => {
    const lista = await api.listarAparelhos();
    setPareados(lista);
  }, []);

  const atualizarUsb = useCallback(async () => {
    const lista = await api.listarUsb();
    setAparelhos(lista);
  }, []);

  useEffect(() => {
    let ativo = true;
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
    const pararUsbAlterado = api.aoAlterarUsb(() => {
      if (!ativo) return;
      atualizarUsb().catch((erro: unknown) => ativo && setErroUsb(textoDoErro(erro)));
    });
    const pararFalhaTeclado = api.aoFalharTeclado((motivo) => {
      if (!ativo) return;
      setAvisoTeclado(interpretarAvisoTeclado(motivo));
    });

    const falhar = (erro: unknown) => {
      if (ativo) setErroGeral(textoDoErro(erro));
    };
    pararToque.catch(falhar);
    pararPedido.catch(falhar);
    pararEncerramento.catch(falhar);
    pararAparelhoPareado.catch(falhar);
    pararUsbAlterado.catch(falhar);
    pararFalhaTeclado.catch(falhar);

    api.estado().then((valor) => {
      if (!ativo) return;
      setEstado(valor);
      setAvisoTeclado((atual) => atual ?? interpretarAvisoTeclado(valor.ultimoMotivoFalhaTeclado));
    }, falhar);
    atualizarRedes().catch((erro: unknown) => ativo && setErroWifi(textoDoErro(erro)));
    atualizarPareados().catch((erro: unknown) => ativo && setErroPareamento(textoDoErro(erro)));
    atualizarUsb().catch((erro: unknown) => ativo && setErroUsb(textoDoErro(erro)));
    return () => {
      ativo = false;
      pararToque.then((cancelar) => cancelar()).catch(() => undefined);
      pararPedido.then((cancelar) => cancelar()).catch(() => undefined);
      pararEncerramento.then((cancelar) => cancelar()).catch(() => undefined);
      pararAparelhoPareado.then((cancelar) => cancelar()).catch(() => undefined);
      pararUsbAlterado.then((cancelar) => cancelar()).catch(() => undefined);
      pararFalhaTeclado.then((cancelar) => cancelar()).catch(() => undefined);
    };
  }, [atualizarPareados, atualizarRedes, atualizarUsb]);

  const dadosConvite = conviteAtivo?.dados ?? null;

  useEffect(() => {
    if (dadosConvite === null) {
      return;
    }

    const intervalo = setInterval(() => {
      setConviteAtivo((atual) => {
        if (atual === null || atual.restante <= 1) {
          return null;
        }
        return { dados: atual.dados, restante: atual.restante - 1 };
      });
    }, 1000);

    return () => clearInterval(intervalo);
  }, [dadosConvite]);

  const executar = async (
    definirErro: (erro: string | null) => void,
    acao: () => Promise<void>,
  ) => {
    setOcupado(true);
    definirErro(null);
    try {
      await acao();
    } catch (erro) {
      definirErro(textoDoErro(erro));
    } finally {
      try {
        setEstado(await api.estado());
      } catch (erro) {
        setErroGeral(textoDoErro(erro));
      }
      setOcupado(false);
    }
  };

  const usb = (acao: () => Promise<void>) => {
    setAvisoUsb(null);
    return executar(setErroUsb, acao);
  };

  const iniciarPareamento = () =>
    executar(setErroPareamento, async () => {
      const novo = await api.criarConvite();
      setConviteAtivo({ dados: novo, restante: novo.validadeSegundos });
    });

  const cancelarPareamento = () =>
    executar(setErroPareamento, async () => {
      await api.cancelarConvite();
      setConviteAtivo(null);
      setPedidoPendente(null);
    });

  const responderPedido = (aceitar: boolean) => {
    if (pedidoPendente === null) return;
    const id = pedidoPendente.pedidoId;
    return executar(setErroPareamento, async () => {
      await api.responderPareamento(id, aceitar);
      setPedidoPendente(null);
      setConviteAtivo(null);
      if (aceitar) {
        await atualizarPareados();
      }
    });
  };

  const confirmarRevogacao = (aparelhoId: string) =>
    executar(setErroPareamento, async () => {
      await api.revogarAparelho(aparelhoId);
      setConfirmandoRevogacaoId(null);
      await atualizarPareados();
    });

  const urlWifi = estado?.urlWifi ?? null;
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

      <EditorLayout ehWayland={estado?.ehWayland ?? false} />

      <div className="colunas">
        <section aria-labelledby="titulo-usb">
          <h2 id="titulo-usb">Cabo USB (Android)</h2>
          <p>Ative a Depuração USB nas Opções do desenvolvedor do celular e conecte o cabo.</p>
          <ul>
            {aparelhos.map((aparelho) => (
              <li key={aparelho.serial}>
                <div>
                  <strong>{aparelho.modelo ?? aparelho.serial}</strong>
                  <small>
                    {aparelho.estado === 'pronto' && aparelho.conectado
                      ? 'Conectado: painel aberto no celular'
                      : TEXTO_APARELHO[aparelho.estado]}
                  </small>
                </div>
                {aparelho.estado === 'pronto' && (
                  <div className="acoes">
                    {aparelho.conectado ? (
                      <button
                        type="button"
                        className="discreto"
                        disabled={ocupado}
                        onClick={() =>
                          usb(async () => {
                            await api.desconectarUsb(aparelho.serial);
                            await atualizarUsb();
                            setAvisoUsb('Cabo liberado.');
                          })
                        }
                      >
                        Desconectar
                      </button>
                    ) : (
                      <button
                        type="button"
                        disabled={ocupado || semServidor}
                        onClick={() =>
                          usb(async () => {
                            await api.conectarUsb(aparelho.serial);
                            await atualizarUsb();
                            setAvisoUsb('Painel aberto no celular.');
                          })
                        }
                      >
                        Conectar
                      </button>
                    )}
                  </div>
                )}
              </li>
            ))}
          </ul>
          {aparelhos.length === 0 && !erroUsb && <p>Nenhum celular encontrado.</p>}
          {erroUsb && <p role="alert">{erroUsb}</p>}
          {avisoUsb && <p role="status">{avisoUsb}</p>}
          <button
            type="button"
            className="discreto"
            disabled={ocupado}
            onClick={() => usb(async () => setAparelhos(await api.listarUsb()))}
          >
            Procurar celulares
          </button>
        </section>

        <section aria-labelledby="titulo-wifi">
          <h2 id="titulo-wifi">Wi-Fi (Android e iPhone)</h2>
          <p className="cuidado">
            O Wi-Fi usa HTTP sem criptografia: no pareamento por Wi-Fi a chave trafega em texto.
            Use só em rede doméstica confiável; USB é o modo mais seguro.
          </p>
          {urlWifi ? (
            <>
              <p>Abra este endereço no navegador do celular:</p>
              <p className="endereco">{urlWifi}</p>
              <button
                type="button"
                disabled={ocupado}
                onClick={() =>
                  executar(setErroWifi, async () => {
                    if (conviteAtivo !== null) {
                      await api.cancelarConvite();
                      setConviteAtivo(null);
                      setPedidoPendente(null);
                    }
                    await api.desligarWifi();
                  })
                }
              >
                Desligar Wi-Fi
              </button>
            </>
          ) : (
            <>
              <label htmlFor="rede">Rede</label>
              <select
                id="rede"
                value={ipEscolhido}
                disabled={ocupado || redes.length === 0}
                onChange={(evento) => setIpEscolhido(evento.target.value)}
              >
                {redes.length === 0 && <option value="">Nenhuma rede encontrada</option>}
                {redes.map((rede) => (
                  <option key={`${rede.nome}-${rede.ip}`} value={rede.ip}>
                    {rede.nome} ({rede.ip})
                  </option>
                ))}
              </select>
              <div className="acoes">
                <button
                  type="button"
                  disabled={ocupado || ipEscolhido === ''}
                  onClick={() =>
                    executar(setErroWifi, async () => {
                      if (conviteAtivo !== null) {
                        await api.cancelarConvite();
                        setConviteAtivo(null);
                      }
                      await api.ligarWifi(ipEscolhido);
                    })
                  }
                >
                  Ligar Wi-Fi
                </button>
                <button
                  type="button"
                  className="discreto"
                  disabled={ocupado}
                  onClick={() => executar(setErroWifi, atualizarRedes)}
                >
                  Atualizar redes
                </button>
              </div>
            </>
          )}
          {erroWifi && <p role="alert">{erroWifi}</p>}
        </section>
      </div>

      <div className="colunas">
        <section aria-labelledby="titulo-parear">
          <h2 id="titulo-parear">Parear aparelho</h2>
          {conviteAtivo === null ? (
            <>
              <p>
                {urlWifi === null
                  ? 'Ligue o Wi-Fi para parear pelo QR. Pelo cabo, use Conectar.'
                  : 'Gere um convite temporário para conectar um novo celular por QR code ou código de 12 caracteres.'}
              </p>
              <button
                type="button"
                disabled={ocupado || semServidor || urlWifi === null}
                onClick={iniciarPareamento}
              >
                Gerar convite de pareamento
              </button>
            </>
          ) : (
            <div className="painel-convite">
              <img
                className="qr-imagem"
                src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(conviteAtivo.dados.qrSvg)}`}
                alt="QR code para pareamento"
              />
              <div className="dados-convite">
                <p>Ou digite este código no celular:</p>
                <p className="codigo-pareamento" data-testid="codigo-pareamento">
                  {conviteAtivo.dados.codigo}
                </p>
                <p data-testid="contagem-convite">Expira em {conviteAtivo.restante} s</p>
                <button
                  type="button"
                  className="discreto"
                  disabled={ocupado}
                  onClick={cancelarPareamento}
                >
                  Cancelar
                </button>
              </div>
            </div>
          )}
          {erroPareamento && <p role="alert">{erroPareamento}</p>}
        </section>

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
      </div>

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
