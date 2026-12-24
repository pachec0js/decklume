import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App, CHAVE_STORAGE_AVISO_IOS } from './App';
import { CHAVE_STORAGE_APARELHO } from './credenciais';

const CHAVE_TESTE = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const APARELHO_ID_TESTE = 'aparelho-teste-1';

const LAYOUT_PADRAO_TESTE = {
  tipo: 'layout',
  revisao: 1,
  grade: { linhas: 2, colunas: 3 },
  paginas: [
    {
      id: 'principal',
      nome: 'Principal',
      botoes: [
        {
          id: 'btn-docs',
          linha: 0,
          coluna: 1,
          rotulo: 'Docs',
          cor: '#0ea5e9',
        },
        {
          id: 'btn-pasta',
          linha: 1,
          coluna: 2,
          rotulo: 'Pasta',
          cor: '#22c55e',
        },
      ],
    },
    {
      id: 'midia',
      nome: 'Mídia',
      botoes: [
        {
          id: 'btn-play',
          linha: 0,
          coluna: 0,
          rotulo: 'Play',
          cor: '#f59e0b',
        },
      ],
    },
  ],
};

class WebSocketFalso extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;

  static instancias: WebSocketFalso[] = [];

  readonly url: string;
  readyState = WebSocketFalso.CONNECTING;
  enviados: string[] = [];
  fechado = false;
  private readonly listenersAtivos = new Map<
    string,
    Set<EventListenerOrEventListenerObject>
  >();
  private timerFechamento: ReturnType<typeof setTimeout> | null = null;

  constructor(url: string) {
    super();
    this.url = url;
    WebSocketFalso.instancias.push(this);
  }

  override addEventListener(
    type: string,
    callback: EventListenerOrEventListenerObject | null,
    options?: AddEventListenerOptions | boolean,
  ): void {
    super.addEventListener(type, callback, options);
    if (callback !== null) {
      let conjunto = this.listenersAtivos.get(type);
      if (conjunto === undefined) {
        conjunto = new Set();
        this.listenersAtivos.set(type, conjunto);
      }
      conjunto.add(callback);
    }
  }

  override removeEventListener(
    type: string,
    callback: EventListenerOrEventListenerObject | null,
    options?: EventListenerOptions | boolean,
  ): void {
    super.removeEventListener(type, callback, options);
    if (callback !== null) {
      this.listenersAtivos.get(type)?.delete(callback);
    }
  }

  contarListeners(tipo?: string): number {
    if (tipo !== undefined) {
      return this.listenersAtivos.get(tipo)?.size ?? 0;
    }
    let total = 0;
    for (const conjunto of this.listenersAtivos.values()) {
      total += conjunto.size;
    }
    return total;
  }

  send(dados: string): void {
    this.enviados.push(dados);
  }

  close(): void {
    if (
      this.readyState === WebSocketFalso.CLOSING ||
      this.readyState === WebSocketFalso.CLOSED
    ) {
      return;
    }
    this.fechado = true;
    this.readyState = WebSocketFalso.CLOSING;
    this.timerFechamento = setTimeout(() => {
      this.timerFechamento = null;
      if (this.readyState === WebSocketFalso.CLOSED) {
        return;
      }
      this.readyState = WebSocketFalso.CLOSED;
      this.dispatchEvent(new Event('close'));
    }, 0);
  }

  static limparPendentes(): void {
    for (const instancia of WebSocketFalso.instancias) {
      if (instancia.timerFechamento !== null) {
        clearTimeout(instancia.timerFechamento);
        instancia.timerFechamento = null;
      }
    }
  }

  simularAbertura(): void {
    this.readyState = WebSocketFalso.OPEN;
    this.dispatchEvent(new Event('open'));
  }

  simularMensagem(payload: unknown): void {
    this.dispatchEvent(
      new MessageEvent('message', {
        data: typeof payload === 'string' ? payload : JSON.stringify(payload),
      }),
    );
  }

  simularErroEFechamento(): void {
    this.dispatchEvent(new Event('error'));
    this.close();
  }
}

function configurarCredencialSalva() {
  window.localStorage.setItem(
    CHAVE_STORAGE_APARELHO,
    JSON.stringify({ aparelhoId: APARELHO_ID_TESTE, chave: CHAVE_TESTE }),
  );
}

function autenticarWs(
  ws: WebSocketFalso,
  desafio = 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
  layout = LAYOUT_PADRAO_TESTE,
) {
  ws.simularAbertura();
  ws.simularMensagem({ tipo: 'ola', versaoProtocolo: 2, desafio });
  ws.simularMensagem({ tipo: 'autenticado' });
  ws.simularMensagem(layout);
}

