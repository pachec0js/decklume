import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { api, type Estado } from './api';

vi.mock('./api', () => ({
  api: {
    estado: vi.fn(),
    listarRedes: vi.fn(),
    ligarWifi: vi.fn(),
    desligarWifi: vi.fn(),
    listarUsb: vi.fn(),
    conectarUsb: vi.fn(),
    desconectarUsb: vi.fn(),
    criarConvite: vi.fn(),
    cancelarConvite: vi.fn(),
    responderPareamento: vi.fn(),
    listarAparelhos: vi.fn(),
    revogarAparelho: vi.fn(),
    obterLayout: vi.fn(),
    salvarLayout: vi.fn(),
    testarBotao: vi.fn(),
    iniciarCapturaTeclado: vi.fn(),
    pararCapturaTeclado: vi.fn(),
    aoTocar: vi.fn(),
    aoPedirPareamento: vi.fn(),
    aoEncerrarPedidoPareamento: vi.fn(),
    aoParearAparelho: vi.fn(),
    aoAlterarUsb: vi.fn(),
    aoFalharTeclado: vi.fn(),
  },
}));

const falsa = vi.mocked(api);
const ativo: Estado = {
  localAtivo: true,
  erroLocal: null,
  urlWifi: null,
  ehWayland: false,
  ultimoMotivoFalhaTeclado: null,
};
const cancelar = vi.fn();
const cancelarPedido = vi.fn();
const cancelarEncerramento = vi.fn();
const cancelarPareado = vi.fn();
const cancelarUsb = vi.fn();
const cancelarFalhaTeclado = vi.fn();

