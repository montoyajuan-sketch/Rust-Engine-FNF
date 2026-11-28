# Rust Engine FNF - Online Runtime

This folder contains the local Node.js bridge used by the player-hosted Online mode.

## How it works

- The host starts a local Colyseus server on port 2567.
- The host exposes that server through their own Cloudflare named tunnel.
- The invitation uses the format ROOM_ID;wss://hostname.
- Remote hosts must use `wss://` (TLS). `ws://` is accepted only for localhost during development.
- The second player connects directly to the host. There is no central game server or public room directory.
- Mod, stage, and skin offers are queued until the guest explicitly accepts them. Nothing is downloaded automatically.
- Leaving the room shuts down the local bridge and tunnel process.

The host must keep the game and internet connection active during the match.

## Install dependencies

Install Node.js (LTS) and npm, then run:

~~~powershell
npm ci --omit=dev
~~~

The game looks for a bundled node.exe beside bridge.js; if it is absent, it falls back to node from PATH.

Install Cloudflare Tunnel (cloudflared) separately, or place a portable cloudflared.exe in this folder. The game can also use the executable path configured in Online Options.

## Configure a named tunnel

1. Copy cloudflared.example.yml to cloudflared.yml.
2. Replace the tunnel UUID, credentials path, and hostname with your own values.
3. Keep the credentials JSON outside the repository. Never commit it or your local cloudflared.yml.
4. Set the Cloudflare config path in Online Options if the file is not at the default location.

The example file contains placeholders only.

## Tests

Run the local two-client integration test:

~~~powershell
node .\selftest.js
~~~

Run the named-tunnel integration test after configuring your own tunnel. Set the following values in PowerShell first:

~~~powershell
$env:FNF_TUNNEL_TEST_HOSTNAME = "game.example.com"
$env:FNF_TUNNEL_TEST_TUNNEL_NAME = "YOUR_TUNNEL_UUID_OR_NAME"
$env:FNF_TUNNEL_TEST_CLOUDFLARED_CONFIG = (Join-Path $PWD "cloudflared.yml")
# Optional when cloudflared is not on PATH:
$env:FNF_TUNNEL_TEST_CLOUDFLARED_PATH = "C:\path\to\cloudflared.exe"
# Optional workaround for a stale DNS cache:
$env:FNF_TUNNEL_TEST_DNS_IPV4 = "203.0.113.10,203.0.113.11"
node .\tunnel-selftest.js
~~~

Use the real values for your own tunnel; the example hostname and IP addresses are documentation placeholders.

Other checks are available through the scripts declared in package.json.
