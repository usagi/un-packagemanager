# UNPackageManager

日本語 · [English](README.en.md)

![UNPackageManager — 使いたい版を、使いたい場所で。](docs/1.0.0/cover.png)

UNPackageManager（UNPM）は、U.N. シリーズのアプリを入れて、新しい版が届いたらまとめて更新するためのツールです。使いたい版に替えたり、前の版に戻したりもできます。同じアプリを複数のフォルダーに置いて、別々の版を使うこともできます。

初めて使う方は [取扱説明書（3ステップ導入・実画面・FAQ）](docs/manual.ja.md)（[English](docs/manual.en.md)）からご覧ください。

## ダウンロード

[GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest) の Assets から、お使いの OS に合うファイルを選んでください。

| 環境 | 配布ファイル（VERSION は版番号） | 最初の操作 |
| --- | --- | --- |
| Windows x64 | `un-packagemanager-VERSION-windows-x86_64.zip` | 展開して `un-packagemanager.exe` を起動 |
| GNU/Linux x86_64 | `un-packagemanager-VERSION-linux-x86_64.tar.gz` | 展開して `./un-packagemanager` を実行 |

「まだ入れていないアプリ」には、各アプリのリポジトリで公開された情報が並びます。お使いの OS で使える版がまだないアプリでは、その旨を表示します。対応アプリが増えても、UNPM を入れ直す必要はありません。

## 表示言語

「設定」の「言葉」で「自動」「日本語」「English」を切り替えられます。初期設定の「自動」では OS の表示言語が日本語なら日本語、それ以外なら英語を使います。日本語を表示できるフォントがない場合、画面は英語で開き、言語の切り替え時に「日本語」をスキップします。選択はユーザーごとに保存され、単独版と同梱版で共有されます。

### 翻訳を追加する

次のフォルダーに、UTF-8 の TOML を言語ごとに置き、UNPM を起動し直してください。端末の表示言語を変える必要はありません。

- Windows では `%LOCALAPPDATA%\UNPackageManager\languages`
- GNU/Linux では `$XDG_CONFIG_HOME/UNPackageManager/languages`（未指定時は `~/.config/UNPackageManager/languages`）

例えば `fr-FR.toml` を次の内容で保存し、「言葉」で `fr-FR` を選びます。

```toml
home.nav_apps = "Applications"
home.update_all = "Tout mettre à jour (%{count})"
service.start = "Démarrer"
```

[辞書のキーと日英の原文](apps/windows/messages.rs)を参照し、`%{count}` などの変数名は維持してください。日本語と英語の上書きには `ja-JP.toml` と `en-US.toml` を使用します。追加言語の未訳部分は英語で表示します。未知のキーや変数の不一致があれば、そのファイル全体を採用しません。辞書を一時的に読めなくても選択は保存され、復旧後の起動で元に戻ります。翻訳に必要な書体は別途ご用意ください。コマンド名、機械処理用の出力、技術診断の一部は翻訳対象外です。

## 使い方

| アプリ | 版を選ぶ |
| --- | --- |
| [![3つのアプリに新しい版が届いている画面](docs/manual/home-ja.png)](docs/manual/home-ja.png) | [![版の一覧から前の版を選んでいる画面](docs/manual/versions-ja.png)](docs/manual/versions-ja.png) |

画面のアプリと版番号は表示例です。画像を押すと拡大できます。Windows と GNU/Linux で同じ画面を使います。

書き込みできるフォルダーに展開し、`UNPM-NOTICES.md` は実行ファイルと一緒に保管してください。

- **入れる**　「まだ入れていないアプリ」から選び、場所を確かめて入れます。通常は安定版だけです。お試しの版も使うときは「先行版も」を選びます。「先行版のみ」と表示されたら、**先行版を入れる** で版と場所を確認します。導入後はこの配置に限り、今後の先行版も更新候補になります。
- **更新する**　届いた分を「まとめて更新」で順に更新します。更新できなかったアプリは前の版のまま残り、理由を表示します。使用中のアプリは、Windows では「閉じて更新」で閉じて開き直し、GNU/Linux では開き直すと新しい版になります。
- **管理**　登録解除はアプリと設定を残します。アンインストールはフォルダーごとごみ箱へ移します。対応製品ではキャッシュだけを削除することもできます。
- **アプリに同梱された UNPM**　アプリのフォルダーにある `un-packagemanager.exe` を開くと、そのアプリだけの更新画面になります。

