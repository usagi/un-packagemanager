# UNPackageManager 取扱説明書

日本語 · [English](manual.en.md)

UNPackageManager（UNPM）は、U.N. シリーズの対応アプリを導入し、使いたいバージョンや配置場所を管理・更新するためのツールです。

## まずは 3 ステップ

1. **ダウンロードして起動する**  
   [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest) の Assets から OS に合う配布物を取得し、書き込み可能なフォルダーに展開します。`UNPM-NOTICES.md`（Linux 版は `RUST-COPYRIGHT.html` も含む）は実行ファイルと同じ場所に置いてください。
   - Windows x64: `un-packagemanager-VERSION-windows-x86_64.zip` を展開して `un-packagemanager.exe` を起動
   - GNU/Linux x86_64: `un-packagemanager-VERSION-linux-x86_64.tar.gz` を展開して `./un-packagemanager --version`（GUI 環境では `./un-packagemanager`）を実行
2. **製品を導入、または既存フォルダーを登録する**  
   「製品カタログ」で製品を選び、導入先フォルダーとインストール後の処理を確認して「インストール」を押します（既定は安定版。「先行版を含む」は必要なときだけオンにします）。既に手元へ展開済みの対応アプリは「ライブラリ」→「フォルダーから登録…」で管理できます。
3. **更新する・バージョンを切り替える**  
   「ライブラリ」で対象の配置を選び、「バージョン変更」から「更新内容の確認」を開いて確認チェックを入れてから適用します。対応アプリに同梱された UNPM の更新通知ポップアップから「↑ 更新を確認…」を押しても、その配置だけを更新できます。

## 主な画面

画像をクリックすると拡大できます。

| 製品カタログ | ライブラリ |
| --- | --- |
| [![製品カタログの画面](manual/catalog-ja.png)](manual/catalog-ja.png) | [![ライブラリの画面](1.0.0/library.png)](1.0.0/library.png) |
| 掲載製品の確認、安定版／先行版の切替、固定ランチャー導入、UNPM 本体の更新を行えます。 | 同じアプリの複数配置（Live / Studio / Portable など）を一覧し、配置ごとに起動・更新・登録解除を行えます。 |

**更新通知ポップアップ（同梱版から更新があるとき）**

[![更新通知ポップアップの画面](manual/notify-popup-ja.png)](manual/notify-popup-ja.png)

更新内容の概要を確認して「↑ 更新を確認…」で更新画面へ進むか、「情報をコピー」で詳細をコピーできます。「今はしない」またはウィンドウ外クリック（ポップアップ形式の場合）で閉じます。

## よくある質問（FAQ）

**Q1. ライブラリから登録を解除すると、アプリや設定は消えますか？**  
既定では登録の解除だけを行い、アプリ本体と設定ファイルはそのまま残ります。削除したい場合だけ、解除画面で「UNPM が作成したショートカット・PATH 登録を撤去」または「製品フォルダーをごみ箱へ移動」に明示的にチェックを入れてください。ごみ箱が利用できない場合や容量超過時は、完全削除せず安全に中止します。

**Q2. 更新や移行の途中で中断・終了してしまった場合は？**  
アプリを起動したり上書き展開したりせず、同じユーザーで UNPM（同梱版が見当たらない場合は単独版）をもう一度起動してください。確定前なら旧版、確定後なら新版のファイルを自動照合して復旧を試みます。復旧が保留された場合は、配置フォルダー全体と `%LOCALAPPDATA%\UNPackageManager\recovery-v2` を削除せず保持してください。

**Q3. 同じアプリを複数フォルダーで使い分けたり、UNPM 自身を更新したりできますか？**  
はい。配信用・制作用・持ち出し用のように別フォルダーへ配置し、それぞれ別のバージョンやチャネルで管理・更新できます。UNPM 自身は単独版の「製品カタログ」で `UNPackageManager` を選び「更新して再起動」（または CLI の `self-update`）で共有版を更新できます。各アプリに同梱された EXE はそのまま残り、次回起動から新しい共有版が使われます。

---

## 詳細ガイド

<details>
<summary>インストール後の処理・初回実行処理・登録解除のオプション</summary>

- **インストール後の処理（カタログ定義）**: デスクトップショートカット、スタートメニュー登録、コマンドの `PATH` 追加、取説をブラウザーで開く、導入後に起動、などの項目が定義されている場合、確認画面に「標準」／「任意」として表示されます。実行内容を事前に確認してから導入できます。
- **初回実行処理（既定 OFF）**: 検証済み配布物に初回実行スクリプトや処理が含まれていても、自動では実行しません。対象・引数・制限時間・内容プレビューを確認し、同意チェックを入れた場合のみ実行します。前回中断して結果不明になった処理は警告を表示し、盲目的な再実行を防ぎます。
- **登録解除・撤去オプション**: 解除画面で「ライブラリから登録を解除」「UNPM が作成したショートカット・PATH 登録を撤去」「製品フォルダーをごみ箱へ移動」を個別に選べます。撤去対象は UNPM が記録した副作用に限られます。

</details>

<details>
<summary>UNPM 本体の更新と固定ランチャー導入</summary>

