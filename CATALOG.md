# 分散カタログ仕様 v1 / v2 / v3 / v4 / v5 / v6

仕様書 5.0.0。製品担当は公開 GitHub リポジトリの既定ブランチ直下に `unpm-catalog.toml` を置き、公開準備ができたらリポジトリにトピック `unpm` を設定する。製品ごとの情報が正本。中央の一覧、別ブランチ、サイトのビルドは不要。1 リポジトリ 1 製品。

## 版と互換性

| 対象 | 例 | 意味 |
| --- | --- | --- |
| カタログ形式 | `schema = 1` | 必須の正整数。構文と意味の互換性を示す |
| この仕様書 | 1.0.0 | 先頭が schema。互換な拡張で minor、記述の訂正で patch を上げる |
| 配布形式 | `package-schema = 2` | ZIP 内の [管理情報](RELEASE.md) の形式 |
| 製品・同梱マネージャー | 2.2.0、1.0.0 | それぞれ独立した [SemVer](VERSIONING.md)。製品版は Releases、同梱版は管理情報で照合 |
| データ改訂 | Git コミット、各画像の SHA-256 | 説明・画像の差替えで schema を上げない |

v1 で許す拡張は省略しても挙動に影響しない `[extensions.<名前>]` 配下の情報に限る。読者は無視できる（例外として `[extensions].min-unpm` は旧クライアントが無視する一方、`2.5.0+` では厳格 SemVer 下限ゲートとして強制される）。実行・配布条件や必須項目の変更、既存キーの型・意味の変更は次の schema とする。通常の表は未知のキーを拒否する。版を省略したときや文字列の "1" を v1 と推測しない。探索では新しい未対応 schema を診断して当該製品だけを飛ばす。個別検査は非ゼロ終了。v1 の不正や取得失敗、重複 ID、不完全な検索では一括結果を確定しない。

## 例

```toml
schema = 1
id = "sample"
name = "Sample"
summary = { ja = "短い紹介", en = "Short summary" }
description = { ja = "製品の説明", en = "Product description" }

[platform.windows-x86_64]
package-schema = 2
directory = "Sample"
executable = "sample.exe"
files = ["sample.exe", "LICENSE"]
```

UTF-8、最大 65,536 バイト。任意としたもの以外は必須。文字数は Unicode スカラー値で数える。空白のみ、制御文字、双方向表示の埋め込み・分離制御文字は不可。

