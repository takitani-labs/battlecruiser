# Google Play Store listing and declarations

Reference copy and exact questionnaire answers for publishing `com.takitanilabs.battlecruiser` on Google Play Console.

## Store listing (English - en-US)

- **App name** (13 / 30 chars): `Battlecruiser`
- **Short description** (76 / 80 chars): `Fast native Android companion for driving coding agents on your own machine.`
- **Category**: `Tools`
- **Contact email**: `andre.takitani@gmail.com`
- **Website**: `https://github.com/takitani-labs/battlecruiser`
- **Privacy policy URL**: `https://github.com/takitani-labs/battlecruiser/blob/master/android/store/PRIVACY.md`

### Full description (en-US)

Battlecruiser for Android is a fast native companion for the Battlecruiser desktop daemon (`battlecruiserd`). Connect straight to your own computer over Tailscale to follow coding agents, approve tool calls, answer questions, and send prompts from your phone.

What it does:
- Connects directly to your paired computer over HTTPS/WSS on your private Tailscale network, with no relay server or cloud account.
- Pairs in seconds by scanning the QR code shown in Battlecruiser on your desktop, or by typing the host address and one-time code.
- Shows your projects and threads immediately from an on-device cache, then syncs live diffs and streaming responses in real time.
- Lets you review syntax-highlighted code and diffs, inspect attached pictures with pinch-to-zoom, search inside transcripts, and approve or deny agent actions.
- Keeps drafts across reconnects, queues prompts while offline, and supports voice dictation through your desktop daemon.
- Offers optional background notifications with inline replies when an agent needs your approval or finishes a turn.
- Includes all six Battlecruiser themes (System, Light, Dark, Dracula, Monokai, Nord) and an adaptive split layout for tablets.

Requires Battlecruiser running on your desktop computer and Tailscale on both devices. Open source under Apache 2.0 at https://github.com/takitani-labs/battlecruiser.

## Store listing (Portuguese - pt-BR)

- **Nome do app** (13 / 30 chars): `Battlecruiser`
- **Descrição curta** (75 / 80 chars): `Cliente Android nativo e rápido para controlar agentes de código no seu PC.`

### Descrição completa (pt-BR)

O Battlecruiser para Android é um cliente nativo e rápido para o daemon Battlecruiser (`battlecruiserd`) rodando no seu próprio computador. Conecte-se direto à sua máquina pela sua rede privada Tailscale para acompanhar agentes de código, aprovar execuções, responder perguntas e enviar instruções do celular.

O que o app faz:
- Conecta direto ao seu computador pareado por HTTPS/WSS via Tailscale, sem servidor intermediário nem conta na nuvem.
- Pareia em segundos lendo o QR code exibido no Battlecruiser do desktop ou digitando o endereço e o código de uso único.
- Abre sua lista de projetos e conversas na hora a partir do cache local e sincroniza respostas em tempo real.
- Mostra código e diffs com destaque de sintaxe, imagens com zoom, busca na conversa e cartões de aprovação ou resposta para ações do agente.
- Preserva rascunhos entre reconexões, enfileira mensagens offline e aceita ditado por voz enviado direto ao seu computador.
- Oferece notificações opcionais em segundo plano com resposta rápida quando um agente pede aprovação ou termina uma tarefa.
- Traz todos os seis temas do Battlecruiser (System, Light, Dark, Dracula, Monokai e Nord) e layout em duas colunas para tablets.

Requer o Battlecruiser rodando no seu computador e Tailscale nos dois dispositivos. Código aberto sob licença Apache 2.0 em https://github.com/takitani-labs/battlecruiser.

## Play Console declarations

### Data safety
- **Does your app collect or share any of the required user data types?**: `No`
- **Note**: All communication goes directly from the user's device to the user's own self-hosted desktop computer over Tailscale. No developer servers receive, collect, or share user data.

### App access (Reviewer instructions)
- Select **"All or some functionality is restricted"** and add one instruction entry:
  - **Name**: `Self-hosted desktop daemon pairing`
  - **Username / Password**: `Not applicable (local one-time pairing code)`
  - **Instructions**: `Battlecruiser is an open-source companion app for a self-hosted desktop daemon (https://github.com/takitani-labs/battlecruiser). There is no developer-hosted server or account login. Users pair their phone with their own desktop machine over Tailscale by scanning the QR code or entering the host address and one-time pairing code displayed in the desktop app. Reviewers can inspect the pairing flow and offline QR scanner directly on the device, or run the included local preview server from the open-source repository (cargo run -p bc-ui --example fake-daemon and cargo run -p bc-daemon --example phone-page 7447) with pairing code 2222-2222.`

### Foreground service permissions (`FOREGROUND_SERVICE_REMOTE_MESSAGING`)
- **Use case**: `Real-time messaging and approval alerts from a user's self-hosted desktop daemon over a private Tailscale network`
- **Justification**: `Battlecruiser connects directly to a user-owned computer over a private Tailscale network without any cloud intermediary or Firebase Cloud Messaging server. When the user opts in to background notifications in Settings, a persistent WebSocket runs in a remoteMessaging foreground service so the user receives immediate approval prompts, questions, and turn completion notifications and can reply inline from the notification shade. The service is disabled by default and can be turned off at any time.`

### Ads, content rating, target audience
- **Contains ads**: `No`
- **Target audience**: `18 and over` (not directed to children)
- **Content rating (IARC)**: All violence/sexual/gambling/user-content questions `No` (rated Everyone / Livre).
- **Government / Financial / Health / News app**: `No`

## Graphic assets in this folder

- `icon-512.png`: 512x512 px RGB PNG (full-bleed square, no alpha corners)
- `feature-graphic-1024x500.png`: 1024x500 px RGB PNG
- `screenshots/phone/`: 4 screenshots at 1080x1920 px PNG
- `screenshots/tablet/`: 1 screenshot at 1920x1200 px PNG