Windows では「製品カタログ」の `UNPackageManager` から「固定ランチャーへ導入」を選ぶか、以下のコマンドで固定パスに導入できます。更新や `self-*` コマンドは管理者権限なし（通常ユーザー）で実行してください。

| コマンド | 内容 |
| --- | --- |
| `self-install [--register-uri] [--shortcut]` | 固定ランチャーへ UNPM を導入する（Windows は `--shortcut`、Linux は `--desktop-entry`）。 |
| `self-install-status` | 固定ランチャーの導入状態と整合性を確認する。 |
| `self-uninstall` | 固定ランチャーと登録済みショートカット・URI 関連付けを解除する。 |
| `self-check` | より新しい安定版 UNPM があるか確認する。 |
| `self-update` | 安定版を取得・有効化して再起動する。 |
| `self-share` | （Windows・製品フォルダー内で実行）検証済み製品に同梱された新しい安定版 UNPM を共有用に保存する。 |
| `self-stage VERSION ARCHIVE SHA256` | オフライン環境で公式配布物と確認済み SHA-256 を指定して保存する。 |
| `self-activate` | 保存済みの新しい安定版へ切り替える。 |
| `self-recover` | 共有版の記録を確認し、必要に応じて復旧する。 |
| `self-reset` | 共有版の有効指定を解除し、各起動ファイル自身の版へ戻す（保存済みファイルは削除しない）。 |

</details>

<details>
<summary>GNU/Linux 版と主要 CLI コマンド</summary>

GNU/Linux 版（glibc 2.39 以上 / `libgcc_s.so.1`）は X11・Wayland の管理画面と CLI の両方を提供します。常駐サービス管理や分散カタログの操作手順は [GNU/Linux 版の使い方](../apps/linux/README.md) を参照してください。

**共通の通知・起動・初回処理コマンド**

| コマンド | 内容 |
| --- | --- |
| `--notify-if-available` | 更新候補があり通知条件を満たす場合のみ更新通知ポップアップを表示する。 |
| `--notify-popup` | 更新候補がある場合、フォーカス喪失で閉じるポップアップ形式で表示する。 |
| `--review-update` | Windows 同梱版で更新確認画面を開く（`--origin-pid <pid> --origin-created <filetime>` で起動元を引き継ぎ可能）。Linux 版は `--review-update <id>`。 |
| `--open-uri <URI>` | 検証済み `unpm://` URI で対象製品をカタログ表示する（多重起動時は既存画面へ転送）。 |
| `first-run-status <id>` | 指定配置の初回実行処理の状態を表示する。 |
| `first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]` | 内容と SHA-256 を表示し、一致する `--confirm-sha256` 指定時のみ実行する。 |

**GNU/Linux 版の主な追加コマンド**

- デスクトップ管理: `install ID [ROOT]`、`library`、`register ROOT`、`forget ID`、`uninstall ID [--cleanup] [--trash]`、`cleanup ID`、`check-updates`、`update ID [VERSION]`、`launch ID`
- 分散カタログ: `catalog-discover`、`catalog-check`、`catalog-build`、`catalog-stage`、`catalog-fetch`
- 常駐サービス（UN-AgentLink / systemd）: `gui|tui ROOT STATE ACTOR OPERATOR`、`agent-unit`、`agent-unit-name`、`agent-start`、`agent-stop`、`agent-update`、`agent-recover`、`agent-resume`

</details>

<details>
<summary>表示言語の切替と翻訳ファイルの追加</summary>

管理画面の言語ボタンで「System」「日本語」「English」を切り替えられます。「System」は OS の表示言語が日本語なら日本語、それ以外なら英語を使用します。日本語フォントがない環境では英語で表示します。

追加翻訳は UTF-8 の TOML ファイルを以下のフォルダーに置いて UNPM を再起動してください。

- Windows: `%LOCALAPPDATA%\UNPackageManager\languages`
- GNU/Linux: `$XDG_CONFIG_HOME/UNPackageManager/languages`（未設定時は `~/.config/UNPackageManager/languages`）

キー名と変数名（`%{n}` など）は [内蔵辞書（messages.rs）](../apps/windows/messages.rs) と一致させてください。上書きには `ja-JP.toml` / `en-US.toml`、追加言語には `fr-FR.toml` のような BCP 47 タグ名を使います。

</details>

<details>
<summary>UN-AgentLink 監督モード・UNVET 2.1.0 移行・関連資料</summary>

- **UN-AgentLink 監督モード（Windows）**: 単独版で `un-packagemanager.exe --agent-gui ROOT STATE ACTOR OPERATOR`（GUI）または `--supervise ROOT STATE ACTOR OPERATOR`（制御パイプ）を使います。詳細は [README.md](../README.md) を参照してください。
- **UNVET 2.1.0 からの移行**: UNVET と連携中のゲームを終了し、単独版 UNPM の「ライブラリ」→「フォルダーから登録…」で `unvet-desktop.exe` のあるフォルダーを選んで「退避して移行」を実行します（10 ファイル一致時のみ移行し、旧版は `.unpm-backup-2.1.0` に退避）。
- **関連ドキュメント**: [README](../README.md) · [GNU/Linux 版の使い方](../apps/linux/README.md) · [配布形式と検証手順](../RELEASE.md) · [分散カタログ](../CATALOG.md) · [バージョニング規約](../VERSIONING.md)

</details>
