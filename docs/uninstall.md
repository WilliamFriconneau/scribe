# Uninstalling

On Linux. For macOS and Windows, see [the guide](install-desktop.md).
First make a [backup](backup.md).

```sh
sudo systemctl disable --now arcula
sudo rm /etc/systemd/system/arcula.service
sudo rm -rf /etc/systemd/system/arcula.service.d
sudo systemctl daemon-reload
sudo rm /usr/local/bin/scribe /usr/local/bin/arcula
```

Memory remains in `/var/lib/arcula`: reinstalling Scribe finds it again. To
erase it for good, with the system user:

```sh
sudo rm -rf /var/lib/arcula
sudo userdel arcula
```

If you published Scribe, also remove access: `sudo tailscale serve reset`, or
port forwarding, the proxy and the DNS record.
