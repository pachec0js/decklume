# Estado do projeto — Decklume

Atualizado em: 2026-12-09 (TAREFA Nº 5).

## O que está pronto

### Servidor e segurança (`crates/decklume-core`)
- `ConfigServidor` e `validar()` com erro tipado (`ErroConfiguracao`), recusando endereços não especificados (`0.0.0.0`, `::`, `::ffff:0.0.0.0`), multicast, broadcast e qualquer IPv4 fora de loopback ou RFC 1918; em IPv6 aceita apenas `::1`.
- `criar_router(config, emissor, acesso)` e `vincular_servidor(config, emissor, acesso)` compartilhando o mesmo `Arc<ControleAcesso>` entre os servidores local (USB) e Wi-Fi.
- Rotas implementadas: `GET /api/saude`, `GET /ws` e arquivos estáticos do painel via `tower-http::services::ServeDir`.
- Middleware de `Host` em todas as rotas (403 quando ausente ou diferente do configurado; aceita `localhost:<porta>` apenas em loopback) e validação estrita de `Origin` em `/ws` antes do upgrade (403 quando ausente ou diferente de `http://<Host>`), inclusive para `parear`.
- Cabeçalhos de segurança aplicados em todas as respostas (inclusive 403 e 503): `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY` e `Content-Security-Policy` sem `unsafe-inline` e sem CORS liberado.
- **Armazenamento de aparelhos (`aparelhos.rs`):** `aparelhos.json` em `<config_dir>/decklume/` com `versao: 1`, pasta criada com `0700` e arquivo com `0600` desde a criação no Unix, gravação atômica (arquivo temporário + `sync_all` + fechamento + `rename`), limpeza de nome (1..40 caracteres imprimíveis), import de `File` restrito a `#[cfg(unix)]` (CI Windows) e preservação automática de arquivo corrompido ou com versão desconhecida em `aparelhos.json.invalido-<timestamp>` sem sobrescrever.
- **Sessão e HMAC (`sessao.rs`):** desafio aleatório de 32 bytes (`getrandom`) único por conexão em `ola`, autenticação HMAC-SHA256 (`decklume-auth-v1\n<desafio>`), MAC por mensagem (`decklume-msg-v1\n<desafio>\n<contador>\n<json_canonico_sem_mac>`), comparação em tempo constante (`subtle`) e contador `u64` estritamente crescente (`>= 1`).
- **Pareamento e controle de acesso (`pareamento.rs`):** convite QR/código único (`segredo` de 32 bytes em `base64url` e `codigo` de 12 caracteres Crockford `XXXX-XXXX-XXXX`, confirmação de 60 s no PC) e convite USB independente (`ConviteUsbCriado`, 32 bytes CSPRNG, sem código digitável, validade de 120 s, uso único, limite de 5 erros, nome lido no PC com fallback `"Celular USB"`, resposta direta `PareadoDireto` sem confirmação no PC); limite global de 10 tentativas/minuto (`pareamento_limite`), prazo de autenticação de 10 s após `ola`, registro atômico de sessões ativas e revogação imediata derrubando conexões abertas do aparelho.
- **Conexão USB (`usb.rs`):** `usb::conectar` lê `ro.product.model` via `adb`, cria convite USB no `ControleAcesso`, abre `http://localhost:47800/#p=<segredo>` pelo `am start`, cancela o convite em caso de falha e mascara `#p=...` em erros do `adb`.
- **Protocolo v2 (`protocolo.rs` / `servidor.rs`):** recusa de campos desconhecidos (`deny_unknown_fields`), limite de 4096 bytes, 20 mensagens/s (incluindo ping/pong), 8 conexões WebSocket simultâneas, `nao_autenticado` e fechamento para mensagens antes da autenticação, resposta única `nao_autorizado` para prova errada, aparelho desconhecido ou revogado, `EventoPainel::AparelhoPareado` para pareamento direto via USB e `Debug` customizado sem vazar segredos, códigos ou chaves.
- Programa de prova `crates/decklume-core/examples/prova.rs` atualizado para `ControleAcesso` e `EventoPainel` v2.
- Suíte unitária (`--lib`) com 48 testes e suíte de integração `crates/decklume-core/tests/websocket.rs` com 22 testes em `127.0.0.1:0`.

