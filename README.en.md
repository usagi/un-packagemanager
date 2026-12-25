# UNPackageManager

[日本語](README.md) · English

![UNPackageManager — Your version, in your folder.](docs/1.0.0/cover-en.png)

UNPackageManager (UNPM) installs supported U.N. apps and lets you switch between versions. If you keep several copies of an app in different folders, you can choose which copy to update.

New users can start with the [User Manual (3-step quick start, screenshots, FAQ)](docs/manual.en.md) ([日本語](docs/manual.ja.md)).

## Download

Under **Assets** on [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest), choose the file for your system.

| System | Download (replace VERSION with the release number) | First step |
| --- | --- | --- |
| Windows x64 | `un-packagemanager-VERSION-windows-x86_64.zip` | Extract the ZIP and open `un-packagemanager.exe` |
| GNU/Linux x86_64 | `un-packagemanager-VERSION-linux-x86_64.tar.gz` | Extract the archive and run `./un-packagemanager --version` in the extracted folder |

UNPM discovers catalog entries published in each product’s repository. A listed product may have no download that matches your selection. You can discover new products without reinstalling UNPM.

### Add a translation

Save one UTF-8 TOML file per language in the following directory and restart UNPM.

- Windows uses `%LOCALAPPDATA%\UNPackageManager\languages`.
- GNU/Linux uses `$XDG_CONFIG_HOME/UNPackageManager/languages` or `~/.config/UNPackageManager/languages` if unset.

For example, save this as `fr-FR.toml` and select `fr-FR` with the language button.

```toml
nav.library = "Mes applis"
library.count = "Dossiers %{n}"
service.start = "Démarrer"
```

See the [keys and built-in translations](apps/windows/messages.rs). Keep variable names such as `%{n}` intact. Use `ja-JP.toml` or `en-US.toml` to override built-in translations. Additional languages use English for missing entries. An unknown key or mismatched variable invalidates the entire file. If a dictionary becomes unreadable, UNPM retains your preference and restores it on startup once the dictionary is available again. Provide fonts for your language. Command names, machine-readable output and some technical diagnostics remain unchanged.

## Display language

Use the language button in the Windows or GNU/Linux interface to switch between **System**, **日本語** (Japanese) and **English**. The default, **System**, uses Japanese if your system language is Japanese and English otherwise. If no Japanese font is available, the interface opens in English and the button skips Japanese. UNPM saves the preference per user and shares it across standalone and bundled copies.

## Windows

| Product catalog | Library |
| --- | --- |
| [![Checking the stable release of UNPM](docs/1.0.0/catalog-en.png)](docs/1.0.0/catalog-en.png) | [![Live selected from three installations](docs/1.0.0/library-en.png)](docs/1.0.0/library-en.png) |

The example shows three copies of one app. Live is for streaming, Studio for production and Portable for travel. Select a star to choose the copy you want to launch or update. Click either screenshot to enlarge it.

Extract the ZIP to a writable folder. Keep `UNPM-NOTICES.md` next to the executable.

- **Install an app.** Choose a product and version in the catalog, then select the parent folder for the installation. UNPM offers stable versions by default. Select **Include previews** to see prereleases.
- **Manage an existing copy.** Register a supported portable installation in the library. Removing its registration leaves the app files in place.
- **Update a bundled app.** Open `un-packagemanager.exe` inside the app folder to check for updates to that copy. The standalone and bundled versions share a library for the current Windows user.

You need an internet connection to fetch the initial catalog, check for releases and download packages. Select **Refresh catalog** to discover new products. The standalone app also refreshes the catalog on launch if the last fetch was at least 24 hours ago.

### Migrate from UNVET 2.1.0

If the catalog offers a compatible U.N. Virtual Eye Tracker (UNVET) release, you can migrate in place.

1. Close any game connected to UNVET, then close UNVET.
2. Open standalone UNPM from a folder outside UNVET.
3. In **Library**, choose **Add folder…**. Select the folder containing `unvet-desktop.exe`.
4. Check the version and folder, then select **Back up and migrate**.

UNPM installs the native version in the same folder only if all ten files from the 2.1.0 distribution match. It backs up those files in `.unpm-backup-2.1.0` and leaves settings and additional data in place. Avoid extracting a new package over the existing installation. If migration fails, UNPM attempts to restore the old files. You cannot switch back to 2.1.0 from the management screen.

You can return to earlier releases that support UNPM. Switching versions leaves app settings unchanged. Older releases may be unable to read settings saved by newer ones.

### Update UNPM

On Windows, select UNPackageManager in the standalone catalog. If a newer version is available, choose the option to update and restart. Opening a bundled copy still takes you to the original app. Each product keeps its bundled executable.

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

Reconnect any external drive at its original location. Launch a recovery-capable UNPM again as the same Windows user. If the bundled executable is missing, use the standalone app. Recovery also covers migrations interrupted before library registration.

For operations started with recovery support, UNPM verifies the old files if interrupted before the commit and the new files if interrupted afterward. You can retry if recovery itself stops. If recovery is pending, avoid launching the app, extracting over it or deleting files. Keep the entire installation folder and the records under `%LOCALAPPDATA%\UNPackageManager\recovery-v2`. Recovery depends on those records and the files themselves.

## GNU/Linux

Use the command line to search the catalog and install a specific version. After setting up UN-AgentLink, use the service interface to check its status, stop it, switch to a downloaded version and resume accepting requests.

```sh
PM_VERSION=1.0.0  # Example release
tar -xzf "un-packagemanager-${PM_VERSION}-linux-x86_64.tar.gz"
cd "un-packagemanager-${PM_VERSION}-linux-x86_64"
./un-packagemanager --version
./un-packagemanager catalog-discover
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
- Send `update VERSION` without a leading `v`. UNPM checks the size, SHA-256 and package contents before pausing intake. It defers switching if requests are pending or their outcomes are uncertain. A normal switch leaves the service in `draining`. Reconcile existing requests before sending `resume` explicitly.
- `stop` acts only on the child this supervisor started. It pauses intake, checks for outstanding requests, freezes the service and sends Ctrl+C to its dedicated console. It verifies a clean exit and exclusive access to the ledger. Send `quit` after shutdown to exit the supervisor.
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
