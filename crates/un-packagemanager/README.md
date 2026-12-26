# un-packagemanager

English · [日本語](#日本語)

Connect desktop apps to [UNPackageManager (UNPM)](https://github.com/usagi/un-packagemanager). On Windows, the library looks for the bundled manager beside the running executable so multiple copies of the same app can update independently. On GNU/Linux, it supports both bundled schema 2 and 3 manifests and `unpm-linux-local-1` placements backed by a verified per-user UNPM launcher under `$XDG_DATA_HOME/un-packagemanager` (falling back to `~/.local/share/un-packagemanager`, never searching `PATH`).

## Add an update command

```toml
[dependencies]
un-packagemanager = "2.2.0"
```

Replace `sample-app` with the product ID in your package manifest. Call `bundled(PRODUCT, false)` to decide whether to show the command, `bundled(PRODUCT, true)` when the user chooses it, and optionally `notify_update(PRODUCT)` once at startup so UNPM checks for updates silently and opens its unified update dialog only when a newer release exists.

```rust
use std::io;
use un_packagemanager::{bundled, notify_update};

const PRODUCT: &str = "sample-app";

fn can_show_updates() -> io::Result<bool> {
    bundled(PRODUCT, false)
}

fn open_updates() -> io::Result<bool> {
    bundled(PRODUCT, true)
}

fn check_updates_at_startup() -> io::Result<bool> {
    notify_update(PRODUCT)
}
```

| Result | What to do |
| --- | --- |
| `Ok(false)` | Hide the command. The manager, manifest, or verified launcher is missing. |
| `Ok(true)` | The probe found a matching manifest, or the launch started the child process. An update may still be declined. |
| `Err(error)` | Report the error. Invalid metadata, untrusted permissions, a failed integrity check, or a launch failure needs attention. |

The probe makes no network requests and does not register the app. Launching (`bundled(PRODUCT, true)` or `notify_update(PRODUCT)`) hashes the manager binary and checks ownership/permissions (on GNU/Linux: regular file, owned by effective UID, not group/world writable, executable) against the manifest or per-user runtime/launcher record (`runtime-v1/active`, then `launcher.json`). `notify_update` never blocks on the network and stays silent (no window, no error dialog) when up to date, offline, set to manual channel, or within the 24-hour per-version cooldown.

## Let UNPM close the app for an update

An app that stays in the corner of the taskbar cannot be updated until it really ends. Call `on_close_request` once at startup (since 2.3.0). UNPM then shows "Close and update", and the app hears about it even without a visible window.

```rust,ignore
let proxy = event_loop.create_proxy();
un_packagemanager::on_close_request(move || {
    let _ = proxy.send_event(AppEvent::Quit); // the same path as your own Quit command
})?;
```

- Quit for real, including helper processes. UNPM waits up to 15 seconds for the files to be free, then updates and starts the app again. It never ends the app by force.
- If you ask about unsaved work first, or cannot quit now, call `decline_close()` when the question appears. The update continues once the app ends.
- Without this call, UNPM can only close an app that has exactly one visible window.

Keep the app running until asked to close. Save changes and release resources before exiting. UNPM handles update notification, confirmation and restart. Use [unpm-build](https://crates.io/crates/unpm-build) to package the app with the [separately distributed manager](https://github.com/usagi/un-packagemanager/releases/latest).

## 日本語

デスクトップアプリから UNPackageManager（UNPM）を呼び出すライブラリです。Windows では同じフォルダーの同梱 UNPM を探し、複数の配置を独立して更新できます。GNU/Linux ではスキーマ 2・3 の同梱形式に加え、`unpm-linux-local-1` 配置を `$XDG_DATA_HOME/un-packagemanager`（既定 `~/.local/share/un-packagemanager`）配下の検証済みランチャー（`runtime-v1/active`、なければ `launcher.json`）経由で起動します（`PATH` は検索しません）。

上の例のように通常の依存関係に追加し、`sample-app` を配布物の製品 ID に置き換えます。

- 更新メニューの表示判定には `can_show_updates()` を使います。通信や配置の登録は行いません。
- 利用者がメニューを選んだら `open_updates()` を呼びます。起動時に限り、管理情報やランチャー記録と UNPM 本体の SHA-256（GNU/Linux では実効 UID 所有・他者書込不可・実行権限も）を照合します。
- 起動時に一度 `check_updates_at_startup()`（`notify_update`）を呼ぶと、アプリ側で通知 UI を実装せずに UNPM が非同期で更新を確認します。最新版・手動チャネル・オフライン・24 時間以内の通知済み版ではウィンドウやエラーを出さずに終了し、新版があるときだけ UNPM の統一された更新確認画面を開きます。
- UNPM・`un-package.json`・検証済みランチャーがなければ `Ok(false)` を返します。この場合はメニューを非表示にします。管理情報の不備や権限・照合・起動の失敗は `Err` として利用者に伝えてください。

起動時の `Ok(true)` は子プロセスの起動成功を示します。更新の通知・確認・再起動は UNPM が担当します。アプリは終了要求を待ち、変更を保存してリソースを解放し、終了してください。

### 更新のためにアプリを閉じられるようにする

タスクバーの隅に残るアプリは、本当に終わるまで更新できません。起動時に一度 `on_close_request` を呼んでおくと（2.3.0 以降）、UNPM の「閉じて更新」が、窓が見えていない時にも届きます。

- 渡した関数は専用のスレッドで呼ばれます。イベントループへ伝えるだけにし、× ではなく、アプリ自身の「終了」と同じ道を通してください。子プロセスも終わらせます。
- UNPM は、ファイルが空くまで最大 15 秒待ち、更新して開き直します。強制終了はしません。
- 保存の確認を出す時や、いま終われない時は、その時点で `decline_close()` を呼びます。アプリが終われば、更新は続きます。
- 呼んでいないアプリは、見えている窓が 1 つだけの時に限り、UNPM から閉じられます。

配布には [UNPM 本体](https://github.com/usagi/un-packagemanager/releases/latest)を別途取得し、[unpm-build](https://crates.io/crates/unpm-build) で同梱します。
