import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type Aparelho } from './api';
import { textoDoErro } from './textoDoErro';

export const INTERVALO_USB_MS = 3_000;
export const ESPERA_APOS_ERRO_USB_MS = 15_000;

/**
 * Lista de celulares no cabo, atualizada sozinha enquanto a janela está visível.
 *
 * O `adb` só é consultado com a opção do cabo aberta ou com um celular conectado por ele.
 *
 * Há no máximo uma chamada ao `adb` por vez. O erro da lista fica separado do erro dos botões e só
 * some quando uma listagem dá certo, para a mensagem não piscar.
 */
export function usarUsb(visivel: boolean, aberto: boolean) {
  const [aparelhos, setAparelhos] = useState<Aparelho[]>([]);
  const [erro, setErro] = useState<string | null>(null);
  const [carregado, setCarregado] = useState(false);
  const emAndamento = useRef<Promise<boolean> | null>(null);
  const repetir = useRef(false);
  const interesse = aberto || aparelhos.some((aparelho) => aparelho.conectado);
  const interesseAtual = useRef(interesse);

  useEffect(() => {
    interesseAtual.current = interesse;
  }, [interesse]);

  const listar = useCallback((): Promise<boolean> => {
    if (emAndamento.current !== null) return emAndamento.current;
    const rodar = async () => {
      let deuCerto = false;
      do {
        repetir.current = false;
        try {
          setAparelhos(await api.listarUsb());
          setErro(null);
          setCarregado(true);
          deuCerto = true;
        } catch (falha) {
          setErro(textoDoErro(falha));
          deuCerto = false;
        }
      } while (repetir.current);
      emAndamento.current = null;
      return deuCerto;
    };
    emAndamento.current = rodar();
    return emAndamento.current;
  }, []);

  /** Garante uma leitura feita depois desta chamada, mesmo que já haja outra em andamento. */
  const atualizar = useCallback(() => {
    repetir.current = emAndamento.current !== null;
    return listar();
  }, [listar]);

  useEffect(() => {
    let ativo = true;
    const parar = api.aoAlterarUsb(() => {
      if (ativo && interesseAtual.current) void atualizar();
    });
    parar.catch((falha: unknown) => ativo && setErro(textoDoErro(falha)));
    return () => {
      ativo = false;
      parar.then((cancelar) => cancelar()).catch(() => undefined);
    };
  }, [atualizar]);

  useEffect(() => {
    if (!visivel || !interesse) return;
    let ativo = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ciclo = async () => {
      const deuCerto = await listar();
      if (ativo) {
        timer = setTimeout(ciclo, deuCerto ? INTERVALO_USB_MS : ESPERA_APOS_ERRO_USB_MS);
      }
    };
    void ciclo();
    return () => {
      ativo = false;
      clearTimeout(timer);
    };
  }, [interesse, listar, visivel]);

  return { aparelhos, erro, carregado, atualizar };
}
