# UNPackageManager User Manual

[日本語](manual.ja.md) · English

UNPackageManager (UNPM) installs supported U.N. apps and manages versions and updates for each installation folder.

## Quick Start (3 Steps)

1. **Download and launch**  
   Download the archive for your OS from **Assets** on [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest) and extract it to a writable folder. Keep `UNPM-NOTICES.md` (and `RUST-COPYRIGHT.html` on GNU/Linux) next to the executable.
   - Windows x64: extract `un-packagemanager-VERSION-windows-x86_64.zip` and run `un-packagemanager.exe`
   - GNU/Linux x86_64: extract `un-packagemanager-VERSION-linux-x86_64.tar.gz` and run `./un-packagemanager --version` (or `./un-packagemanager` in a desktop session)
2. **Install a product or register an existing folder**  
   Open **Catalog**, pick a product, confirm the destination folder and post-install options, and select **Install** (stable versions are selected by default; enable **Include previews** only when needed). To manage an existing supported portable copy, open **Library** → **Add folder…**.
3. **Update or switch versions**  
   Select an installation in **Library**, open **Versions** → **Review update**, check the confirmation box, and apply. You can also select **↑ Update…** from the bundled update notification popup to update just that copy.

## Key Screens

Click any screenshot to enlarge it.

| Product catalog | Library |
| --- | --- |
| [![Product catalog screen](manual/catalog-en.png)](manual/catalog-en.png) | [![Library screen](1.0.0/library-en.png)](1.0.0/library-en.png) |
| Browse listed products, switch between stable and preview channels, install the local launcher, and update UNPM itself. | Manage multiple copies of an app (such as Live, Studio, and Portable) and launch, update, or remove each copy independently. |

**Update notification popup (when a bundled app has an update)**

[![Update notification popup](manual/notify-popup-en.png)](manual/notify-popup-en.png)

Review the release summary, choose **↑ Update…** to open the update screen, or choose **Copy details**. Select **Later** (or click outside when opened in popup mode) to dismiss it.

## FAQ

**Q1. Does removing an app from the Library delete the app or its settings?**  
No. By default, UNPM only removes the Library entry and leaves the app files and settings untouched. To clean up or remove files, explicitly check **Remove UNPM-managed shortcuts & PATH entries** or **Move installation folder to Recycle Bin** on the removal screen. If the Recycle Bin is unavailable or full, UNPM stops safely without permanently deleting anything.

**Q2. What if an update or migration is interrupted?**  
Do not launch the app or extract files over the folder. Reopen UNPM as the same user (use the standalone copy if the bundled executable is missing). UNPM checks the files against the previous version before commit or the new version after commit and attempts recovery. If recovery stays pending, keep the entire app folder and `%LOCALAPPDATA%\UNPackageManager\recovery-v2` intact.

**Q3. Can I keep multiple copies of one app or update UNPM itself?**  
Yes. You can place separate copies for streaming, production, or travel and track different versions or channels per folder—each update touches only the selected copy. To update UNPM itself, select **UNPackageManager** in standalone **Catalog** and choose **Update and restart** (or run `self-update`). Bundled executables inside app folders remain intact and pick up the updated shared manager on next launch.

---

## Detailed Reference

<details>
<summary>Post-install actions, first-run actions, and removal options</summary>

- **Post-install actions (declared in the catalog)**: Items such as creating a desktop or Start menu shortcut, adding the command to `PATH`, opening the manual in a browser, or launching after install appear on the confirmation screen labeled **Auto** or **Optional**. Review them before confirming installation.
- **Optional first-run actions (default OFF)**: Verified scripts or setup actions bundled inside a release never run automatically. You review the target, arguments, timeout, and script preview and must check consent before running them. Any action interrupted with an unknown outcome shows a warning to prevent blind retries.
- **Removal options**: Independently toggle **Remove from UNPM library**, **Remove UNPM-managed shortcuts & PATH entries**, and **Move installation folder to Recycle Bin**. Cleanup only removes side effects recorded by UNPM.

</details>

<details>
<summary>Updating UNPM and installing the local launcher</summary>

On Windows, choose **Install UNPM locally** under `UNPackageManager` in **Catalog**, or use the commands below. Run self-update and `self-*` commands as a standard (non-elevated) user.