### App do PC (`src-tauri` e `apps/editor`)
- `src-tauri`: comandos `conectar_usb` (cria convite USB automático e abre `#p=<segredo>`), `criar_convite` (exige Wi-Fi ligado, nunca gera QR com `127.0.0.1`), `cancelar_convite`, `responder_pareamento`, `listar_aparelhos` e `revogar_aparelho`, geração de QR code em SVG no Rust (`qrcode`) e eventos `pedido_pareamento`, `pedido_pareamento_encerrado` e `aparelho_pareado` sem expor segredos ou chaves.
- `apps/editor`: seção **Parear aparelho** com QR disponível apenas com Wi-Fi ligado (com Wi-Fi desligado exibe `"Ligue o Wi-Fi para parear pelo QR. Pelo cabo, use Conectar."`), contagem regressiva atômica (`conviteAtivo` inicializado já com `validadeSegundos`, eliminando o flash de `0 s` no CI), atualização da lista ao receber `aparelho_pareado`, diálogo modal para **Permitir** / **Recusar** e confirmação de revogação.
- Suíte Vitest do editor atualizada (10 testes em `apps/editor/src/App.test.tsx`).

### Painel web (`apps/painel`)
- Configuração Vite + Vitest (`fsModuleCache: false`) + TypeScript estrito compartilhando o `package.json` da raiz, com saída em `apps/painel/dist`.
- Criptografia no cliente (`cripto.ts`) usando exclusivamente `@noble/hashes` (`hmac` + `sha256`), sem WebCrypto, com vetores de JSON canônico e HMAC-SHA256 idênticos aos do Rust.
- Leitura automática de `#p=<segredo>` com apagamento imediato via `history.replaceState` (compatível com `<StrictMode>`): sem credencial salva, pareia automaticamente sem exibir formulário; se já houver credencial válida, apaga o fragmento e autentica direto. Tela **Parear** com código de 12 caracteres e nome permanece para entrada manual sem QR.
- Suíte Vitest do painel atualizada (5 testes em `apps/painel/src/protocolo.test.ts` e 14 em `apps/painel/src/App.test.tsx`, 19 no total).

### CI e versão portátil para Windows (TAREFA Nº 3)
- `.github/workflows/ci.yml` e `.github/workflows/portatil-windows.yml`, `LEIA-ME-WINDOWS.txt` e busca de `adb` ao lado do executável em `crates/decklume-core/src/usb.rs`.

## Decisões técnicas da TAREFA Nº 5
- **Convites QR e USB independentes:** `ControleAcesso` mantém `convite_qr` e `convite_usb` separados (no máximo um de cada ativo simultaneamente). Criar um novo convite QR substitui apenas o convite QR anterior; criar um novo convite USB substitui apenas o convite USB anterior.
- **Pareamento direto via USB:** o convite USB não possui código digitável; aceita apenas o segredo de 32 bytes e grava o aparelho com o modelo lido pelo PC (`adb -s <serial> shell getprop ro.product.model`, fallback `"Celular USB"`), ignorando o nome enviado pelo celular e respondendo `pareado` sem confirmação manual.
- **QR exclusivo com Wi-Fi:** `criar_convite` recusa gerar convite quando o Wi-Fi está desligado, evitando URLs com `127.0.0.1` no QR; `desligar_wifi` cancela eventual convite QR ativo.
- **Correções de CI:** `File` em `aparelhos.rs` isolado com `#[cfg(unix)]` para eliminar warning de import não usado no Windows; `conviteAtivo` unificado no `apps/editor/src/App.tsx` (`{ dados, restante }`) para eliminar a renderização intermediária de `Expira em 0 s` antes do `useEffect`.

## Decisões técnicas da TAREFA Nº 4
- **JSON canônico sem `mac`:** objeto compacto sem espaços extras e com as chaves do payload em ordem alfabética ASCII fixa (`{"botaoId":...,"contador":...,"seq":...,"tipo":"pressionar"}`), garantindo serialização determinística e idêntica entre `serde_json` (Rust) e `JSON.stringify` (TypeScript).
- **Registro atômico de sessão ativa:** a verificação da chave em `aparelhos` e o registro do canal `oneshot` de revogação ocorrem sob o mesmo lock do mutex em `ControleAcesso::autenticar_e_registrar`, evitando janela de corrida com `revogar_aparelho`.
- **QR code seguro no editor:** o SVG gerado em Rust é renderizado por `<img src="data:image/svg+xml;charset=utf-8,..." />`, compatível com `img-src 'self' data:` da CSP do Tauri e sem uso de `dangerouslySetInnerHTML`.
- **Risco residual documentado:** o Wi-Fi opera em HTTP puro (a chave trafega em texto plano no pareamento por Wi-Fi); uso recomendado apenas em rede doméstica confiável, sendo USB o modo mais seguro.

## Pendências e próximos passos
- Validar o pareamento real no app com o celular por USB e por Wi-Fi.
- Conferir o primeiro run dos workflows no GitHub Actions após criar/publicar o repositório e validar o ZIP portátil no notebook Windows.
- Windows e iPhone ainda não validados em aparelho real.
- Fatia 3 (botões e editor de layout): aguarda aprovação.
- O `adb reverse` continua no celular se o app fechar sem **Desconectar**; some ao retirar o cabo.
