# rig Engine Specification v0.1

## 1. 設計理念（Core Philosophy）

`rig` は単体のゲームエンジンではなく、**Linuxの設計思想に基づく「ゲーム用の極小土台（Microkernel）＋ パッケージエコシステム」**である。

### 絶対に守る4つの原則
1. **土台はゲームを知らない（Zero Domain Logic in Core）**
   `rig-core` はエンティティ状態の保持・イベント中継・プロセス管理のみを行う。描画、3D/2D数学、物理、時計（FPS制御）、入力解釈、オーディオは一切コアに含めない。
2. **1部品 ＝ 1責務（Do One Thing Well）**
   すべての機能は外部パッケージとして提供する。役割を「〜と〜をする」と2つ以上並べて説明する必要がある場合は、必ず別パッケージへ分割する。
3. **部品間の直接通信禁止（Bus-Only Communication）**
   すべての部品は `rig-core`（ローカルソケット＋NDJSON）のみを介して通信する。これにより、実装言語の自由度と部品の差し替え互換性を保つ。
4. **契約の後方互換性（Schema Evolution）**
   標準スキーマは既存フィールドの削除・型変更を行わない。拡張は省略可能フィールドの追加、または新バージョン（例：`v2`）の並存で行う。

---

## 2. リポジトリ構成（開発用モノレポ）

初期開発は単一リポジトリで管理するが、`core/` と `packages/*` は完全に分離し、各パッケージをそのまま独立Gitリポジトリへ切り出せる構造を維持する。

```text
rig-engine/
├── SPEC.md                     # 本仕様書
├── core/                       # 土台本体（Rust Workspace）
│   ├── Cargo.toml
│   ├── rig-proto/              # NDJSONメッセージ・rig.toml・pkg.tomlの型定義
│   ├── rig-core/               # 状態ストア＋ソケット中継デーモン
│   └── rig-cli/                # `rig` コマンド本体
├── packages/                   # 公式スターター部品群（すべて外部パッケージ扱い）
│   ├── clock-fixed/            # 60Hzで sys.tick を発行
│   ├── input-kbd/              # sys.key を std.input.axis.v1 へ変換
│   ├── move-3d/                # 入力とTickからプレイヤー座標を更新
│   ├── cam-follow/             # 対象エンティティを追従するカメラ座標を計算
│   └── view-3d-web/            # WebSocket + Three.js によるブラウザ3D描画デーモン
└── examples/
    └── walk-3d/                # 5部品を配線した3D歩行デモ
        └── rig.toml
```

### コア肥大化防止ガイドライン
- **言語**: Rust（安定した単一バイナリ配布と並行通信の安全性を重視）。
- **依存クレート最小化**: `tokio`, `serde`, `serde_json`, `toml`, `clap` 等の標準的な最小構成に留める。
- **規模目安**: `rig-core` 本体は概ね 500〜800行程度に収まる簡潔さを維持する。機能追加時は「外部パッケージとして実装できないか」を先に検討する。

---

## 3. CLI仕様（`rig` コマンド）

`rig` は開発者とAIエージェント共通の操作インターフェースとして機能する。

| コマンド | 動作 |
| :--- | :--- |
| `rig init [dir]` | 空のプロジェクトと初期 `rig.toml` を生成する（土台のみ、部品なし） |
| `rig add <source>` | 部品を導入し、`rig.toml` と `rig.lock` を更新して互換性を検査する |
| `rig rm <name>` | 指定した部品をプロジェクトから除外する |
| `rig ls` | 導入済み部品、提供Capability（`provides`）、読み書き契約を一覧表示する |
| `rig check` | 契約整合性（Capability衝突・未接続スキーマ・ランタイム存在）を検証する |
| `rig up` | `rig-core` を起動し、`rig.toml` の初期エンティティを投入後、各部品を起動する |
| `rig inspect` | 実行中 `rig-core` の全ワールド状態（エンティティ・コンポーネント）をJSON出力する |
| `rig set <entity> <comp> <json>` | 実行中の指定コンポーネントを直接更新する（AI操作・デバッグ用） |
| `rig emit <topic> <json>` | 実行中のバスへ一過性イベントを注入する（AI自動テスト・入力注入用） |

### `rig add` の取得元フォーマット
1. **ローカルパス**: `rig add path:../../packages/view-3d-web`（MVP最優先）
2. **Gitリポジトリ**: `rig add git:https://github.com/owner/repo[#ref]`
3. **レジストリ短縮名**: `rig add view-3d-web`（将来の中央/ローカルインデックスJSON解決）