はじめての取得と更新にはインターネット接続が必要です。単独版は保存した一覧を先に表示し、前回の取得から10分以上たっていれば起動時に裏で新しいアプリを探します。すぐに探すには「更新とカタログを確認」を押します。

## Windows での補足

### UNVET 2.1.0 からの移行

カタログに U.N. Virtual Eye Tracker（UNVET）の対応版がある場合、2.1.0 と同じフォルダーに移行できます。

1. UNVET と連携中のゲームを終了し、UNVET も終了します。
2. UNVET とは別の場所に展開した単独版 UNPM を起動します。
3. 「設定」→「フォルダーから加える」で `unvet-desktop.exe` のあるフォルダーを選びます。
4. 版と場所を確認して「退避して移行」を押します。

2.1.0 の配布ファイル10件がすべて一致した場合に限り、同じ場所へネイティブ版を導入します。旧ファイルは `.unpm-backup-2.1.0` に退避します。設定や追加データは移動しません。既存の配置への上書き展開は避けてください。処理中のエラーでは旧ファイルの復元を試みます。2.1.0 は管理画面からの復帰対象外です。

過去の版に戻せるのは UNPM 対応版の範囲です。アプリの設定は巻き戻りません。新しい版で保存した設定が古い版で使えない場合があります。

### UNPM 自身の更新

「設定」の「UNPM の版」に新しい版が出ていれば、「更新して開き直す」を押します。各アプリに同梱された EXE はそのまま残ります。

GitHub から取得・検証した Windows 製品に新しい安定版の UNPM と権利表示が含まれる場合、共有用に保存します。信頼済みの別のアプリに同梱された新版を使うには、そのフォルダーで `un-packagemanager.exe self-share` を実行します。製品の全管理ファイルを照合します。保存しただけでは切り替わりません。

両 OS で `self-check` は安定版の確認、`self-update` は取得・有効化と再起動、`self-activate` は保存済みの新版への切り替えです。ネットワークにつながらない環境では、公式配布物と別途確認した SHA-256 を指定して `self-stage VERSION ARCHIVE SHA256` で保存できます。入力した SHA-256 が信頼の基準になるため、入手元が不明なファイルを使わないでください。

共有版に問題があれば元の起動ファイルから `self-recover` で記録を確認し、`self-reset` で有効版と候補の指定を解除してください。以後は各起動ファイル自身の版に戻ります。保存した版のファイルは残ります。すでに動いているプロセスは停止しません。

### 更新や移行が中断したとき

同じ Windows ユーザーで復旧対応の UNPM をもう一度起動してください。同梱の EXE が見当たらない場合は単独版を起動します。外付けドライブは元の場所に接続してください。一覧に加わる前の移行も復旧対象です。

復旧対応版で開始した処理は、確定前なら旧版、確定後なら新版のファイルを照合します。復旧の途中で停止した場合も再試行できます。復旧が保留された場合は、アプリの起動、上書き展開、ファイルの削除を避けてください。配置フォルダー全体と `%LOCALAPPDATA%\UNPackageManager\recovery-v2` の記録を残してください。復旧記録やファイル自体が失われた場合、データの復元を保証できません。

## GNU/Linux での補足

`./un-packagemanager` を引数なしで実行すると、デスクトップ画面が開きます。X11 と Wayland、fontconfig を使います。同じ操作はコマンドでもでき、`install ID`、`check-updates`、`update ID [VERSION]` などを使います。UN-AgentLink の常駐管理画面は別にあり、稼働状態の確認、停止、取得済みの版への切替、受付再開ができます。

```sh
PM_VERSION=1.0.0  # 取得した版に合わせて変更
tar -xzf "un-packagemanager-${PM_VERSION}-linux-x86_64.tar.gz"
cd "un-packagemanager-${PM_VERSION}-linux-x86_64"
./un-packagemanager
```

配布バイナリは glibc 2.39 以上と libgcc_s.so.1 を使用します。常駐管理には systemd のユーザー環境が必要です。セットアップと復旧の手順は [GNU/Linux 版の使い方](apps/linux/README.md)を参照してください。

## Windows での UN-AgentLink 監督モード

単独版で常駐管理画面を開くには、次の形式を使います。

