# Platify

**English:** Platify is a local Windows desktop app (Rust + Tauri) for achievement hunters. It brings your Steam, GOG
and Epic games together, shows what is left to reach 100%, and lets you pin games, track achievements and take notes.
No telemetry. GOG and Epic rely on unofficial APIs. The interface and docs are in Brazilian Portuguese.

---

> **Feito com vibe coding.** O código deste projeto foi escrito em grande parte por IA, guiado por conversa. Há testes
> automatizados, mas nem tudo foi revisado por uma pessoa: leia o código antes de confiar suas contas a ele.

Platify reúne Steam, GOG e Epic para quem busca a platina: o que falta em cada jogo, o que está perto de fechar e as
conquistas que você decidiu perseguir. Seus dados ficam no seu computador.

![Tela Caçada: jogando agora, mais perto da platina e conquistas rastreadas](docs/caca.png)
![Tela Biblioteca: jogos das três lojas com progresso, conquistas que faltam e tempo de jogo](docs/biblioteca.png)
![Tela de um jogo: lista de conquistas com raridade, rastreio, notas e guias](docs/jogo.png)

## O que faz

- **Caçada:** "Jogando agora" (fixados e incompletos com atividade recente), "Mais perto da platina" e suas
  conquistas rastreadas.
- **Biblioteca:** jogos das três lojas, com filtro por loja, ordenação por coluna e opção de esconder não jogados,
  completos e sem conquistas.
- **Jogo:** conquistas com a raridade quando a loja informa, opção de esconder as feitas, rastreio, notas no jogo e
  em cada conquista, marcar como "já joguei" e ocultar o jogo.
- **Atualização sozinha:** com o app aberto, a cada 30 minutos (ajustável em Contas) ele busca só jogos novos ou
  jogados desde a última vez. **Sincronizar** relê tudo.
- **Sobreposição no jogo:** `Shift+F7` (ajustável em Contas) abre uma janela por cima com o que falta e a descrição. Funciona com jogo em
  janela ou tela cheia sem borda; em tela cheia exclusiva ela não aparece. Jogos da Steam são detectados sozinhos.
- **Dicas da comunidade:** em cada conquista, **Mandar dica** abre uma issue pública neste repositório (precisa de conta
  no GitHub). Os votos são as reações 👍 e 👎 dela; com 100 ou mais 👎 a dica vai para o fim como troll. Para tirar uma
  dica do ar, feche a issue.
- **Lista da Steam para GOG e Epic:** quando a loja não envia conquistas (caso de alguns jogos antigos da Epic), a tela
  do jogo pode usar a lista da Steam de mesmo título. O que está feito você marca à mão.
- **Guias:** link para os guias na Steam (quando o jogo existe lá) e para uma busca na web.
- **Atalhos:** busca com `Ctrl+K`, `F` fixa, `T` rastreia, `H` mostra ou esconde as concluídas.
- **Consulta sem internet:** o que já foi sincronizado fica salvo. Sincronizar, entrar nas lojas e baixar capas
  exigem conexão.

## Requisitos

- Windows com [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/) (já vem no Windows 11).
- [Rust](https://rustup.rs/) na versão estável atual (`rustup update`).
- Ferramentas de compilação C++ do Visual Studio (MSVC).

## Como rodar

Baixe ou clone este repositório e dê dois cliques em `abrir.cmd`. Ele compila e abre a janela. A primeira
compilação demora alguns minutos.

## Configurar as contas

### Steam

1. Gere uma chave em <https://steamcommunity.com/dev/apikey>.
2. Na pasta do projeto, crie um arquivo `.env` com as duas linhas:

   ```
   STEAM_API_KEY=
   STEAM_ID=
   ```

   `STEAM_ID` é o seu SteamID64 (o número de 17 dígitos).
3. No perfil da Steam, em privacidade, deixe **Detalhes dos jogos** como **Público**.
4. No Platify, clique em **Sincronizar**.

### GOG e Epic

Em **Contas**, use **Abrir login**, entre na loja e cole de volta o endereço (GOG) ou o texto (Epic) que aparecer.
O código vale por pouco tempo e uma vez só.

## Onde ficam os dados

Na pasta do projeto, por padrão. A variável de ambiente `TRACKER_DIR` muda o lugar. Sem ela, se a pasta de onde o
programa for aberto tiver um `.env`, essa pasta é usada. A pasta do projeto é definida na compilação: se você
movê-la, compile de novo.

| Arquivo | Conteúdo |
|---|---|
| `.env` | sua chave da Steam e seu SteamID |
| `tokens.json` | logins salvos da GOG e da Epic, **em texto puro** |
| `tracker.json`, `gog.json`, `epic.json` | jogos e conquistas de cada loja |
| `prefs.json` | fixados, rastreadas, notas e preferências de tela |
| `covers/` | capas dos jogos em "Jogando agora" |

**Nunca compartilhe `.env` nem `tokens.json`.** Quem tiver esses arquivos pode usar seu acesso. Os dois já estão no
`.gitignore`.

## Privacidade

Não há telemetria, conta própria nem servidor do Platify. O programa acessa apenas os servidores da Steam, da GOG e
da Epic (APIs e imagens de capa). Os links de guia abrem no seu navegador: a comunidade Steam ou uma busca no
DuckDuckGo com o nome do jogo e da conquista.

## Aviso

- **GOG e Epic usam APIs não oficiais**, com as credenciais públicas dos launchers das lojas (como fazem o Heroic e o
  Legendary). Elas podem mudar, parar de funcionar ou ser bloqueadas, e esse uso pode contrariar os termos das
  lojas. Use por sua conta e risco.
- O Platify não é afiliado, patrocinado nem endossado pela Valve, pela GOG ou pela Epic Games. Nomes e marcas
  pertencem aos seus donos.

## Terminal

```sh
cargo run --release --bin platify -- sync          # Steam e as lojas com login
cargo run --release --bin platify -- sync gog      # só uma loja: steam, gog ou epic
cargo run --release --bin platify -- list
cargo run --release --bin platify -- show steam 620   # troque 620 por um id mostrado em list
```

A interface conversa com o Rust pelos comandos descritos em [`dev/API.md`](dev/API.md).

## Licença

[MIT](LICENSE).