---

## 4. IPCプロトコル仕様 v0.1（言語非依存）

### 接続方式と起動環境変数
- **トランスポート**: ローカルTCP（デフォルト `tcp://127.0.0.1:7700`、ポート自動割当または指定可）。Linux/macOSでは将来的に `unix://` ソケットへ拡張可能なURI形式を採用する。
- **フレーミング**: **NDJSON**（UTF-8、1メッセージ1行、`\n` 区切り）。
- **環境変数**: `rig up` は子プロセス起動時に以下を注入する。
  - `RIG_ADDR`: 接続先アドレス（例：`127.0.0.1:7700`）
  - `RIG_MODULE`: モジュール名（例：`move-3d`）

### メッセージ定義

#### 1. 部品 / CLI → `rig-core`
```json
// 接続宣言と購読開始（ワイルドカード "*" で全購読可）
{"op":"hello","module":"move-3d","version":"0.1.0","sub":["sys.tick","std.input.axis.v1","std.transform.v1","tag.controllable"]}

// コンポーネントの作成・更新（エンティティが無ければ自動生成）
{"op":"set","entity":"player","component":"std.transform.v1","value":{"pos":[0,0.5,-1],"rot":[0,0,0],"scale":[1,1,1]}}

// コンポーネントまたはエンティティの削除（component省略時はエンティティ全体削除）
{"op":"del","entity":"player","component":"tag.controllable"}

// 一過性イベントの発行（状態ストアには保存しない）
{"op":"emit","topic":"sys.key","payload":{"code":"KeyW","down":true}}

// ワールド全体の現在状態を取得
{"op":"inspect"}
```

#### 2. `rig-core` → 部品 / CLI
```json
// hello直後またはinspect応答で返す全状態スナップショット
{"op":"snapshot","entities":{"player":{"std.transform.v1":{"pos":[0,0.5,0],"rot":[0,0,0],"scale":[1,1,1]}}}}

// 購読中コンポーネントの変更通知（発信元自身へのエコーバックは原則除外）
{"op":"patch","entity":"player","component":"std.transform.v1","value":{"pos":[0,0.5,-1],"rot":[0,0,0],"scale":[1,1,1]}}

// 購読中コンポーネントの削除通知
{"op":"removed","entity":"player","component":"tag.controllable"}

// 購読中イベントの配信
{"op":"event","topic":"sys.tick","payload":{"tick":42,"dt":0.0166}}

// エラー応答
{"op":"error","code":"invalid_json","message":"expected valid JSON object"}
```

### プロセス障害の隔離（クラッシュ耐性）
- いずれかの外部部品プロセスが異常終了しても、`rig-core` 自体は停止せず稼働を継続する。
- `rig up` の親プロセスは異常終了した部品名と終了コードをログ出力し、他の部品（または `rig inspect`）は引き続き動作可能とする。

---

## 5. 標準データ契約（Standard Schemas v1）

3D座標系は **右手系・Y-up（+X:右、+Y:上、-Z:奥）**、角度は人間・AIの可読性を優先し **度数法（deg）の `[pitch, yaw, roll]`** を採用する。

### コンポーネント（状態ストアに保持）
```json
// std.transform.v1
{
  "pos": [0.0, 0.5, 0.0],
  "rot": [0.0, 0.0, 0.0],
  "scale": [1.0, 1.0, 1.0]
}

// std.mesh.v1（MVPは基本プリミティブのみ）
{
  "kind": "box",          // "box" | "plane" | "sphere"
  "size": [1.0, 1.0, 1.0],
  "color": "#4ade80"
}

// std.camera.v1
{
  "active": true,
  "fov_deg": 60.0,
  "look_at": [0.0, 0.5, 0.0]
}

// std.input.axis.v1
{
  "move": [0.0, 0.0, 0.0], // [右+, 上+, 奥-] の入力ベクトル
  "turn": 0.0
}

// tag.controllable（操作対象マーカー）
true

// cam.target（カメラ追従対象エンティティID）
"player"
```

### イベントトピック（一過性）
```json
// sys.tick
{"tick": 1, "dt": 0.016666}

// sys.key
{"code": "KeyW", "down": true}
```

---

## 6. マニフェスト仕様

### パッケージ定義（`pkg.toml`）
各パッケージのルート直下に配置する。

```toml
[package]
name = "view-3d-web"
version = "0.1.0"
description = "Browser-based 3D renderer daemon via WebSocket and Three.js"
provides = ["renderer-3d", "input-source-key"]

[contracts]
reads  = ["std.transform.v1", "std.mesh.v1", "std.camera.v1"]
writes = ["sys.key"]

[runtime]
cmd = ["node", "server.js"]
```

