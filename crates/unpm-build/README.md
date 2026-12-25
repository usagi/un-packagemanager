# unpm-build

English · [日本語](#日本語)

Plan a release version and package a prebuilt app for [UNPackageManager](https://github.com/usagi/un-packagemanager). All operations run offline. Your build tool supplies the binaries and publishes the resulting archive.

## Choose a feature

```toml
[dev-dependencies]
unpm-build = { version = "2.1.1", features = ["linux"] }
```

This enables both formats. For Windows ZIP only, omit `features`. For GNU/Linux tar.gz only, add `default-features = false`. For version planning alone, disable defaults and omit `features`. A separate packaging tool such as an xtask uses `[dependencies]` instead.

## Plan a version

```rust
use unpm_build::{Version, versioning::next};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let history = ["1.0.0", "1.1.0-beta.1"].map(|s| s.parse::<Version>().unwrap());
    let version = next(&history, "minor", "beta")?;
    assert_eq!(version.to_string(), "1.1.0-beta.2");
    Ok(())
}
```

Include released and reserved versions. Choose the change level and release stage before building. Use the same product version in the app and its archive.

## Windows x64 ZIP

Copy [release.rs](https://docs.rs/crate/unpm-build/2.1.1/source/examples/release.rs) into your project's `examples/` directory. Replace `sample-app`, `example/sample-app` and the file list to match your app and its catalog entry.

1. Create separate `stage` and `out` directories. For this example, put only `sample-app.exe`, `LICENSE` and `THIRD_PARTY_NOTICES.md` in `stage`. Include the text of `UNPM-NOTICES.md` in the notices.
2. Extract the verified [Windows manager](https://github.com/usagi/un-packagemanager/releases/latest) outside both directories. Replace `MANAGER_EXE` with its executable path and `MANAGER_SHA256` with the trusted SHA-256 of the **executable**.
3. Run the command below. The last two arguments are the manager version and the product version, in that order.

```sh
cargo run --example release -- stage out MANAGER_EXE MANAGER_SHA256 2.0.0 1.1.0-beta.2
```

The example adds the manager and its manifest, verifies the ZIP and prints its tag, path and SHA-256. It rejects extra files, a manager digest mismatch or an existing output file.

### Folders and large packages

List a file in a folder as `models/voice.onnx`. Names may contain `+`. A package may hold 1024 files and 2 GiB, both packed and unpacked. The program that starts the app stays at the top.

Folders, `+`, or more than 128 MiB or 128 files need UNPM 2.7.0 or later as the bundled manager. The manifest then uses schema 3 and names that version. Use `schema = 5` in the [catalog](https://github.com/usagi/un-packagemanager/blob/main/CATALOG.md). Apps that call UNPM through the `un-packagemanager` crate need version 2.2.0 or later of it.

## GNU/Linux x86_64 tar.gz

Use a separate stage containing exactly the files below and an existing output directory. The manager runs separately on GNU/Linux.

```rust
use std::path::Path;
use unpm_build::LinuxPackage;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let package = LinuxPackage {
        id: "sample-app",
        version: "1.1.0-beta.2".parse()?,
        files: &["sample-app", "LICENSE", "THIRD_PARTY_NOTICES.md"],
        executables: &["sample-app"],
    };
    let asset = package.build(Path::new("stage"), Path::new("out"))?;
    package.verify(&asset.path)?;
    Ok(())
}
```

Executable files receive mode `0755`, other files `0644`. Check the target ABI separately.

## Release safety gate (opt-in)

Enable the `gate` feature to use the `unpm-gate` CLI (or `unpm_build::gate`) for explicit pre-release vulnerability audits, SPDX license policy checks, and deterministic `THIRD_PARTY_NOTICES.md` / JSON notice generation. It is never hooked into `build.rs` or release builds and works for both UNPM-packaged Rust apps and standalone Web (npm) apps.

```sh
cargo install unpm-build --version 2.1.1 --no-default-features --features gate --bin unpm-gate --locked
unpm-gate init --profile web --output unpm-gate.json
unpm-gate run --config unpm-gate.json --write
unpm-gate run --config unpm-gate.json --check
```

Profiles: `web`, `rust`, `hybrid`, `unpm-win`, `unpm-linux`. Default mode is `--check` (read-only). Use `--dry-run` to validate without writing or reading existing outputs. `run` evaluates both `audit` and `notices` in one pass, and `--report-json` is written on both pass and failure. Cargo collection prunes dependencies with `cargo tree` (optional `features`, `no_default_features`, `all_features`, `include_proc_macro`). Exceptions require a non-empty `reason` and an `expires` date (`YYYY-MM-DD`); expired exceptions fail closed.

## 日本語

[UNPackageManager](https://github.com/usagi/un-packagemanager) 向けの版番号を計算し、ビルド済みのアプリをオフラインで梱包します。製品のビルドと公開は呼び出し側で行います。

### 機能の選択と採番

冒頭の依存設定で Windows ZIP と GNU/Linux tar.gz の両方を生成できます。Windows のみなら `features` を省き、GNU/Linux のみなら `default-features = false` を追加します。採番のみなら既定機能を無効にして `features` を省きます。独立した xtask では `[dependencies]` に指定します。

公開済みと予約済みの版を `next` に渡します。上の例ではマイナー更新のベータ版を選び、次の版は `1.1.0-beta.2` です。製品と配布物には同じ版番号を使います。

### Windows x64 の ZIP

1. [release.rs](https://docs.rs/crate/unpm-build/2.1.1/source/examples/release.rs) を製品の `examples/` にコピーし、製品 ID、リポジトリ、ファイル一覧をカタログの定義に合わせます。
2. `stage` と `out` を別々に作成します。例では `stage` に `sample-app.exe`、`LICENSE`、`THIRD_PARTY_NOTICES.md` のみを置き、権利表示に `UNPM-NOTICES.md` の全文を含めます。
3. 検証済みの [UNPM 本体](https://github.com/usagi/un-packagemanager/releases/latest)を両フォルダーの外に展開します。上のコマンドの `MANAGER_EXE` と `MANAGER_SHA256` を実行ファイルのパスとその EXE の信頼済み SHA-256 に置き換えます。末尾は UNPM の版、製品の版の順です。

サンプルは UNPM と管理情報を同梱し、ZIP を検査してタグ、パス、SHA-256 を出力します。余分なファイル、EXE のハッシュ不一致、出力先の同名ファイルがあれば停止します。

### フォルダーと大きな配布物

フォルダーの中のファイルは `models/voice.onnx` のように列挙します。名前に `+` も使えます。1024ファイル、圧縮後と展開後のそれぞれ 2 GiB まで梱包できます。アプリを起動する実行ファイルは直下に置きます。

フォルダー、`+`、展開後128 MiB または128ファイルを超える内容のいずれかを使う場合は、UNPM 2.7.0 以降を同梱します。管理情報はスキーマ 3 になり、必要な UNPM の版を記録します。[カタログ](https://github.com/usagi/un-packagemanager/blob/main/CATALOG.md)は `schema = 5` にします。`un-packagemanager` クレートで UNPM を呼び出すアプリは、同クレートの 2.2.0 以降を使います。

### GNU/Linux x86_64 の tar.gz

上の `LinuxPackage` の例では、専用の `stage` に列挙した3ファイルだけを置き、出力用の `out` を作成します。UNPM は別置きです。実行ファイルは `0755`、その他は `0644` になります。対象の ABI は別途確認してください。

### リリース安全ゲート（オプトイン）

`gate` 機能を有効にすると、`unpm-gate` CLI（および `unpm_build::gate`）で脆弱性監査、SPDX ライセンス検査、決定的な `THIRD_PARTY_NOTICES.md` / JSON 出力を行えます。`build.rs` や通常のリリースパフォーマンス計測ビルドにはフックしません。UNPM 配布の Rust アプリだけでなく、独立した Web（npm）アプリでも単体利用できます。

`init --profile <web|rust|hybrid|unpm-win|unpm-linux>` でひな形を作成し、更新時は `--write`、検証時は既定の `--check`、出力に触れず検証する際は `--dry-run` を明示実行します。`run` は監査と集約の両方を最後まで検査し、`--report-json` は失敗時にも出力されます。Cargo 集約は `cargo tree` で実際に使われる依存に絞り込みます（任意の `features` / `no_default_features` / `all_features` / `include_proc_macro` を指定可能）。例外には `reason` と有効期限 `expires`（`YYYY-MM-DD`）が必須で、期限切れは失敗します。