| Command | Effect |
| --- | --- |
| `self-install [--register-uri] [--shortcut]` | Install the fixed local launcher (`--shortcut` on Windows, `--desktop-entry` on GNU/Linux). |
| `self-install-status` | Check the local launcher status and integrity. |
| `self-uninstall` | Remove the local launcher and registered shortcut / URI handler. |
| `self-check` | Check for a newer stable UNPM release. |
| `self-update` | Download, activate, and restart into the latest stable release. |
| `self-share` | (Windows, run inside a verified app folder) Save a newer bundled stable UNPM for shared use. |
| `self-stage VERSION ARCHIVE SHA256` | Save an official archive offline using an independently verified SHA-256 digest. |
| `self-activate` | Switch to a newer saved stable release. |
| `self-recover` | Inspect shared runtime records and recover if needed. |
| `self-reset` | Clear the active shared version so each executable runs its own version (saved files remain). |

</details>

<details>
<summary>GNU/Linux usage and CLI reference</summary>

The GNU/Linux build (glibc 2.39+ / `libgcc_s.so.1`) supports both X11/Wayland GUI management and CLI workflows. See the [GNU/Linux guide](../apps/linux/README.md) for systemd service supervision and distributed catalog setup.

**Shared notification, launch, and first-run commands**

| Command | Effect |
| --- | --- |
| `--notify-if-available` | Show the update notification popup only when an update is available and due. |
| `--notify-popup` | Show the update notification in popup mode (dismisses on focus loss). |
| `--review-update` | Open the update review screen from a Windows bundled copy (optionally `--origin-pid <pid> --origin-created <filetime>`). On GNU/Linux, pass `--review-update <id>`. |
| `--open-uri <URI>` | Open a validated `unpm://` URI in **Catalog** (forwards to an existing instance if running). |
| `first-run-status <id>` | Show recorded first-run action states for placement `<id>`. |
| `first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]` | Print action details/SHA-256 and execute only when matching `--confirm-sha256` is supplied. |

**Additional GNU/Linux commands**

- Desktop library: `install ID [ROOT]`, `library`, `register ROOT`, `forget ID`, `uninstall ID [--cleanup] [--trash]`, `cleanup ID`, `check-updates`, `update ID [VERSION]`, `launch ID`
- Distributed catalog: `catalog-discover`, `catalog-check`, `catalog-build`, `catalog-stage`, `catalog-fetch`
- Service supervision (UN-AgentLink / systemd): `gui|tui ROOT STATE ACTOR OPERATOR`, `agent-unit`, `agent-unit-name`, `agent-start`, `agent-stop`, `agent-update`, `agent-recover`, `agent-resume`

</details>

<details>
<summary>Display language and custom translations</summary>

Use the language button in the UI to switch between **System**, **日本語**, and **English**. **System** follows your OS display language (Japanese if Japanese, English otherwise). If no Japanese font is available, the UI opens in English.

To add or override translations, place UTF-8 TOML files in the following folder and restart UNPM:

- Windows: `%LOCALAPPDATA%\UNPackageManager\languages`
- GNU/Linux: `$XDG_CONFIG_HOME/UNPackageManager/languages` (defaults to `~/.config/UNPackageManager/languages`)

Keep keys and placeholders (such as `%{n}`) identical to the [built-in dictionary (messages.rs)](../apps/windows/messages.rs). Use `ja-JP.toml` / `en-US.toml` to override built-in languages, or a BCP 47 tag such as `fr-FR.toml` to add a language.

</details>

<details>
<summary>UN-AgentLink supervision, UNVET 2.1.0 migration, and references</summary>

- **UN-AgentLink supervision (Windows)**: Run standalone UNPM with `--agent-gui ROOT STATE ACTOR OPERATOR` (GUI) or `--supervise ROOT STATE ACTOR OPERATOR` (control pipe). See [README.en.md](../README.en.md) for details.
- **Migrate from UNVET 2.1.0**: Close UNVET and any connected game, then open standalone UNPM → **Library** → **Add folder…**, select the folder containing `unvet-desktop.exe`, and choose **Back up and migrate** (verifies all 10 files and backs up 2.1.0 to `.unpm-backup-2.1.0`).
- **Related documentation**: [README](../README.en.md) · [GNU/Linux guide](../apps/linux/README.md) · [Release and verification guide](../RELEASE.md) · [Distributed catalog](../CATALOG.md) · [Versioning policy](../VERSIONING.md)

</details>
