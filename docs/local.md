# Connecting locally only

This is the default mode: the server only accepts connections from the
same machine (`127.0.0.1`).

- site: <http://127.0.0.1:8791> (the memory interface is under `/mem`; the pages
  that used to be at `/app`, `/account`, ... redirect there)
- MCP: `http://127.0.0.1:8791/mcp`

To reach the machine from another device on the same network, see
"Listening on the local network" in [install-linux.md](install-linux.md).

For another use: [Tailscale](tailscale.md) (your own devices) or
[a domain name](domaine.md) (online assistants).

Locally, the server publishes nothing. An assistant installed on this machine but
whose model runs at a provider still sends it what it reads:
see [Connecting an assistant](connect-assistant.md#what-leaves-your-machine).

## Bots workspace on one device (optional)

Only in a build with the `bots` feature, and off by default. With `ARCULA_BOTS=1`
the home page `/` is the bots workspace and signs in with the account session,
like the rest of the site. To use it on a single-user laptop without signing in
to the site, set a secret and pick the local mode:

```
ARCULA_BOTS=1 ARCULA_BOTS_AUTH=local \
ARCULA_BOTS_LOCAL_TOKEN=<24 or more random characters> \
ARCULA_BOTS_LOCAL_ACCOUNT=<account name> \
scribe serve --bind 127.0.0.1:8791
```

Then open `http://127.0.0.1:8791/#token=<the token>`. The page keeps the token for
the tab only and removes it from the address bar. The account name can be left out
when the instance has a single account.

The local mode refuses to start on a non-loopback `--bind` address and on a public
instance, answers only requests that come from the loopback interface with a
loopback `Host` header and no proxy header, and still checks `Origin`. Anyone who
can read the token, or run a process on the device, has the access of that
account: it protects against other devices and other web pages, not against other
users of the same machine. The API contract is in
[bots-api-draft.md](bots-api-draft.md).
