import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api, type ConfigLayout } from './api';
import { EditorLayout } from './EditorLayout';

vi.mock('./api', () => ({
  api: {
    obterLayout: vi.fn(),
    salvarLayout: vi.fn(),
    testarBotao: vi.fn(),
    iniciarCapturaTeclado: vi.fn(),
    pararCapturaTeclado: vi.fn(),
  },
}));

const falsa = vi.mocked(api);

function layoutBase(): ConfigLayout {
  return {
    grade: { linhas: 2, colunas: 3 },
    paginas: [
      {
        id: 'principal',
        nome: 'Principal',
        botoes: [
          {
            id: 'btn-1',
            linha: 0,
            coluna: 0,
            rotulo: 'Docs',
            cor: '#0ea5e9',
            acao: { tipo: 'site', url: 'https://example.com' },
          },
        ],
      },
    ],
  };
}

describe('EditorLayout', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    let memoria = layoutBase();
    falsa.obterLayout.mockImplementation(async () => structuredClone(memoria));
    falsa.salvarLayout.mockImplementation(async (novo) => {
      let seq = 10;
      const salvo: ConfigLayout = {
        ...novo,
        paginas: novo.paginas.map((p) => ({
          ...p,
          id: p.id || `pag-${seq++}`,
          botoes: p.botoes.map((b) => ({
            ...b,
            id: b.id || `btn-${seq++}`,
          })),
        })),
      };
      memoria = structuredClone(salvo);
      return salvo;
    });
    falsa.testarBotao.mockResolvedValue(undefined);
    falsa.iniciarCapturaTeclado.mockResolvedValue(undefined);
    falsa.pararCapturaTeclado.mockResolvedValue(undefined);
  });

  afterEach(() => {
    cleanup();
  });

  it('cria botão de programa com argumentos separados em linhas, edita, testa e remove', async () => {
    render(<EditorLayout />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    // Clicar em célula vazia (linha 1, coluna 2) para criar novo botão.
    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'Terminal' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: '#22c55e' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'programa' } });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: '/usr/bin/gnome-terminal' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), {
      target: { value: '--working-directory\n/tmp' },
    });

    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByText('Botão salvo.');

    expect(falsa.salvarLayout).toHaveBeenCalledWith({
      grade: { linhas: 2, colunas: 3 },
      paginas: [
        {
          id: 'principal',
          nome: 'Principal',
          botoes: [
            expect.objectContaining({ id: 'btn-1', rotulo: 'Docs' }),
            {
              id: '',
              linha: 0,
              coluna: 1,
              rotulo: 'Terminal',
              cor: '#22c55e',
              acao: {
                tipo: 'programa',
                caminho: '/usr/bin/gnome-terminal',
                argumentos: ['--working-directory', '/tmp'],
              },
            },
          ],
        },
      ],
    });

    // Testar botão recém-salvo.
    fireEvent.click(screen.getByRole('button', { name: 'Testar' }));
    await screen.findByText('Ação executada no PC.');
    expect(falsa.testarBotao).toHaveBeenCalledWith('btn-10');

    // Editar botão existente para pasta.
    fireEvent.click(screen.getByRole('button', { name: /Botão Docs/i }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'Home' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'pasta' } });
    fireEvent.change(screen.getByLabelText('Caminho da pasta'), {
      target: { value: '/home/fabio' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByRole('button', { name: /Botão Home/i });

    // Remover botão.
    fireEvent.click(screen.getByRole('button', { name: 'Remover' }));
    await screen.findByText('Botão removido.');
    expect(screen.queryByRole('button', { name: /Botão Home/i })).toBeNull();
  });

  it('cria, renomeia e apaga página somente após confirmação', async () => {
    render(<EditorLayout />);
    await screen.findByRole('tab', { name: 'Principal' });

    const botaoApagar = screen.getByRole<HTMLButtonElement>('button', { name: 'Apagar página' });
    expect(botaoApagar.disabled).toBe(true);

    // Criar nova página.
    fireEvent.click(screen.getByRole('button', { name: 'Nova página' }));
    fireEvent.change(screen.getByLabelText('Nome da página'), { target: { value: 'Mídia' } });
    fireEvent.click(screen.getByRole('button', { name: 'Criar página' }));

    const abaMidia = await screen.findByRole('tab', { name: 'Mídia' });
    expect(abaMidia.getAttribute('aria-selected')).toBe('true');
    expect(botaoApagar.disabled).toBe(false);

    // Renomear página.
    fireEvent.click(screen.getByRole('button', { name: 'Renomear página' }));
    fireEvent.change(screen.getByLabelText('Novo nome da página'), {
      target: { value: 'Atalhos' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar nome' }));
    await screen.findByRole('tab', { name: 'Atalhos' });

    // Apagar exige confirmação.
    const chamadasAntes = falsa.salvarLayout.mock.calls.length;
    fireEvent.click(screen.getByRole('button', { name: 'Apagar página' }));
    expect(screen.getByText("Apagar a página 'Atalhos'?")).toBeTruthy();
    expect(falsa.salvarLayout).toHaveBeenCalledTimes(chamadasAntes);

    fireEvent.click(screen.getByRole('button', { name: 'Confirmar exclusão' }));
    await screen.findByRole('tab', { name: 'Principal' });
    expect(screen.queryByRole('tab', { name: 'Atalhos' })).toBeNull();
  });

  it('exibe erros de validação no campo certo sem chamar salvarLayout', async () => {
    render(<EditorLayout />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: '   ' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: 'azul' } });
    fireEvent.change(screen.getByLabelText('URL do site'), {
      target: { value: 'javascript:alert(1)' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));

    expect(screen.getByText(/rótulo deve ter de 1 a 24/)).toBeTruthy();
    expect(screen.getByText(/cor válida no formato #rrggbb/)).toBeTruthy();
    expect(screen.getByText(/Apenas endereços http:\/\/ ou https:\/\//)).toBeTruthy();
    expect(falsa.salvarLayout).not.toHaveBeenCalled();

    // Caminho relativo e >32 argumentos no tipo programa.
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'App' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: '#0ea5e9' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'programa' } });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: 'relativo/bin' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), {
      target: { value: Array.from({ length: 33 }, (_, i) => `--a${i}`).join('\n') },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));

    expect(screen.getByText(/caminho absoluto do programa/)).toBeTruthy();
    expect(screen.getByText(/no máximo 32 argumentos/)).toBeTruthy();
    expect(falsa.salvarLayout).not.toHaveBeenCalled();

    // Erro estruturado devolvido pelo backend vai para o campo certo.
    falsa.salvarLayout.mockRejectedValueOnce({
      campo: 'caminho',
      mensagem: 'Caminho recusado no servidor.',
    });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: '/usr/bin/env' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByText('Caminho recusado no servidor.');
  });

  it('abre modal Definir atalho, captura Ctrl+Shift+M, trata Esc, monta Ctrl+Alt+T manualmente, cancela e salva', async () => {
    render(<EditorLayout ehWayland />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'Mutar' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'atalho' } });

    expect(
      screen.getByText('O sistema vai pedir permissão para o Decklume controlar o teclado.'),
    ).toBeTruthy();

    const campoFormulario = screen.getByLabelText<HTMLInputElement>('Atalho de teclado');
    expect(campoFormulario.value).toBe('');

    // Tentar salvar sem atalho definido é recusado.
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    expect(screen.getByText('Grave uma combinação de teclas válida.')).toBeTruthy();
    expect(falsa.salvarLayout).not.toHaveBeenCalled();

    // Abre o modal e confirma aviso Wayland + montagem manual recolhida + captura iniciada.
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    const dialogo = screen.getByRole('dialog');
    expect(dialogo).toBeTruthy();
    expect(falsa.iniciarCapturaTeclado).toHaveBeenCalledTimes(1);
    expect(
      screen.getByText('Permita que o Decklume capture o teclado para gravar atalhos do sistema.'),
    ).toBeTruthy();

    const detalhesManual = dialogo.querySelector<HTMLDetailsElement>('details.montagem-manual');
    expect(detalhesManual).not.toBeNull();
    expect(detalhesManual!.open).toBe(false);

    const abrirMontagemManual = () => {
      const det = screen.getByRole('dialog').querySelector<HTMLDetailsElement>('details.montagem-manual');
      if (det !== null && !det.open) {
        fireEvent.click(screen.getByText('Montar manualmente'));
        det.open = true;
      }
    };

    const botaoUsar = screen.getByRole<HTMLButtonElement>('button', {
      name: 'Usar este atalho',
    });
    expect(botaoUsar.disabled).toBe(true);

    const campoCaptura = screen.getByLabelText<HTMLInputElement>(
      'Pressione a combinação (ex.: Ctrl+Alt+T)',
    );

    // Modificador sozinho é ignorado e não encerra a captura.
    fireEvent.keyDown(campoCaptura, { key: 'Control', ctrlKey: true });
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Nenhuma tecla selecionada');
    expect(falsa.pararCapturaTeclado).not.toHaveBeenCalled();

    // Grava Ctrl+Shift+M, impede ação padrão e para a captura.
    const eventoValido = new KeyboardEvent('keydown', {
      key: 'M',
      code: 'KeyM',
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    act(() => {
      campoCaptura.dispatchEvent(eventoValido);
    });
    expect(eventoValido.defaultPrevented).toBe(true);
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Shift + M');
    expect(falsa.pararCapturaTeclado).toHaveBeenCalledTimes(1);
    expect(botaoUsar.disabled).toBe(false);

    abrirMontagemManual();
    expect(screen.getByLabelText<HTMLInputElement>('Ctrl').checked).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>('Shift').checked).toBe(true);
    expect(screen.getByLabelText<HTMLSelectElement>('Tecla').value).toBe('m');

    // Tecla fora da lista mostra erro sem perder o atalho atual.
    fireEvent.keyDown(campoCaptura, { key: ';', code: 'Semicolon' });
    expect(screen.getByText('Tecla não suportada para atalho.')).toBeTruthy();
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Shift + M');

    // Esc durante a captura grava Esc e NÃO fecha o modal.
    fireEvent.keyDown(campoCaptura, { key: 'Escape', code: 'Escape' });
    expect(screen.getByRole('dialog')).toBeTruthy();
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Esc');

    // Cancelar não altera o formulário.
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(campoFormulario.value).toBe('');

    // Reabre, confirma foco/Esc fora da captura fecha sem salvar e para a captura.
    falsa.pararCapturaTeclado.mockClear();
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    abrirMontagemManual();
    const checkboxCtrl = screen.getByLabelText<HTMLInputElement>('Ctrl');
    checkboxCtrl.focus();
    fireEvent.keyDown(checkboxCtrl, { key: 'Escape', code: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(campoFormulario.value).toBe('');
    expect(falsa.pararCapturaTeclado).toHaveBeenCalled();

    // Reabre e monta Ctrl+Alt+T apenas pelas caixas e pela lista.
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    abrirMontagemManual();
    fireEvent.click(screen.getByLabelText('Ctrl'));
    fireEvent.click(screen.getByLabelText('Alt'));
    fireEvent.change(screen.getByLabelText('Tecla'), { target: { value: 't' } });
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Alt + T');
    expect(
      screen.getByLabelText<HTMLInputElement>('Pressione a combinação (ex.: Ctrl+Alt+T)').value,
    ).toBe('Ctrl + Alt + T');

    fireEvent.click(screen.getByRole('button', { name: 'Usar este atalho' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(campoFormulario.value).toBe('Ctrl + Alt + T');

    // Reabre com atalho já preenchido no formulário e confirma pré-carregamento no modal.
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    expect(screen.getByRole('dialog')).toBeTruthy();
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Alt + T');
    expect(
      screen.getByLabelText<HTMLInputElement>('Pressione a combinação (ex.: Ctrl+Alt+T)').value,
    ).toBe('Ctrl + Alt + T');
    abrirMontagemManual();
    expect(screen.getByLabelText<HTMLInputElement>('Ctrl').checked).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>('Alt').checked).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>('Shift').checked).toBe(false);
    expect(screen.getByLabelText<HTMLInputElement>('Super').checked).toBe(false);
    expect(screen.getByLabelText<HTMLSelectElement>('Tecla').value).toBe('t');
    expect(
      screen.getByRole<HTMLButtonElement>('button', { name: 'Usar este atalho' }).disabled,
    ).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(campoFormulario.value).toBe('Ctrl + Alt + T');

    // Limpar apaga a combinação no formulário e impede salvar.
    fireEvent.click(screen.getByRole('button', { name: 'Limpar' }));
    expect(campoFormulario.value).toBe('');
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    expect(screen.getByText('Grave uma combinação de teclas válida.')).toBeTruthy();

    // Monta Ctrl+Alt+T novamente, usa, salva e testa.
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    abrirMontagemManual();
    fireEvent.click(screen.getByLabelText('Ctrl'));
    fireEvent.click(screen.getByLabelText('Alt'));
    fireEvent.change(screen.getByLabelText('Tecla'), { target: { value: 't' } });
    fireEvent.click(screen.getByRole('button', { name: 'Usar este atalho' }));

    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByText('Botão salvo.');

    expect(falsa.salvarLayout).toHaveBeenCalledWith({
      grade: { linhas: 2, colunas: 3 },
      paginas: [
        {
          id: 'principal',
          nome: 'Principal',
          botoes: [
            expect.objectContaining({ id: 'btn-1', rotulo: 'Docs' }),
            {
              id: '',
              linha: 0,
              coluna: 1,
              rotulo: 'Mutar',
              cor: '#0ea5e9',
              acao: {
                tipo: 'atalho',
                modificadores: ['ctrl', 'alt'],
                tecla: 't',
              },
            },
          ],
        },
      ],
    });

    fireEvent.click(screen.getByRole('button', { name: 'Testar' }));
    await screen.findByText('Ação executada no PC.');
    expect(falsa.testarBotao).toHaveBeenCalledWith('btn-10');

    // Seleciona outro botão e volta ao botão salvo com atalho para validar pré-carregamento.
    fireEvent.click(screen.getByRole('button', { name: /Botão Docs/i }));
    fireEvent.click(screen.getByRole('button', { name: /Botão Mutar/i }));
    const campoSalvo = screen.getByLabelText<HTMLInputElement>('Atalho de teclado');
    expect(campoSalvo.value).toBe('Ctrl + Alt + T');

    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    expect(screen.getByRole('dialog')).toBeTruthy();
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Alt + T');
    expect(
      screen.getByLabelText<HTMLInputElement>('Pressione a combinação (ex.: Ctrl+Alt+T)').value,
    ).toBe('Ctrl + Alt + T');
    abrirMontagemManual();
    expect(screen.getByLabelText<HTMLInputElement>('Ctrl').checked).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>('Alt').checked).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>('Shift').checked).toBe(false);
    expect(screen.getByLabelText<HTMLInputElement>('Super').checked).toBe(false);
    expect(screen.getByLabelText<HTMLSelectElement>('Tecla').value).toBe('t');
    expect(
      screen.getByRole<HTMLButtonElement>('button', { name: 'Usar este atalho' }).disabled,
    ).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(campoSalvo.value).toBe('Ctrl + Alt + T');
  });

  it('inicia e para captura ao abrir, gravar, cancelar, Esc, perder foco e avisa quando grab falha', async () => {
    render(<EditorLayout ehWayland />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'atalho' } });

    // 1) Abrir inicia captura; perder foco para captura.
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    expect(falsa.iniciarCapturaTeclado).toHaveBeenCalledTimes(1);
    act(() => {
      window.dispatchEvent(new Event('blur'));
    });
    expect(falsa.pararCapturaTeclado).toHaveBeenCalledTimes(1);

    // 2) Cancelar com captura ativa também para captura.
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));
    expect(screen.queryByRole('dialog')).toBeNull();

    falsa.iniciarCapturaTeclado.mockClear();
    falsa.pararCapturaTeclado.mockClear();
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    expect(falsa.iniciarCapturaTeclado).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));
    expect(falsa.pararCapturaTeclado).toHaveBeenCalledTimes(1);

    // 3) Gravar Esc no campo de captura também para a captura.
    falsa.iniciarCapturaTeclado.mockClear();
    falsa.pararCapturaTeclado.mockClear();
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    const campoEsc = screen.getByLabelText<HTMLInputElement>(
      'Pressione a combinação (ex.: Ctrl+Alt+T)',
    );
    fireEvent.keyDown(campoEsc, { key: 'Escape', code: 'Escape' });
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Esc');
    expect(falsa.pararCapturaTeclado).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Cancelar' }));

    // 4) Falha no grab mostra aviso claro e permite captura normal e montagem manual.
    falsa.iniciarCapturaTeclado.mockRejectedValueOnce('grab recusado');
    fireEvent.click(screen.getByRole('button', { name: 'Definir atalho' }));
    await screen.findByText(
      'Este sistema não deixou capturar atalhos do sistema; use Montar manualmente.',
    );

    const campoNormal = screen.getByLabelText<HTMLInputElement>(
      'Pressione a combinação (ex.: Ctrl+Alt+T)',
    );
    fireEvent.keyDown(campoNormal, {
      key: 't',
      code: 'KeyT',
      ctrlKey: true,
      altKey: true,
    });
    expect(screen.getByTestId('previa-atalho').textContent).toBe('Ctrl + Alt + T');
    expect(
      screen.getByRole<HTMLButtonElement>('button', { name: 'Usar este atalho' }).disabled,
    ).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Usar este atalho' }));
    expect(screen.getByLabelText<HTMLInputElement>('Atalho de teclado').value).toBe(
      'Ctrl + Alt + T',
    );
  });
});
