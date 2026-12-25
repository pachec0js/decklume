# Decklume

Decklume é um aplicativo open source para Linux e Windows que transforma um celular em painel de controle do PC por meio de uma página web em tela cheia na rede local ou via cabo USB.

> **Estado atual:** conexão, **pareamento autenticado** (Fatias 1 e 2) e **botões com editor e ações de programa, site, pasta e atalho de teclado** (Fatias 3a e 3b) prontos. Monitoramento de hardware e controles de música entram nas próximas fatias.

## Como rodar

Você precisa de Node 22, Rust e das [dependências do Tauri](https://tauri.app/start/prerequisites/) do seu sistema.

```bash
npm install
npm run build
cargo run -p decklume
```

Gere o build antes do `cargo`: o app inclui as páginas prontas.

Em **Conectar celular**, escolha **Pelo cabo (Android)** ou **Pelo Wi-Fi, com QR Code (Android e iPhone)**. O app abre sem nenhuma opção marcada: enquanto você não escolher o Wi-Fi, nenhuma porta é aberta na rede e nenhum QR é gerado, mesmo em rede confiável.

### Celular por cabo USB (Android — modo mais seguro)

1. Instale o `adb` (Android Platform Tools) no PC (na versão portátil Windows ele já acompanha a pasta).
2. No celular, ative a **Depuração USB** nas Opções do desenvolvedor e conecte o cabo.
3. Na janela do PC, clique em **Pelo cabo (Android)** e autorize o PC na tela do celular. Ele aparece sozinho em até 3 segundos; clique em **Conectar**. Pelo cabo, o Wi-Fi não é necessário e o firewall não atrapalha.
4. O Decklume lê o modelo do aparelho pelo `adb`, cria um convite USB de uso único e abre o navegador já com `#p=...`, pareando automaticamente sem pedir código nem confirmação no PC. Se já estiver pareado, entra autenticado direto.
5. Enquanto o painel estiver aberto pelo cabo, a janela do PC mostra **Conectado: painel aberto no celular** e apenas o botão **Desconectar**. Ao clicar em **Desconectar**, o Decklume remove o `adb reverse` e encerra imediatamente a sessão daquele celular (ele mostra **"Desconectado pelo PC. Clique em Conectar no Decklume para voltar."**, para de tentar reconectar e continua pareado). Ao clicar em **Conectar** novamente, o painel volta a conectar sem precisar parear de novo. Tirar o cabo ou fechar a conexão do painel também faz voltar a aparecer **Conectar**.
6. No celular, logo após conectar e autenticar, um único toque na cobertura **Toque para começar** coloca o painel em tela cheia e na horizontal (quando suportado pelo navegador). No iPhone/iPad, o aviso discreto orienta a usar **Compartilhar → Adicionar à Tela de Início**.

### Celular por Wi-Fi (Android e iPhone)

1. Clique em **Pelo Wi-Fi, com QR Code (Android e iPhone)**. Em rede confiável, o Wi-Fi liga e o QR aparece na hora.
2. Em rede nova, a janela pergunta **Você confia nesta rede?**. Escolha **Confiar e ligar** na rede da sua casa: das próximas vezes, um clique no Wi-Fi já mostra o QR. **Só desta vez** liga agora e não guarda a rede.
3. Aponte a câmera do celular para o QR code. O celular e o PC precisam estar na mesma rede.

Quando um celular se conecta, o QR some e o convite é cancelado. Para mais um aparelho, clique em **Conectar outro celular**; **Esconder QR** cancela.

**Trocar de opção:** ir do Wi-Fi para o cabo desliga o Wi-Fi, a menos que haja celular conectado ou um pedido aguardando **Permitir**; nesse caso ele continua ligado e aparece uma linha com **Desligar Wi-Fi**. Ir do cabo para o Wi-Fi não desconecta o celular do cabo.

O Decklume escolhe a rede sozinho: Wi-Fi antes de cabo de rede, só com IP privado e gateway, ignorando containers, VMs e VPNs. Para usar outra, abra **Outras opções**, onde também ficam o endereço para digitar e **Esquecer esta rede**.

- **Rede confiável** é reconhecida pelo endereço físico (MAC) do roteador **e** pela sub-rede; só um dos dois não basta. As redes (até 50) ficam em `~/.config/decklume/redes-confiaveis.json` no Linux, com permissão `0600`, e o MAC nunca aparece em log nem na janela. Isso evita ligar por engano em outra rede, mas não protege contra quem falsifique o MAC.
- **Se a rede mudar** (outro IP, outro roteador ou interface que some), o Wi-Fi desliga em até 5 segundos e só religa sozinho se a nova rede for confiável. Se o app não conseguir conferir a rede três vezes seguidas, ele também desliga, por segurança.
- **Desligar Wi-Fi** volta às duas opções e não apaga a confiança. O Wi-Fi só liga de novo com outro clique. **Esquecer esta rede** apaga a confiança e desliga.

- **Firewall no Linux:** se o QR abre no celular mas a página não carrega, o firewall pode estar bloqueando a porta `47800`. O Decklume nunca altera o firewall. Com `ufw`, libere só para a sua própria rede, trocando `192.168.0.0/24` pela sua sub-rede:

  ```bash
  sudo ufw allow from 192.168.0.0/24 to any port 47800 proto tcp
  ```

  Não libere a porta para qualquer origem. O cabo USB não precisa dessa regra.

> **Risco residual do Wi-Fi em HTTP:** o servidor local de Wi-Fi usa HTTP sem criptografia (TLS). Durante o pareamento por Wi-Fi, a chave do aparelho trafega em texto pela rede e um atacante ativo na mesma rede poderia interceptar ou alterar a página. Use o Wi-Fi apenas em rede doméstica confiável; **o cabo USB é o modo mais seguro**.

### Pareamento e revogação de aparelhos

1. **Pelo Wi-Fi:** com a opção Wi-Fi aberta e nenhum celular conectado (ou em **Conectar outro celular**), a janela mostra o QR code (que leva o segredo no fragmento `#p=...`) e o código digitável de 12 caracteres (`XXXX-XXXX-XXXX`), de uso único e válidos por 120 segundos. Eles se renovam sozinhos enquanto a janela está visível, nunca com um pedido aguardando resposta. Ao abrir pelo QR code, o painel envia o pedido automaticamente; se abriu sem QR, digite o código e o nome na tela **Parear**. Em seguida, confirme na janela do PC clicando em **Permitir** (prazo de 60 segundos).
2. **Pelo cabo USB:** clique em **Conectar**; o convite USB é de uso único, usa o modelo lido pelo `adb` e pareia diretamente sem confirmação manual.
3. Depois de pareado, o celular salva a credencial localmente e autentica toda sessão por desafio-resposta HMAC-SHA256, assinando cada toque com contador crescente.
4. Para remover o acesso de um aparelho, clique em **Revogar** e confirme na lista **Aparelhos pareados** — conexões ativas daquele aparelho são fechadas imediatamente.

### Botões, páginas e ações no PC

1. Na seção **Botões do painel** da janela do PC, ajuste o tamanho da grade (1–6 linhas × 1–8 colunas) e gerencie as páginas (criar, renomear e apagar com confirmação).
2. Clique em qualquer célula da grade para configurar rótulo, cor (`#rrggbb`) e ação:
   - **Abrir site:** aceita apenas endereços `http://` e `https://` (abertos via `xdg-open` no Linux ou `explorer.exe` no Windows).
   - **Abrir programa:** caminho absoluto do executável e argumentos separados (um por linha), iniciados diretamente sem shell (`sh -c` / `cmd /c` nunca são usados).
   - **Abrir pasta:** caminho absoluto de diretório existente.
   - **Atalho de teclado:** clique em **Definir atalho** para abrir a janela de configuração e pressione a combinação (ex.: `Ctrl+Alt+T`). No Linux Wayland, o Decklume pede permissão ao sistema para capturar temporariamente o teclado e evitar que o ambiente execute o atalho durante a gravação; a captura é solta automaticamente ao gravar, cancelar, perder o foco ou após 15 segundos. Caso prefira ou o sistema não permita a captura, abra **Montar manualmente** (caixas **Ctrl**, **Alt**, **Shift**, **Super** + lista de teclas com nomes amigáveis). Só é aceita a lista fechada de teclas suportadas (`a`–`z`, `0`–`9`, `F1`–`F24`, `Enter`, `Esc`, `Tab`, `Espaço`, `Backspace`, `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, setas e `PrintScreen`). No Windows e no Linux X11 o envio usa `enigo`; no Linux Wayland usa o portal RemoteDesktop somente com teclado (`DeviceType::KEYBOARD`), sem `ydotool`/`xdotool` ou shell.
3. Clique em **Salvar** para gravar atomicamente em `config.json` (permissões `0700`/`0600` no Unix) e atualizar na hora todos os celulares autenticados, ou em **Testar** para executar a ação diretamente no PC.
4. O celular recebe apenas ID, rótulo, cor e posição dos botões — nunca caminhos, URLs, argumentos ou combinações de atalho — e mostra retorno curto (**OK**, **Erro**, **Ocupado** ou **Indisponível**) no próprio botão tocado.

#### Permissão de teclado no Linux Wayland (GNOME)

O Decklume detecta a sessão Wayland pelas variáveis de ambiente (`WAYLAND_DISPLAY` ou `XDG_SESSION_TYPE=wayland`) e, caso o app tenha sido aberto sem essas variáveis e sem `DISPLAY` (por exemplo, via `tmux` ou serviço do usuário), procura um socket Unix `wayland-0`..`wayland-9` do próprio usuário dentro de `XDG_RUNTIME_DIR` (modo `0700`) e conecta ao D-Bus da sessão (`DBUS_SESSION_BUS_ADDRESS` ou socket `bus` do mesmo usuário em `XDG_RUNTIME_DIR`), sem alterar variáveis de ambiente do processo.

Na primeira vez que um atalho é executado em sessão Wayland, o sistema abre o diálogo de permissão do portal **RemoteDesktop** pedindo autorização para o Decklume controlar apenas o teclado. Quando aceito, o token de restauração é salvo em `~/.config/decklume/portal-teclado.token` (pasta `0700`, arquivo `0600`) para não pedir permissão novamente — e nunca é exibido em logs ou enviado ao celular.

Em caso de falha, o terminal do PC registra o motivo técnico não sensível (sem token nem combinação de teclas) e o celular recebe apenas o código genérico `atalho_indisponivel`, exibindo a mensagem **Atalho indisponível. Veja o aviso na janela do Decklume no PC.** Na janela do PC aparece um aviso não modal com botão **Entendi** para:

- **`sem_sessao_grafica`:** o Decklume foi aberto fora de qualquer sessão gráfica (ex.: `tmux`, `ssh` ou serviço sem `XDG_RUNTIME_DIR`/sockets válidos). Feche e abra o app pelo terminal da área de trabalho.
- **`portal_negado`:** o sistema negou a permissão para enviar atalhos de teclado. Ao tentar novamente, aceite o diálogo de permissão do sistema (ou revise as permissões de controle remoto nas configurações).

Para revogar a permissão no GNOME:

1. Abra **Configurações → Aplicativos → Decklume** e revogue a permissão de controle remoto/dispositivos (se exibida pelo seu ambiente).
2. Remova o token salvo localmente (se ainda existir): `~/.config/decklume/portal-teclado.token`.
3. Na próxima execução de um atalho, o sistema voltará a pedir permissão.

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
