# Connecting with Tailscale

Tailscale creates a private network between your devices. No port is opened
on the Internet: only your devices see the machine.

## Steps

1. Install [Tailscale](https://tailscale.com/download) on the computer
   hosting Scribe and on your phone or other computer, with the same
   account.
2. Create your Scribe account locally (<http://127.0.0.1:8791>).
3. In the Tailscale admin console, enable MagicDNS and HTTPS
   certificates.
4. On the Scribe computer, publish it on your private network:

```sh
sudo tailscale serve --bg 8791
tailscale serve status
```

Tailscale shows an HTTPS address ending in `ts.net`. That is the one
you open from other devices. The setting is kept after a restart.
Scribe listens only on its own machine: `http://machine-name:8791` does not
answer from another device, which is normal.

## Telling Scribe its address

On Linux, with the service from the installation script:

```sh
sudo systemctl edit arcula.service
# add:
# [Service]
# Environment=ARCULA_PUBLIC_URL=<displayed address>
# Environment=ARCULA_PUBLIC=true
sudo systemctl restart arcula
```

On macOS or Windows, or when starting by hand, set these two environment
variables before `scribe serve`.

## Address to paste into the MCP client

```
<displayed address>/mcp
```

Only your Tailscale devices reach this address: Claude Code, Codex,
VS Code and the other tools installed on those devices work. Online
assistants (Claude, ChatGPT, Gemini, Mistral), which call from
their own servers, cannot reach it: for them, a public address is needed, see
[With a domain name](domaine.md).

## Funnel, and why it is discouraged by default

`tailscale funnel` makes the service visible from the Internet. This is not the
same mode: anyone knowing the address can reach the sign-in
page. For a memory server, keep `serve` (private network) and
enable `funnel` only if you know why.