```text
un-packagemanager.exe --agent-gui ROOT STATE ACTOR OPERATOR
```

管理版の配置とカタログの対応付けが必要です。引数は下記の監督用パイプと共通です。画面から起動・停止・更新・復旧と受付の再開を操作できます。切替先にはプレリリースも含まれます。「再確認」で候補を再取得できます。監督中は停止を確認してから画面を閉じます。

「自動起動に登録」を選んだ場合に限り、現在のユーザーのスタートアップにこの配置と設定を指定したショートカットを作成します。次回ログイン時に管理画面が開き、検証後に起動します。受付を停止していた場合の再開は手動です。「登録を解除」でこのショートカットを削除できます。実行ファイルや配置を移動する前に解除してください。OS のスタートアップ無効化は変更しません。

### 監督用パイプ

管理版の配置とカタログの対応付けを済ませ、配置外の単独版を制御プログラムから起動します。

```text
un-packagemanager.exe --supervise ROOT STATE ACTOR OPERATOR
```

ROOT は配置先、STATE は設定と台帳のディレクトリです。互いに独立した絶対パスを指定します。`ACTOR` と `OPERATOR` はそれぞれ `STATE` 直下にある実行用と管理用の設定ファイル名です。標準入出力をパイプで接続し、同じプロセスに1行ずつ命令を送り、JSON 行の ok と state または error を確認します。

- start で専用の子を起動し、status で PID、版、受付状態を確認します。
- `update VERSION` に v を付けずに版を指定します。配布物のサイズ、SHA-256、内容を照合してから受付を止めます。チェックポイント対応版では、相手に届いた質問は回答待ちのまま引き継げます。転送中のデータ、未読の回答、成否不明の処理は先に確認してください。切替後は `draining` で既存の質問を確認し、`resume` で受付を再開します。照合に失敗した場合は状態フォルダーを保全して原因を確認してください。
- `stop` は監督中の子に専用パイプで停止を依頼し、正常終了と台帳の排他を確認します。チェックポイント非対応の旧版では未処理がなくなってから凍結し、専用コンソールに Ctrl+C を送ります。停止後の `quit` で監督を終了します。
- 切替中断後は子が残っていないことを確認し、監督を起動して recover、start の順に実行します。[配布物と配置の整合性確認](RELEASE.md)も参照してください。

制御接続の切断時には子が残る場合があります。既存 PID の引き取り、強制停止、自動再送、Windows サービス登録には対応していません。

## アプリへの組み込み

| Rust パッケージ | 用途 |
| --- | --- |
| [un-packagemanager](https://crates.io/crates/un-packagemanager) | Windows アプリから同梱の UNPM を開く |
| [unpm-build](https://crates.io/crates/unpm-build) | 次版を計算し、Windows の ZIP または GNU/Linux の tar.gz を生成する |

組み込み用ライブラリには GUI 本体は含まれません。製品のリポジトリに置く [分散カタログ](CATALOG.md)、[配布形式と検証手順](RELEASE.md)、[バージョニング規約](VERSIONING.md)を参照してください。

## ビルドとテスト

Rust 2024 edition に対応した安定版ツールチェーンで、リポジトリのルートから実行します。

```sh
cargo test --locked --workspace
cargo test --locked -p unpm-build --all-features
```

Windows x64 版には Rust MSVC ツールチェーン、C++ ビルドツールと Windows SDK が必要です。リソースコンパイラーの場所は環境変数 `RC` で指定できます。

```powershell
cargo build --release --locked --manifest-path apps/windows/Cargo.toml --bin un-packagemanager
cargo test --locked --manifest-path apps/windows/Cargo.toml --all-targets
```

GNU/Linux x86_64 版は独立したワークスペースです。

```sh
cargo build --release --locked --manifest-path apps/linux/Cargo.toml
cargo test --locked --manifest-path apps/linux/Cargo.toml
```

## ライセンス

UNPM のプログラムと描画コードは [MIT License](LICENSE) で提供します。依存ライブラリの権利表示は各配布物の `UNPM-NOTICES.md` に収録しています。GNU/Linux 版には Rust 標準ライブラリの権利表示 `RUST-COPYRIGHT.html` も同梱しています。

製品アイコンやスクリーンショットは製品ごとの `unpm-catalog.toml` に従って取得します。画像の権利表示と利用条件は各定義の `credit` と `license` を確認してください。
