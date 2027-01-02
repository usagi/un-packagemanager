# UNPackageManager User Manual

[日本語](manual.ja.md) · English

UNPackageManager (UNPM) adds the apps of the U.N. series and updates them together when new versions arrive. You can also return to an earlier version.

## Quick Start (3 Steps)

1. **Open UNPM**  
   Download the file for your system from **Assets** on [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest), extract it to a writable folder and open it.
   - Windows x64: extract `un-packagemanager-VERSION-windows-x86_64.zip` and open `un-packagemanager.exe`
   - GNU/Linux x86_64: extract `un-packagemanager-VERSION-linux-x86_64.tar.gz` and run `./un-packagemanager`
2. **Get an app**  
   To pick your first app, select a large icon in the center. You can also choose an app under **More apps** at the bottom. Select **Get** or **Get this app** on the right. Check the folder and confirm. For an app marked **Preview only**, select **Get preview** and check the version and folder. Only this copy will receive future preview offers. If a new app is missing, select **Check apps and catalog**.
3. **Update when something arrives**  
   The box opens when new versions arrive. Select the golden **Update all** button to update them one after another. You can keep using the current versions until then. Follow the progress under each icon. A check mark means the update finished. A red exclamation mark means the app needs your attention.

## Key Screens

Select a picture to enlarge it. The apps and version numbers shown are examples.

**Apps**

[![Three apps with new versions waiting](manual/home-en.png)](manual/home-en.png)

The center shows what has arrived. Choose an app at the bottom to see its changes and actions on the right. Select a picture of the app to see it large, and use the ← and → keys for the others. Click outside it or press Esc to close it. A small window shows fewer pictures, or none. The links under the name open the website (or GitHub) and the download page in your browser. Select **Update only this** to update a single app. For an app that is open, select **Close and update**: UNPM closes it, updates it and opens it again.

**Versions**

[![Choosing an earlier version from the list](manual/versions-en.png)](manual/versions-en.png)

Choose any listed version to update or return to it. Returning to an earlier version asks for a confirmation first. Under **Receives**, decide whether to get previews too, or to choose every version yourself.

**Notification**

[![A small window about a new version](manual/notify-en.png)](manual/notify-en.png)

Supported apps tell you about a new version in a small window. **See what is new** opens an update page for that app alone.

## FAQ

**Q1. Does removing an app delete it or its settings?**  
**Manage → Unregister** keeps your app and settings. **Uninstall** moves the entire app folder to the Recycle Bin or Trash, including anything saved inside. Settings outside the folder stay.

**Q2. What if an update fails or is interrupted?**  
An app that could not be updated still works in its previous version, and the reason is shown on the right. If your computer stopped during an update, do not open the app or extract files over it. Open UNPM again as the same user, and it completes either the previous or the new version. If Windows reports that recovery is pending, keep the app folder and `%LOCALAPPDATA%\UNPackageManager\recovery-v2`.

**Q3. Do my settings stay when I return to an earlier version?**  
UNPM does not change them. An earlier version may still be unable to read settings saved by a newer one, so back up important settings first. The newer version is then offered again. To stay on the earlier one, set **Receives** to **Choose myself** under **Versions**.

---

## Detailed Reference

<details>
<summary>Add apps from other places, or use several copies</summary>

- **Apps beside the others**: UNPM marks app folders in its own place that are not listed yet as **Found**. Select one and then **Add to your apps**. The files are checked first.
- **Apps extracted elsewhere (Windows)**: Open **Settings**, select **Choose** next to **Add from a folder** and pick the app folder. On GNU/Linux use `un-packagemanager register ROOT`.
- **Several copies**: Keep copies in separate folders, for example for streaming and production, and use a different version in each. The folder name tells them apart.
- An app that is not in the catalog can be found, but not added or updated.

</details>

<details>
<summary>Choices when adding, on first run and when removing</summary>

- **Also do this**: Some apps offer shortcuts, a command on `PATH` or opening the manual. Choose them before the app is added.
- **First-time setup**: A setup action inside a package never runs by itself. UNPM shows its target, arguments, time limit and contents, and runs it only after you tick the confirmation. An action whose earlier result is unknown is marked as such.
- **Manage** only cleans up shortcuts and commands recorded by UNPM. For eligible catalog installations, **Clear cache** permanently deletes recognized, rebuildable files. For new installations, this is checked when uninstalling the last registered copy. Once the updated catalog is available, older installations need no reinstall. For older or manually registered copies, select the checkbox to clear the cache during uninstall. Uncheck it if another unregistered copy uses the same cache. Cleanup is unavailable when multiple copies are registered, the app is running or verification fails.

</details>

<details>
<summary>Updating an app that is open</summary>

- **Windows**: Other apps are updated first. The update of an open app waits until the app closes.
  - **Close and update**: UNPM downloads the new version, closes the app, replaces it and opens it again. Streaming and sound stop in the meantime. UNPM never ends an app by force. If the app asks about unsaved work, answer in its window.
  - To close it yourself, use the × of its window. If UNPM says that it is still running, it stays in the corner of the taskbar: click the “∧” there, right-click the icon of the app and choose “Quit”. UNPM shows the same steps as a moving picture.
  - If only part of the app is running, select **Open**, then quit the app.
  - If another app, such as an AI app, uses a part of the app, UNPM shows its name. Quit that app and the update continues. Some parts can be updated without waiting. In that case, open the other app again later to use the new version.
  - If you opened the update from the app, save your work first. Choose **Later** to keep working.
  - **Updated but could not start** means the new version is installed. Check the error before reopening the app. If you see **Recovery required**, leave the app closed and reopen UNPM.
  - Select **Stop waiting** to leave the app on its current version.