| キー | 型・条件 |
| --- | --- |
| id | 改名でも保持する一意の ID。`[a-z][a-z0-9-]{0,63}` |
| name | 表示名、100 文字以内 |
| homepage | 任意。資格情報を含まない HTTPS URI。紹介欄の「公式サイト」が開くページ。省略時や GitHub の時は「GitHub」と出す。配布元として使わない |
| summary / description | それぞれ ja と en の文字列表。各言語 140 / 2048 文字以内 |
| platform.windows-x86_64 | v1 の対応環境は x86_64-pc-windows-msvc。package-schema は整数 2 |
| directory | 新規配置時に親フォルダーの下に作るフォルダー名 |
| executable | files に含まれる起動ファイル名。末尾は .exe |
| files | 製品直下の管理対象ファイル名を最大128件列挙（フォルダーと1024件までは [v5](#v5フォルダー大きな配布物)）。UNPM と un-package.json は標準で加えるので記載不可。設定や利用者データを含めない |
| media | 任意。最大12件の配列テーブル。配列順に掲載。アイコンは最大1件 |

ファイル・フォルダー名は各1〜128文字の ASCII 英数字と `_ - .` のみ。先頭・末尾のドット、Windows デバイス名、英字大小だけ異なる重複は禁止。パスやコマンド・引数を起動対象に指定しない。

### 画像

`[[media]]` ごとに以下を指定する。英語向けの画像は標準の画像に続けて別の項目にし、ファイル名を `-en.png` で終えると英語表示で優先される。`home.png`（または `home-ja.png`）と `home-en.png` のように名前をそろえた組は、並び順が離れていてもよい。コードのライセンスから画像の利用許諾を推定しない。

| キー | 型・条件 |
| --- | --- |
| role | icon / screenshot / cover のいずれか |
| path | 同じリポジトリのルート相対パス。上記の名前を / で連結し全体で256文字以内。v1 は .png、8 MiB 以下、縦横それぞれ1〜4096画素 |
| sha256 | 配布する PNG 自体の SHA-256（小文字16進64桁） |
| credit / license | 帰属表示と利用条件の文字列。512 / 2048文字以内 |
| usage | 文字列配列。UNPM 取得・保存・縮小表示の unpm-cache-display-resize は必須。公式サイト転載・縮小を許可する場合だけ official-web-republish-resize を追加 |
| alt | 任意。ja と en の文字列表、各256文字以内 |

画像の差替えではダイジェストも同じコミットで更新する。表示側は取得したバイトを照合してからデコードし、失敗時は画像を表示しない。利用許諾は権利者に確認した範囲でのみ記述する。

`2.9.0` からは、アプリを選ぶと右の欄に `screenshot` が縮小されて並び、押すと大きく表示して左右に切り替えられる。`screenshot` がない時は `cover` を使う。1枚目を大きめに出すので、アプリの様子が最も伝わる画面を先頭に置く。`alt` は大きく表示した時の説明にも使う。

#### 用意する画像の目安（`2.9.0` 以降の表示）

迷ったら、画面の画像は **アプリの窓をそのまま撮った、横 1200 画素以上の PNG**、アイコンは **512×512 の透過 PNG** にする。

| | 画面（`screenshot` / `cover`） | アイコン（`icon`） |
| --- | --- | --- |
| 形式 | 静止画の PNG だけ。JPEG、WebP、GIF、SVG は不可。アニメーションは動かない | 同左 |
| 推奨の大きさ | 横 1200〜1920 画素。小さい画像を引き伸ばして合わせない | 512×512。最低 256×256 |
| 推奨の縦横比 | 横長の 16:10 前後（3:2〜16:9）。縦長も使える | 1:1 |
| 上限 | 8 MiB、縦横それぞれ 4096 画素 | 同左 |
| 枚数 | 言語ごとに 3〜5 枚が目安。右の欄に並ぶのは 5 枚までで、残りは「+2」のように数で示す | 1 枚 |

標準の窓（1180×760）での表示寸法は次のとおり。単位は表示倍率 100% の画素で、150% の画面ではその 1.5 倍の画素を使う。窓の大きさによって変わる。

| 場所 | 最大の大きさ |
| --- | --- |
| 右の欄の 1 枚目 | 約 319×198 |
| 右の欄の 2 枚目以降 | 約 74×46 |
| 押して大きく表示した時 | 約 802×524（`2.10.0` までは約 1124×654）。広い窓ではさらに大きい |
| アイコン | 50〜116 四方 |

- 画像を押すと、元の画面に重ねて大きく表示する（`2.10.0` までは窓全体が切り替わる）。
- 画像は切り抜かず、縦横比を保って枠に収める。縦長の画像は、右の欄では幅が狭くなる。
- 大きく表示する時は、長い辺を 1920 画素まで縮めて使う。それより大きくしても、きれいにはならない。横 1200 画素あれば、150% の画面でもほぼ等倍で出る。それより小さい画像は引き伸ばすので、ぼやける。
- 1 枚目は約 319 画素の幅でも内容が伝わる画面にする。細かい文字は、大きく表示した時に読めればよい。
- アイコンは周囲の透明な余白を除き、角を丸く切り抜いて表示する。四隅に大事な絵や文字を置かない。
- 窓が低い時や説明が長い時は、1 枚目も小さく並べるか、画像を出さない。
- 画面の画像がないアプリは、OGP 用の絵（1200×630 など）を PNG でリポジトリに置き、`role = "cover"` で指定できる。`screenshot` がない時だけ出る。UNPM は公式サイトの `og:image` を読みに行かない。
- 画像が出るのは単独版の「アプリ」画面。更新が届いているアプリでは、画像の代わりに更新内容を出す。アプリに同梱した UNPM では、アイコンだけを使う。

## 発見と検査

開発用 CLI をリポジトリ直下で実行する。

```sh
cargo run --locked --manifest-path apps/windows/Cargo.toml --bin unpm-catalog -- discover
cargo run --locked --manifest-path apps/windows/Cargo.toml --bin unpm-catalog -- check usagi/un-virtual-eye-tracker ../un-virtual-eye-tracker
```

- discover は匿名の GitHub リポジトリ検索 `user:usagi topic:unpm fork:false archived:false` を使う。100件ずつ最大1000件。所有者 ID 115972、ログイン名、公開状態、トピックを照合し、各リポジトリの HEAD から定義を読み込む。出力は ID 順の JSON（診断用）。画像と Releases は巡回しない。検索反映の遅れや通信制約があるため、検索結果だけで既存の登録を消さない。
- check は所有者/リポジトリとローカルルートを受け取り、TOML、画像の実体・ヘッダーとハッシュを検査する。最後に ZIP パスを加えると命名、ルート、管理対象全件、内部マニフェスト、各 SHA-256 も照合する。ZIP は 2 GiB 以下、管理ファイルの展開量は合計 2 GiB 以下。`schema = 4` 以前のカタログで、配布物が新しい UNPM を必要とするのに `min-unpm` が足りない場合も失敗とする。書き出し・実行は行わない。PNG の完全なデコードや、ローカル ZIP の公開元の証明は行わない。
- 発見は導入許可を意味しない。配布元は発見したリポジトリに固定し、既存の製品 ID とリポジトリ ID の対応は自動で付け替えない。導入時には [配布規約](RELEASE.md) の HTTPS 経由の資産 SHA-256 とマニフェスト照合が別途必要（Immutable Releases は任意の追加保護）。未対応の旧版は専用移行経路で扱う。GUI は CLI と共通の探索処理を使う。`catalog-v2` の最小紐付けでは製品 ID・リポジトリ ID・配布元（および必要に応じ起動対象）を固定し、管理対象ファイル集合は各リリースのマニフェストで検証する。


## GNU/Linux x86_64 と schema 2

Windows のみなら従来の `schema = 1` を使う。Linux がある場合は先頭の整数を `schema = 2` に変更し、下記を追加する。v2 は Linux 必須、Windows は任意。両 OS を提供する場合は v1 と同じ Windows 表を併記できる。説明・画像・探索・重複拒否の規則は共通。旧クライアントでは v2 の製品全体が見えなくなる。

```toml
[platform.linux-x86_64]
package-schema = 1
directory = "UN-AgentLink"
launch = "managed"
files = ["un-agent-link", "LICENSE", "README.md", "THIRD_PARTY_NOTICES.md"]
executables = ["un-agent-link"]
```

- 対象は `x86_64-unknown-linux-gnu`。Linux 配布形式 1 は版別ディレクトリ直下の tar.gz。カタログの schema、Windows ZIP の package-schema はそれぞれ独立している。
- `directory` は配置名の提案。明示した ROOT を優先する。`managed` は管理専用。カタログからコマンド、引数、設定パスやサービス名を渡すことはできない。
- `files` は重複のない通常ファイル名 1〜128 件（[v5](#v5フォルダー大きな配布物) は1024件まで）。共通の名前規則で各100バイト以内。`executables` はその非空の部分集合。実行ファイルは0755、その他は0644。管理 CLI、un-package.json、利用者データを含めない。
- Linux CLI は探索・梱包・検査でこの一般形式を扱う。実配置とサービス更新は現在 UN-AgentLink の上記構成と、旧版の `ual-ops` を files と executables の両方に追加した構成に限定する。Windows GUI では Windows 表のある製品だけを掲載する。Linux のコマンドは [Linux 版](apps/linux/README.md) を参照。

## Windows GUI

単独版はバックグラウンドでユーザー別の `UNPackageManager/catalog-v2` を読み（`catalog-v1` は非破壊の読み取り専用フォールバック）、保存済みの一覧を先に表示する。起動時に前回取得から10分以上経過していれば再検索する。「更新とカタログを確認」で再検索を要求できる。取得処理中の重複更新は拒否する。一覧と画像はそれぞれ一時ファイルから置換する。画像は一覧の全製品のアイコンと、選択した製品の最初のスクリーンショット（なければカバー）を SHA-256 ごとに保存する。画像だけの失敗では製品の導入を妨げない。

同梱起動は配置の更新確認を優先する。カタログ検索の失敗や画像の不足を配布候補なしと混同しない。初めて扱う製品は単独版で定義を取得してから登録する。UNVET も同じ扱いで、2.1.0 からの移行にもカタログの定義が必要になる。登録した製品の配布構成を変える場合は互換性の審査が必要になる。

## v3　UNPM 本体専用

[実例](unpm-catalog.toml) の製品 ID `un-packagemanager` と `usagi/un-packagemanager` の組だけに予約する。通常製品は v1 / v2 を引き続き使用する。v3 を読めない旧クライアントはスキップする。画像と説明の規則は共通。両プラットフォームの定義は必須で、ファイル名・順序・起動種別は実例と一致させる。

- Windows の単独 ZIP は直下に EXE と UNPM-NOTICES.md の2件を収録する。
- GNU/Linux は `un-packagemanager-VERSION-linux-x86_64/` 内に実行ファイルと4件の付属ファイルを収録する。
- 通常製品の配置・起動コマンドは使わない。取得先と名前はクライアントが固定する。カタログから URL や引数を受け取らない。[更新規約](RELEASE.md)を参照。

## v4　定型後処理（`[post-process]`）と `catalog-v2`

`schema = 4` は Windows（`platform.windows-x86_64`）・GNU/Linux（`platform.linux-x86_64`）のいずれか一方または両方を定義でき、任意の定型後処理 `[post-process]` を宣言できる。任意スクリプトやコマンド引数の指定はできない。`schema = 1..=3` で `[post-process]` を記述した場合は拒否される。

```toml
schema = 4
id = "sample"
name = "Sample"
summary = { ja = "短い紹介", en = "Short summary" }
description = { ja = "製品の説明", en = "Product description" }

[platform.windows-x86_64]
package-schema = 2
directory = "Sample"
executable = "sample.exe"
files = ["sample.exe", "LICENSE"]

[platform.linux-x86_64]
package-schema = 1
directory = "Sample"
launch = "sample"
files = ["sample", "LICENSE"]
executables = ["sample"]

[post-process]
shortcut-desktop = "on"
shortcut-start-menu = "optional"
launch = "optional"

[post-process.open-manual]
mode = "optional"
url = "https://example.com/manual"

[post-process.add-to-path]
mode = "optional"
commands = ["sample"]
```

- 各モードは `"off"`（既定・非表示）/ `"optional"`（導入前確認画面で同意切替）/ `"on"`（導入前確認画面に「標準」として明示）。
- Linux の `schema = 4` では `launch` に `"managed"` または `executables` に含まれる実行ファイル名を指定できる。
- `launch` は常駐サービス（`un-agent-link`）では指定不可。
- `open-manual.url` は資格情報を含まない HTTPS URI のみ許可する。
- `add-to-path.commands` は 1〜8 件。`un-packagemanager` / `un-packagemanager.exe` は予約名のため不可。宣言済みファイル／実行ファイルに対応している必要がある。Windows では `%LOCALAPPDATA%\UNPackageManager\bin` に中継シム EXE を配置し、GNU/Linux では `~/.local/bin` から `current/<cmd>` へのシンボリックリンクを作成する。
- 副作用は二相所有権台帳（`side-effects-v1`）に SHA-256 と配置 ID 付きで記録し、既存物・利用者編集物・他配置と共有中の項目は自動削除しない。

### `catalog-v2` の最小 binding

`catalog-v2/binding-<id>.json` は `(id, repository_id, repo)`（および任意の `executable`）のみを固定し、ファイル集合や `schema` 番号を固定しない。これにより `schema = 1/2` から `schema = 4` への更新や管理対象ファイル数の増減で全製品のカタログ更新が止まらない。1 製品の `repository_id` / `repo` 不一致が発生した場合も、当該製品だけを隔離して他の製品更新は継続する。既存の `catalog-v1` は読み取り専用フォールバックとして保全し削除しない。

UNPM 2.12.1 では、製品 ID `un-connect`、所有者 `usagi`（115972）、リポジトリ ID `698916230` に限り、`usagi/un-virtual-avatar-connect` と `usagi/un-connect` を同じ配布元として扱う。旧版 ZIP のマニフェストは変更しない。旧名が別 ID に再割当てされた場合は対象外。別製品の改名は自動承認されない。

## v5　フォルダー・大きな配布物

UNPM 2.7.0 以降で使える。`schema = 5` は v4 の内容に次を加える。

- `files` に `models/voice.onnx` のようなフォルダー付きの名前を書ける。区切りは `/`。全体で200文字以内、Linux は各区切りの間が100バイト以内。
- ファイル名に `+` を使える（例 `libstdc++-6.dll`）。
- `files` は1024件まで。
- 起動ファイル（Windows の `executable`、Linux の `launch`）は、これまでどおり製品直下に置く。
- 同じ名前をファイルとフォルダーの両方に使わない。Windows では、英字の大小だけが違うフォルダー名も重複とみなす。

`schema = 4` 以前でこれらを使うと拒否する。旧クライアントは知らない schema の製品だけを飛ばすが、知っている schema の中に読めない名前があると、一覧全体の更新を止めるためである。

`schema = 5` に変えた製品は、UNPM 2.6.2 以前の一覧で更新されない。UNPM 自身を 2.7.0 以降に更新すると、新しい版を選べる。Windows 版は起動中に自動で更新を準備し、次に開いたときに切り替わる。

展開後の合計だけが128 MiB を超える製品は `schema` を上げなくてもよい。その場合は `[extensions]` に `min-unpm = "2.7.0"` を記載する。旧クライアントには、その版が表示されない。

## v6　製品の保存領域（UNPM 2.12.0 以降）

v5 の通常製品で、必要な場合に限り冒頭を `schema = 6` に変更し、次のように記述する。配布物の `package-schema` は変わらない。v5 までの読者は v6 製品を読み飛ばすため、既存利用者への移行案内を先に行う。

```toml
[[storage]]
kind = "cache"
path = "texture-cache/v1"

[[storage]]
kind = "cache"
path = "pipeline-cache/v1"
```

- 任意の配列、最大32件。各項目は `kind` と `path` のみ。製品ごとに全配置で共有する標準データ領域からの相対名を使う。区切りは `/`、全体で160バイト以内。各要素は半角英数字・ハイフン・下線・ピリオドのみ。空要素、先頭・末尾のピリオド、大小文字を無視した重複と親子関係は禁止。
- `settings`、`user-data`、`credentials`、`logs` は保護対象。`cache` は再生成できるものに限定する。台帳、再送防止記録、履歴、原素材を含めない。この指定だけで削除権限は生じない。
- 最初の対応範囲は Windows 版 U.N. Avatar の上記2領域。GUI で新規導入した時点の宣言を配置に結び付ける。UNPM 側でも製品、配布元、標準位置、ファイル名と先頭の識別子を照合する。独自の保存先、未知の形式、別版の領域やリンクをたどって削除しない。導入時の記録がない旧配置や手動登録では、ローカルに取得済みのカタログで同じ製品と配布元を照合し、宣言があるときだけ削除を提案する。実行ファイル3点のハッシュ、登録内容、稼働状態を実行前にも確認する。この場合の同時削除は初期状態でオフ。
- アプリ本体は既存の配置情報で管理する。アンインストールでは配置フォルダー内のデータもごみ箱に移る。保護するユーザーデータは配置外に保存する。

### 既存のカタログを段階的に移行する

旧版での掲載を継続する場合、先頭の `schema` は 1、2、4、5 の元の値を維持する。上の例の見出しだけを次のように置き換える。

```toml
[[extensions.unpm-v6.storage]]
kind = "cache"
path = "texture-cache/v1"

[[extensions.unpm-v6.storage]]
kind = "cache"
path = "pipeline-cache/v1"
```

旧クライアントは任意拡張を無視し、2.12.0 からは v6 と同じ分類・検査を適用する。拡張内では空配列と未知のキーを拒否する。キャッシュ管理だけのために `min-unpm` を上げる必要はない。移行を終える場合は同一の変更で `schema = 6` にし、全項目を `[[storage]]` に移す。v6 との二重指定は禁止。旧版での掲載が必要な間は拡張形式を継続できる。

## ダウンロードページ（`2.9.0`）

紹介欄の「ダウンロード」が開くページを指定できる。省略すると、そのリポジトリの GitHub Releases を開く。2.8.0 以前はこの欄を無視する。

```toml
[extensions.links]
download = "https://example.org/download"
```

`download` は、資格情報を含まない HTTPS の URL。人が読むためのページで、UNPM 自身はここから取得しない。導入と更新は、これまでどおり GitHub Releases から行う。

## ほかのアプリが使うファイル（`2.9.0`、Windows）

AI アプリが起動する MCP サーバーのように、本体を閉じても残るファイルを申告できる。省略してもよい。2.8.0 以前はこの欄を無視し、そのファイルが使われている間は更新を待つ。

```toml
[extensions.used-by-others."sample-cli.exe"]
keep-running = true
what = { ja = "MCP サーバー", en = "MCP server" }
```

| キー | 型・条件 |
| --- | --- |
| 表の名前 | `platform.windows-x86_64` の `files` にある `.exe` か `.dll`。`executable` は指定できない |
| keep-running | 任意、既定は `false`。`true` なら、動いている古いファイルを脇へどけ、終了を待たずに更新する。古い方は、使われなくなった後に消す |
| what | 任意。画面に出す呼び名。ja と en、各40文字以内 |

`keep-running = true` は、次のすべてを満たす時だけ指定する。

- 起動した後に、配布したほかのファイルを読みに行かない。読むと、新旧の版が混ざる。
- 古いまま動き続けても、新しい版の本体や保存データと一緒に使える。

前の版へ戻す時は、この指定を使わず終了を待つ。申告がなくても、UNPM は使っているアプリの名前を調べて表示する。誤りのある欄は検査で拒否する。

## `first-run` 安全実行ゲート（`2.5.0`）

リモート `unpm-catalog.toml` には `first-run` の実行対象・引数・スクリプトを**記載しない**。すべての宣言は SHA-256 検証済みのリリースアーカイブ内部に限定する。

- **旧クライアント向け下限通知（M-21）**: `[extensions]` に `min-unpm = "2.5.0"`（厳格 SemVer、build metadata 不可）を記載できる。`2.0.0〜2.4.1` のパーサーは `[extensions]` を無視して互換性を保ち、`2.5.0+` では不正値を検証エラーとして拒否し、導入・更新開始前に下限検査を行う。
- **Windows `un-package.json` schema `3`**: 従来の `schema = 2` に加えて、`min_unpm`（必須強制の下限）、版固有 `executable`（`.exe` 限定・管理本体予約名不可・`files` 収録必須、M-22）、および `first_run` 配列（最大 8 件・既定 OFF のみ・`on` 不可）をサポートする。アーカイブ内マニフェストを先行検証して版ごとのファイル構成変更を許可し、追加ファイルが未管理の既存ファイルと衝突する場合は適用前に拒否する。
- **GNU/Linux `unpm-first-run.json`**: `schema = 1`・任意の `min_unpm`・`actions` 配列（`executable` は ELF 必須 / `posix-script` は BOM 禁止・CR 禁止・`#!` 必須、最大 8 件・既定 OFF のみ）。実行時の作業フォルダーは書き込み可能な製品別 `UNPM_APP_DATA_DIR`（`0700`）とし、`active_dir`（`UNPM_INSTALL_ROOT`）の変更は実行前後の `inspect_any` および版・ダイジェスト一致検査で検出する。Windows の実行時作業フォルダーは配置ルート（`root`）とし、`on_remove_hint_*` は `2.5.0` では入力検証のみ行い UI 表示は将来版に送る。`un-agent-link` 等の旧構成および `2.4.1` 導入済みの記録（`first_run` 欄欠落）との互換性を維持し、旧版に未対応宣言が含まれる場合は物理配置検査を妨げず `first-run` 読込のみエラーとする。
- **実行・同意・回復契約（R-19）**: スクリプトは 64 KiB 以下・厳格 UTF-8・制御/BiDi 文字拒否（PowerShell 非 ASCII は UTF-8 BOM 必須かつ単独 CR 拒否、POSIX は BOM/CR 禁止＋`#!` 必須）。同意は `(product_id, version, action_id, target, target_sha256, kind, args)` に暗号学的バインドする。状態は `side-effects-v1` と独立した `first-run-v1`（配置単位のロックで更新を直列化）に保存し、配置ロックを取得できた場合のみ中断された `running` を `unknown` へ昇格させ（実行中の照会や更新では変更しない）、`unknown` の自動再試行・自動再提示を行わない。親プロセス終了後は成否を問わず管理対象の Job Object（Windows）/ プロセスグループ（GNU/Linux）に属する背景プロセスを終了してパイプ保持・残留を防ぎ、プロセスグループから分離した子孫に対しても有期限ドレインにより待機を打ち切る（強制終了の待機も有期限）。
- **CLI 契約（Windows / GNU/Linux 共通）**: `install` / `update` は `first-run` を自動実行せず `FIRST_RUN_PENDING <placement-id> <action-id> <sha256>` を通知する（Linux）。Windows ランチャーからの委譲時も `first-run-*` は同期 CLI として標準入出力と終了コードをそのまま伝搬する。`first-run-status <id>` は `<action-id> <target> <state> <sha256>`（kebab-case）を出力し、`first-run-exec <id> <action-id> [--confirm-sha256 <sha256>]` は対象・引数・スクリプト全文を開示した上で確認値一致時のみ実行する（`completed` 以外は終了コード `1`、未知・重複・余剰・不足・非数値 ID などの用法エラーは stderr 出力のうえ終了コード `2`）。`unpm://` URI 起動からは `first-run` を実行しない。
