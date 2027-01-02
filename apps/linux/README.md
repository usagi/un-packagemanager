# UNPackageManager for GNU/Linux x86_64

## 最初に使うとき

[配布物](https://github.com/usagi/un-packagemanager/releases/latest)を、管理する製品や設定と重ならない場所に展開する。実行ファイルと同じディレクトリに `UNPM-NOTICES.md` と `RUST-COPYRIGHT.html` を保管する。

```bash
PM_VERSION=1.0.0  # 取得した版に合わせて変更
tar -xzf "un-packagemanager-${PM_VERSION}-linux-x86_64.tar.gz"
cd "un-packagemanager-${PM_VERSION}-linux-x86_64"
PM="$PWD/un-packagemanager"
"$PM" --version
"$PM" catalog-discover
```

配布バイナリは glibc 2.39 以上、libgcc_s.so.1 を使用する。カタログに製品が見つからない場合は、製品側で Linux 対応の定義が公開されているか確認する。以下はカタログに掲載された UN-AgentLink 管理版の初回導入手順。変数にはカタログで確認したリポジトリと公開済みの版を指定する。

```bash
# REPO は owner/repository、VERSION は v を除いた版番号
ROOT="$HOME/un-apps/un-agent-link"
mkdir -p -m 700 "$ROOT"
"$PM" catalog-fetch "$ROOT" "${REPO:?}" un-agent-link "${VERSION:?}"
"$PM" activate "$ROOT" "$VERSION"
"$PM" verify "$ROOT"
```

既にサービスが稼働している配置には初回の activate を使わず、取得後に GUI または agent-update で切り替える。製品の案内に従い、配置外に専用の設定と鍵を用意する。STATE にそのディレクトリの絶対パス、ACTOR と OPERATOR に実行用と管理用の設定ファイル名を指定する。

## 常駐サービスの画面

既定のビルドには Windows 版と共有する UNUIT の描画・操作部品を含む。CLI 専用のビルドは `--no-default-features`。GUI は X11 または Wayland と fontconfig を利用する。日本語書体がない場合は英語で表示する。[言語設定と翻訳の追加](../../README.md)も参照。初回の配置と設定作成を済ませてから開く。常設ユニットを登録した場合は登録時と同じ実行ファイルを使う。

```bash
"$PM" gui "$ROOT" "$STATE" "$ACTOR" "$OPERATOR"
```
デスクトップのアプリ一覧から開く場合は、同梱の `un-packagemanager.desktop.in` をひな形にする。`@PM@`・`@ROOT@`・`@STATE@` は上の絶対パス、`@ACTOR@`・`@OPERATOR@` は設定ファイル名に置き換える。Exec の予約文字はデスクトップエントリーの規則でエスケープする。設定内容や鍵は記入しない。完成したファイルは `$XDG_DATA_HOME/applications/un-packagemanager.desktop`、同梱の `un-packagemanager.png` は `$XDG_DATA_HOME/icons/hicolor/256x256/apps/un-packagemanager.png` に置く。未設定時は XDG のユーザーデータディレクトリの既定値を使う。


- 約5秒ごと、または F5 で再確認する。systemd の PID と署名 IPC の受付状態を別々に表示する。Tab、Shift+Tab で移動、Enter または Space で選択、確認中の Esc で取り消す。
- 取得済みの版を選び「更新して再起動」を確認する。未処理・未確認の項目があれば操作を保留する。更新後は状態を確認してから「受付を再開」を押す。確認中に起動世代や配置が変わればやり直す。
- この画面から正常に停止した直後は、停止したまま別の版に切り替えることもできる。「起動」後に受付状態を確認する。別の操作で停止した配置は先に起動して状態を照合する。
- サービスの保守記録が残っていれば「復旧へ」から確認する。単独の配置切替の中断には下記の `recover` を使う。画面を閉じても常駐サービスは継続する。

## UN-AgentLink と systemd

Rust 製 CLI が専用の常設または一時ユーザーサービスを扱い、署名 IPC と systemd による停止、切替、復旧を調整する。systemd が常駐プロセスの親となる。実行環境には systemd のユーザーバス、systemd-run、systemctl、GNU timeout が必要。常設登録には利用者の明示操作が必要。

- ROOT は本人所有の専用絶対パス（0700）。STATE は領域外の独立した設定・鍵・DB 用ディレクトリ（0700）。ACTOR と OPERATOR は STATE 内の設定ファイル名。テスト以外で秘密を引数やログに含めない。
- 基本形式は `un-packagemanager agent-操作 ROOT STATE ACTOR OPERATOR`。最初は下記の stage と activate で配置してから agent-start。管理する配置と設定の組からユニット名を決める。制御コマンドは STATE のロックで直列化する。
- agent-update の末尾に展開済みの対象版を指定。現行版、対象版、ユニットの世代、実行物、作業ディレクトリ、IPC 相手、DB を照合する。pause 後と freeze 後に残件と成否不明を再点検。拒否時には保留理由を解消し、同じコマンドを再試行する。未処理がある場合、旧プロセスは受付停止のまま残る。
- 起動時に ROOT の共有ロックをデーモンに継承する。更新中は .unpm-service が再起動を防ぐ。systemd の明示停止と ExecStopPost の正常終了記録、プロセス終了、DB 排他、ソケット消失を確認してから切り替える。異常終了では正常停止扱いにしない。Restart=always でも起動禁止時は終了コード75を再試行しない。
- 復旧情報が残る場合は agent-recover。更新中断前のサービス世代と照合し、切替前なら旧版、確定後なら新版で起動する。終了証跡がなく対象が不明な場合は保留する。起動禁止を解除した後、起動前に止まった場合は agent-start。サービス管理下で通常の activate や recover を代用しない。
- 更新・復旧後は frozen を確認し、thaw 後の draining で返る。既存処理と配送先を確認したら agent-resume で受付を再開する。停止のみは agent-stop。稼働中のユニットと同じ場所に管理 CLI を維持する。

## 分散カタログ

リポジトリのルートから `cargo build --manifest-path apps/linux/Cargo.toml --locked --release` でビルドする。Linux 用 CLI には [共通カタログ](../../CATALOG.md) の解釈と unpm-build の tar.gz 生成を組み込んでいる。

| コマンド | 動作 |
|---|---|
| `catalog-discover` | 公開リポジトリを検索し、Linux 対応定義を JSON で表示 |
| `catalog-check DOC [VERSION ARCHIVE]` | ローカル TOML と画像、任意で tar.gz の構成を検査 |
| `catalog-build DOC VERSION INPUT OUTPUT` | ステージから tar.gz を生成。SHA-256 を表示 |
| `catalog-stage ROOT DOC VERSION ARCHIVE SHA256` | 手元の定義と信頼済みハッシュで展開だけを行う |
| `catalog-fetch ROOT OWNER/REPO ID VERSION` | 探索結果と製品を照合し、指定版を Immutable Releases から取得、検査、展開 |

DOC は TOML ファイル。VERSION は v を含まない明示的な版。初回は展開後に activate、稼働中は agent-update を使う。カタログからの起動とサービス登録は自動で行わない。

## 常設ユーザーサービス

既存のサービスとは併用しない。管理 CLI は更新対象と状態領域の外に固定する。起動設定には専用の構成と運用者を使う。次の例では初回配置とプロファイル作成を済ませた状態を想定する。

```bash
set -eu
umask 077
name=$("$PM" agent-unit-name "$ROOT" "$STATE" "$ACTOR" "$OPERATOR")
dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
mkdir -p "$dir"
(set -C; "$PM" agent-unit "$ROOT" "$STATE" "$ACTOR" "$OPERATOR" > "$dir/$name")
systemd-analyze --user verify "$dir/$name"
systemctl --user daemon-reload
systemctl --user enable "$name"
"$PM" agent-start "$ROOT" "$STATE" "$ACTOR" "$OPERATOR"
```

ユーザーマネージャーの起動に連動する。システムサービスやログイン前の常駐設定は変更しない。常設ファイルが見つからない場合に限り一時ユニットを使う。UNPM は生成したファイルの所有者・実体・内容・再読込状態を検査し、変更やドロップインがある場合は管理を拒否する。既存の別管理ユニットは移管しない。停止して登録を外す場合は agent-stop、`systemctl --user disable "$name"`、自分が作成したファイルの撤去、daemon-reload の順で行う。

## 配置と復旧

catalog-fetch は [配布規約](../../RELEASE.md) に基づき Immutable Releases の資産名、サイズと SHA-256 を確認する。catalog-check はローカルの梱包内容を検査する。stage と catalog-stage は信頼する SHA-256 を指定して使う。

- stage ROOT VERSION ARCHIVE SHA256 は信頼した別経路のダイジェストと照合し、本体・README.md・LICENSE・THIRD_PARTY_NOTICES.md の4件（旧版は ual-ops を加えた5件）、権限、サイズを検査して版別ディレクトリを作る。ROOT は所有者本人の絶対パスで 0700。版別ディレクトリを再利用するときは verify ROOT VERSION を使う。
- 一般のカタログ製品でも、切替の中断時は単独版の `un-packagemanager recover ROOT` を使う。ROOT は `current` の親の絶対パス。登録や通信は不要。初回の切替前は有効版がない状態に戻る。検証に失敗したらマーカーを手で消さない。
- activate ROOT VERSION は同一ファイルシステムで current を原子的に切り替える。前後の版に起動阻止マーカーを置き、ルートに復旧情報を記録する。recover ROOT は current が示す確定状態と両版を照合する。矛盾があれば保留。旧版や未知データを自動削除しない。verify ROOT は有効版を検査する。

管理対象のプロセスを別のユニットや直接起動と併用しない。DB の互換性は製品側の案内で確認する。電源断による記録の消失や、同一ユーザーによる管理情報を含む全体の書き換えには対応しない。

### 再検証用の保存領域

版ごとに展開後の容量に加えて元の圧縮ファイル1本分を確保する。保存した .unpm-source.tar.gz と配置記録、各ファイルを照合する。recover の後は verify で有効版の整合性を確認する。

## UNPM の自己更新

[共通手順](../../README.md)のコマンドは管理対象の配置を指定せず実行する。`"$PM" self-update` または `"$PM" self-activate` は切替後に新版で --version を実行する。管理画面を開くには末尾に `gui "$ROOT" "$STATE" "$ACTOR" "$OPERATOR"` を追加する。元のパスは systemd からも使用するため削除しない。共有版は XDG_DATA_HOME の un-packagemanager/runtime-v1 に保存する。
