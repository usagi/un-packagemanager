# UNPackageManager

[日本語](README.md) · English

![UNPackageManager — Your version, in your folder.](docs/1.0.0/cover-en.png)

UNPackageManager (UNPM) adds the apps of the U.N. series and updates them together when new versions arrive. You can also choose a version or return to an earlier one, and keep several copies of an app in separate folders.

New users can start with the [User Manual (3-step quick start, screenshots, FAQ)](docs/manual.en.md) ([日本語](docs/manual.ja.md)).

## Download

Under **Assets** on [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest), choose the file for your system.

| System | Download (replace VERSION with the release number) | First step |
| --- | --- | --- |
| Windows x64 | `un-packagemanager-VERSION-windows-x86_64.zip` | Extract the ZIP and open `un-packagemanager.exe` |
| GNU/Linux x86_64 | `un-packagemanager-VERSION-linux-x86_64.tar.gz` | Extract the archive and run `./un-packagemanager` |

**More apps** lists what each app’s repository has published. If an app has no version for your system yet, UNPM says so. New apps appear without reinstalling UNPM.

### Add a translation

Save one UTF-8 TOML file per language in the following directory and restart UNPM.

- Windows uses `%LOCALAPPDATA%\UNPackageManager\languages`.
- GNU/Linux uses `$XDG_CONFIG_HOME/UNPackageManager/languages` or `~/.config/UNPackageManager/languages` if unset.

For example, save this as `fr-FR.toml` and select `fr-FR` under **Language**.

```toml
home.nav_apps = "Applications"
home.update_all = "Tout mettre à jour (%{count})"
service.start = "Démarrer"
```

See the [keys and built-in translations](apps/windows/messages.rs). Keep variable names such as `%{count}` intact. Use `ja-JP.toml` or `en-US.toml` to override built-in translations. Additional languages use English for missing entries. An unknown key or mismatched variable invalidates the entire file. If a dictionary becomes unreadable, UNPM retains your preference and restores it on startup once the dictionary is available again. Provide fonts for your language. Command names, machine-readable output and some technical diagnostics remain unchanged.

## Display language

Use **Language** in **Settings** to switch between **Auto**, **日本語** (Japanese) and **English**. The default, **Auto**, uses Japanese if your system language is Japanese and English otherwise. If no Japanese font is available, the interface opens in English and the button skips Japanese. UNPM saves the preference per user and shares it across standalone and bundled copies.

## Use UNPM

| Apps | Versions |
| --- | --- |
| [![Three apps with new versions waiting](docs/manual/home-en.png)](docs/manual/home-en.png) | [![Choosing an earlier version from the list](docs/manual/versions-en.png)](docs/manual/versions-en.png) |

The apps and version numbers shown are examples. Select a picture to enlarge it. Windows and GNU/Linux use the same pages.

Extract UNPM to a writable folder. Keep `UNPM-NOTICES.md` next to the executable.

- **Get an app.** Choose it under **More apps** and confirm the folder. UNPM offers stable versions by default. Select **Previews too** to include prereleases. For an app marked **Preview only**, select **Get preview** and check the version and folder. Only this copy will receive future preview offers.
- **Update.** **Update all** updates what has arrived, one app after another. An app that fails stays on its previous version and the reason is shown. On Windows, **Close and update** closes an open app, updates it and opens it again. On GNU/Linux the new version is used after you open the app again.
- **Manage.** Unregister keeps your app and settings. Uninstall moves the entire app folder to the Recycle Bin or Trash. Supported apps also offer separate cache cleanup.
- **UNPM inside an app.** Open `un-packagemanager.exe` in the app folder for an update page about that app alone.

You need an internet connection to get and update apps. The standalone app shows the saved catalog first. On launch, it checks for new apps in the background if the last refresh was at least 10 minutes ago. Select **Check apps and catalog** to refresh immediately.

## More on Windows

### Migrate from UNVET 2.1.0

If the catalog offers a compatible U.N. Virtual Eye Tracker (UNVET) release, you can migrate in place.

1. Close any game connected to UNVET, then close UNVET.
2. Open standalone UNPM from a folder outside UNVET.
3. In **Settings**, select **Choose** next to **Add from a folder**. Pick the folder containing `unvet-desktop.exe`.
4. Check the version and folder, then select **Back up and migrate**.

UNPM installs the native version in the same folder only if all ten files from the 2.1.0 distribution match. It backs up those files in `.unpm-backup-2.1.0` and leaves settings and additional data in place. Avoid extracting a new package over the existing installation. If migration fails, UNPM attempts to restore the old files. You cannot switch back to 2.1.0 from the management screen.

You can return to earlier releases that support UNPM. Switching versions leaves app settings unchanged. Older releases may be unable to read settings saved by newer ones.

### Update UNPM

If **Settings** shows a newer version of UNPM, select **Update and restart**. Each app keeps its bundled executable.

When a Windows product downloaded and verified from GitHub includes a newer stable UNPM and its notices, UNPM saves them for shared use. To share a newer version bundled with another trusted app, run `un-packagemanager.exe self-share` in that app's folder. UNPM checks all managed product files. Saving a version does not activate it.

Both systems support these commands.

| Command | Effect |
| --- | --- |
| `self-check` | Check for a newer stable release. |
| `self-update` | Download, activate and restart. |
| `self-activate` | Switch to a newer version already saved. |
| `self-stage VERSION ARCHIVE SHA256` | Save an official package offline. Verify its SHA-256 independently. UNPM trusts the hash you supply, so use only files from a known source. |

