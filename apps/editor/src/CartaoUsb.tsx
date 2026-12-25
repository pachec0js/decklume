import { useState } from 'react';
import { api, type Aparelho } from './api';
import type { usarUsb } from './usarUsb';

const TEXTO_APARELHO: Record<Aparelho['estado'], string> = {
  pronto: 'Pronto para conectar',
  nao_autorizado: 'Autorize a depuração USB na tela do celular',
  offline: 'Sem resposta: reconecte o cabo',
  outro: 'Indisponível',
};

interface Props {
  ocupado: boolean;
  semServidor: boolean;
  usb: ReturnType<typeof usarUsb>;
  executar: (acao: () => Promise<void>, aoFalhar: (erro: string) => void) => Promise<void>;
}

export function CartaoUsb({ ocupado, semServidor, usb, executar }: Props) {
  const { aparelhos, erro: erroLista, carregado, atualizar } = usb;
  const [erroAcao, setErroAcao] = useState<string | null>(null);
  const [aviso, setAviso] = useState<string | null>(null);

  const agir = (acao: () => Promise<void>, textoPronto: string) => {
    setAviso(null);
    setErroAcao(null);
    return executar(async () => {
      try {
        await acao();
      } finally {
        await atualizar();
      }
      setAviso(textoPronto);
    }, setErroAcao);
  };

  return (
    <section className="cartao" aria-labelledby="titulo-usb">
      <h3 id="titulo-usb">Cabo USB (Android)</h3>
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
                      agir(() => api.desconectarUsb(aparelho.serial), 'Cabo liberado.')
                    }
                  >
                    Desconectar
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={ocupado || semServidor}
                    onClick={() =>
                      agir(() => api.conectarUsb(aparelho.serial), 'Painel aberto no celular.')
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
      {carregado && aparelhos.length === 0 && erroLista === null && (
        <p>Nenhum celular encontrado. Conecte o cabo e ative a Depuração USB.</p>
      )}
      {erroLista !== null && <p role="alert">{erroLista}</p>}
      {erroAcao !== null && erroAcao !== erroLista && <p role="alert">{erroAcao}</p>}
      {aviso !== null && <p role="status">{aviso}</p>}
    </section>
  );
}
