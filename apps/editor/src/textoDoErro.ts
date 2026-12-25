export const textoDoErro = (erro: unknown) =>
  typeof erro === 'string' ? erro : 'Algo deu errado. Tente de novo.';
