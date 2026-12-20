# Tonari

[English](README.md) · [インストール](#インストールして試す) · [利用ガイド](docs/guide.ja.md)

**いつもの Bash 設定で、起動は速く、補完は fish 風に。**

Tonari は Rust 製の高速で軽量な Bash 互換シェルです。macOS と Linux で普段のログインシェルとして使えます。

Mac で zsh の起動を待つのがもどかしくて、Tonari を作りました。欲しかったのは、細かい設定なしで Bash の手軽さと fish の補完を両方使えるシェルです。

![Starship を使った Tonari で ls src/ の薄い候補と Tab を2回押した後の候補一覧を表示](docs/media/tonari.png)

<details>
<summary>ログイン・補完・履歴を見る（17秒）</summary>

![ディレクトリの候補を確定し、省略パスを展開して保存履歴を検索](docs/media/vanilla.gif)

</details>

<details>
<summary>Starship で候補を絞り込む（12秒）</summary>

![ソースの候補47件を2件に絞り、ディレクトリを選択](docs/media/starship.gif)

</details>

<details>
<summary>起動、ログ集計、UnixBench のシェル処理を比較する（20秒）</summary>

![初回プロンプト、起動と終了、ログ集計、UnixBench の8並列処理](docs/media/speed.gif)

</details>

操作が追えるように入力間隔を調整しています。速度は別に計測しました。

## 1.0.0 プレビュー

Linux x86-64（WSL2）では ShellBench の**比較可能な68件すべてで zsh 5.9 を上回りました**。処理量が zsh の2倍以上だったのは、Linux で **68件中36件**、Apple M1 で **67件中46件**です。

| zsh 5.9 に勝った件数 / 比較可能な件数 | Linux x86-64（WSL2） | macOS（M1） |
|---|---:|---:|
| [ShellBench](https://github.com/shellspec/shellbench) | **68 / 68** | **65 / 67** |
| [Koala](https://github.com/kbensh/koala/tree/268b8de57d4e335e7e0f6fa8b2c73991e68c0c29/oneliners/scripts) | **12 / 12** | **8 / 12** |

実行順を入れ替えても処理量の比が両方で1.05以上なら勝ちとしました。残りは僅差か実行順による逆転でした。[全結果・僅差・除外理由・再現手順](docs/benchmarks.md#public-preview)

### 対話操作

WSL2 で Linux x86-64 配布用ビルド（musl）と Bash を設定ファイルなしで起動し、各操作の結果が疑似端末に届くまでを60回測った中央値です。

| 操作 | Tonari | Bash |
|---|---:|---:|
| ログインシェルの起動から初回プロンプトまで | 0.580 ms | 1.141 ms |
| 最初の1文字を表示 | 0.084 ms | 0.098 ms |
| 1,000ファイルから Tab で1件を補完 | 0.403 ms | 0.345 ms |
| Enter で `echo` の結果を表示 | 0.411 ms | 0.132 ms |
| ↑ で直前のコマンドを表示 | 0.087 ms | 0.078 ms |

### スクリプト実行

UnixBench のシェルスクリプトを WSL2 で8並列実行しました。起動から終了までの中央値です。

| Tonari | dash | ksh93 | Bash | zsh |
|---:|---:|---:|---:|---:|
| **9.603 ms** | 9.770 ms | 10.719 ms | 11.292 ms | 17.594 ms |

<details>
<summary>ログ集計（hyperfine）と UnixBench をグラフで比較</summary>

[![ログ集計は ksh93 が 1.576 ms、Tonari が 2.077 ms。8並列は Tonari が 9.603 ms、dash が 9.770 ms](docs/media/speed.png)](docs/benchmarks.md#readme-preview)

</details>

[測定値・バージョン・再現手順](docs/benchmarks.md#readme-preview) · [その他のベンチマーク](#速度)

## fish 風の補完と履歴検索

- **入力中に候補を表示** — 履歴が空でも、`Projects/` があれば `cd Pr` に続く `ojects/` が薄く表示されます。→ で候補全体を、Alt-F で次の引数だけを取り込めます。
- **パスを省略** — `cat s/b/c/ker` + Tab で `cat src/backend/cuda/kernel.cu` のように、途中の階層もまとめて補完できます。
- **候補を絞り込む** — Tab で一覧を表示し、もう一度 Tab で選択。[Ctrl-S で絞り込み、Esc で取り消し](docs/guide.ja.md#completion)。
- **履歴を検索** — Ctrl-R → Tab → `ssh 15432` で、別の端末の履歴も語順を問わず検索できます。

## Bash と共存できるログインシェル

`/bin/bash` を残したまま、[Tonari をログインシェルに設定](docs/guide.ja.md#login)できます。再ログイン後の `$SHELL` は `…/libexec/tonari/bash` なので、末尾の名前で判別するツールには Bash として見えます。スクリプトからは `$BASH_VERSION` も参照できます。

**多くのツールで Bash 用の設定をそのまま使えます。** たとえば [nvm、bash-completion、Starship](docs/guide.ja.md#starship) は、ツール側で Tonari に個別対応する必要がありません。

### macOS で Homebrew を使っている場合

`~/.bashrc` で Homebrew 版 Bash をパスで判定していると、Tonari ではその条件が偽になります。次のコマンドで探せます。

```sh
grep -n 'bin/bash' ~/.bashrc
```

下の 1 行目のような行があれば、バージョンでの判定に書き換えてください。Tonari は Bash 5.2 として通り、macOS 標準の Bash 3.2 は対象外のままです。

```diff
-if [[ $BASH -ef /opt/homebrew/bin/bash ]]; then
+if (( BASH_VERSINFO[0] >= 5 )); then
```

パスの判定を残す場合は、`if` の中のコマンドを [`~/.config/tonari/rc`](docs/guide.ja.md#settings) にも書きます。

## インストールして試す

[macOS](docs/install.ja.md#macos) · [Debian / Ubuntu / WSL2](docs/install.ja.md#apt) · [Fedora / openSUSE](docs/install.ja.md#rpm) · [ソースから](docs/install.ja.md#source)

- `tonari` で `~/.bashrc` を読み込んで起動。`exit` で元のシェルに戻れます。ログインシェルの変更は不要です。
- [スクリプトを試す](docs/guide.ja.md#scripts)なら `tonari ./build.sh`。

## Bash・POSIX sh との互換性

Bash の構文と動作を Rust で一から実装しました。[CI](.github/workflows/posix-shell.yml) では GNU Bash 5.2.21（Ubuntu 24.04 標準）と 5.3.20 を比較対象にし、`sh` モードで POSIX の動作も検証しています。

| 外部テスト・実行例（抜粋） | 対象 | 結果 |
|---|---|---|
| GNU Bash 5.3 回帰テスト | `run-quote`・`run-extglob`・`run-procsub` など | 26 組で期待出力と一致 |
| yash | POSIX シェル（`sh`） | 11,034 / 11,079 件合格（99.6%） |
| Oils | 拡張パターン照合（`extglob-match`） | 全 29 件合格 |
| bensch | 対話操作（`posix_core`） | 全 119 件合格 |
| [Pnut](docs/compatibility.md#pnut) | シェルで動く C コンパイラ | 自己コンパイルの出力がバイト単位で一致 |
| brainbash | Bash 製の Brainfuck 処理系 | 無改変で `A` を出力 |

[テスト全体の結果](docs/compatibility.md#external-results) · [Bash との違い](docs/compatibility.md#intentional-differences)

## 速度

Apple M1 で起動済みのシェルを比較すると、[測定した 25 項目](docs/benchmarks.md#idle-memory-20261216)すべてで初回実行時間の中央値が Bash を下回りました。

| 操作（Apple M1、macOS での中央値） | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| [ログインからプロンプト表示まで（bash-completion あり）](docs/benchmarks.md#scalar-memory-20261216) | 32.8 ms | 57.7 ms |
| [Tab から候補 8 件目の表示まで（シンボリックリンク 4,000 件）](docs/benchmarks.md#completion-grid) | 2.68 ms | 38.11 ms |
| [nvm を読み込んで起動し、`node --version` を実行](docs/benchmarks.md#expansion-command-review) | 204 ms | 259 ms |

## メモリ使用量

Apple M1 での再測定では、[25 項目中 22 項目](docs/benchmarks.md#scalar-memory-20261216)で初回実行後のメモリ使用量が Bash を下回りました。

| [入力待ちの物理メモリ使用量](docs/benchmarks.md#idle-memory-20261216)（Apple M1、macOS での中央値） | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| 履歴なし | 1,184 KiB | 2,736 KiB |
| 保存した履歴 5 万件 | 2,400 KiB | 7,024 KiB |
| 補完候補 2 万件の一覧を 3 回開閉した後 | 2,528 KiB | 4,240 KiB |

## 謝辞

スクリプトの動作は [GNU Bash](https://www.gnu.org/software/bash/) をお手本に、対話補完は [fish](https://fishshell.com/) に学びました。[ksh93](https://github.com/ksh93/ksh) からは、[サブシェルで不要なプロセス生成を省く設計](docs/ksh93.md#ja)を学びました。

候補の絞り込みには [fzf](https://github.com/junegunn/fzf)、差分描画には [Neovim](https://neovim.io/)、文字列の検索や分割には [ripgrep](https://github.com/BurntSushi/ripgrep) と [Align](https://github.com/sanohiro/align) を参考にしました。各プロジェクトを支える皆さんに感謝します。

## ライセンス

[MIT](LICENSE)
