# Tonari

[English](README.md) · [インストール](#インストールして試す) · [利用ガイド](docs/guide.ja.md)

**いつもの Bash 設定で、起動は速く、補完は fish 風に。**

Tonari は Rust 製の高速で軽量な Bash 互換シェルです。macOS と Linux で普段のログインシェルとして使えます。

Mac で zsh の起動を待つのがもどかしくて、Tonari を作りました。欲しかったのは、細かい設定なしで Bash の手軽さと fish の補完を両方使えるシェルです。

![Starship を使った Tonari で ls src/ に続く薄い補完候補と Tab を2回押した後の一覧を表示](docs/media/tonari.png)

<details>
<summary>設定なしでログインし、パス補完と履歴検索を使う（18秒）</summary>

![ディレクトリを確定し、s/e/high を src/editor/highlight.rs に展開して履歴から Git コマンドを実行](docs/media/vanilla.gif)

</details>

<details>
<summary>Starship の Powerline 風プロンプトで候補を絞り込む（12秒）</summary>

![47件の候補を2件に絞り、session.rs を選んでコマンドを実行](docs/media/starship.gif)

</details>

## 速度とメモリ使用量・1.0.0

- **普段の操作**　起動や Tab 補完など4つの操作で、Bash の **約1.5〜7.2倍**（Linux）、**約2.5〜21.9倍**（macOS）の速さでした。
- **スクリプト**　Linux での独自テスト125項目すべてで Bash より速く、**中央値で6.8倍**。ksh93 や dash と比べても、ほとんどの項目で上回りました。
- **メモリ**　Linux で測った全29項目で、**RSS の中央値が Bash を下回りました**。

[![5シェルの実行時間の中央値。Tonari は整数1万個の加算が3.070 ms、1,000行のログ集計が1.531 ms](docs/media/speed.png)](docs/benchmarks.md#preview-five)

<details>
<summary>ループ、ログ集計、関数呼び出し、起動の速さを比較する（20秒）</summary>

![Tonari、Bash、zsh、ksh93、dash の実行時間を比較](docs/media/speed.gif)

</details>

<details>
<summary>Linux と macOS での操作別の時間を見る</summary>

ログインプロファイルを読み込まずに測った中央値です。パスの補完にはファイルが1,000件あるディレクトリを使いました。動画では操作を追えるように入力を遅くしていますが、測定時はキー入力の間に待ち時間を入れていません。

#### Linux (x86-64, WSL2)

| 結果が表示されるまでの時間 | Tonari | Bash 5.2.37 |
|---|---:|---:|
| ログインシェルを起動してプロンプトを表示 | **0.500 ms** | 1.100 ms |
| 起動してパスを補完し、`echo` を実行 | **1.182 ms** | 1.798 ms |
| ファイル名1万件の共通部分を Tab で補完 | **2.735 ms** | 4.723 ms |
| PATH 上のコマンド名1万件の共通部分を Tab で補完 | **17.592 ms** | 126.055 ms |

#### macOS (Apple M1)

| 結果が表示されるまでの時間 | Tonari | Bash 5.3.20 |
|---|---:|---:|
| ログインシェルを起動してプロンプトを表示 | **3.223 ms** | 7.994 ms |
| 起動してパスを補完し、`echo` を実行 | **3.860 ms** | 79.008 ms |
| ファイル名1万件の共通部分を Tab で補完 | **4.229 ms** | 92.465 ms |
| PATH 上のコマンド名1万件の共通部分を Tab で補完 | **89.078 ms** | 221.047 ms |

履歴10万件を読み込んでから `q` を入力すると、最も古い履歴が Linux では **0.221 ms**、macOS では **0.316 ms** で候補として表示されました。

</details>

<details>
<summary>5シェルのスクリプト比較と公開ベンチマーク（Linux）</summary>

独自テストで Tonari が速かったのは、Bash 比で125項目中125項目、ksh93 比で124項目中123項目、dash 比で15項目中14項目、zsh 比で15項目中15項目です。上のグラフは [hyperfine](https://github.com/sharkdp/hyperfine) で別途測定しました。

5シェル共通の項目で比べると、Tonari の速さは **Bash の約1.1〜3.3倍**でした。表はベンチマークごとの倍率の中央値です。1.00倍はほぼ同速です。

| ベンチマーク | 件数 | 対 Bash | 対 zsh | 対 ksh93 | 対 dash |
|---|---:|---:|---:|---:|---:|
| ShellBench | 47 | 3.28倍 | 3.17倍 | 1.34倍 | 1.19倍 |
| Koala | 12 | 1.12倍 | 1.97倍 | 1.02倍 | 1.00倍 |
| UnixBench | 4 | 1.23倍 | 1.82倍 | 1.15倍 | 1.00倍 |

</details>

<details>
<summary>メモリ使用量を Bash と比較する（Linux x86-64、WSL2）</summary>

| 入力待ちの RSS 中央値（KiB） | Tonari | Bash 5.2.37 |
|---|---:|---:|
| 履歴5万件を保存して起動 | 3,948 | 9,508 |
| 同じシェルで `history 3` を実行した後 | 8,024 | 9,508 |
| 履歴なしで起動 | 2,840 | 3,680 |
| 補完候補2万件の一覧を3回開閉した後 | 4,564 | 4,852 |

対話操作4項目とスクリプト25項目（初回実行後）を測定しました。共有分を按分した場合（PSS）は、Bash のほうが小さい項目もあります。[測定条件と全結果](docs/benchmarks.md#preview-memory)

</details>

<details>
<summary>過去の macOS での測定結果（Apple M1）</summary>

Apple M1 での再測定では、[25 項目中 22 項目](docs/benchmarks.md#scalar-memory-20261216)で初回実行後のメモリ使用量が Bash を下回りました。

| [入力待ちの物理メモリ使用量](docs/benchmarks.md#idle-memory-20261216)（Apple M1、macOS での中央値） | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| 履歴なし | 1,184 KiB | 2,736 KiB |
| 保存した履歴 5 万件 | 2,400 KiB | 7,024 KiB |
| 補完候補 2 万件の一覧を 3 回開閉した後 | 2,528 KiB | 4,240 KiB |

</details>

リリース前の測定結果・バージョン・再現手順（[Linux](docs/benchmarks.md#preview-five)・[macOS](docs/benchmarks.md#preview-macos)）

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

## 謝辞

スクリプトの動作は [GNU Bash](https://www.gnu.org/software/bash/) をお手本に、対話補完は [fish](https://fishshell.com/) に学びました。[ksh93](https://github.com/ksh93/ksh) からは、[サブシェルで不要なプロセス生成を省く設計](docs/ksh93.md#ja)を学びました。

候補の絞り込みには [fzf](https://github.com/junegunn/fzf)、差分描画には [Neovim](https://neovim.io/)、文字列の検索や分割には [ripgrep](https://github.com/BurntSushi/ripgrep) と [Align](https://github.com/sanohiro/align) を参考にしました。各プロジェクトを支える皆さんに感謝します。

## ライセンス

[MIT](LICENSE)