beforeEach(() => {
  vi.resetAllMocks();
  falsa.estado.mockResolvedValue(ativo);
  falsa.listarRedes.mockResolvedValue([{ nome: 'wlan0', ip: '192.168.0.5' }]);
  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  falsa.listarAparelhos.mockResolvedValue([]);
  falsa.aoTocar.mockResolvedValue(cancelar);
  falsa.aoPedirPareamento.mockResolvedValue(cancelarPedido);
  falsa.aoEncerrarPedidoPareamento.mockResolvedValue(cancelarEncerramento);
  falsa.aoParearAparelho.mockResolvedValue(cancelarPareado);
  falsa.aoAlterarUsb.mockResolvedValue(cancelarUsb);
  falsa.aoFalharTeclado.mockResolvedValue(cancelarFalhaTeclado);
  falsa.ligarWifi.mockResolvedValue(undefined);
  falsa.desligarWifi.mockResolvedValue(undefined);
  falsa.conectarUsb.mockResolvedValue(undefined);
  falsa.desconectarUsb.mockResolvedValue(undefined);
  falsa.criarConvite.mockResolvedValue({
    url: 'http://192.168.0.5:47800/#p=segredo',
    codigo: 'ABCD-EFGH-JKMN',
    qrSvg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>',
    validadeSegundos: 120,
  });
  falsa.cancelarConvite.mockResolvedValue(undefined);
  falsa.responderPareamento.mockResolvedValue(null);
  falsa.revogarAparelho.mockResolvedValue(undefined);
  falsa.obterLayout.mockResolvedValue({
    grade: { linhas: 3, colunas: 5 },
    paginas: [{ id: 'principal', nome: 'Principal', botoes: [] }],
  });
  falsa.salvarLayout.mockImplementation(async (layout) => layout);
  falsa.testarBotao.mockResolvedValue(undefined);
  falsa.iniciarCapturaTeclado.mockResolvedValue(undefined);
  falsa.pararCapturaTeclado.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const abrir = async () => {
  const tela = render(<App />);
  await screen.findByText('SM A155M');
  return tela;
};
const botao = (name: string) => screen.getByRole<HTMLButtonElement>('button', { name });

it('conecta e desconecta o celular pronto mostrando só o botão adequado e orienta o não autorizado', async () => {
  await abrir();
  expect(screen.getByText('Autorize a depuração USB na tela do celular')).toBeTruthy();
  expect(screen.getAllByRole('button', { name: 'Conectar' })).toHaveLength(1);
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: true },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  fireEvent.click(botao('Conectar'));
  await screen.findByText('Painel aberto no celular.');
  expect(falsa.conectarUsb).toHaveBeenCalledWith('ABC');
  expect(screen.getByText('Conectado: painel aberto no celular')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Conectar' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Desconectar' })).toBeTruthy();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  fireEvent.click(botao('Desconectar'));
  await screen.findByText('Cabo liberado.');
  expect(falsa.desconectarUsb).toHaveBeenCalledWith('ABC');
  expect(screen.getByRole('button', { name: 'Conectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();
});

it('atualiza lista USB automaticamente ao receber evento usb_alterado', async () => {
  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: true },
  ]);
  await abrir();
  expect(screen.getByText('Conectado: painel aberto no celular')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Desconectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Conectar' })).toBeNull();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
  ]);
  const aoAlterarUsb = falsa.aoAlterarUsb.mock.calls[0]![0];
  act(() => {
    aoAlterarUsb();
  });
  await screen.findByText('Pronto para conectar');
  expect(screen.getByRole('button', { name: 'Conectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();
});

it('desabilita os botões durante a operação e mostra o erro do USB', async () => {
  let falhar: (erro: string) => void = () => undefined;
  falsa.conectarUsb.mockReturnValue(new Promise((_, rejeitar) => (falhar = rejeitar)));
  await abrir();
  fireEvent.click(botao('Conectar'));
  for (const nome of [
    'Conectar',
    'Procurar celulares',
    'Ligar Wi-Fi',
    'Gerar convite de pareamento',
  ]) {
    expect(botao(nome).disabled).toBe(true);
  }
  await act(async () => falhar('Reconecte o cabo.'));
  expect(screen.getByRole('alert').textContent).toBe('Reconecte o cabo.');
  expect(botao('Conectar').disabled).toBe(false);
});

it('liga o Wi-Fi na rede escolhida, mostra o endereço com aviso de risco residual e desliga', async () => {
  await abrir();
  falsa.estado.mockResolvedValue({ ...ativo, urlWifi: 'http://192.168.0.5:47800' });
  fireEvent.click(botao('Ligar Wi-Fi'));
  await screen.findByText('http://192.168.0.5:47800');
  expect(falsa.ligarWifi).toHaveBeenCalledWith('192.168.0.5');
  expect(screen.getByText(/USB é o modo mais seguro/)).toBeTruthy();
  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Desligar Wi-Fi'));
  await screen.findByRole('button', { name: 'Ligar Wi-Fi' });
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
});

it('mostra a porta ocupada e impede a conexão USB e pareamento', async () => {
  falsa.estado.mockResolvedValue({
    localAtivo: false,
    erroLocal: 'A porta 47800 já está em uso.',
    urlWifi: null,
    ehWayland: false,
    ultimoMotivoFalhaTeclado: null,
  });
  await abrir();
  expect(screen.getByText('Servidor parado')).toBeTruthy();
  expect(screen.getByRole('alert').textContent).toContain('já está em uso');
  expect(botao('Conectar').disabled).toBe(true);
  expect(botao('Gerar convite de pareamento').disabled).toBe(true);
});

it('mostra orientação e desabilita botão de QR quando Wi-Fi está desligado', async () => {
  await abrir();
  expect(
    screen.getByText('Ligue o Wi-Fi para parear pelo QR. Pelo cabo, use Conectar.'),
  ).toBeTruthy();
  expect(botao('Gerar convite de pareamento').disabled).toBe(true);
});

it('gera convite com QR e contagem regressiva, confirma pedido com nome como texto e cancela', async () => {
  falsa.estado.mockResolvedValue({ ...ativo, urlWifi: 'http://192.168.0.5:47800' });
  await abrir();
  fireEvent.click(botao('Gerar convite de pareamento'));

  await screen.findByTestId('codigo-pareamento');
  expect(screen.getByTestId('codigo-pareamento').textContent).toBe('ABCD-EFGH-JKMN');
  expect(screen.getByTestId('contagem-convite').textContent).toBe('Expira em 120 s');

  const qr = screen.getByAltText('QR code para pareamento') as HTMLImageElement;
  expect(qr.getAttribute('src')?.startsWith('data:image/svg+xml;charset=utf-8,')).toBe(true);

  // Recebe pedido de pareamento com caracteres HTML que devem ser renderizados como texto puro.
  const pedir = falsa.aoPedirPareamento.mock.calls[0]![0];
  act(() => {
    pedir({ pedidoId: 'ped-1', nome: '<img src=x onerror=alert(1)>' });
  });

  const dialogo = screen.getByRole('dialog');
  expect(dialogo.textContent).toContain("Permitir o aparelho '<img src=x onerror=alert(1)>'?");
  expect(dialogo.querySelector('img')).toBeNull();

  falsa.listarAparelhos.mockResolvedValue([
    {
      aparelhoId: 'ap-1',
      nome: '<img src=x onerror=alert(1)>',
      criadoEm: 1700000000,
      ultimoUsoEm: 1700000100,
    },
  ]);

  fireEvent.click(botao('Permitir'));
  await screen.findByText('<img src=x onerror=alert(1)>');
  expect(falsa.responderPareamento).toHaveBeenCalledWith('ped-1', true);

  // Gera e cancela outro convite.
  fireEvent.click(botao('Gerar convite de pareamento'));
  await screen.findByTestId('codigo-pareamento');
  fireEvent.click(botao('Cancelar'));
  await screen.findByRole('button', { name: 'Gerar convite de pareamento' });
  expect(falsa.cancelarConvite).toHaveBeenCalledOnce();
});

it('faz contagem regressiva determinística do convite e encerra após 120 s', async () => {
  vi.useFakeTimers();
  falsa.estado.mockResolvedValue({ ...ativo, urlWifi: 'http://192.168.0.5:47800' });

  render(<App />);
  await act(async () => {
    await Promise.resolve();
  });

  await act(async () => {
    fireEvent.click(botao('Gerar convite de pareamento'));
    await Promise.resolve();
  });

  expect(screen.getByTestId('contagem-convite').textContent).toBe('Expira em 120 s');

  act(() => {
    vi.advanceTimersByTime(1000);
  });
  expect(screen.getByTestId('contagem-convite').textContent).toBe('Expira em 119 s');

  act(() => {
    vi.advanceTimersByTime(119 * 1000);
  });
  expect(screen.queryByTestId('contagem-convite')).toBeNull();
  expect(botao('Gerar convite de pareamento')).toBeTruthy();
});

it('atualiza aparelhos pareados quando recebe evento aparelho_pareado do USB', async () => {
  await abrir();
  expect(screen.getByText('Nenhum aparelho pareado.')).toBeTruthy();

  falsa.listarAparelhos.mockResolvedValue([
    {
      aparelhoId: 'ap-usb',
      nome: 'SM A155M',
      criadoEm: 1700000000,
      ultimoUsoEm: 1700000000,
    },
  ]);

  const notificarPareado = falsa.aoParearAparelho.mock.calls[0]![0];
  act(() => {
    notificarPareado();
  });

  await screen.findByText('SM A155M', { selector: 'section[aria-labelledby="titulo-pareados"] strong' });
});

it('lista aparelhos pareados e revoga somente após confirmação', async () => {
  falsa.listarAparelhos.mockResolvedValue([
    {
      aparelhoId: 'ap-1',
      nome: 'Pixel 8',
      criadoEm: 1700000000,
      ultimoUsoEm: 1700000100,
    },
  ]);
  await abrir();
  await screen.findByText('Pixel 8');

  fireEvent.click(botao('Revogar'));
  expect(falsa.revogarAparelho).not.toHaveBeenCalled();

  falsa.listarAparelhos.mockResolvedValue([]);
  fireEvent.click(botao('Confirmar revogação'));
  await screen.findByText('Nenhum aparelho pareado.');
  expect(falsa.revogarAparelho).toHaveBeenCalledWith('ap-1');
});

it('lista os toques mais recentes e cancela todas as escutas ao fechar', async () => {
  const tela = await abrir();
  const tocar = falsa.aoTocar.mock.calls[0]![0];
  act(() => {
    for (let i = 1; i <= 10; i += 1) tocar(`botao-${i}`);
  });
  expect(screen.getByText('botao-10')).toBeTruthy();
  expect(screen.queryByText('botao-2')).toBeNull();
  tela.unmount();
  await act(async () => undefined);
  expect(cancelar).toHaveBeenCalledOnce();
  expect(cancelarPedido).toHaveBeenCalledOnce();
  expect(cancelarEncerramento).toHaveBeenCalledOnce();
  expect(cancelarPareado).toHaveBeenCalledOnce();
  expect(cancelarUsb).toHaveBeenCalledOnce();
  expect(cancelarFalhaTeclado).toHaveBeenCalledOnce();
});

it('exibe aviso não modal para sem_sessao_grafica e portal_negado e esconde ao clicar em Entendi', async () => {
  await abrir();
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  const aoFalharTeclado = falsa.aoFalharTeclado.mock.calls[0]![0];
  act(() => {
    aoFalharTeclado('sem_sessao_grafica');
  });

  const avisoSemSessao = screen.getByTestId('aviso-teclado');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(avisoSemSessao.textContent).toContain('Atalhos de teclado indisponíveis');
  expect(avisoSemSessao.textContent).toContain('terminal da área de trabalho');

  fireEvent.click(botao('Entendi'));
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  // Novo evento do mesmo motivo volta a mostrar o aviso.
  act(() => {
    aoFalharTeclado('sem_sessao_grafica');
  });
  expect(screen.getByTestId('aviso-teclado')).toBeTruthy();

  // Outro motivo não exibe aviso; null limpa.
  act(() => {
    aoFalharTeclado('enigo_falhou');
  });
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  act(() => {
    aoFalharTeclado('portal_negado');
  });
  expect(screen.getByTestId('aviso-teclado').textContent).toContain(
    'Permissão de teclado negada',
  );
  act(() => {
    aoFalharTeclado(null);
  });
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();
});

it('carrega portal_negado do estado inicial e não reabre após Entendi ao atualizar estado', async () => {
  falsa.estado.mockResolvedValue({
    ...ativo,
    ultimoMotivoFalhaTeclado: 'portal_negado',
  });
  await abrir();

  const aviso = await screen.findByTestId('aviso-teclado');
  expect(aviso.textContent).toContain('Permissão de teclado negada');
  expect(screen.queryByRole('dialog')).toBeNull();

  fireEvent.click(botao('Entendi'));
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  // Ação que recarrega api.estado() não deve reabrir o aviso já dispensado.
  fireEvent.click(botao('Procurar celulares'));
  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();
});
