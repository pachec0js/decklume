# Decklume

Decklume é um aplicativo open source para Linux e Windows que transforma um celular em painel de controle do PC por meio de uma página web em tela cheia na rede local ou via cabo USB.

> **Estado atual:** conexão, **pareamento autenticado** (Fatias 1 e 2) e **botões com editor e ações de programa, site e pasta** (Fatia 3a) prontos. Atalhos de teclado, monitoramento de hardware e controles de música entram nas próximas fatias.

## Como rodar

Você precisa de Node 22, Rust e das [dependências do Tauri](https://tauri.app/start/prerequisites/) do seu sistema.

```bash
npm install
npm run build
cargo run -p decklume
```

Gere o build antes do `cargo`: o app inclui as páginas prontas.

### Celular por cabo USB (Android — modo mais seguro)

1. Instale o `adb` (Android Platform Tools) no PC (na versão portátil Windows ele já acompanha a pasta).
2. No celular, ative a **Depuração USB** nas Opções do desenvolvedor e conecte o cabo.
3. Autorize o PC na tela do celular, clique em **Procurar celulares** e depois em **Conectar**.
4. O Decklume lê o modelo do aparelho pelo `adb`, cria um convite USB de uso único e abre o navegador já com `#p=...`, pareando automaticamente sem pedir código nem confirmação no PC. Se já estiver pareado, entra autenticado direto.

### Celular por Wi-Fi (Android e iPhone)

1. Na janela do PC, escolha a rede e clique em **Ligar Wi-Fi** (o QR code fica disponível apenas com o Wi-Fi ligado).
2. Clique em **Gerar convite de pareamento** e leia o QR code ou abra o endereço mostrado no navegador do celular.

> **Risco residual do Wi-Fi em HTTP:** o servidor local de Wi-Fi usa HTTP sem criptografia (TLS). Durante o pareamento por Wi-Fi, a chave do aparelho trafega em texto pela rede e um atacante ativo na mesma rede poderia interceptar ou alterar a página. Use o Wi-Fi apenas em rede doméstica confiável; **o cabo USB é o modo mais seguro**.

### Pareamento e revogação de aparelhos

1. **Pelo Wi-Fi:** com o Wi-Fi ligado, clique em **Gerar convite de pareamento** para exibir o QR code (que leva o segredo no fragmento `#p=...`) e o código digitável de 12 caracteres (`XXXX-XXXX-XXXX`), válidos por 120 segundos. Ao abrir pelo QR code, o painel envia o pedido automaticamente; se abriu sem QR, digite o código e o nome na tela **Parear**. Em seguida, confirme na janela do PC clicando em **Permitir** (prazo de 60 segundos).
2. **Pelo cabo USB:** clique em **Conectar**; o convite USB é de uso único, usa o modelo lido pelo `adb` e pareia diretamente sem confirmação manual.
3. Depois de pareado, o celular salva a credencial localmente e autentica toda sessão por desafio-resposta HMAC-SHA256, assinando cada toque com contador crescente.
4. Para remover o acesso de um aparelho, clique em **Revogar** e confirme na lista **Aparelhos pareados** — conexões ativas daquele aparelho são fechadas imediatamente.

### Botões, páginas e ações no PC

1. Na seção **Botões do painel** da janela do PC, ajuste o tamanho da grade (1–6 linhas × 1–8 colunas) e gerencie as páginas (criar, renomear e apagar com confirmação).
2. Clique em qualquer célula da grade para configurar rótulo, cor (`#rrggbb`) e ação:
   - **Abrir site:** aceita apenas endereços `http://` e `https://` (abertos via `xdg-open` no Linux ou `explorer.exe` no Windows).
   - **Abrir programa:** caminho absoluto do executável e argumentos separados (um por linha), iniciados diretamente sem shell (`sh -c` / `cmd /c` nunca são usados).
   - **Abrir pasta:** caminho absoluto de diretório existente.
3. Clique em **Salvar** para gravar atomicamente em `config.json` (permissões `0700`/`0600` no Unix) e atualizar na hora todos os celulares autenticados, ou em **Testar** para executar a ação diretamente no PC.
4. O celular recebe apenas ID, rótulo, cor e posição dos botões — nunca caminhos, URLs ou argumentos — e mostra retorno curto (**OK**, **Erro** ou **Indisponível**) no próprio botão tocado.

## Versão portátil para Windows

Você pode baixar uma versão pronta que roda sem instalar (ideal para testar sem permissão de administrador):

1. No GitHub, abra a aba **Actions** do repositório.
2. Selecione o workflow **Portátil Windows** (executado manualmente ou em tags `v*`) e baixe o artefato **`Decklume-portatil-windows`** (disponível por 14 dias).
3. Extraia o ZIP mantendo todos os arquivos juntos na mesma pasta e abra `decklume.exe`.

O pacote (`Decklume-portatil/`) inclui:
- `decklume.exe` (janela e servidor do PC)
- `painel/` (interface web servida ao celular)
- `adb.exe`, `AdbWinApi.dll`, `AdbWinUsbApi.dll` e `NOTICE.txt` (Android Platform Tools oficial)
- `ORIGEM-ADB.txt` (URL, data e SHA-256 do ZIP oficial do `adb`)
- `LEIA-ME-WINDOWS.txt` e `LICENSE`

O aplicativo procura automaticamente o `adb.exe` na mesma pasta do executável e só recorre ao `adb` do `PATH` se ele não estiver lá.

### Só o servidor, sem a janela

```bash
cargo run -p decklume-core --example prova
```

## Verificação

- Testes Rust (unitários): `cargo test --lib`
- Testes Rust completos (inclui WebSocket em rede local): `cargo test`
- Linter Rust: `cargo clippy --all-targets -- -D warnings`
- Testes do painel e da janela: `npm test`
- Verificação de tipos: `npm run typecheck`

## Licença

Distribuído sob a licença **GPL-3.0** (`LICENSE`).
