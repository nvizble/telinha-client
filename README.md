# Telinha — cliente desktop

Cliente nativo de compartilhamento de tela e webcam para Windows, macOS e Linux (experimental),
feito em Rust com GPUI e LiveKit. Várias pessoas podem transmitir ao mesmo
tempo; a conversa por voz continua no Discord.

**Código disponível para consulta e compilação pessoal (source-available).**
A [licença](LICENSE) permite consultar, compilar e executar para uso próprio
não comercial. Não permite redistribuir o código ou os binários, nem explorá-los
comercialmente, ressalvados os direitos de terceiros e os direitos de plataforma
descritos na licença. Não é uma licença open source aprovada pela OSI.

[Site e download oficial](https://telinha.tech) ·
[Verificações de build](https://github.com/nvizble/telinha-client/actions)

## Conteúdo

- `app/`: interface, captura, reprodução, conta, atualizações e feedback.
- `shared/`: contratos da API, validações e verificação de atualizações.
- `vendor/nokhwa-bindings-windows/`: correção local do suporte a webcams no Windows.
- `scripts/`: compilação e empacotamento local.

Este repositório compila sozinho. O servidor, o bot Discord, o viewer web, o
site e o painel administrativo são mantidos separadamente. O app se conecta a
`https://telinha.tech` por padrão; nenhum segredo de infraestrutura é necessário
para compilar. As funções online dependem da disponibilidade desse serviço.

## Usar o cliente

Entre com o Discord para encontrar sua call ou use a área de convites para
criar uma sessão ou entrar pelo link ou código de 12 caracteres, mesmo sem conta.
Entrar na sessão não liga a webcam nem compartilha a tela.

Em **Compartilhar tela**, escolha uma janela ou tela, revise a qualidade e
confirme a transmissão. No Windows, confira também a origem do áudio.
Ao compartilhar uma tela inteira, escolha um aplicativo, **Som do PC**
ou **Sem áudio**. No macOS e no Wayland, escolha a qualidade e use
**Escolher no sistema** para selecionar e confirmar o que será exibido.

- **Tab** e **Shift + Tab** percorrem os controles. **Enter** ou **Espaço**
  acionam o botão em foco.
- **Esc** fecha o menu, volta à lista de fontes ou cancela a seleção.
- **Ctrl + V** (ou **⌘ + V** no Mac) cola o convite na tela inicial.
- No controle de volume, as setas ajustam 5 pontos percentuais por vez.
  **Home** silencia e **End** ajusta para 100%.

No Windows, a Telinha mantém a tela ligada enquanto há vídeo em reprodução
em tela cheia, inclusive na galeria. Ao minimizar a janela, sair da tela
cheia ou interromper o vídeo, o tempo de inatividade configurado no Windows
volta a contar normalmente. O app não altera o plano de energia.

## Marca e comunidade

O gorro aparece na marca dentro do app em 24 e 25 de dezembro, conforme a
data local. O cliente verifica a data também enquanto fica aberto.

O botão [Discord oficial](https://discord.gg/XQp95SCcM) na tela inicial
abre o convite do servidor da Telinha. É possível abrir o convite sem
fazer login no app nem instalar o bot na sua call.

Para usar outro convite em uma compilação própria, defina
`TELINHA_DISCORD_INVITE` com um link HTTPS de `discord.gg` ou
`discord.com/invite/`. Um valor vazio ou inválido oculta o botão.

## Compilar no macOS

Requisitos: macOS 14 ou posterior, Git, Rust instalado com rustup, Python 3.11+
e Xcode Command Line Tools (`xcode-select --install`). O toolchain Rust está
fixado em `rust-toolchain.toml` e é instalado automaticamente pelo rustup.
Os shaders do GPUI compilam em runtime, sem exigir o Xcode completo.

```sh
git clone https://github.com/nvizble/telinha-client.git
cd telinha-client
python3 scripts/bundle_macos.py
open dist/telinha.app
```

Para otimização, use `python3 scripts/bundle_macos.py --release`. O script compila
também o auxiliar Swift da câmera, inclui os ícones e as descrições de permissão,
assina o pacote localmente e registra o protocolo `telinha://`. O pacote usa
assinatura ad hoc; não é notarizado. Use o `.app` para ter o auxiliar de webcam.
O macOS solicita acesso à tela/câmera quando você usa esses recursos.

## Compilar no Windows

Requisitos: Windows x64, Git, Rust com toolchain MSVC e Visual Studio Build Tools
com **Desktop development with C++** e Windows SDK, incluindo `fxc.exe`.
Execute no PowerShell:

```powershell
git clone https://github.com/nvizble/telinha-client.git
cd telinha-client
rustup target add x86_64-pc-windows-msvc
./scripts/build-windows.ps1
./dist/telinha.exe
```

O executável fica em `dist/telinha.exe`, acompanhado do SHA-256. Para um build de
desenvolvimento mais rápido, acrescente `-DebugBuild`. O script localiza o `fxc.exe`
do SDK; se necessário, informe seu caminho pela variável `GPUI_FXC_PATH`.
O áudio por aplicativo exige Windows build 20348 ou posterior, como Windows 11.

## Compilar no Linux (experimental)

Requisitos: Linux x86_64 com driver Vulkan, Git, Rust instalado com rustup e
clang 21 ou posterior, exigido pelo SDK WebRTC. O Ubuntu 24.04 traz uma versão
mais antiga; use o repositório oficial do LLVM:

```sh
sudo install -d -m 0755 /etc/apt/keyrings
sudo curl -fsSL https://apt.llvm.org/llvm-snapshot.gpg.key -o /etc/apt/keyrings/apt.llvm.org.asc
echo "deb [signed-by=/etc/apt/keyrings/apt.llvm.org.asc] https://apt.llvm.org/noble/ llvm-toolchain-noble-21 main" | sudo tee /etc/apt/sources.list.d/llvm.list
sudo apt-get update
sudo apt-get install build-essential pkg-config clang-21 libclang-21-dev \
  libglib2.0-dev libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev
export CC=clang-21 CXX=clang++-21
```

Depois compile e execute:

```sh
git clone https://github.com/nvizble/telinha-client.git
cd telinha-client
cargo build --locked --release -p telinha
./target/release/telinha
```

No Wayland, escolha a fonte pelo portal do sistema. No X11, o app lista janelas e
telas sem prévias. O compartilhamento envia somente vídeo, sem áudio.
Ainda não há pacote nem atualização automática.

Para abrir links `telinha://` com esse build, rode o script abaixo. Ele não precisa
de root e também coloca a telinha no menu de aplicativos. O script aceita o caminho
de outro executável como argumento. Se mover a pasta, rode de novo.

```sh
./scripts/install_linux.sh
```

No primeiro build, o Cargo baixa dependências e o SDK nativo WebRTC. Reserve
vários GB de disco, conexão com a internet e alguns minutos para a compilação.

## Verificar

Em uma das plataformas desktop suportadas:

```sh
cargo fmt --all -- --check
cargo test --locked --workspace
```

Após empacotar no Mac:

```sh
dist/telinha.app/Contents/MacOS/telinha --check-fonts
dist/telinha.app/Contents/MacOS/telinha --camera-probe
```

No Windows, `./dist/telinha.exe --camera-probe` também está disponível e já é
executado pelo script de build. Esse teste usa imagens sintéticas, sem acessar
a webcam, a tela ou o microfone. Os workflows públicos verificam builds e testes
nas três plataformas; não contêm credenciais de produção ou de assinatura.

Quem tem uma API de teste compatível e um servidor LiveKit locais pode verificar
as camadas de vídeo e a troca de qualidade com mídia sintética. O segundo teste
usa cinco conexões e exige que a API e o LiveKit estejam em loopback.

```sh
export TELINHA_SERVER_URL=http://127.0.0.1:3010
cargo run --locked -p telinha -- --media-smoke
cargo test --locked -p telinha switching_quality_and_fifth_connection -- --ignored --nocapture
```

## Textos do aplicativo

Os textos da interface e os erros do cliente ficam em
[`app/locales/pt-BR.json`](app/locales/pt-BR.json). Português do Brasil é o
único idioma. O build incorpora os textos ao executável. Para revisar uma
mensagem, edite o JSON, mantenha os nomes entre chaves e recompile.

No código, `tr!(picker.title)` retorna um texto fixo e
`tr!(people.count, count = n)` preenche o campo `{count}`. O compilador
confere as chaves e os argumentos usados. As regras de singular, plural e
contagem zero ficam em [`app/src/locale.rs`](app/src/locale.rs).

## Serviço e dados

Tela, webcam e áudio usam E2EE AES-GCM do LiveKit. Chaves são geradas nos dispositivos e trocadas automaticamente em envelopes ECDH P-256/HKDF/AES-GCM. O relay não recebe chaves de mídia em claro; não há fallback sem criptografia. Entrada automática e links públicos continuam funcionando: participantes admitidos recebem as chaves e podem gravar a mídia.

Falhas transitórias no relay têm novas tentativas limitadas pelo prazo de renovação da sessão. Um participante sem chave não encerra a sala dos demais: somente sua mídia fica sem decodificação. Revogação e falhas de integridade continuam encerrando a conexão. Os diagnósticos registram categorias e tentativas, sem chaves ou credenciais.

A autenticação das chaves e a lista de membros dependem da API de admissão. Não há verificação fora de banda; um servidor de admissão malicioso poderia substituir chaves ou admitir participantes. E2EE não oculta metadados nem protege dispositivos comprometidos. `shared/testdata/e2ee-v1.json` contém apenas chaves artificiais públicas para teste.

**Trocar tela** preserva a sessão e a webcam. Se a qualidade máxima ou as
dimensões mudarem, o app publica uma nova faixa de vídeo com os limites
escolhidos e recalcula a escala da miniatura. No Windows,
compartilhar um monitor pede a fonte de áudio explicitamente. Discord e Telinha
ficam de fora. Se o Discord estiver em uma aba, escolha o jogo como fonte.
A captura por processo não separa abas de navegador.

**Qualidade máxima** define o limite da transmissão. O padrão é 1080p a 30 fps.
Para mudar com a transmissão no ar, clique em **Qualidade** ao lado de
**NO AR** e escolha o novo limite. A tela ou janela continua a mesma, sem
abrir o seletor do sistema. A webcam, o áudio e a prévia local continuam ativos
se já estavam ligados. A primeira linha do botão mostra o limite escolhido.
A segunda mostra a resolução e a taxa de quadros atuais.
O WebRTC controla o bitrate. Sob carga ou limitação de rede, o app reduz os
quadros por segundo e a resolução na mesma faixa cifrada e recupera a qualidade
gradualmente. Para telas ultrawide, o limite considera o total de pixels.
Em 1080p, uma tela de 3440×1440 fica em cerca de 2224×930 e uma de 5120×1440
em 2714×762. O encoder pode arredondar essas dimensões.

| Qualidade | Limite de vídeo da camada principal |
| --- | --- |
| 720p a 60 fps | 3 Mb/s |
| 1080p a 30 fps | 4 Mb/s |
| 1080p a 60 fps | 6 Mb/s |
| 1440p a 30 fps | 7,6 Mb/s com miniatura ou 8 Mb/s sem ela |

A opção de 1440p fica disponível em salas de até quatro conexões, incluindo quem transmite.
Dois dispositivos da mesma pessoa contam separadamente. Se entrar uma quinta
conexão, a tela passa para 1080p a 30 fps. Para voltar a 1440p depois que a
sala diminuir, selecione a opção em **Qualidade**.

No Windows, **Desktop** mistura o áudio dos aplicativos com sessões de saída, incluindo programas abertos depois de começar a transmissão. Discord nativo, suas variantes e Telinha ficam excluídos; árvores sobrepostas não duplicam o volume. Não captura microfone, sons de sistema sem processo associado ou aplicativos protegidos/inacessíveis, nem faz fallback para áudio global sem filtros. Discord em uma aba não pode ser separado do mesmo navegador: use **Outro app** e escolha o jogo. **Da janela**, **Outro app** e **Sem áudio** continuam disponíveis. O Mac mantém captura de vídeo e reprodução de áudio recebido.

**Ver minha tela** abre uma prévia local opcional, sem reprodução de áudio, a partir da captura já em andamento. Ela começa desligada, limita a prévia a 720p e 10 fps e não altera o áudio enviado aos outros participantes. O ícone fica laranja enquanto tela ou webcam estão publicadas. Em tela cheia, logo e nome desaparecem após cinco segundos de inatividade.

O cliente envia os dados necessários para entrar na sessão, autenticar a conta
opcional do Discord e publicar/receber mídia. Nome e avatar identificam os
participantes. A webcam começa desligada e é ativada pela escolha do usuário.

O serviço registra eventos de sessão e de publicação de mídia a partir dos
webhooks autenticados do LiveKit, como entrada/saída e início/fim de webcam ou
tela. Esse registro contém metadados, não quadros do vídeo. Não existe uma chamada
separada de analytics do cliente para registrar “webcam ligada”. O código e os
dados desse registro administrativo não fazem parte deste repositório.

O feedback é opcional: notas e comentário só são enviados ao confirmar o
formulário e ficam associados à pessoa e à sessão, como informado na interface.
Logs de diagnóstico de captura são locais. Não publique tokens, códigos de salas
privadas ou dados pessoais ao relatar um problema.

## Atualizações e builds pessoais

O Windows mantém o atualizador da distribuição oficial: verifica versões,
baixa uma atualização assinada e oferece **Reiniciar e atualizar**. Aceitar essa
oferta substitui o build pessoal pela versão oficial. No macOS, recompile para
atualizar. `shared/assets/update-key.bin` é somente a chave **pública** de
verificação Ed25519, e não permite assinar atualizações.

`TELINHA_SERVER_URL` permite selecionar uma API compatível para desenvolvimento.
A API e as ferramentas para operar o serviço não são distribuídas aqui. Os
testes de mídia que dependem de um backend não são executados contra produção
pelos workflows públicos.

## Licenças e manutenção

Copyright © 2026 Athenabyte S T Ltda.

Leia [LICENSE](LICENSE) para os termos completos e
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) para as exceções de terceiros.
GitHub permite visualizar e criar forks dentro da plataforma conforme seus
[termos](https://docs.github.com/en/site-policy/github-terms/github-terms-of-service#d-user-generated-content);
isso não transforma o projeto em software livre.

O histórico público começa com um snapshot do cliente. `SOURCE.json` identifica
a versão e os hashes dos arquivos desse snapshot. Novas versões são sincronizadas
pela manutenção do Telinha. Relatos de bugs são bem-vindos nas Issues; neste
momento, não estamos solicitando contribuições de código sob uma licença aberta.

## Galeria, destaque e call

**Galeria** reúne telas e webcams. Clique em um vídeo para destacá-lo e use
ampliar para tela cheia. A própria tela aparece sem áudio. O áudio remoto segue
apenas a transmissão escolhida. Destacar uma webcam mantém essa escolha.
A seleção por participante sobrevive a republicações e reconexões.

O cliente assina até quatro vídeos visíveis. Em fontes maiores com VP8 ou
H.264, o simulcast oferece uma camada adicional de até 0,4 Mb/s por vídeo.
A galeria e a barra lateral pedem essa camada leve, com até 640×360 a 10 fps
para telas e 640×480 a 15 fps para webcams. O destaque pede a melhor qualidade
disponível. Fontes pequenas e os codecs experimentais VP9 e AV1 usam uma
camada só. Com suporte a dynacast no servidor LiveKit, o emissor pode pausar
as camadas sem espectadores.

Sair de uma call do Discord encerra a sessão vinculada, tela e webcam, mesmo durante captura ou conexão. A entrada automática pode acompanhar a nova call. Falhas temporárias de descoberta não contam como saída confirmada. Sessões abertas manualmente por link/código continuam independentes.