### プロジェクト配線ファイル（`rig.toml`）
```toml
[project]
name = "walk-3d"
core = "0.1"
addr = "127.0.0.1:7700"

[packages]
clock-fixed = { path = "../../packages/clock-fixed" }
input-kbd   = { path = "../../packages/input-kbd" }
move-3d     = { path = "../../packages/move-3d" }
cam-follow  = { path = "../../packages/cam-follow" }
view-3d-web = { path = "../../packages/view-3d-web" }

[[entities]]
id = "ground"
"std.transform.v1" = { pos = [0, 0, 0], rot = [0, 0, 0], scale = [1, 1, 1] }
"std.mesh.v1"      = { kind = "plane", size = [20, 0.1, 20], color = "#334155" }

[[entities]]
id = "player"
"std.transform.v1" = { pos = [0, 0.5, 0], rot = [0, 0, 0], scale = [1, 1, 1] }
"std.mesh.v1"      = { kind = "box", size = [1, 1, 1], color = "#4ade80" }
"tag.controllable" = true

[[entities]]
id = "main_cam"
"std.transform.v1" = { pos = [0, 6, 10], rot = [0, 0, 0], scale = [1, 1, 1] }
"std.camera.v1"    = { active = true, fov_deg = 60.0, look_at = [0, 0.5, 0] }
"cam.target"       = "player"
```

### 互換性検証ルール（`rig check` / `rig add` / `rig up`）
1. **Capability衝突**: 複数パッケージの `provides` が重複した場合はエラーで通知する（明示的な入れ替えを促す）。
2. **契約未接続警告**: あるパッケージが `reads` に挙げたスキーマを、どのパッケージも `writes` しておらず初期エンティティにも存在しない場合は警告を表示する（ヘッドレスやAI手動注入を妨げないため停止はしない）。
3. **ランタイム検証**: `[runtime].cmd[0]` が実行可能か事前確認する。

---

## 7. MVP 5部品の責務定義（言語非依存の実証）

| パッケージ | 推奨実装言語 | `reads` | `writes` | 唯一の責務 |
| :--- | :--- | :--- | :--- | :--- |
| `clock-fixed` | Rust | — | `sys.tick` | 60Hzで `sys.tick` を発行するだけ |
| `input-kbd` | Python | `sys.key` | `std.input.axis.v1` | WASDの押下状態を正規化ベクトルへ変換するだけ |
| `move-3d` | Rust | `sys.tick`, `std.input.axis.v1`, `std.transform.v1`, `tag.controllable` | `std.transform.v1` | 操作対象エンティティの座標を更新するだけ |
| `cam-follow` | Python | `std.transform.v1`, `std.camera.v1`, `cam.target` | `std.transform.v1`, `std.camera.v1` | 対象の後方斜め上へカメラを追従させるだけ |
| `view-3d-web` | Node.js + Three.js | `std.transform.v1`, `std.mesh.v1`, `std.camera.v1` | `sys.key` | HTTP/WSでブラウザ描画し、生キー入力を送り返すだけ |

---

## 8. 実装フェーズと完了条件（Definition of Done）

### 実装順序
- **Phase 1（土台）**: `core/`（`rig-proto`, `rig-core`, `rig-cli`）を実装し、`rig inspect` / `rig set` / `rig emit` の疎通テストを通す。
- **Phase 2（ロジック部品）**: `clock-fixed`, `input-kbd`, `move-3d`, `cam-follow` を作成し、ヘッドレス環境で `rig emit sys.key` によるプレイヤー移動を検証する。
- **Phase 3（3D表示部品）**: `view-3d-web` を作成し、`examples/walk-3d` で `rig up` によるブラウザ3D表示とWASD操作を完成させる。

### MVP完了条件（すべて満たすこと）
1. `rig init` → `rig add path:...` で5部品を導入でき、`rig check` が通る。
2. `rig up` で起動し、ブラウザ（`http://localhost:8080`）に地面と緑色のプレイヤー箱が3D描画される。
3. ブラウザ上で `W / A / S / D` を押すとプレイヤーが滑らかに移動し、カメラが追従する。
4. 別ターミナルから `rig inspect` で移動後座標が取得でき、`rig set player std.transform.v1 ...` でブラウザ上の箱が即座に移動する。
5. `rig rm view-3d-web` 後に `rig up` してもエラーにならず、`rig emit` 経由でヘッドレス動作し続ける。