If the shared version fails, run `self-recover` from the original executable to check the records. Use `self-reset` to clear the active version and candidate. Each executable will then run its own version. Saved files remain on disk and running processes continue.

### Recover an interrupted update or migration

Reconnect any external drive at its original location. Launch a recovery-capable UNPM again as the same Windows user. If the bundled executable is missing, use the standalone app. Recovery also covers migrations interrupted before the app was listed.

For operations started with recovery support, UNPM verifies the old files if interrupted before the commit and the new files if interrupted afterward. You can retry if recovery itself stops. If recovery is pending, avoid launching the app, extracting over it or deleting files. Keep the entire installation folder and the records under `%LOCALAPPDATA%\UNPackageManager\recovery-v2`. Recovery depends on those records and the files themselves.

## More on GNU/Linux

Run `./un-packagemanager` without arguments to open the desktop window. It uses X11 or Wayland and fontconfig. The same can be done with commands such as `install ID`, `check-updates` and `update ID [VERSION]`. UN-AgentLink has its own service interface to check its status, stop it, switch to a downloaded version and resume accepting requests.

```sh
PM_VERSION=1.0.0  # Example release
tar -xzf "un-packagemanager-${PM_VERSION}-linux-x86_64.tar.gz"
cd "un-packagemanager-${PM_VERSION}-linux-x86_64"
./un-packagemanager
```

The binary requires glibc 2.39 or later and libgcc_s.so.1. Service management requires a systemd user session. See the [GNU/Linux guide](apps/linux/README.md) for setup and recovery.

## Supervise UN-AgentLink on Windows

Open the service interface with standalone UNPM.

```text
un-packagemanager.exe --agent-gui ROOT STATE ACTOR OPERATOR
```

Link the managed installation to its catalog entry first. Arguments are the same as for the supervisor pipe below. The interface lets you start, stop, update, recover and resume intake. Refresh the list to check again for available versions, including prereleases. Confirm that the child has stopped before closing the supervisor.

If you explicitly enable automatic startup, UNPM creates a shortcut in the current user's Startup folder for this installation and configuration. At the next sign-in the supervisor opens, verifies the installation and starts the child. If intake was paused, resume it manually. Remove the startup registration before moving the executable or installation. UNPM respects startup items disabled by the OS.

### Supervisor pipe

After linking the installation to its catalog entry, launch standalone UNPM from your controller outside the managed folder.

```text
un-packagemanager.exe --supervise ROOT STATE ACTOR OPERATOR
```

Use separate absolute paths for the installation (`ROOT`) and the directory containing the configuration and ledger (`STATE`). `ACTOR` and `OPERATOR` name the runtime and operator configuration files directly under `STATE`. Pipe standard input and output. Send one command per line to the same process. Check each JSON response for `ok` and either `state` or `error`.

- Send `start` to launch a dedicated child. Use `status` to check its PID, version and intake state.
- Send `update VERSION` without a leading `v`. UNPM checks the size, SHA-256 and package contents before pausing intake. With checkpoint support, delivered questions can remain unanswered. Resolve unfinished transfers, unread replies and uncertain outcomes first. After the switch, check the outstanding questions in `draining` and send `resume` explicitly. If verification fails, preserve the state directory and investigate before retrying.
- `stop` requests a clean shutdown through the supervised child's private pipe and checks exclusive access to the ledger. For older versions without checkpoints, UNPM requires a drained queue, freezes the service and sends Ctrl+C to its dedicated console. Send `quit` after shutdown.
- After an interrupted switch, make sure no child remains, launch the supervisor and send `recover` followed by `start`. See [package and installation checks](RELEASE.md).

The child may survive a disconnected control pipe. UNPM does not adopt an existing PID, force termination, retry requests automatically or register a Windows service.

## Integrate an app

| Rust package | Purpose |
| --- | --- |
| [un-packagemanager](https://crates.io/crates/un-packagemanager) | Open the bundled UNPM from a Windows app |
| [unpm-build](https://crates.io/crates/unpm-build) | Calculate the next version and build a Windows ZIP or GNU/Linux tar.gz |

The integration libraries do not include the GUI executable. See the [distributed catalog](CATALOG.md), [distribution and verification guide](RELEASE.md) and [versioning policy](VERSIONING.md).

## Build and test

Run these commands from the repository root with a stable Rust toolchain supporting the 2024 edition.

```sh
cargo test --locked --workspace
cargo test --locked -p unpm-build --all-features
```

Windows x64 requires the Rust MSVC toolchain, C++ build tools and the Windows SDK. Set `RC` to specify the resource compiler location.

```powershell
cargo build --release --locked --manifest-path apps/windows/Cargo.toml --bin un-packagemanager
cargo test --locked --manifest-path apps/windows/Cargo.toml --all-targets
```

GNU/Linux x86_64 uses a separate workspace.

```sh
cargo build --release --locked --manifest-path apps/linux/Cargo.toml
cargo test --locked --manifest-path apps/linux/Cargo.toml
```

## License

UNPM and its drawing code are available under the [MIT License](LICENSE). Each distribution includes third-party notices in `UNPM-NOTICES.md`. The GNU/Linux distribution also includes `RUST-COPYRIGHT.html` for the Rust standard library.

UNPM fetches product icons and screenshots according to each product's `unpm-catalog.toml`. See `credit` and `license` in the corresponding entry for attribution and terms of use.
