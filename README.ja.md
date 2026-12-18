# Tonari

[English](README.md) · [利用ガイド](docs/guide.ja.md)

**いつもの Bash 設定で、fish のような補完を。** Tonari は macOS と Linux で動く、Rust 製の高速で軽量な Bash 互換シェルです。

Mac で zsh の起動を待つのがもどかしくて、Tonari を作りました。欲しかったのは、細かい設定なしで Bash の手軽さと fish の補完を両方使えるシェルです。

## インストールして試す

[macOS](docs/install.ja.md#macos) · [Debian / Ubuntu / WSL2](docs/install.ja.md#apt) · [Fedora / openSUSE](docs/install.ja.md#rpm) · [ソースから](docs/install.ja.md#source)

- `tonari` で `~/.bashrc` を読み込んで起動。`exit` で元のシェルに戻れます。ログインシェルの変更は不要です。
- [スクリプトを試す](docs/guide.ja.md#scripts)なら `tonari ./build.sh`。

## 補完と履歴

- `Projects/` があれば、履歴が空でも `cd Pr` の続きが薄く表示されます。→ で候補全体を、Alt-F で次の引数だけを取り込めます。
- `cat s/b/c/ker` + Tab で `cat src/backend/cuda/kernel.cu` のように、パスの各階層をまとめて補完できます。
- 候補が複数なら、もう一度 Tab で選択。[Ctrl-S で絞り込み、Esc で取り消し](docs/guide.ja.md#completion)。
- Ctrl-R → Tab → `ssh 15432` で、別の端末の履歴も語順を問わず検索できます。

## Bash・POSIX sh との互換性

`/bin/bash` を残したまま、Tonari を[ログインシェル](docs/guide.ja.md#login)にできます。nvm・bash-completion・Starship は [Bash 用の設定](docs/guide.ja.md#starship)で動きます。

Bash の構文と動作を Rust で一から実装しました。[CI](.github/workflows/posix-shell.yml) では GNU Bash 5.2.21（Ubuntu 24.04 標準）と 5.3.20 を比較対象にし、`sh` モードで POSIX の動作も検証しています。

| 外部テスト・実行例（抜粋） | 対象 | 結果 |
|---|---|---|
| GNU Bash 5.3 回帰テスト | `run-quote`・`run-extglob`・`run-procsub` など | 26 組で期待出力と一致 |
| yash | POSIX シェル（`sh`） | 11,034 / 11,079 件合格（99.6%） |
| Oils | 拡張パターン照合（`extglob-match`） | 全 29 件合格 |
| bensch | 対話操作（`posix_core`） | 全 119 件合格 |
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

---

Tonari 独自のコードとドキュメントは [MIT ライセンス](LICENSE) です。依存ライブラリや外部のテスト資料には各ライセンスが適用されます。
