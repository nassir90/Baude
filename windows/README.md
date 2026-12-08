# Baude on Windows

Baude is written against Linux and macOS (Unix sockets, `fcntl`, ptys, WebKitGTK, VTE), so on Windows it runs in
WSL: `install.ps1` makes a WSL distro of its own for it and puts Baude, Record, Emission and Multiplex in the Start
Menu. WSLg draws their windows on the Windows desktop, each with a taskbar button, as any app's.

You need Windows 11 (or Windows 10 with WSL from the Microsoft Store), with WSL 2.4.4 or later (`wsl --update`).

```powershell
powershell -ExecutionPolicy Bypass -File windows\install.ps1
wsl -d Baude -- claude        # sign claude in, once
```

It can be run again: what's done is skipped or written again. `uninstall.ps1` takes the shortcuts away, and with
`-RemoveDistro` the distro, its chats and its settings too.

## What it makes

- A distro named `Baude` (Ubuntu 26.04, under `%LOCALAPPDATA%\BaudeWSL`), with GTK 4, libadwaita, WebKitGTK and
  VTE, the Linux `claude`, and a checkout of Baude in `~/Baude` copied from this one, which updates itself from
  GitHub. About 2 GB.
- Start Menu → Baude: a shortcut for each app, with its logo. Each runs `wslg.exe`, so there's no console window.
- Explorer: right-click a folder, or inside one → Open in Baude (`-NoContextMenu` leaves it out).

## Windows and Linux, joined

| Windows | In the distro |
|---|---|
| The folder Baude's started from (`C:\src\app`) | the chat's folder (`/mnt/c/src/app`) |
| Desktop, Documents, Downloads, Pictures | `~/Desktop`, `~/Documents`, `~/Downloads`, `~/Pictures`; the profile is `~/Windows` |
| Each drive | in the file chooser's sidebar |
| The default browser and apps | what Baude opens (a link, a file, a folder) is opened by them: `files/baude-winopen` |
| Toasts | the apps' notifications, under Baude's name: `files/baude-notifyd` |

## What isn't done

- Baude says paths as Linux has them (`/mnt/c/Users/you`), not as Windows does.
- Clicking a toast doesn't bring Baude's window forward.
- It's drawn without the GPU (Mesa's D3D12 driver isn't installed).
- A folder on a Windows drive is slower than one in the distro: large repositories are better cloned in `~`.
- `claude` in the distro is its own: it doesn't share Windows' sign-in or chats.
