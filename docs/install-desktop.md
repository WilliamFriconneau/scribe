# Installing on macOS or Windows

Ready-to-use programs are published: no Git or Rust to install.
On the [releases page](https://github.com/WilliamFriconneau/scribe/releases/latest),
take the archive for your system:

| System | Archive |
|---|---|
| Apple silicon Mac | `scribe-<version>-aarch64-macos.tar.gz` |
| 64-bit Windows | `scribe-<version>-x86_64-windows.zip` |

The `.sha256` file with the same name lets you check the download. The main
command is `scribe`; `arcula`, also in the archive, is the same program
(old name). Intel Macs and Windows on ARM do not have a
ready-to-use program for now.

> These two paths have not been replayed end to end on a fresh machine:
> only the Linux path has been. If a step does not work, report it.

## macOS

### 1. Install

In Terminal, from the downloads folder:

```sh
tar -xzf scribe-<version>-aarch64-macos.tar.gz
mkdir -p ~/Applications/Scribe
cp scribe-<version>-aarch64-macos/scribe ~/Applications/Scribe/
cd ~/Applications/Scribe
xattr -d com.apple.quarantine ./scribe   # if macOS refuses to open the program
./scribe init
./scribe serve
```

Open <http://127.0.0.1:8791> and create the first account. As long as the
Terminal window stays open, Scribe answers. `Ctrl-C` stops it.

### 2. Make it start with the Mac

First stop the program (`Ctrl-C`), then:

```sh
mkdir -p ~/Library/LaunchAgents
~/Applications/Scribe/scribe service print > ~/Library/LaunchAgents/dev.arcula.server.plist
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.arcula.server.plist
curl http://127.0.0.1:8791/healthz
```

Scribe then starts when you log in. After a restart, log in
for memory to answer.

### 3. Prevent sleep

In System Settings, Battery or Energy section, prevent automatic sleep
on power adapter. A sleeping Mac no longer answers.

### Updating

```sh
launchctl bootout gui/$(id -u)/dev.arcula.server
cp <new archive folder>/scribe ~/Applications/Scribe/
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/dev.arcula.server.plist
```

### Backing up, uninstalling

Memory is in `~/Library/Application Support/Arcula`. To back it up,
stop the service (`bootout`), copy the whole folder, then start it again. To
restore, put the folder back in place, service stopped.

Uninstall: `bootout`, then delete
`~/Library/LaunchAgents/dev.arcula.server.plist` and `~/Applications/Scribe`.
The memory folder only goes away if you delete it yourself.

## Windows (PowerShell)

### 1. Install

Unzip the archive, place `scribe.exe` in a fixed folder, for example
`%LOCALAPPDATA%\Scribe`, open PowerShell in that folder, then:

```powershell
.\scribe.exe init
.\scribe.exe serve
```

If Windows shows a warning, choose "Informations complémentaires" ("More information")
then "Exécuter quand même" ("Run anyway"). Open <http://127.0.0.1:8791> and create the first
account. Closing the window stops Scribe.

### 2. Make it start with Windows

First stop the program (`Ctrl-C`). In PowerShell, from the same folder,
display the commands to paste:

```powershell
.\scribe.exe service print
```

They create a "Scribe" task launched when you log in.

### 3. Prevent sleep

Settings, System, Power: set sleep to "Jamais" ("Never") when
the PC is plugged in.

### Updating, backing up, uninstalling

Memory is in `%PROGRAMDATA%\Arcula`. Before any operation, stop
the task: `Stop-ScheduledTask -TaskName Scribe`.

- Update: replace `scribe.exe`, then `Start-ScheduledTask -TaskName Scribe`.
- Back up: copy the whole memory folder.
- Uninstall: `Unregister-ScheduledTask -TaskName Scribe`, then delete the
  program folder. Memory only goes away if you delete its folder.

## Next

[Local](local.md) · [Tailscale](tailscale.md) · [Domain name](domaine.md) ·
[Connecting an assistant](connect-assistant.md)
