# With a domain name (without a Loculus account)

For online assistants, which must reach your server from the Internet,
over HTTPS. The examples use `scribe.example.com`: replace it with yours.

**Know this beforehand**: your sign-in page becomes visible on the Internet, and what
an online assistant reads from your memory is sent to its provider.

## Before you start

- **Create your account locally** (<http://127.0.0.1:8791>): creating the first
  account is refused through the public address.
- **Choose a password**, always locally: open
  <http://127.0.0.1:8791/login/key>, paste your access key, then Scribe asks you for
  the password. The online assistant's sign-in page needs it.
- **A domain name** bought from a registrar.
- **Your own public IP address.** Compare the "WAN" address shown by your router
  with the one shown by a "what is my IP address" site. If they differ, or if the router shows an address between `100.64` and `100.127`, your
  ISP shares the address: port forwarding will not work.
  Ask it for a non-shared IPv4 address, or use [Tailscale](tailscale.md).
- **An address that does not change**, or a dynamic DNS service that follows its
  changes.
- **A computer that does not sleep**, with always the same address on your
  network (static lease or "DHCP reservation" in the router).

## Steps

1. At your registrar, create an `A` DNS record (or `AAAA` for IPv6)
   `scribe.example.com` pointing to your public address.
2. In your router, forward TCP ports 80 and 443 to that computer.
3. Install a reverse proxy (a relay that handles HTTPS), for example Caddy:
   on Debian or Ubuntu, `sudo apt install caddy`. Replace the content of
   `/etc/caddy/Caddyfile` with:

   ```
   scribe.example.com {
       reverse_proxy 127.0.0.1:8791
   }
   ```

   then `sudo systemctl reload caddy`.

4. Give this address to Scribe. On Linux, with the service from the installation
   script:

   ```sh
   sudo systemctl edit arcula.service
   # add:
   # [Service]
   # Environment=ARCULA_PUBLIC_URL=https://scribe.example.com
   # Environment=ARCULA_PUBLIC=true
   sudo systemctl restart arcula
   ```

   On macOS or Windows, see [below](#macos-and-windows).

5. Check from another network (a phone without Wi-Fi):
   `https://scribe.example.com/healthz` must answer `"status":"ok"`.
6. The address to paste into the assistant:

   ```
   https://scribe.example.com/mcp
   ```

## macOS and Windows

The same two variables, kept from one start to the next.

macOS, with automatic startup from the [guide](install-desktop.md):

```sh
P=~/Library/LaunchAgents/dev.arcula.server.plist
plutil -insert EnvironmentVariables.ARCULA_PUBLIC_URL -string https://scribe.example.com "$P"
plutil -insert EnvironmentVariables.ARCULA_PUBLIC -string true "$P"
launchctl bootout gui/$(id -u)/dev.arcula.server
launchctl bootstrap gui/$(id -u) "$P"
```

Windows (PowerShell), then log out and back in:

```powershell
setx ARCULA_PUBLIC_URL https://scribe.example.com
setx ARCULA_PUBLIC true
```

`ARCULA_PUBLIC_URL` accepts several addresses separated by commas: the
first is used by default, the others are recognized from the requested address.
