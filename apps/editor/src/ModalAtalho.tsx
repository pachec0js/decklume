import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { api, type ModificadorTecla, type TeclaAtalho } from './api';
import {
  capturarEventoTeclado,
  formatarAtalho,
  OPCOES_MODIFICADOR,
  OPCOES_TECLA_ATALHO,
  ordenarModificadores,
} from './validacaoLayout';

interface ModalAtalhoProps {
  modificadoresIniciais: ModificadorTecla[];
  teclaInicial: TeclaAtalho | null;
  ehWayland?: boolean;
  aoConfirmar: (modificadores: ModificadorTecla[], tecla: TeclaAtalho) => void;
  aoCancelar: () => void;
}

const SELETOR_FOCAVEIS =
  'button:not(:disabled), input:not(:disabled), select:not(:disabled), summary, [tabindex]:not([tabindex="-1"])';

const AVISO_FALHA_GRAB =
  'Este sistema não deixou capturar atalhos do sistema; use Montar manualmente.';

export function ModalAtalho({
  modificadoresIniciais,
  teclaInicial,
  ehWayland = false,
  aoConfirmar,
  aoCancelar,
}: ModalAtalhoProps) {
  const dialogoRef = useRef<HTMLDivElement | null>(null);
  const capturaRef = useRef<HTMLInputElement | null>(null);
  const capturaAtivaRef = useRef(false);
  const encerradaRef = useRef(false);
  const gravouRef = useRef(false);
  const perdeuFocoRef = useRef(false);
  const [modificadores, setModificadores] = useState<ModificadorTecla[]>(() =>
    ordenarModificadores(modificadoresIniciais),
  );
  const [tecla, setTecla] = useState<TeclaAtalho | null>(teclaInicial);
  const [erroCaptura, setErroCaptura] = useState<string | null>(null);
  const [erroGrab, setErroGrab] = useState<string | null>(null);

  const pararCaptura = useCallback(() => {
    if (!capturaAtivaRef.current) {
      return;
    }
    capturaAtivaRef.current = false;
    void api.pararCapturaTeclado().catch(() => undefined);
  }, []);

  const iniciarCaptura = useCallback(() => {
    if (encerradaRef.current || capturaAtivaRef.current) {
      return;
    }
    capturaAtivaRef.current = true;
    api.iniciarCapturaTeclado().then(
      () => {
        if (encerradaRef.current || !capturaAtivaRef.current) {
          void api.pararCapturaTeclado().catch(() => undefined);
        }
      },
      () => {
        capturaAtivaRef.current = false;
        if (!encerradaRef.current) {
          setErroGrab(AVISO_FALHA_GRAB);
        }
      },
    );
  }, []);

  useEffect(() => {
    encerradaRef.current = false;
    gravouRef.current = false;
    perdeuFocoRef.current = false;
    capturaRef.current?.focus();
    iniciarCaptura();

    const aoTeclarJanela = (evento: globalThis.KeyboardEvent) => {
      const ehTabSimples =
        evento.key === 'Tab' && !evento.ctrlKey && !evento.altKey && !evento.metaKey;
      const ehF = /^F([1-9]|1[0-9]|2[0-4])$/.test(evento.key);
      if (!ehTabSimples && (evento.ctrlKey || evento.altKey || evento.metaKey || ehF)) {
        evento.preventDefault();
      }
    };

    const aoPerderFoco = () => {
      perdeuFocoRef.current = true;
      pararCaptura();
    };

    const aoGanharFoco = () => {
      if (
        perdeuFocoRef.current &&
        !gravouRef.current &&
        !encerradaRef.current &&
        !capturaAtivaRef.current
      ) {
        perdeuFocoRef.current = false;
        iniciarCaptura();
      }
    };

    window.addEventListener('keydown', aoTeclarJanela);
    window.addEventListener('blur', aoPerderFoco);
    window.addEventListener('focus', aoGanharFoco);
    return () => {
      encerradaRef.current = true;
      window.removeEventListener('keydown', aoTeclarJanela);
      window.removeEventListener('blur', aoPerderFoco);
      window.removeEventListener('focus', aoGanharFoco);
      pararCaptura();
    };
  }, [iniciarCaptura, pararCaptura]);

  const previa = formatarAtalho(modificadores, tecla);

  const alternarModificador = (mod: ModificadorTecla, marcado: boolean) => {
    setErroCaptura(null);
    setModificadores((atuais) => {
      const conjunto = new Set(atuais);
      if (marcado) {
        conjunto.add(mod);
      } else {
        conjunto.delete(mod);
      }
      return ordenarModificadores(Array.from(conjunto));
    });
  };

  const aoTeclarCaptura = (evento: KeyboardEvent<HTMLInputElement>) => {
    if (evento.key === 'Tab' && !evento.ctrlKey && !evento.altKey && !evento.metaKey) {
      return;
    }

    evento.preventDefault();
    evento.stopPropagation();

    const captura = capturarEventoTeclado(evento.nativeEvent);
    if (captura.tipo === 'modificador_sozinho') {
      return;
    }
    if (captura.tipo === 'invalido') {
      setErroCaptura(captura.mensagem);
      return;
    }

    gravouRef.current = true;
    setErroCaptura(null);
    setModificadores(captura.modificadores);
    setTecla(captura.tecla);
    pararCaptura();
  };

  const aoTeclarDialogo = (evento: KeyboardEvent<HTMLDivElement>) => {
    if (
      evento.key === 'Escape' &&
      !evento.ctrlKey &&
      !evento.altKey &&
      !evento.metaKey &&
      !evento.shiftKey &&
      evento.target !== capturaRef.current
    ) {
      evento.preventDefault();
      evento.stopPropagation();
      pararCaptura();
      aoCancelar();
      return;
    }

    if (evento.key !== 'Tab' || evento.ctrlKey || evento.altKey || evento.metaKey) {
      return;
    }

    const dialogo = dialogoRef.current;
    if (dialogo === null) {
      return;
    }
    const focaveis = Array.from(dialogo.querySelectorAll<HTMLElement>(SELETOR_FOCAVEIS)).filter(
      (el) => el.tagName === 'SUMMARY' || el.closest('details:not([open])') === null,
    );
    if (focaveis.length === 0) {
      return;
    }
    const primeiro = focaveis[0]!;
    const ultimo = focaveis[focaveis.length - 1]!;
    const ativo = document.activeElement;

    if (evento.shiftKey) {
      if (ativo === primeiro || !dialogo.contains(ativo)) {
        evento.preventDefault();
        ultimo.focus();
      }
    } else if (ativo === ultimo || !dialogo.contains(ativo)) {
      evento.preventDefault();
      primeiro.focus();
    }
  };

  return (
    <div className="modal-fundo">
      <div
        ref={dialogoRef}
        className="modal-atalho"
        role="dialog"
        aria-modal="true"
        aria-labelledby="titulo-modal-atalho"
        onKeyDown={aoTeclarDialogo}
      >
        <h3 id="titulo-modal-atalho">Definir atalho</h3>

        <div className="campo-editor">
          <label htmlFor="captura-atalho">Pressione a combinação (ex.: Ctrl+Alt+T)</label>
          <input
            ref={capturaRef}
            id="captura-atalho"
            type="text"
            readOnly
            placeholder="Pressione a combinação (ex.: Ctrl+Alt+T)"
            value={previa}
            onKeyDown={aoTeclarCaptura}
          />
          {erroCaptura !== null && (
            <p className="erro-campo" role="alert">
              {erroCaptura}
            </p>
          )}
        </div>

        {erroGrab !== null ? (
          <p className="aviso-wayland" role="alert">
            {erroGrab}
          </p>
        ) : (
          ehWayland && (
            <p className="dica-atalho">
              Permita que o Decklume capture o teclado para gravar atalhos do sistema.
            </p>
          )
        )}

        <p className="previa-atalho" data-testid="previa-atalho">
          {previa || 'Nenhuma tecla selecionada'}
        </p>

        <details className="montagem-manual">
          <summary>Montar manualmente</summary>
          <div className="montagem-manual-conteudo">
            <fieldset className="modificadores-atalho">
              <legend>Modificadores</legend>
              {OPCOES_MODIFICADOR.map((opcao) => (
                <label key={opcao.valor} className="modificador-opcao">
                  <input
                    type="checkbox"
                    checked={modificadores.includes(opcao.valor)}
                    onChange={(e) => alternarModificador(opcao.valor, e.target.checked)}
                  />
                  <span>{opcao.rotulo}</span>
                </label>
              ))}
            </fieldset>

            <div className="campo-editor">
              <label htmlFor="atalho-tecla-manual">Tecla</label>
              <select
                id="atalho-tecla-manual"
                value={tecla ?? ''}
                onChange={(e) => {
                  const valor = e.target.value;
                  setErroCaptura(null);
                  setTecla(valor === '' ? null : (valor as TeclaAtalho));
                }}
              >
                <option value="">Selecione uma tecla</option>
                {OPCOES_TECLA_ATALHO.map((opcao) => (
                  <option key={opcao.valor} value={opcao.valor}>
                    {opcao.rotulo}
                  </option>
                ))}
              </select>
            </div>
          </div>
        </details>

        <div className="acoes">
          <button
            type="button"
            disabled={tecla === null}
            onClick={() => {
              if (tecla !== null) {
                pararCaptura();
                aoConfirmar(ordenarModificadores(modificadores), tecla);
              }
            }}
          >
            Usar este atalho
          </button>
          <button
            type="button"
            className="discreto"
            onClick={() => {
              pararCaptura();
              aoCancelar();
            }}
          >
            Cancelar
          </button>
        </div>
      </div>
    </div>
  );
}
