# un-packagemanager

English · [日本語](#日本語)

Open the copy of [UNPackageManager (UNPM)](https://github.com/usagi/un-packagemanager) bundled with a Windows app. The library looks beside the running executable, so two installations of the same app can update independently.

## Add an update command

```toml
[dependencies]
un-packagemanager = "2.0.0"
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
| `Ok(false)` | Hide the command. The manager or `un-package.json` is missing. |
| `Ok(true)` | The probe found a matching schema 2 manifest, or the launch started the child process. An update may still be declined. |
| `Err(error)` | Report the error. Invalid metadata, a failed integrity check or a launch failure needs attention. |

The probe makes no network requests and does not register the app. Launching (`bundled(PRODUCT, true)` or `notify_update(PRODUCT)`) hashes the manager and compares it with the local manifest. `notify_update` never blocks on the network and stays silent (no window, no error dialog) when up to date, offline, set to manual channel, or within the 24-hour per-version cooldown. This detects corruption but cannot authenticate the manifest itself.

Keep the app running until asked to close. Save changes and release resources before exiting. UNPM handles update notification, confirmation and restart. Use [unpm-build](https://crates.io/crates/unpm-build) to package the app with the [separately distributed manager](https://github.com/usagi/un-packagemanager/releases/latest).

## 日本語

Windows アプリと同じフォルダーにある UNPackageManager（UNPM）を開くライブラリです。同じアプリを複数の場所に置いても、起動中の配置を対象に更新できます。

上の例のように通常の依存関係に追加し、`sample-app` を配布物の製品 ID に置き換えます。

- 更新メニューの表示判定には `can_show_updates()` を使います。スキーマ 2 の管理情報と製品 ID を確認します。通信や配置の登録は行いません。
- 利用者がメニューを選んだら `open_updates()` を呼びます。起動時に限り、UNPM の SHA-256 を管理情報と照合します。破損は検出できますが、管理情報自体の真正性は保証できません。
- 起動時に一度 `check_updates_at_startup()`（`notify_update`）を呼ぶと、アプリ側で通知 UI を実装せずに UNPM が非同期で更新を確認します。最新版・手動チャネル・オフライン・24 時間以内の通知済み版ではウィンドウやエラーを出さずに終了し、新版があるときだけ UNPM の統一された更新確認画面を開きます。
- どちらも UNPM または `un-package.json` がなければ `Ok(false)` を返します。この場合はメニューを非表示にします。管理情報の不備や照合・起動の失敗は `Err` として利用者に伝えてください。

起動時の `Ok(true)` は子プロセスの起動成功を示します。更新の通知・確認・再起動は UNPM が担当します。アプリは終了要求を待ち、変更を保存してリソースを解放し、終了してください。

配布には [UNPM 本体](https://github.com/usagi/un-packagemanager/releases/latest)を別途取得し、[unpm-build](https://crates.io/crates/unpm-build) で同梱します。