function configurarAmbiente({
  userAgent = 'Mozilla/5.0 (Linux; Android 14; Pixel 8)',
  displayMode = 'browser',
  standaloneNavigator = false,
  suporteFullscreen = true,
  requestFullscreen = vi.fn().mockResolvedValue(undefined),
  orientationLock = vi.fn().mockResolvedValue(undefined),
  suporteWakeLock = false,
  requestWakeLock = vi.fn(),
  isSecureContext = true,
  maxTouchPoints = 0,
}: {
  userAgent?: string;
  displayMode?: 'browser' | 'standalone' | 'fullscreen';
  standaloneNavigator?: boolean;
  suporteFullscreen?: boolean;
  requestFullscreen?: (options?: FullscreenOptions) => Promise<void>;
  orientationLock?: ((orientation: string) => Promise<void>) | undefined;
  suporteWakeLock?: boolean;
  requestWakeLock?: () => Promise<WakeLockSentinel>;
  isSecureContext?: boolean;
  maxTouchPoints?: number;
} = {}) {
  Object.defineProperty(window, 'isSecureContext', {
    configurable: true,
    value: isSecureContext,
  });

  Object.defineProperty(navigator, 'userAgent', {
    configurable: true,
    value: userAgent,
  });

  Object.defineProperty(navigator, 'maxTouchPoints', {
    configurable: true,
    value: maxTouchPoints,
  });

  Object.defineProperty(navigator, 'standalone', {
    configurable: true,
    value: standaloneNavigator ? true : undefined,
  });

  Object.defineProperty(window, 'matchMedia', {
    configurable: true,
    value: vi.fn().mockImplementation((query: string) => ({
      matches: query === `(display-mode: ${displayMode})`,
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  });

  Object.defineProperty(document, 'fullscreenEnabled', {
    configurable: true,
    value: suporteFullscreen,
  });

  Object.defineProperty(document, 'fullscreenElement', {
    configurable: true,
    writable: true,
    value: null,
  });

  Object.defineProperty(document.documentElement, 'requestFullscreen', {
    configurable: true,
    value: suporteFullscreen ? requestFullscreen : undefined,
  });

  Object.defineProperty(window, 'screen', {
    configurable: true,
    value: {
      orientation:
        orientationLock !== undefined ? { lock: orientationLock } : undefined,
    },
  });

  Object.defineProperty(navigator, 'wakeLock', {
    configurable: true,
    value: suporteWakeLock ? { request: requestWakeLock } : undefined,
  });
}

describe('Painel Decklume', () => {
  beforeEach(() => {
    WebSocketFalso.instancias = [];
    window.localStorage.clear();
    window.history.replaceState(null, '', '/');
    vi.stubGlobal('WebSocket', WebSocketFalso);
    configurarAmbiente();
  });

  afterEach(() => {
    cleanup();
    WebSocketFalso.limparPendentes();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it('lê #p=<segredo>, apaga o fragmento com history.replaceState, pareia automaticamente sem formulário e grava credencial', () => {
    const replaceSpy = vi.spyOn(window.history, 'replaceState');
    window.history.replaceState(null, '', '/#p=segredo_qr_1234567890');
    replaceSpy.mockClear();

    const { container } = render(
      <StrictMode>
        <App />
      </StrictMode>,
    );

    expect(replaceSpy).toHaveBeenCalledWith(null, '', '/');
    expect(window.location.hash).toBe('');
    expect(container.querySelector('form')).toBeNull();
    expect(screen.queryByLabelText('Nome do aparelho')).toBeNull();
    expect(screen.queryByLabelText('Código de pareamento')).toBeNull();
    expect(screen.getByText('Pareando...')).toBeTruthy();

    expect(WebSocketFalso.instancias.length).toBeGreaterThanOrEqual(1);
    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });

    expect(JSON.parse(ws.enviados[0]!)).toEqual({
      tipo: 'parear',
      segredo: 'segredo_qr_1234567890',
      nome: 'Pixel 8',
    });

    act(() => {
      ws.simularMensagem({ tipo: 'aguardando_confirmacao' });
    });
    expect(screen.getByText('Confirme no PC')).toBeTruthy();

    act(() => {
      ws.simularMensagem({
        tipo: 'pareado',
        aparelhoId: APARELHO_ID_TESTE,
        chave: CHAVE_TESTE,
      });
    });

    expect(
      JSON.parse(window.localStorage.getItem(CHAVE_STORAGE_APARELHO)!),
    ).toEqual({
      aparelhoId: APARELHO_ID_TESTE,
      chave: CHAVE_TESTE,
    });
    expect(JSON.parse(ws.enviados[1]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });

    expect(screen.getByText('Carregando botões...')).toBeTruthy();

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
      ws.simularMensagem(LAYOUT_PADRAO_TESTE);
    });
    const botaoDocs = screen.getByRole('button', {
      name: 'Docs',
    }) as HTMLButtonElement;
    expect(botaoDocs.disabled).toBe(false);
  });

  it('pareia convite USB com #p= direto sem aguardando_confirmacao nem formulário e apaga fragmento', () => {
    const replaceSpy = vi.spyOn(window.history, 'replaceState');
    window.history.replaceState(null, '', '/#p=segredo_usb_1234567890');
    replaceSpy.mockClear();

    const { container } = render(
      <StrictMode>
        <App />
      </StrictMode>,
    );

    expect(replaceSpy).toHaveBeenCalledWith(null, '', '/');
    expect(window.location.hash).toBe('');
    expect(container.querySelector('form')).toBeNull();
    expect(screen.queryByLabelText('Nome do aparelho')).toBeNull();
    expect(screen.queryByLabelText('Código de pareamento')).toBeNull();

    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });

    expect(JSON.parse(ws.enviados[0]!)).toEqual({
      tipo: 'parear',
      segredo: 'segredo_usb_1234567890',
      nome: 'Pixel 8',
    });

    act(() => {
      ws.simularMensagem({
        tipo: 'pareado',
        aparelhoId: APARELHO_ID_TESTE,
        chave: CHAVE_TESTE,
      });
    });

    expect(
      JSON.parse(window.localStorage.getItem(CHAVE_STORAGE_APARELHO)!),
    ).toEqual({
      aparelhoId: APARELHO_ID_TESTE,
      chave: CHAVE_TESTE,
    });
    expect(JSON.parse(ws.enviados[1]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
      ws.simularMensagem(LAYOUT_PADRAO_TESTE);
    });

    const botaoDocs = screen.getByRole('button', {
      name: 'Docs',
    }) as HTMLButtonElement;
    expect(botaoDocs.disabled).toBe(false);
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectado');
  });

  it('com credencial válida já gravada e #p= na URL, apaga fragmento e autentica direto sem parear', () => {
    configurarCredencialSalva();
    const replaceSpy = vi.spyOn(window.history, 'replaceState');
    window.history.replaceState(null, '', '/#p=segredo_usb_ignorado_1234');
    replaceSpy.mockClear();

    render(<App />);

    expect(replaceSpy).toHaveBeenCalledWith(null, '', '/');
    expect(window.location.hash).toBe('');

    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });

    expect(ws.enviados).toHaveLength(1);
    expect(JSON.parse(ws.enviados[0]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
      ws.simularMensagem(LAYOUT_PADRAO_TESTE);
    });

    const botaoDocs = screen.getByRole('button', {
      name: 'Docs',
    }) as HTMLButtonElement;
    expect(botaoDocs.disabled).toBe(false);
  });

  it('pareia por código de 12 caracteres e não reconecta em laço após pareamento_recusado', () => {
    vi.useFakeTimers();
    render(<App />);

    expect(screen.getByRole('heading', { name: 'Parear' })).toBeTruthy();
    const inputCodigo = screen.getByLabelText('Código de pareamento');
    fireEvent.change(inputCodigo, { target: { value: 'ABCD-EFGH-JKMN' } });
    fireEvent.click(screen.getByRole('button', { name: 'Parear' }));

    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });
    expect(JSON.parse(ws.enviados[0]!)).toEqual({
      tipo: 'parear',
      codigo: 'ABCDEFGHJKMN',
      nome: 'Pixel 8',
    });

    act(() => {
      ws.simularMensagem({ tipo: 'aguardando_confirmacao' });
    });
    expect(screen.getByText('Confirme no PC')).toBeTruthy();

    act(() => {
      ws.simularMensagem({ tipo: 'erro', codigo: 'pareamento_recusado' });
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByText('Pareamento recusado no PC.')).toBeTruthy();
    expect(window.localStorage.getItem(CHAVE_STORAGE_APARELHO)).toBeNull();

    // Não deve agendar nova tentativa de conexão sem ação do usuário.
    act(() => {
      vi.advanceTimersByTime(30000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(1);
  });

  it('autentica antes de habilitar botões da grade e apaga credencial ao receber nao_autorizado sem reconectar', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);

    const status = screen.getByTestId('status-conexao');

    expect(status.textContent).toBe('Conectando');
    expect(screen.getByText('Carregando botões...')).toBeTruthy();

    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });

    // Após `ola`, enviou `autenticar`, mas continua Conectando até `autenticado`.
    expect(JSON.parse(ws.enviados[0]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });
    expect(status.textContent).toBe('Conectando');

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
      ws.simularMensagem(LAYOUT_PADRAO_TESTE);
    });
    expect(status.textContent).toBe('Conectado');
    const botaoDocs = screen.getByRole('button', {
      name: 'Docs',
    }) as HTMLButtonElement;
    expect(botaoDocs.disabled).toBe(false);

    // Receber nao_autorizado apaga credencial e volta à tela de pareamento sem reconectar.
    act(() => {
      ws.simularMensagem({ tipo: 'erro', codigo: 'nao_autorizado' });
      vi.advanceTimersByTime(0);
    });

    expect(window.localStorage.getItem(CHAVE_STORAGE_APARELHO)).toBeNull();
    expect(
      screen.getByText('Este aparelho não está mais autorizado. Pareie de novo'),
    ).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Parear' })).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(30000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(1);
  });

  it('envia contador crescente com botaoId e mostra retorno curto apenas no botão correspondente', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws);
    });

    const botaoDocs = screen.getByRole('button', { name: 'Docs' });

    fireEvent.click(botaoDocs);
    expect(ws.enviados).toHaveLength(2);
    expect(JSON.parse(ws.enviados[1]!)).toMatchObject({
      tipo: 'pressionar',
      botaoId: 'btn-docs',
      seq: 1,
      contador: 1,
    });
    expect(typeof JSON.parse(ws.enviados[1]!).mac).toBe('string');
    expect(screen.queryByTestId('retorno-btn-docs')).toBeNull();

    // Resultado com seq diferente é ignorado.
    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 99, ok: true });
    });
    expect(screen.queryByTestId('retorno-btn-docs')).toBeNull();

    // Resultado com seq 1 mostra OK no botão e some após o prazo curto.
    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 1, ok: true });
    });
    expect(screen.getByTestId('retorno-btn-docs').textContent).toBe('OK');

    act(() => {
      vi.advanceTimersByTime(1200);
    });
    expect(screen.queryByTestId('retorno-btn-docs')).toBeNull();

    // Novo toque incrementa seq e contador, e exibe erro curto no botão.
    fireEvent.click(botaoDocs);
    expect(JSON.parse(ws.enviados[2]!)).toMatchObject({
      tipo: 'pressionar',
      botaoId: 'btn-docs',
      seq: 2,
      contador: 2,
    });

    act(() => {
      ws.simularMensagem({
        tipo: 'resultado',
        seq: 2,
        ok: false,
        erro: 'acao_falhou',
      });
    });
    expect(screen.getByTestId('retorno-btn-docs').textContent).toBe('Erro');

    fireEvent.click(screen.getByRole('button', { name: 'Pasta' }));
    act(() => {
      ws.simularMensagem({
        tipo: 'resultado',
        seq: 3,
        ok: false,
        erro: 'botao_desconhecido',
      });
    });
    expect(screen.getByTestId('retorno-btn-pasta').textContent).toBe('Indisponível');
  });

  it('apaga o retorno curto dos botões quando a conexão cai', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    act(() => ws.simularMensagem({ tipo: 'resultado', seq: 1, ok: true }));
    expect(screen.getByTestId('retorno-btn-docs').textContent).toBe('OK');

    act(() => {
      ws.close();
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Sem conexão');
    expect(screen.queryByTestId('retorno-btn-docs')).toBeNull();
  });

  it('desenha a grade nas posições corretas, troca página por aba/deslize e atualiza ao receber novo layout', () => {
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });

    const grade = screen.getByTestId('grade-painel');
    expect(grade.getAttribute('data-linhas')).toBe('2');
    expect(grade.getAttribute('data-colunas')).toBe('3');
    expect(screen.getByTestId('vazia-0-0')).toBeTruthy();
    const docs = screen.getByRole('button', { name: 'Docs' });
    expect(docs.getAttribute('data-linha')).toBe('0');
    expect(docs.getAttribute('data-coluna')).toBe('1');
    const pasta = screen.getByRole('button', { name: 'Pasta' });
    expect(pasta.getAttribute('data-linha')).toBe('1');
    expect(pasta.getAttribute('data-coluna')).toBe('2');

    // Troca para a página Mídia pela aba inferior.
    fireEvent.click(screen.getByRole('tab', { name: 'Mídia' }));
    expect(screen.getByRole('button', { name: 'Play' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Docs' })).toBeNull();

    // Novo layout mantendo a página Mídia deve permanecer nela e atualizar seus botões.
    act(() => {
      ws.simularMensagem({
        tipo: 'layout',
        revisao: 2,
        grade: { linhas: 2, colunas: 3 },
        paginas: [
          LAYOUT_PADRAO_TESTE.paginas[0]!,
          {
            id: 'midia',
            nome: 'Mídia',
            botoes: [
              {
                id: 'btn-pause',
                linha: 0,
                coluna: 1,
                rotulo: 'Pause',
                cor: '#ef4444',
              },
            ],
          },
        ],
      });
    });
    expect(screen.getByRole('button', { name: 'Pause' })).toBeTruthy();

    // Deslize para a direita volta para Principal.
    fireEvent.touchStart(screen.getByTestId('grade-painel'), {
      changedTouches: [{ clientX: 40 }],
    });
    fireEvent.touchEnd(screen.getByTestId('grade-painel'), {
      changedTouches: [{ clientX: 160 }],
    });
    expect(screen.getByRole('button', { name: 'Docs' })).toBeTruthy();

    // Deslize para a esquerda avança para Mídia; depois um layout que remove Mídia volta à primeira página.
    fireEvent.touchStart(screen.getByTestId('grade-painel'), {
      changedTouches: [{ clientX: 180 }],
    });
    fireEvent.touchEnd(screen.getByTestId('grade-painel'), {
      changedTouches: [{ clientX: 60 }],
    });
    expect(screen.getByRole('button', { name: 'Pause' })).toBeTruthy();

    act(() => {
      ws.simularMensagem({
        tipo: 'layout',
        revisao: 3,
        grade: { linhas: 1, colunas: 2 },
        paginas: [
          {
            id: 'principal',
            nome: 'Principal',
            botoes: [
              {
                id: 'btn-novo',
                linha: 0,
                coluna: 0,
                rotulo: 'Atualizado',
                cor: '#10b981',
              },
            ],
          },
        ],
      });
    });
    expect(screen.getByRole('button', { name: 'Atualizado' })).toBeTruthy();
  });

  it('reconecta com espera crescente (1, 2, 4, 8, 15s), zera após autenticado e limpa ao desmontar', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    const { unmount } = render(<App />);

    expect(WebSocketFalso.instancias).toHaveLength(1);

    const esperas = [1000, 2000, 4000, 8000, 15000, 15000];
    for (const [indice, espera] of esperas.entries()) {
      const atual = WebSocketFalso.instancias[indice]!;
      act(() => {
        atual.close();
        vi.advanceTimersByTime(0);
      });
      expect(atual.readyState).toBe(WebSocketFalso.CLOSED);

      act(() => {
        vi.advanceTimersByTime(espera - 1);
      });
      expect(WebSocketFalso.instancias).toHaveLength(indice + 1);

      act(() => {
        vi.advanceTimersByTime(1);
      });
      expect(WebSocketFalso.instancias).toHaveLength(indice + 2);
    }

    const conectado = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(conectado);
      conectado.close();
      vi.advanceTimersByTime(0);
    });

    const totalAntes = WebSocketFalso.instancias.length;
    act(() => {
      vi.advanceTimersByTime(999);
    });
    expect(WebSocketFalso.instancias).toHaveLength(totalAntes);

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(WebSocketFalso.instancias).toHaveLength(totalAntes + 1);

    const ultimo = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    unmount();
    expect(ultimo.fechado).toBe(true);

    act(() => {
      vi.advanceTimersByTime(20000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(totalAntes + 1);
  });

  it('mantém um único socket ativo em StrictMode mesmo com close atrasado do primeiro socket', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();

    render(
      <StrictMode>
        <App />
      </StrictMode>,
    );

    expect(WebSocketFalso.instancias).toHaveLength(2);
    const ws1 = WebSocketFalso.instancias[0]!;
    const ws2 = WebSocketFalso.instancias[1]!;

    expect(ws1.fechado).toBe(true);
    expect(ws1.contarListeners()).toBe(0);

    act(() => {
      vi.advanceTimersByTime(0);
    });
    expect(ws1.readyState).toBe(WebSocketFalso.CLOSED);
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectando');

    act(() => {
      vi.advanceTimersByTime(20000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(2);

    act(() => {
      autenticarWs(ws2);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectado');
    expect(
      WebSocketFalso.instancias.filter((ws) => ws.readyState === WebSocketFalso.OPEN),
    ).toHaveLength(1);
  });

  it('remove imediatamente todos os listeners do socket ao desmontar', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();

    const { unmount } = render(<App />);
    const ws = WebSocketFalso.instancias[0]!;

    expect(ws.contarListeners()).toBe(4);
    unmount();
    expect(ws.contarListeners()).toBe(0);

    act(() => {
      vi.advanceTimersByTime(20000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(1);
  });

  it('controla botão Entrar em tela cheia com suporte, erro e sem suporte', async () => {
    const requestFullscreen = vi
      .fn()
      .mockRejectedValueOnce(new Error('bloqueado'))
      .mockResolvedValueOnce(undefined);

    configurarAmbiente({
      suporteFullscreen: true,
      requestFullscreen,
    });

    render(<App />);
    const botaoTelaCheia = screen.getByRole('button', {
      name: 'Entrar em tela cheia',
    });

    await act(async () => {
      fireEvent.click(botaoTelaCheia);
    });
    expect(
      screen.getByText('Não foi possível entrar em tela cheia.'),
    ).toBeTruthy();

    await act(async () => {
      Object.defineProperty(document, 'fullscreenElement', {
        configurable: true,
        writable: true,
        value: document.documentElement,
      });
      fireEvent.click(botaoTelaCheia);
    });
    expect(
      screen.queryByRole('button', { name: 'Entrar em tela cheia' }),
    ).toBeNull();

    cleanup();

    configurarAmbiente({ suporteFullscreen: false });
    render(<App />);
    expect(
      screen.queryByRole('button', { name: 'Entrar em tela cheia' }),
    ).toBeNull();
  });

  it('trata Wake Lock ausente, solicitação no primeiro toque e reaquisição ao ficar visível', async () => {
    configurarAmbiente({ suporteWakeLock: false });
    render(<App />);
    expect(
      screen.getByText('Ajuste o bloqueio automático da tela no aparelho'),
    ).toBeTruthy();

    cleanup();

    const release = vi.fn().mockResolvedValue(undefined);
    const requestWakeLock = vi
      .fn()
      .mockResolvedValue({ released: false, release } as unknown as WakeLockSentinel);
    configurarAmbiente({ suporteWakeLock: true, requestWakeLock });
    configurarCredencialSalva();

    render(<App />);
    expect(
      screen.queryByText('Ajuste o bloqueio automático da tela no aparelho'),
    ).toBeNull();

    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws);
    });

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    });
    expect(requestWakeLock).toHaveBeenCalledTimes(1);

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    });
    expect(requestWakeLock).toHaveBeenCalledTimes(1);

    Object.defineProperty(document, 'visibilityState', {
      configurable: true,
      value: 'visible',
    });
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(requestWakeLock).toHaveBeenCalledTimes(2);

    requestWakeLock.mockRejectedValueOnce(new Error('sem contexto seguro'));
    await act(async () => {
      document.dispatchEvent(new Event('visibilitychange'));
    });
    expect(
      screen.getByText('Ajuste o bloqueio automático da tela no aparelho'),
    ).toBeTruthy();
  });

  it('mostra cobertura após autenticado, entra em tela cheia e deitado nessa ordem sem enviar pressionar e volta ao sair', async () => {
    const ordem: string[] = [];
    const requestFullscreen = vi.fn().mockImplementation(async () => {
      ordem.push('requestFullscreen');
      Object.defineProperty(document, 'fullscreenElement', {
        configurable: true,
        writable: true,
        value: document.documentElement,
      });
      document.dispatchEvent(new Event('fullscreenchange'));
    });
    const orientationLock = vi.fn().mockImplementation(async () => {
      ordem.push('orientation.lock');
    });

    configurarAmbiente({ requestFullscreen, orientationLock });
    configurarCredencialSalva();

    render(<App />);
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();

    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });

    const cobertura = screen.getByTestId('cobertura-inicio');
    expect(cobertura.textContent).toContain('Toque para começar');
    const enviadosAntes = ws.enviados.length;

    await act(async () => {
      fireEvent.pointerUp(cobertura);
    });

    expect(requestFullscreen).toHaveBeenCalledWith({ navigationUI: 'hide' });
    expect(orientationLock).toHaveBeenCalledWith('landscape');
    expect(ordem).toEqual(['requestFullscreen', 'orientation.lock']);
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    expect(ws.enviados).toHaveLength(enviadosAntes);

    // Sair da tela cheia faz a cobertura voltar sem desconectar.
    act(() => {
      Object.defineProperty(document, 'fullscreenElement', {
        configurable: true,
        writable: true,
        value: null,
      });
      document.dispatchEvent(new Event('fullscreenchange'));
    });

    expect(screen.getByTestId('cobertura-inicio')).toBeTruthy();
    expect(ws.fechado).toBe(false);
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectado');
  });

  it('falha em requestFullscreen ou orientation.lock não impede a outra nem trava o painel', async () => {
    const requestFullscreenFalha = vi
      .fn()
      .mockRejectedValueOnce(new Error('bloqueado'));
    const orientationLockOk = vi.fn().mockResolvedValueOnce(undefined);

    configurarAmbiente({
      requestFullscreen: requestFullscreenFalha,
      orientationLock: orientationLockOk,
    });
    configurarCredencialSalva();

    render(<App />);
    const ws1 = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws1);
    });

    await act(async () => {
      fireEvent.pointerUp(screen.getByTestId('cobertura-inicio'));
    });

    expect(requestFullscreenFalha).toHaveBeenCalledTimes(1);
    expect(orientationLockOk).toHaveBeenCalledWith('landscape');
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    expect(ws1.enviados).toHaveLength(2);

    cleanup();

    const requestFullscreenOk = vi.fn().mockResolvedValueOnce(undefined);
    const orientationLockFalha = vi
      .fn()
      .mockRejectedValueOnce(new Error('nao suportado'));

    configurarAmbiente({
      requestFullscreen: requestFullscreenOk,
      orientationLock: orientationLockFalha,
    });
    configurarCredencialSalva();

    render(<App />);
    const ws2 = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws2);
    });

    await act(async () => {
      fireEvent.pointerUp(screen.getByTestId('cobertura-inicio'));
    });

    expect(requestFullscreenOk).toHaveBeenCalledTimes(1);
    expect(orientationLockFalha).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    expect(ws2.enviados).toHaveLength(2);
  });

  it('no iOS simulado fecha a cobertura sem requestFullscreen e mostra aviso dispensável lembrado no localStorage', async () => {
    const requestFullscreen = vi.fn().mockResolvedValue(undefined);
    const orientationLock = vi.fn().mockResolvedValue(undefined);
    configurarAmbiente({
      userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)',
      displayMode: 'browser',
      suporteFullscreen: false,
      requestFullscreen,
      orientationLock,
    });
    configurarCredencialSalva();

    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });

    expect(
      screen.getByText(
        'Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de Início',
      ),
    ).toBeTruthy();

    const enviadosAntes = ws.enviados.length;
    await act(async () => {
      fireEvent.pointerUp(screen.getByTestId('cobertura-inicio'));
    });

    expect(requestFullscreen).not.toHaveBeenCalled();
    expect(orientationLock).not.toHaveBeenCalled();
    expect(ws.enviados).toHaveLength(enviadosAntes);
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();

    // Fechar o aviso grava no localStorage e permanece fechado ao remontar.
    fireEvent.click(screen.getByRole('button', { name: 'Fechar aviso' }));
    expect(window.localStorage.getItem(CHAVE_STORAGE_AVISO_IOS)).toBe('1');
    expect(
      screen.queryByText(
        'Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de Início',
      ),
    ).toBeNull();

    cleanup();

    render(<App />);
    expect(
      screen.queryByText(
        'Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de Início',
      ),
    ).toBeNull();
  });

  it('em modo standalone (display-mode ou navigator.standalone) não mostra cobertura nem aviso iOS', () => {
    configurarAmbiente({
      userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)',
      displayMode: 'standalone',
      suporteFullscreen: false,
    });
    configurarCredencialSalva();

    render(<App />);
    const ws1 = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws1);
    });

    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    expect(
      screen.queryByText(
        'Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de Início',
      ),
    ).toBeNull();
    expect(screen.getByText('Diagnóstico')).toBeTruthy();

    cleanup();

    configurarAmbiente({
      userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)',
      displayMode: 'browser',
      standaloneNavigator: true,
      suporteFullscreen: false,
    });
    configurarCredencialSalva();

    render(<App />);
    const ws2 = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws2);
    });

    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    expect(
      screen.queryByText(
        'Para tela cheia no iPhone: Compartilhar → Adicionar à Tela de Início',
      ),
    ).toBeNull();
  });

  it('mostra orientação clara quando recebe resultado atalho_indisponivel e limpa após sucesso', () => {
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });

    const botaoDocs = screen.getByRole('button', { name: 'Docs' });
    fireEvent.click(botaoDocs);
    act(() => {
      ws.simularMensagem({
        tipo: 'resultado',
        seq: 1,
        ok: false,
        erro: 'atalho_indisponivel',
      });
    });

    expect(screen.getByTestId('retorno-btn-docs').textContent).toBe('Indisponível');
    expect(
      screen.getByText(
        'Atalho indisponível. Veja o aviso na janela do Decklume no PC.',
      ),
    ).toBeTruthy();

    fireEvent.click(botaoDocs);
    act(() => {
      ws.simularMensagem({
        tipo: 'resultado',
        seq: 2,
        ok: true,
      });
    });

    expect(
      screen.queryByText(
        'Atalho indisponível. Veja o aviso na janela do Decklume no PC.',
      ),
    ).toBeNull();
  });

  it('trata desconectado_pelo_pc mantendo credencial, sem reconectar, sem cobertura mesmo em tela cheia e reconecta via hashchange', () => {
    vi.useFakeTimers();
    window.history.replaceState(null, '', '/#p=segredo_inicial_123456');
    const replaceSpy = vi.spyOn(window.history, 'replaceState');
    replaceSpy.mockClear();

    render(<App />);

    expect(window.location.hash).toBe('');
    const ws1 = WebSocketFalso.instancias[0]!;
    act(() => {
      ws1.simularAbertura();
      ws1.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
      ws1.simularMensagem({
        tipo: 'pareado',
        aparelhoId: APARELHO_ID_TESTE,
        chave: CHAVE_TESTE,
      });
      ws1.simularMensagem({ tipo: 'autenticado' });
      ws1.simularMensagem(LAYOUT_PADRAO_TESTE);
    });

    // Entra em tela cheia e registra um retorno curto no botão.
    act(() => {
      Object.defineProperty(document, 'fullscreenElement', {
        configurable: true,
        writable: true,
        value: document.documentElement,
      });
      document.dispatchEvent(new Event('fullscreenchange'));
    });
    fireEvent.click(screen.getByRole('button', { name: 'Docs' }));
    act(() => {
      ws1.simularMensagem({ tipo: 'resultado', seq: 1, ok: true });
    });
    expect(screen.getByTestId('retorno-btn-docs').textContent).toBe('OK');

    // Recebe desconectado_pelo_pc do PC.
    act(() => {
      ws1.simularMensagem({ tipo: 'erro', codigo: 'desconectado_pelo_pc' });
      vi.advanceTimersByTime(0);
    });

    const aviso = screen.getByTestId('aviso-desconectado-pc');
    expect(aviso.textContent).toBe(
      'Desconectado pelo PC. Clique em Conectar no Decklume para voltar.',
    );
    expect(aviso.getAttribute('style')).toBeNull();
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
    expect(screen.queryByTestId('grade-painel')).toBeNull();
    expect(screen.queryByTestId('retorno-btn-docs')).toBeNull();
    expect(screen.getByTestId('status-conexao').textContent).toBe('Desconectado');
    // Credencial continua salva.
    expect(
      JSON.parse(window.localStorage.getItem(CHAVE_STORAGE_APARELHO)!),
    ).toEqual({
      aparelhoId: APARELHO_ID_TESTE,
      chave: CHAVE_TESTE,
    });

    // Mesmo após mais de 15 s, não tenta reconectar sozinho.
    act(() => {
      vi.advanceTimersByTime(30000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(1);

    // hashchange sem #p= não faz nada.
    act(() => {
      window.history.replaceState(null, '', '/#outro=1');
      window.dispatchEvent(new HashChangeEvent('hashchange'));
    });
    expect(WebSocketFalso.instancias).toHaveLength(1);
    expect(screen.getByTestId('aviso-desconectado-pc')).toBeTruthy();

    // Ciclo 1 de reconexão via Conectar no PC (hashchange com #p=).
    replaceSpy.mockClear();
    act(() => {
      window.history.replaceState(null, '', '/#p=novo_segredo_usb_123456');
      window.dispatchEvent(new HashChangeEvent('hashchange'));
    });
    expect(replaceSpy).toHaveBeenCalledWith(null, '', '/');
    expect(window.location.hash).toBe('');
    expect(WebSocketFalso.instancias).toHaveLength(2);
    expect(screen.queryByTestId('aviso-desconectado-pc')).toBeNull();

    const ws2 = WebSocketFalso.instancias[1]!;
    act(() => {
      ws2.simularAbertura();
      ws2.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB',
      });
    });
    expect(JSON.parse(ws2.enviados[0]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });
    act(() => {
      ws2.simularMensagem({ tipo: 'autenticado' });
      ws2.simularMensagem(LAYOUT_PADRAO_TESTE);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectado');

    // Ciclo 2: desconectar de novo e voltar via hashchange.
    act(() => {
      ws2.simularMensagem({ tipo: 'erro', codigo: 'desconectado_pelo_pc' });
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByTestId('aviso-desconectado-pc')).toBeTruthy();
    act(() => {
      window.history.replaceState(null, '', '/#p=outro_segredo_usb_654321');
      window.dispatchEvent(new HashChangeEvent('hashchange'));
    });
    expect(WebSocketFalso.instancias).toHaveLength(3);
    const ws3 = WebSocketFalso.instancias[2]!;
    act(() => {
      autenticarWs(ws3);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Conectado');
  });

  it('sem cobertura sobre o aviso desconectado_pelo_pc mesmo fora de tela cheia', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });
    expect(screen.getByTestId('cobertura-inicio')).toBeTruthy();

    act(() => {
      ws.simularMensagem({ tipo: 'erro', codigo: 'desconectado_pelo_pc' });
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByTestId('aviso-desconectado-pc')).toBeTruthy();
    expect(screen.queryByTestId('cobertura-inicio')).toBeNull();
  });

  it('queda comum sem desconectado_pelo_pc continua exibindo Sem conexão e reconectando sozinha', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
      ws.close();
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Sem conexão');
    expect(screen.queryByTestId('aviso-desconectado-pc')).toBeNull();
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(WebSocketFalso.instancias).toHaveLength(2);
  });
});
