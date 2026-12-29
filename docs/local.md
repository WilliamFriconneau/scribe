# Connecting locally only

This is the default mode: the server only accepts connections from the
same machine (`127.0.0.1`).

- site: <http://127.0.0.1:8791>
- MCP: `http://127.0.0.1:8791/mcp`

To reach the machine from another device on the same network, see
"Listening on the local network" in [install-linux.md](install-linux.md).

For another use: [Tailscale](tailscale.md) (your own devices) or
[a domain name](domaine.md) (online assistants).

Locally, the server publishes nothing. An assistant installed on this machine but
whose model runs at a provider still sends it what it reads:
see [Connecting an assistant](connect-assistant.md#what-leaves-your-machine).
