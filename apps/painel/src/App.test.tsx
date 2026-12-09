import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { StrictMode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from './App';
import { CHAVE_STORAGE_APARELHO } from './credenciais';

const CHAVE_TESTE = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const APARELHO_ID_TESTE = 'aparelho-teste-1';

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

function autenticarWs(ws: WebSocketFalso, desafio = 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA') {
  ws.simularAbertura();
  ws.simularMensagem({ tipo: 'ola', versaoProtocolo: 2, desafio });
  ws.simularMensagem({ tipo: 'autenticado' });
}

function configurarAmbiente({
  userAgent = 'Mozilla/5.0 (Linux; Android 14; Pixel 8)',
  displayMode = 'browser',
  suporteFullscreen = true,
  requestFullscreen = vi.fn().mockResolvedValue(undefined),
  suporteWakeLock = false,
  requestWakeLock = vi.fn(),
  isSecureContext = true,
}: {
  userAgent?: string;
  displayMode?: 'browser' | 'standalone' | 'fullscreen';
  suporteFullscreen?: boolean;
  requestFullscreen?: () => Promise<void>;
  suporteWakeLock?: boolean;
  requestWakeLock?: () => Promise<WakeLockSentinel>;
  isSecureContext?: boolean;
} = {}) {
  Object.defineProperty(window, 'isSecureContext', {
    configurable: true,
    value: isSecureContext,
  });

  Object.defineProperty(navigator, 'userAgent', {
    configurable: true,
    value: userAgent,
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

    const botaoToque = screen.getByRole('button', {
      name: 'Testar toque',
    }) as HTMLButtonElement;
    expect(botaoToque.disabled).toBe(true);

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
    });
    expect(botaoToque.disabled).toBe(false);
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
    });

    const botaoToque = screen.getByRole('button', {
      name: 'Testar toque',
    }) as HTMLButtonElement;
    expect(botaoToque.disabled).toBe(false);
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
    });

    const botaoToque = screen.getByRole('button', {
      name: 'Testar toque',
    }) as HTMLButtonElement;
    expect(botaoToque.disabled).toBe(false);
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

  it('autentica antes de habilitar Testar toque e apaga credencial ao receber nao_autorizado sem reconectar', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);

    const status = screen.getByTestId('status-conexao');
    const botaoToque = screen.getByRole('button', {
      name: 'Testar toque',
    }) as HTMLButtonElement;

    expect(status.textContent).toBe('Conectando');
    expect(botaoToque.disabled).toBe(true);

    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      ws.simularAbertura();
      ws.simularMensagem({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
      });
    });

    // Após `ola`, enviou `autenticar`, mas continua desabilitado até `autenticado`.
    expect(JSON.parse(ws.enviados[0]!)).toMatchObject({
      tipo: 'autenticar',
      aparelhoId: APARELHO_ID_TESTE,
    });
    expect(status.textContent).toBe('Conectando');
    expect(botaoToque.disabled).toBe(true);

    act(() => {
      ws.simularMensagem({ tipo: 'autenticado' });
    });
    expect(status.textContent).toBe('Conectado');
    expect(botaoToque.disabled).toBe(false);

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

  it('envia contador crescente por sessão e confirma apenas resultado com o mesmo seq', () => {
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws);
    });

    const botaoToque = screen.getByRole('button', { name: 'Testar toque' });

    fireEvent.click(botaoToque);
    expect(ws.enviados).toHaveLength(2);
    expect(JSON.parse(ws.enviados[1]!)).toMatchObject({
      tipo: 'pressionar',
      botaoId: 'teste',
      seq: 1,
      contador: 1,
    });
    expect(typeof JSON.parse(ws.enviados[1]!).mac).toBe('string');
    expect(screen.queryByText('Recebido pelo PC')).toBeNull();

    // Resultado com seq diferente não confirma o toque atual.
    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 99, ok: true });
    });
    expect(screen.queryByText('Recebido pelo PC')).toBeNull();

    // Resultado com o seq 1 confirma.
    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 1, ok: true });
    });
    expect(screen.getByText('Recebido pelo PC')).toBeTruthy();

    // Novo toque incrementa seq e contador.
    fireEvent.click(botaoToque);
    expect(JSON.parse(ws.enviados[2]!)).toMatchObject({
      tipo: 'pressionar',
      botaoId: 'teste',
      seq: 2,
      contador: 2,
    });
    expect(screen.queryByText('Recebido pelo PC')).toBeNull();

    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 2, ok: true });
    });
    expect(screen.getByText('Recebido pelo PC')).toBeTruthy();
  });

  it('apaga a confirmação do toque anterior quando a conexão cai', () => {
    vi.useFakeTimers();
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[0]!;
    act(() => {
      autenticarWs(ws);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Testar toque' }));
    act(() => ws.simularMensagem({ tipo: 'resultado', seq: 1, ok: true }));
    expect(screen.getByText('Recebido pelo PC')).toBeTruthy();

    act(() => {
      ws.close();
      vi.advanceTimersByTime(0);
    });
    expect(screen.getByTestId('status-conexao').textContent).toBe('Sem conexão');
    expect(screen.queryByText('Recebido pelo PC')).toBeNull();
  });

  it('mostra "O PC não recebeu o toque" quando resultado tem ok:false para o seq pendente', () => {
    configurarCredencialSalva();
    render(<App />);
    const ws = WebSocketFalso.instancias[WebSocketFalso.instancias.length - 1]!;
    act(() => {
      autenticarWs(ws);
    });

    const botaoToque = screen.getByRole('button', { name: 'Testar toque' });
    fireEvent.click(botaoToque);

    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 99, ok: false });
    });
    expect(screen.queryByText('O PC não recebeu o toque')).toBeNull();

    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 1, ok: false });
    });
    expect(screen.getByText('O PC não recebeu o toque')).toBeTruthy();

    fireEvent.click(botaoToque);
    expect(screen.queryByText('O PC não recebeu o toque')).toBeNull();

    act(() => {
      ws.simularMensagem({ tipo: 'resultado', seq: 2, ok: true });
    });
    expect(screen.getByText('Recebido pelo PC')).toBeTruthy();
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
      fireEvent.click(screen.getByRole('button', { name: 'Testar toque' }));
    });
    expect(requestWakeLock).toHaveBeenCalledTimes(1);

    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Testar toque' }));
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

  it('mostra instrução no iPhone apenas fora do modo standalone', () => {
    configurarAmbiente({
      userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)',
      displayMode: 'browser',
      suporteFullscreen: false,
    });
    render(<App />);
    expect(
      screen.getByText(
        'Toque em Compartilhar e depois em Adicionar à Tela de Início',
      ),
    ).toBeTruthy();

    cleanup();

    configurarAmbiente({
      userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)',
      displayMode: 'standalone',
      suporteFullscreen: false,
    });
    render(<App />);
    expect(
      screen.queryByText(
        'Toque em Compartilhar e depois em Adicionar à Tela de Início',
      ),
    ).toBeNull();
    expect(screen.getByText('Diagnóstico')).toBeTruthy();
  });
});
