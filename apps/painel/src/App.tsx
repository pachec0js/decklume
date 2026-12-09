import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react';
import {
  ehIphone,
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
};

function nomeValidoInicial(): string {
  const sugerido = sugerirNomeAparelho()
    .replace(/[\u0000-\u001F\u007F]/g, '')
    .trim();
  return sugerido.length > 0 ? sugerido : 'Celular';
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

  const [emTelaCheia, setEmTelaCheia] = useState<boolean>(() =>
    estaEmTelaCheia(),
  );
  const [modoExibicao, setModoExibicao] = useState<ModoExibicao>(() =>
    obterModoExibicao(),
  );
  const [erroTelaCheia, setErroTelaCheia] = useState<string | null>(null);
  const [erroWakeLock, setErroWakeLock] = useState(false);

  const temFullscreen = suportaFullscreenApi();
  const temWakeLock = suportaWakeLockApi();
  const iphoneForaStandalone =
    ehIphone() &&
    modoExibicao !== 'standalone' &&
    modoExibicao !== 'fullscreen';
  const contextoSeguro =
    typeof window !== 'undefined' && Boolean(window.isSecureContext);

  const primeiroToqueFeitoRef = useRef(false);
  const sentinelaWakeLockRef = useRef<WakeLockSentinel | null>(null);
  const desmontadoRef = useRef(false);
  const proximoPedidoIdRef = useRef(1);

  useEffect(() => {
    if (extrairSegredoDoFragmento(window.location.hash) !== null) {
      apagarFragmentoDaUrl();
    }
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
    resultadoToque,
    ultimoErroProtocolo,
    enviarToque,
  } = usarConexao({
    credencialInicial: credencialSessao,
    pareamentoPendente,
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
      setEmTelaCheia(estaEmTelaCheia());
      setModoExibicao(obterModoExibicao());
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

  const aoClicarTestarToque = () => {
    const enviou = enviarToque('teste');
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
      setEmTelaCheia(estaEmTelaCheia());
    } catch {
      setErroTelaCheia('Não foi possível entrar em tela cheia.');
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

  const mostrarBotaoTelaCheia =
    temFullscreen &&
    !emTelaCheia &&
    modoExibicao !== 'standalone' &&
    modoExibicao !== 'fullscreen';

  const mostrarAvisoWakeLock = !temWakeLock || erroWakeLock;
  const pareandoAtivo = estadoPareamento !== 'nenhum';

  return (
    <main className="painel">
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
        {!pareadoNaTela ? (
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
        ) : (
          <button
            type="button"
            className="botao-principal"
            disabled={estado !== 'conectado'}
            onClick={aoClicarTestarToque}
          >
            Testar toque
          </button>
        )}

        <div className="mensagens" aria-live="polite">
          {resultadoToque === 'recebido' && (
            <p className="retorno-positivo">Recebido pelo PC</p>
          )}
          {resultadoToque === 'nao_recebido' && (
            <p className="retorno-alerta">O PC não recebeu o toque</p>
          )}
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
          {iphoneForaStandalone && (
            <p className="aviso-sistema">
              Toque em Compartilhar e depois em Adicionar à Tela de Início
            </p>
          )}
        </div>
      </section>

      <footer className="rodape">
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
