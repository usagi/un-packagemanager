# UNPackageManager 取扱説明書

日本語 · [English](manual.en.md)

UNPackageManager（UNPM）は、U.N. シリーズのアプリを入れて、新しい版が届いたらまとめて更新するためのツールです。前の版に戻すこともできます。

## まずは 3 ステップ

1. **UNPM を開く**  
   [GitHub Releases](https://github.com/usagi/un-packagemanager/releases/latest) の Assets から、お使いの OS に合うファイルを取得し、書き込みできるフォルダーに展開して開きます。
   - Windows x64: `un-packagemanager-VERSION-windows-x86_64.zip` を展開して `un-packagemanager.exe`
   - GNU/Linux x86_64: `un-packagemanager-VERSION-linux-x86_64.tar.gz` を展開して `./un-packagemanager`
2. **アプリを入れる**  
   下の「まだ入れていないアプリ」から選び、右側の **入れる** を押します。入れる場所を確かめて、もう一度 **入れる** を押すと終わりです。
3. **届いたら更新する**  
   新しい版が届くと、箱が開きます。金色の **まとめて更新** を押すと、届いた分を順に更新します。更新するまでは、いまの版をそのまま使えます。

## 主な画面

画像を押すと拡大できます。画面のアプリと版番号は表示例です。

**アプリ**

[![3つのアプリに新しい版が届いている画面](manual/home-ja.png)](manual/home-ja.png)

中央が、いま届いているものです。下のアプリを選ぶと、右側に新しくなることと、そのアプリでできることが出ます。アプリの画像は、押すと大きく表示し、「←」「→」で切り替えられます。画像の外側を押すか Esc で閉じます（小さな窓では、並ぶ画像が減ったり、出なかったりします）。名前の下のリンクは、公式サイト（なければ GitHub）とダウンロードのページをブラウザーで開きます。1つだけ更新するときは **これだけ更新** を押します。使用中のアプリは、**閉じて更新** を押すと、UNPM が閉じて更新し、開き直します。

**版を選ぶ**

[![版の一覧から前の版を選んでいる画面](manual/versions-ja.png)](manual/versions-ja.png)

版の一覧から選んで、更新したり前の版に戻したりできます。前の版に戻すときは、確認のチェックが必要です。下の「受け取る版」では、お試しの先行版も受け取るか、自動では受け取らず自分で選ぶかを決められます。

**通知**

[![新しい版を知らせる小さな窓](manual/notify-ja.png)](manual/notify-ja.png)

対応するアプリでは、新しい版が届いたことを小さな窓で知らせます。**内容を見る** を押すと、そのアプリだけの更新画面が開きます。

## よくある質問（FAQ）

**Q1. アプリを外すと、アプリや設定も消えますか？**  
消えません。はじめは「一覧から外す」だけが選ばれていて、アプリのフォルダーと設定は残ります。フォルダーも片づけたいときだけ「アプリのフォルダーをごみ箱へ移す」を選んでください。フォルダーの中に保存した設定やデータも、いっしょに移ります。ごみ箱に入らないときは、消さずにやめます。

**Q2. 更新できなかったり、途中で止まったりしたら？**  
更新できなかったアプリは、前の版のまま使えます。理由は右側に出ます。更新中にパソコンが止まったときは、アプリを開いたり上書きで展開したりせず、同じユーザーで UNPM をもう一度開いてください。前の版か新しい版のどちらかにそろえ直します。Windows で復旧できないと表示されたときは、アプリのフォルダーと `%LOCALAPPDATA%\UNPackageManager\recovery-v2` を消さずに残してください。

**Q3. 前の版に戻しても、設定はそのままですか？**  
設定は変えません。ただし、新しい版で保存した設定を、前の版が読めないことがあります。大切な設定は、戻す前に控えを取ってください。戻したあとは、新しい版がまた届いた状態になります。前の版を使い続けるなら、「版を選ぶ」の「受け取る版」を **自分で選ぶ** にしておけます。

---

## 詳細ガイド

<details>
<summary>ほかの場所にあるアプリを加える・同じアプリを複数使う</summary>

- **UNPM の置き場所にあるアプリ**: まだ一覧に入っていないものを見つけると、「見つけました」と出します。選んで **一覧に加える** を押すと、ファイルを確かめてから加えます。
- **ほかの場所に展開したアプリ（Windows）**: 「設定」の「フォルダーから加える」で **選ぶ** を押し、アプリのフォルダーを指定します。GNU/Linux では `un-packagemanager register ROOT` を使います。
- **同じアプリを複数使う**: 配信用と制作用のように別々のフォルダーに置けば、それぞれ別の版を使えます。一覧ではフォルダー名を添えて区別します。
- カタログに載っていないアプリは、見つけても加えたり更新したりできません。

</details>

<details>
<summary>入れるとき・初回・外すときに選べること</summary>

- **いっしょに行うこと**: ショートカットの作成、コマンドの `PATH` への追加、説明書を開くなどを用意しているアプリでは、入れる前の画面で選べます。
- **初回の準備**: アプリが一度だけ行いたい処理を持っている場合、勝手には行いません。対象、引数、制限時間、内容を見せ、確認のチェックを入れたときだけ行います。前回中断して結果が分からないものは、その旨を表示します。
- **外す**: 「一覧から外す」「UNPM が作ったショートカットやコマンドを片づける」「アプリのフォルダーをごみ箱へ移す」を選べます。片づけるのは、UNPM が作成を記録したものだけです。

</details>

<details>
<summary>使用中のアプリの更新</summary>

- **Windows**: ほかのアプリを先に更新し、使用中のアプリは閉じるまで待ちます。
  - **閉じて更新**: 新しい版を受け取ってからアプリを閉じ、入れ替えて開き直します。その間は、配信や音声が途切れます。強制終了はしません。保存の確認が出たら、アプリの窓で答えてください。
  - 自分で閉じる時は、窓の × を押します。× を押しても「まだ動いています」と出るアプリは、タスクバーの隅に残っています。隅の「∧」を押し、アプリのアイコンを右クリックして「終了」を選んでください。画面にも、動く絵で手順が出ます。
  - アプリの一部だけが動いている時は、**開く** で開き直してから終了してください。
  - AI アプリなど、ほかのアプリが部品を使っている時は、その名前が出ます。そのアプリを終了すると、更新が始まります。終了を待たずに更新できる部品もあります。その時は、使っているアプリを後で開き直すと、新しい版に変わります。
  - アプリから更新を開いたときは、先に作業を保存してください。今は閉じたくない場合は **あとで** を選びます。
  - **更新済み・起動できません** と出たときは、新しい版がすでに入っています。表示された理由を確認してから開き直してください。**復旧が必要です** と出たときは、アプリを起動せず、UNPM を開き直してください。
  - **待つのをやめる** を押すと、そのアプリは前の版のまま残ります。
- **GNU/Linux**: 新しい版をいまの版の隣に置くので、使用中でも更新できます。新しい版は、アプリを開き直すと使えます。

</details>

<details>
<summary>UNPM 自身の更新とスタートメニューへの追加</summary>

「設定」の「UNPM の版」に、いまの版と新しい版が出ます。新しい版があるときは **更新して開き直す** を押します。「スタートメニュー」（GNU/Linux では「アプリの一覧」）の **入れる** を押すと、UNPM を決まった場所に置き、そこから開けるようになります。「Web のリンクから開く」の **開けるようにする** を押すと、サイトの「UNPMで開く」から UNPM が開きます。**やめる** で元に戻せます。リンクを開いただけでは、アプリは入りません。

同じことはコマンドでもできます。管理者権限を付けず、ふだんのユーザーで実行してください。

| コマンド | 内容 |
| --- | --- |
| `self-install [--register-uri] [--shortcut]` | UNPM を決まった場所に置く（Windows は `--shortcut`、Linux は `--desktop-entry`）。 |
| `self-install-status` | 決まった場所に置いた UNPM の状態を確かめる。 |
| `self-uninstall` | 置いた UNPM と、登録したショートカット・URI の関連付けを外す。 |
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
| `--notify-if-available` | 新しい版があり、知らせる時期なら通知の窓を出す。 |
| `--notify-popup` | 同じ通知を、ほかの窓へ移ると閉じる形で出す。 |
| `--review-update` | Windows の同梱版で、そのアプリの更新画面を開く（`--origin-pid <pid> --origin-created <filetime>` で起動元を引き継ぎ可能）。Linux 版は `--review-update <id>`。 |
| `--open-uri <URI>` | `unpm://` の URI で指定したアプリを画面で選ぶ（すでに開いていれば、その画面に出す）。 |
| `first-run-status <id>` | 指定配置の初回実行処理の状態を表示する。 |
| `first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]` | 内容と SHA-256 を表示し、一致する `--confirm-sha256` 指定時のみ実行する。 |

**GNU/Linux 版の主な追加コマンド**

- デスクトップ管理: `install ID [ROOT]`、`library`、`register ROOT`、`forget ID`、`uninstall ID [--cleanup] [--trash]`、`cleanup ID`、`check-updates`、`update ID [VERSION]`、`launch ID`
- 分散カタログ: `catalog-discover`、`catalog-check`、`catalog-build`、`catalog-stage`、`catalog-fetch`
- 常駐サービス（UN-AgentLink / systemd）: `gui|tui ROOT STATE ACTOR OPERATOR`、`agent-unit`、`agent-unit-name`、`agent-start`、`agent-stop`、`agent-update`、`agent-recover`、`agent-resume`

</details>

<details>
<summary>表示言語の切替と翻訳ファイルの追加</summary>

「設定」の「言葉」を押すと、「自動」「日本語」「English」が切り替わります。「自動」では、OS の表示言語が日本語なら日本語、それ以外なら英語を使用します。日本語フォントがない環境では英語で表示します。

追加翻訳は UTF-8 の TOML ファイルを以下のフォルダーに置いて UNPM を再起動してください。

- Windows: `%LOCALAPPDATA%\UNPackageManager\languages`
- GNU/Linux: `$XDG_CONFIG_HOME/UNPackageManager/languages`（未設定時は `~/.config/UNPackageManager/languages`）

キー名と変数名（`%{n}` など）は [内蔵辞書（messages.rs）](../apps/windows/messages.rs) と一致させてください。上書きには `ja-JP.toml` / `en-US.toml`、追加言語には `fr-FR.toml` のような BCP 47 タグ名を使います。

</details>

<details>
<summary>UN-AgentLink 監督モード・UNVET 2.1.0 移行・関連資料</summary>

- **UN-AgentLink 監督モード（Windows）**: 単独版で `un-packagemanager.exe --agent-gui ROOT STATE ACTOR OPERATOR`（GUI）または `--supervise ROOT STATE ACTOR OPERATOR`（制御パイプ）を使います。詳細は [README.md](../README.md) を参照してください。
- **UNVET 2.1.0 からの移行**: UNVET と連携中のゲームを終了し、UNVET とは別の場所に置いた UNPM の「設定」→「フォルダーから加える」で `unvet-desktop.exe` のあるフォルダーを選び、「退避して移行」を押します（カタログに対応版がある場合。10 ファイル一致時のみ移行し、旧版は `.unpm-backup-2.1.0` に退避）。
- **関連ドキュメント**: [README](../README.md) · [GNU/Linux 版の使い方](../apps/linux/README.md) · [配布形式と検証手順](../RELEASE.md) · [分散カタログ](../CATALOG.md) · [バージョニング規約](../VERSIONING.md)

</details>
