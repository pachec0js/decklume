import { useCallback, useEffect, useRef, useState, type FormEvent, type TouchEvent } from 'react';
import {
  ehIos,
  estaEmTelaCheia,
  obterModoExibicao,
  sugerirNomeAparelho,
  suportaFullscreenApi,
  suportaWakeLockApi,
  type ModoExibicao,
} from './ambiente';
import {
  apagarCredencial,
  apagarFragmentoDaUrl,
  carregarCredencial,
  extrairSegredoDoFragmento,
  salvarCredencial,
  type CredencialAparelho,
} from './credenciais';
import {
  usarConexao,
  type EstadoConexao,
  type PedidoPareamentoCliente,
} from './usarConexao';

const ROTULOS_CONEXAO: Record<EstadoConexao, string> = {
  conectando: 'Conectando',
  conectado: 'Conectado',
  sem_conexao: 'Sem conexão',
  desconectado_pelo_pc: 'Desconectado',
};

export const CHAVE_STORAGE_AVISO_IOS = 'decklume.avisoIosDispensado';

const LIMIAR_DESLIZE_PX = 50;

function lerAvisoIosDispensado(): boolean {
  try {
    return window.localStorage.getItem(CHAVE_STORAGE_AVISO_IOS) === '1';
  } catch {
    return false;
  }
}

function nomeValidoInicial(): string {
  const sugerido = sugerirNomeAparelho()
    .replace(/[\u0000-\u001F\u007F]/g, '')
    .trim();
  return sugerido.length > 0 ? sugerido : 'Celular';
}

function corTextoContraste(hex: string): '#04141f' | '#f8fafc' {
  if (!/^#[0-9a-fA-F]{6}$/.test(hex)) {
    return '#f8fafc';
  }
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  const luminancia = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return luminancia > 0.6 ? '#04141f' : '#f8fafc';
}