- **GNU/Linux**: The new version is placed beside the current one, so the app can stay open. The new version is used after you open the app again.

</details>

<details>
<summary>Updating UNPM and adding it to the Start menu</summary>

**Settings** shows the version of UNPM and whether a newer one is available. Select **Update and restart** to install it. Select **Add** next to **Start menu** (**App menu** on GNU/Linux) to keep UNPM in one place and open it from there. Select **Turn on** next to **Open from websites** to let “Open in UNPM” on websites open UNPM, and **Turn off** to stop. Opening a link does not install anything by itself.

The same can be done with commands. Run them as your normal user, without administrator rights.

| Command | Effect |
| --- | --- |
| `self-install [--register-uri] [--shortcut]` | Keep UNPM in one fixed place (`--shortcut` on Windows, `--desktop-entry` on GNU/Linux). |
| `self-install-status` | Check the UNPM kept there. |
| `self-uninstall` | Remove it with its shortcut and URI handler. |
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
| `--review-update` | Open the update page of one app from its bundled copy on Windows (optionally `--origin-pid <pid> --origin-created <filetime>`). On GNU/Linux, pass `--review-update <id>`. |
| `--open-uri <URI>` | Select the app named by a `unpm://` URI (in the window that is already open, if any). |
| `first-run-status <id>` | Show recorded first-run action states for placement `<id>`. |
| `first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]` | Print action details/SHA-256 and execute only when matching `--confirm-sha256` is supplied. |

**Additional GNU/Linux commands**

- Desktop library: `install ID [ROOT]`, `library`, `register ROOT`, `forget ID`, `uninstall ID [--cleanup] [--trash]`, `cleanup ID`, `check-updates`, `update ID [VERSION]`, `launch ID`
- Distributed catalog: `catalog-discover`, `catalog-check`, `catalog-build`, `catalog-stage`, `catalog-fetch`
- Service supervision (UN-AgentLink / systemd): `gui|tui ROOT STATE ACTOR OPERATOR`, `agent-unit`, `agent-unit-name`, `agent-start`, `agent-stop`, `agent-update`, `agent-recover`, `agent-resume`

</details>

<details>
<summary>Display language and custom translations</summary>

Select the button next to **Language** in **Settings** to switch between **Auto**, **日本語** and **English**. **Auto** follows your OS display language (Japanese if Japanese, English otherwise). If no Japanese font is available, the UI opens in English.

To add or override translations, place UTF-8 TOML files in the following folder and restart UNPM:

- Windows: `%LOCALAPPDATA%\UNPackageManager\languages`
- GNU/Linux: `$XDG_CONFIG_HOME/UNPackageManager/languages` (defaults to `~/.config/UNPackageManager/languages`)

Keep keys and placeholders (such as `%{n}`) identical to the [built-in dictionary (messages.rs)](../apps/windows/messages.rs). Use `ja-JP.toml` / `en-US.toml` to override built-in languages, or a BCP 47 tag such as `fr-FR.toml` to add a language.

</details>

<details>
<summary>UN-AgentLink supervision, UNVET 2.1.0 migration, and references</summary>

- **UN-AgentLink supervision (Windows)**: Run standalone UNPM with `--agent-gui ROOT STATE ACTOR OPERATOR` (GUI) or `--supervise ROOT STATE ACTOR OPERATOR` (control pipe). See [README.en.md](../README.en.md) for details.
- **Questions awaiting a reply** (Windows and GNU/Linux). With checkpoint support on both versions, UNPM can carry delivered questions across a supervised update. After an interruption, keep the installation and state folders intact. Once the supervised process has stopped, use `recover` then `start` on Windows or `agent-recover` on Linux. Check the inbox before explicitly resuming intake with `resume` or `agent-resume`. If verification fails, keep intake paused and investigate. Do not resend the questions.
- **Migrate from UNVET 2.1.0**: Close UNVET and any connected game, then open a UNPM kept outside the UNVET folder → **Settings** → **Add from a folder**, select the folder containing `unvet-desktop.exe`, and choose **Back up and migrate** (requires a compatible release in the catalog; verifies all 10 files and backs up 2.1.0 to `.unpm-backup-2.1.0`).
- **Interrupted app update on GNU/Linux**. Close the app and run `un-packagemanager recover ROOT` using standalone UNPM. Replace ROOT with the absolute path of the installation folder containing `current`. The old version stays active before the switch and the new one stays active afterwards. If recovery fails, leave the markers and version folders intact and report the error. For supervised UN-AgentLink, use `agent-recover`.
- **Related documentation**: [README](../README.en.md) · [GNU/Linux guide](../apps/linux/README.md) · [Release and verification guide](../RELEASE.md) · [Distributed catalog](../CATALOG.md) · [Versioning policy](../VERSIONING.md)

</details>