export function App() {
  const [credencialSessao, setCredencialSessao] =
    useState<CredencialAparelho | null>(() => carregarCredencial());
  const [pareadoNaTela, setPareadoNaTela] = useState(
    () => credencialSessao !== null,
  );
  const [nomeAparelho, setNomeAparelho] = useState(() => nomeValidoInicial());
  const [codigoDigitado, setCodigoDigitado] = useState('');
  const [pareamentoPendente, setPareamentoPendente] =
    useState<PedidoPareamentoCliente | null>(() => {
      if (credencialSessao !== null) {
        return null;
      }
      const segredo = extrairSegredoDoFragmento(window.location.hash);
      if (segredo === null) {
        return null;
      }
      return {
        id: 0,
        modo: 'segredo',
        valor: segredo,
        nome: nomeValidoInicial(),
      };
    });
  const [erroPareamento, setErroPareamento] = useState<string | null>(null);
  const [paginaAtivaId, setPaginaAtivaId] = useState<string>('');
  const [geracaoConexao, setGeracaoConexao] = useState(0);

  const [emTelaCheia, setEmTelaCheia] = useState<boolean>(() =>
    estaEmTelaCheia(),
  );
  const [modoExibicao, setModoExibicao] = useState<ModoExibicao>(() =>
    obterModoExibicao(),
  );
  const [erroTelaCheia, setErroTelaCheia] = useState<string | null>(null);
  const [erroWakeLock, setErroWakeLock] = useState(false);
  const [coberturaDispensada, setCoberturaDispensada] = useState(false);
  const [avisoIosDispensado, setAvisoIosDispensado] = useState<boolean>(() =>
    lerAvisoIosDispensado(),
  );

  const temFullscreen = suportaFullscreenApi();
  const temWakeLock = suportaWakeLockApi();
  const emStandalone =
    modoExibicao === 'standalone' || modoExibicao === 'fullscreen';
  const modoIosOuSemFullscreen = ehIos() || !temFullscreen;
  const mostrarAvisoIos =
    modoIosOuSemFullscreen && !emStandalone && !avisoIosDispensado;
  const contextoSeguro =
    typeof window !== 'undefined' && Boolean(window.isSecureContext);

  const primeiroToqueFeitoRef = useRef(false);
  const sentinelaWakeLockRef = useRef<WakeLockSentinel | null>(null);
  const desmontadoRef = useRef(false);
  const proximoPedidoIdRef = useRef(1);
  const inicioToqueXRef = useRef<number | null>(null);
  const esteveEmTelaCheiaRef = useRef<boolean>(estaEmTelaCheia());
  const processandoCoberturaRef = useRef(false);
  const credencialSessaoRef = useRef(credencialSessao);
  const nomeAparelhoRef = useRef(nomeAparelho);
  credencialSessaoRef.current = credencialSessao;
  nomeAparelhoRef.current = nomeAparelho;

  useEffect(() => {
    if (extrairSegredoDoFragmento(window.location.hash) !== null) {
      apagarFragmentoDaUrl();
    }

    const aoMudarHash = () => {
      const segredo = extrairSegredoDoFragmento(window.location.hash);
      if (segredo === null) {
        return;
      }
      apagarFragmentoDaUrl();

      const credencialAtual = credencialSessaoRef.current ?? carregarCredencial();
      if (credencialAtual !== null) {
        setCredencialSessao(credencialAtual);
        setPareadoNaTela(true);
        setPareamentoPendente(null);
        setErroPareamento(null);
        setGeracaoConexao((atual) => atual + 1);
        return;
      }

      const id = proximoPedidoIdRef.current;
      proximoPedidoIdRef.current += 1;
      setErroPareamento(null);
      setPareamentoPendente({
        id,
        modo: 'segredo',
        valor: segredo,
        nome: nomeAparelhoRef.current.trim() || 'Celular',
      });
      setGeracaoConexao((atual) => atual + 1);
    };

    window.addEventListener('hashchange', aoMudarHash);
    return () => {
      window.removeEventListener('hashchange', aoMudarHash);
    };
  }, []);

  const aoParear = useCallback((novaCredencial: CredencialAparelho) => {
    salvarCredencial(novaCredencial);
    setPareadoNaTela(true);
    setErroPareamento(null);
  }, []);

  const aoPerderAutorizacao = useCallback((mensagem: string) => {
    apagarCredencial();
    setCredencialSessao(null);
    setPareadoNaTela(false);
    setPareamentoPendente(null);
    setErroPareamento(mensagem);
  }, []);

  const aoFalharPareamento = useCallback((mensagem: string) => {
    setPareamentoPendente(null);
    setErroPareamento(mensagem);
  }, []);

  const {
    estado,
    estadoPareamento,
    layout,
    retornosBotoes,
    ultimoErroProtocolo,
    enviarToque,
  } = usarConexao({
    credencialInicial: credencialSessao,
    pareamentoPendente,
    geracaoConexao,
    aoParear,
    aoPerderAutorizacao,
    aoFalharPareamento,
  });

  const solicitarWakeLock = useCallback(async () => {
    if (!suportaWakeLockApi() || desmontadoRef.current) {
      return;
    }

    try {
      const anterior = sentinelaWakeLockRef.current;
      if (anterior !== null && !anterior.released) {
        await anterior.release().catch(() => undefined);
      }

      const sentinela = await navigator.wakeLock.request('screen');
      if (desmontadoRef.current) {
        await sentinela.release().catch(() => undefined);
        return;
      }

      sentinelaWakeLockRef.current = sentinela;
      setErroWakeLock(false);
    } catch {
      if (!desmontadoRef.current) {
        setErroWakeLock(true);
      }
    }
  }, []);

  useEffect(() => {
    desmontadoRef.current = false;

    const aoMudarTelaCheia = () => {
      const agoraTelaCheia = estaEmTelaCheia();
      setEmTelaCheia(agoraTelaCheia);
      setModoExibicao(obterModoExibicao());
      if (agoraTelaCheia) {
        esteveEmTelaCheiaRef.current = true;
      } else if (esteveEmTelaCheiaRef.current) {
        esteveEmTelaCheiaRef.current = false;
        setCoberturaDispensada(false);
      }
    };

    const aoMudarVisibilidade = () => {
      if (
        document.visibilityState === 'visible' &&
        primeiroToqueFeitoRef.current &&
        suportaWakeLockApi()
      ) {
        void solicitarWakeLock();
      }
    };

    document.addEventListener('fullscreenchange', aoMudarTelaCheia);
    document.addEventListener('visibilitychange', aoMudarVisibilidade);

    return () => {
      desmontadoRef.current = true;
      document.removeEventListener('fullscreenchange', aoMudarTelaCheia);
      document.removeEventListener('visibilitychange', aoMudarVisibilidade);

      const sentinela = sentinelaWakeLockRef.current;
      sentinelaWakeLockRef.current = null;
      if (sentinela !== null) {
        void sentinela.release().catch(() => undefined);
      }
    };
  }, [solicitarWakeLock]);

  useEffect(() => {
    if (estado !== 'conectado') {
      setCoberturaDispensada(false);
    }
  }, [estado]);

  const aoClicarBotao = (botaoId: string) => {
    const enviou = enviarToque(botaoId);
    if (!enviou) {
      return;
    }

    if (!primeiroToqueFeitoRef.current) {
      primeiroToqueFeitoRef.current = true;
      if (temWakeLock) {
        void solicitarWakeLock();
      }
    }
  };

  const aoClicarTelaCheia = async () => {
    setErroTelaCheia(null);
    try {
      await document.documentElement.requestFullscreen();
      const agora = estaEmTelaCheia();
      setEmTelaCheia(agora);
      if (agora) {
        esteveEmTelaCheiaRef.current = true;
      }
    } catch {
      setErroTelaCheia('Não foi possível entrar em tela cheia.');
    }
  };

  const aoTocarCobertura = async () => {
    if (processandoCoberturaRef.current) {
      return;
    }
    if (modoIosOuSemFullscreen) {
      setCoberturaDispensada(true);
      return;
    }
    processandoCoberturaRef.current = true;
    try {
      try {
        await document.documentElement.requestFullscreen({
          navigationUI: 'hide',
        });
        const agora = estaEmTelaCheia();
        setEmTelaCheia(agora);
        if (agora) {
          esteveEmTelaCheiaRef.current = true;
        }
      } catch {
        // Falha não impede orientation.lock nem trava o painel.
      }

      const orientacao =
        typeof screen !== 'undefined'
          ? (screen.orientation as
              | (ScreenOrientation & {
                  lock?: (orientation: 'landscape') => Promise<void>;
                })
              | undefined)
          : undefined;
      if (typeof orientacao?.lock === 'function') {
        try {
          await orientacao.lock('landscape');
        } catch {
          // Falha não trava o painel.
        }
      }
    } finally {
      processandoCoberturaRef.current = false;
      setCoberturaDispensada(true);
    }
  };

  const aoFecharAvisoIos = () => {
    setAvisoIosDispensado(true);
    try {
      window.localStorage.setItem(CHAVE_STORAGE_AVISO_IOS, '1');
    } catch {
      // Ignora erro de armazenamento indisponível.
    }
  };

  const aoEnviarPareamento = (evento: FormEvent) => {
    evento.preventDefault();
    const nomeLimpo = nomeAparelho.trim() || 'Celular';

    const codigoLimpo = codigoDigitado.replace(/[\s-]/g, '').toUpperCase();
    if (codigoLimpo.length !== 12) {
      setErroPareamento('Digite os 12 caracteres do código mostrado no PC.');
      return;
    }

    setErroPareamento(null);
    const id = proximoPedidoIdRef.current;
    proximoPedidoIdRef.current += 1;
    setPareamentoPendente({
      id,
      modo: 'codigo',
      valor: codigoLimpo,
      nome: nomeLimpo,
    });
  };

  const paginas = layout?.paginas ?? [];
  const indicePaginaAtual = Math.max(
    0,
    paginas.findIndex((p) => p.id === paginaAtivaId),
  );
  const paginaAtual = paginas[indicePaginaAtual] ?? null;

  const aoIniciarToqueDeslize = (evento: TouchEvent<HTMLDivElement>) => {
    const toque = evento.changedTouches[0];
    inicioToqueXRef.current = toque !== undefined ? toque.clientX : null;
  };

  const aoTerminarToqueDeslize = (evento: TouchEvent<HTMLDivElement>) => {
    const inicioX = inicioToqueXRef.current;
    inicioToqueXRef.current = null;
    const toque = evento.changedTouches[0];
    if (inicioX === null || toque === undefined || paginas.length <= 1) {
      return;
    }
    const deltaX = toque.clientX - inicioX;
    if (Math.abs(deltaX) < LIMIAR_DESLIZE_PX) {
      return;
    }
    const proximoIndice =
      deltaX < 0
        ? Math.min(paginas.length - 1, indicePaginaAtual + 1)
        : Math.max(0, indicePaginaAtual - 1);
    const destino = paginas[proximoIndice];
    if (destino !== undefined) {
      setPaginaAtivaId(destino.id);
    }
  };

  const mostrarBotaoTelaCheia = temFullscreen && !emTelaCheia && !emStandalone;
  const mostrarCobertura =
    estado === 'conectado' &&
    !emTelaCheia &&
    !emStandalone &&
    !coberturaDispensada;

  const mostrarAvisoWakeLock = !temWakeLock || erroWakeLock;
  const pareandoAtivo = estadoPareamento !== 'nenhum';

  return (
    <main className="painel">
      {mostrarCobertura && (
        <div
          className="cobertura-inicio"
          data-testid="cobertura-inicio"
          role="button"
          tabIndex={0}
          aria-label="Toque para começar"
          onPointerDown={(e) => {
            e.preventDefault();
            e.stopPropagation();
          }}
          onPointerUp={(e) => {
            e.preventDefault();
            e.stopPropagation();
            void aoTocarCobertura();
          }}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
          }}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault();
              e.stopPropagation();
              void aoTocarCobertura();
            }
          }}
        >
          <div className="cobertura-inicio-conteudo">
            <span className="cobertura-inicio-titulo">Toque para começar</span>
            {!modoIosOuSemFullscreen && (
              <span className="cobertura-inicio-subtitulo">
                Abre o painel em tela cheia
              </span>
            )}
          </div>
        </div>
      )}
      <header className="topo">
        <div className="marca">
          <span className="titulo">Decklume</span>
          <span
            className={`indicador-conexao indicador-${estado}`}
            data-testid="status-conexao"
          >
            {ROTULOS_CONEXAO[estado]}
          </span>
        </div>

        {mostrarBotaoTelaCheia && (
          <button
            type="button"
            className="botao-secundario"
            onClick={() => {
              void aoClicarTelaCheia();
            }}
          >
            Entrar em tela cheia
          </button>
        )}
      </header>

      <section className="area-central">
        {estado === 'desconectado_pelo_pc' ? (
          <div
            className="cartao-desconectado"
            data-testid="aviso-desconectado-pc"
            role="status"
          >
            <p className="texto-desconectado">
              Desconectado pelo PC. Clique em Conectar no Decklume para voltar.
            </p>
          </div>
        ) : !pareadoNaTela ? (
          pareamentoPendente !== null && pareamentoPendente.modo === 'segredo' ? (
            <div className="cartao-pareamento">
              <h1 className="titulo-pareamento">Parear</h1>
              <p className="retorno-positivo" role="status">
                {estadoPareamento === 'aguardando_confirmacao'
                  ? 'Confirme no PC'
                  : 'Pareando...'}
              </p>
              {erroPareamento !== null && (
                <p className="retorno-alerta" role="alert">
                  {erroPareamento}
                </p>
              )}
            </div>
          ) : (
            <form className="cartao-pareamento" onSubmit={aoEnviarPareamento}>
              <h1 className="titulo-pareamento">Parear</h1>
              {estadoPareamento === 'aguardando_confirmacao' ? (
                <p className="retorno-positivo" role="status">
                  Confirme no PC
                </p>
              ) : (
                <>
                  <label className="campo">
                    <span>Código de pareamento</span>
                    <input
                      type="text"
                      value={codigoDigitado}
                      onChange={(e) => setCodigoDigitado(e.target.value)}
                      placeholder="XXXX-XXXX-XXXX"
                      autoComplete="off"
                      autoCapitalize="characters"
                      disabled={pareandoAtivo}
                    />
                  </label>

                  <label className="campo">
                    <span>Nome do aparelho</span>
                    <input
                      type="text"
                      value={nomeAparelho}
                      onChange={(e) => setNomeAparelho(e.target.value)}
                      maxLength={40}
                      disabled={pareandoAtivo}
                    />
                  </label>

                  <button
                    type="submit"
                    className="botao-principal botao-parear"
                    disabled={pareandoAtivo}
                  >
                    {pareandoAtivo ? 'Conectando...' : 'Parear'}
                  </button>
                </>
              )}

              {erroPareamento !== null && (
                <p className="retorno-alerta" role="alert">
                  {erroPareamento}
                </p>
              )}
            </form>
          )
        ) : layout === null || paginaAtual === null ? (
          <p className="aviso-sistema" role="status">
            Carregando botões...
          </p>
        ) : (
          <div
            className="grade-painel"
            data-testid="grade-painel"
            data-linhas={layout.grade.linhas}
            data-colunas={layout.grade.colunas}
            onTouchStart={aoIniciarToqueDeslize}
            onTouchEnd={aoTerminarToqueDeslize}
          >
            {Array.from({ length: layout.grade.linhas }, (_, linha) =>
              Array.from({ length: layout.grade.colunas }, (_, coluna) => {
                const botao =
                  paginaAtual.botoes.find(
                    (b) => b.linha === linha && b.coluna === coluna,
                  ) ?? null;
                if (botao === null) {
                  return (
                    <div
                      key={`${linha}-${coluna}`}
                      className="celula-vazia"
                      data-testid={`vazia-${linha}-${coluna}`}
                      aria-hidden="true"
                    />
                  );
                }
                const retorno = retornosBotoes[botao.id];
                return (
                  <button
                    key={botao.id}
                    type="button"
                    className={`botao-painel${
                      retorno !== undefined ? ` retorno-${retorno.estado}` : ''
                    }`}
                    style={{
                      backgroundColor: botao.cor,
                      color: corTextoContraste(botao.cor),
                    }}
                    disabled={estado !== 'conectado'}
                    data-linha={linha}
                    data-coluna={coluna}
                    onClick={() => aoClicarBotao(botao.id)}
                  >
                    <span className="rotulo-botao">{botao.rotulo}</span>
                    {retorno !== undefined && (
                      <span
                        className="badge-retorno"
                        data-testid={`retorno-${botao.id}`}
                      >
                        {retorno.texto}
                      </span>
                    )}
                  </button>
                );
              }),
            )}
          </div>
        )}

        {(ultimoErroProtocolo !== null ||
          erroTelaCheia !== null ||
          mostrarAvisoWakeLock ||
          mostrarAvisoIos) && (
          <div className="mensagens" aria-live="polite">
            {ultimoErroProtocolo !== null && (
              <p className="retorno-alerta">{ultimoErroProtocolo}</p>
            )}
            {erroTelaCheia !== null && (
              <p className="retorno-alerta">{erroTelaCheia}</p>
            )}
            {mostrarAvisoWakeLock && (
              <p className="aviso-sistema">
                Ajuste o bloqueio automático da tela no aparelho
              </p>
            )}
            {mostrarAvisoIos && (
              <div className="aviso-ios" role="note">
                <span>
                  Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de
                  Início
                </span>
                <button
                  type="button"
                  className="botao-fechar-aviso"
                  aria-label="Fechar aviso"
                  onClick={aoFecharAvisoIos}
                >
                  ×
                </button>
              </div>
            )}
          </div>
        )}
      </section>

      <footer className="rodape">
        {pareadoNaTela && paginas.length > 0 && paginaAtual !== null && (
          <nav className="abas-painel" role="tablist" aria-label="Páginas">
            {paginas.map((pagina) => (
              <button
                key={pagina.id}
                type="button"
                role="tab"
                aria-selected={pagina.id === paginaAtual.id}
                className={
                  pagina.id === paginaAtual.id ? 'aba-painel ativa' : 'aba-painel'
                }
                onClick={() => setPaginaAtivaId(pagina.id)}
              >
                {pagina.nome}
              </button>
            ))}
          </nav>
        )}

        <details className="diagnostico">
          <summary>Diagnóstico</summary>
          <dl className="lista-diagnostico">
            <div className="item-diagnostico">
              <dt>Contexto seguro</dt>
              <dd>{contextoSeguro ? 'Sim' : 'Não'}</dd>
            </div>
            <div className="item-diagnostico">
              <dt>Fullscreen API</dt>
              <dd>{temFullscreen ? 'Sim' : 'Não'}</dd>
            </div>
            <div className="item-diagnostico">
              <dt>Wake Lock</dt>
              <dd>{temWakeLock ? 'Sim' : 'Não'}</dd>
            </div>
            <div className="item-diagnostico">
              <dt>Modo de exibição</dt>
              <dd>{modoExibicao}</dd>
            </div>
          </dl>
        </details>
      </footer>
    </main>
  );
}
