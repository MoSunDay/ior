# data 目录说明

本目录存放 ior 输入法的数据文件与格式文档。除 `data/dicts/core.ior` /
`core.gram` 预编译主词库**入库**外，其余 `.ior` / `.gram` 构建产物不入库
（见根目录 `.gitignore`），由 `dict-tools` 从词表构建。

## 目录结构

```
data/
├── dicts/
│   ├── core.ior                 # 预编译主词库（入库，163.8 万简体词条，44.0 MiB）
│   ├── core.gram                # 预编译字符 n-gram 模型（入库，含现代语料与领域词共现，6.6 MiB）
│   ├── domain-it-ai.tsv/.ior    # 可插拔 IT/AI/云原生/系统开发领域词包（MIT，481 条）
│   ├── domain-office.tsv/.ior   # 可插拔现代办公/产品/财经/消费科技领域词包（MIT，293 条）
│   ├── domain-daily.tsv/.ior    # 可插拔日常口语/互联网/餐饮/出行/文娱领域词包（MIT，313 条）
│   ├── modern-corpus.txt        # 现代中文句子语料（MIT，105 句，用于 core.gram 跨词共现统计）
│   └── sample-extra.tsv         # IT 领域示例词库（20 条，M0 冒烟测试用）
├── opencc/                      # OpenCC ver.1.4.2 t2s 表（Apache-2.0）
│   ├── TSCharacters.txt
│   ├── TSPhrases.txt
│   ├── LICENSE
│   └── README.md
├── double-pinyin/
│   ├── natural.tsv              # ior 双拼键位表（引擎加载格式）
│   ├── flypy.tsv
│   └── mspy.tsv
└── README.md                    # 本文件
```

`data/dicts/core.ior`（约 44.0 MiB / 1,468,944 keys / 1,638,462 简体词条）与
`data/dicts/core.gram`（约 6.6 MiB）是**入库的预编译产物**，由 `ior-daemon` / addon 直接加载，
安装用 `scripts/install-core-dict.sh`（仅复制，不再现场编译）。
现网 `core.ior` 由现代简体开源词源 [iDvel/rime-ice](https://github.com/iDvel/rime-ice)（GPL-3.0，锁定 commit `a324536f15d62f0f46315c4ee93f58d01d294342`）的
`cn_dicts/{8105,41448,base,ext,others,tencent}.dict.yaml` 叠加 3 份自研 MIT 领域词表（`domain-it-ai.tsv`、`domain-office.tsv`、`domain-daily.tsv`）经 `scripts/build-modern-dict.sh`（调用
`dict-tools bundle --simplify --lenient --max-len 8 --min-freq 1 --max-phrase-freq 600000`，其中无注音 `tencent.dict.yaml` 自动按 Rime 5% 字频阈值编码 3–4 字词组）
编译而成（210 词现代抽检集 `scripts/dict_quality_probe.py` 命中率 **210/210 = 100.0%**、首候选 **198/210 = 94.3%**）；原始上游 `.dict.yaml` 缓存于 `/tmp` 不入库。
内置的 `crates/engine-core/assets/core.tsv`（~90 条）仅作为测试/无数据时的兜底。

`data/dicts/core.gram`（可选语言模型，约 6.6 MiB，满足 ≤ 10 MiB 预算）与 `core.ior` 一同**入库**：
由 `scripts/build-domains-and-gram.sh` 调用 `dict-tools train` 基于新版 `core.ior` +
`domain-it-ai.ior` + `domain-office.ior` + `domain-daily.ior` + `modern-corpus.txt` 混合训练，并以
`--min-bigram 250 --min-trigram 250` 裁剪长尾噪声（37,491 unigram / 309,749 bigram /
338,518 trigram，6,932,539 字节，格式见 `engine-core/src/lm.rs`）。
需要独立启用可插拔领域词包时，运行 `scripts/install-core-dict.sh --user --with-domains`
（或系统目录模式 `scripts/install-core-dict.sh --with-domains`），并在 `config.toml` 的
`[dict]` 节配置 `layers = ["core.ior", "domain-it-ai.ior", "domain-office.ior", "domain-daily.ior"]`。

## 简体转换数据（OpenCC t2s）

`data/opencc/` 原样收录 OpenCC `ver.1.4.2` 的两张繁体→简体表和
Apache-2.0 许可证，供 `dict-tools compile --simplify` 在**构建期**使用；
引擎与运行时没有 OpenCC 依赖。详细来源与 sha256 见
`data/opencc/README.md`。

| 文件 | 上游 | 大小 | 许可证 |
|------|------|-----:|--------|
| `opencc/TSCharacters.txt` | OpenCC ver.1.4.2 `data/dictionary/` | 104,516 B | Apache-2.0 |
| `opencc/TSPhrases.txt` | OpenCC ver.1.4.2 `data/dictionary/` | 8,786 B | Apache-2.0 |
| `opencc/LICENSE` | OpenCC ver.1.4.2 | 9,165 B | Apache-2.0 |

转换等价于 OpenCC 的 `t2s.json` 链：最长短语优先，未命中短语时逐字查表，
每行只取第一个候选值。源词库仍保留繁体原文；转换后按简化后的
`(key, hanzi)` 重新归一化，因此同音同形词条会合并——本轮改写 268,003
词条，词条总数由 429,870 降至 427,661。OpenCC 表未收录的字按原样保留
（例如 `妳`，所以 `妳好` 仍是候选但不影响首选 `你好`）。

## 双拼键位表（P1 数据导入落地）

三套真实双拼键位表（`natural.tsv` / `flypy.tsv` / `mspy.tsv`）由上游
schema 的 `algebra` 规则**求值**得到，不靠记忆编造：对
`crates/engine-core/src/syllable.rs` 的 425 音节逐个套用 rime 规则
（erase/derive/xform/xlit），再反演出 `final<TAB>key`、`zh|ch|sh<TAB>key`
与 `0syllable<TAB>key` 三种行。转换零 final 冲突；两处不可避免的缺口
写入表头：小鶴无法用两键表达 `lvan`，微軟无法表达 `eh`。
engine-core 的单测再把三张表逐音节回环校验：除上述缺口外每个音节都有码，
`lue`/`lve`（同一 ü 韵母的别名）、`luo`/`lo` 与自然碼/微軟的
`lvan`/`luan`（同码异音）属方案固有碰撞，显式登记。

- 上游：<https://github.com/rime/rime-double-pinyin>（GPL-3.0）。
  键位映射属于功能性事实数据，本仓库保留出处与许可证说明。
- 上游 schema 原文与一次性转换脚本已移出仓库；表头保留上游出处，
  请勿手改三张 `.tsv`。

## preset vocabulary（编译期，可选）

rime 系 dict.yaml 只收录字词，常用多字短语依赖 Rime 部署期的 preset
vocabulary：`use_preset_vocabulary: true`（或显式 `vocabulary: essay`）时，
`compile` 读取输入同级目录的 `essay.txt`（不入库，可从 rime-essay 上游
获取），用 dict 中每个字的读音给短语编码。编码规则对齐 librime：

- 只使用占该字总权重 ≥5% 的读音；
- 最长匹配 DFS，每短语最多 32 个码组合、最长 32 字；
- dict.yaml 中已存在的短语直接跳过（显式词条优先）；
- 权重为 0 或低于 `min_phrase_weight` 的短语丢弃；
- 启用 preset 后所有 rime 权重以 `WEIGHT_SCALE=100` 定点化；百分比行按
  `essay_weight * pct / 100` 缩放。

入库的 `core.ior` 即包含源 dict 的 70,055 条外加约 37 万条 essay 编码
短语（编译期一次性并入）。

## TSV 词库格式

每行一条词条：

```
pinyin<TAB>hanzi<TAB>freq
```

- `pinyin`：小写全拼，音节分隔符统一为 `'`（如 `shu'ju'ku`）。
  源文件中用空格或 `'` 分隔均可，`dict-tools build` 会自动归一化为 `'`。
- `hanzi`：候选词文本（UTF-8）。
- `freq`：可选，词频，非负整数，默认 `1`。
- `#` 开头的注释行与空白行会被忽略。
- 解析错误会带行号报告（退出码 3）。

归一化规则（`dict_tools::format::normalize`）：

- 按 `(pinyin, hanzi)` 去重，freq 求和；
- 排序：`pinyin` 升序 → `freq` 降序 → `hanzi` 升序，保证输出确定。

示例：

```tsv
# 注释
kai'fa	开发	500
cheng'xu	程序
```

## `.ior` 二进制格式（小端序）

由 `crates/dict-tools/src/format.rs` 定义。当前写出版本为 **v2**；
读取端同时兼容 v1（`dict-tools deserialize` 与 `engine-core
dict::Dictionary::from_ior_bytes` 行为逐字节一致，两边常量各自实现）。

### v2（当前版本）

头 13 字节：

| 偏移 | 长度 | 字段        | 说明 |
|-----:|-----:|-------------|------|
| 0    | 4    | MAGIC       | 固定 `"IORD"` |
| 4    | 1    | VERSION     | `u8`，当前为 `2` |
| 5    | 4    | entry_count | `u32` LE，(key,hanzi) 总对数 |
| 9    | 4    | key_count   | `u32` LE，去重后的 key 数 |

之后是两个区域：

1. **key 索引区**：`key_count` 条记录，每条
   `varint(key_len) + key UTF-8 字节 + varint(values_len)`。
   key 按字节序升序、已去重（多个词条合并到同一 key 下）。
2. **值区**：按 key 索引顺序，每个 key 连续 `values_len` 条
   `varint(hanzi_len) + hanzi UTF-8 字节 + varint(freq)`。
   同一 key 内按 freq 降序、hanzi 升序（与 `normalize` 排序一致）。

**varint** = LEB128 无符号 u32：每字节低 7 位为负载，最高位是连续
标志；最多 5 字节，第 5 字节只允许低 4 位（实现见
`crates/dict-tools/src/varint.rs`）。

### v1（旧版，仅读取兼容）

| 偏移 | 长度 | 字段          | 说明 |
|-----:|-----:|---------------|------|
| 0    | 4    | MAGIC         | 固定 `"IORD"` |
| 4    | 1    | VERSION       | `u8` = `1` |
| 5    | 4    | entry_count   | `u32`，词条数 |
| 之后 | 变长 | entries       | 每条记录依次排列（见下） |

每条 entry 记录：

```
pinyin_len (u32) | pinyin UTF-8 字节 | hanzi_len (u32) | hanzi UTF-8 字节 | freq (u32)
```

所有多字节整数均为小端序。两个版本的读取都校验 magic、版本号、
截断、UTF-8 合法性（v2 另校验 entry_count 与值区条数一致）以及结尾
多余字节，错误信息为带偏移量/条目号的可读字符串。

## 词库工具

```sh
cargo run -p dict-tools -- build    data/dicts/sample-extra.tsv /tmp/extra.ior
cargo run -p dict-tools -- inspect  /tmp/extra.ior
cargo run -p dict-tools -- export   /tmp/extra.ior /tmp/extra-back.tsv
cargo run -p dict-tools -- merge    /tmp/a.ior /tmp/b.ior -o /tmp/merged.ior
cargo run -p dict-tools -- compile  data/dicts/sample-extra.tsv /tmp/extra.ior
cargo run -p dict-tools -- validate data/dicts/sample-extra.tsv --dump-syllables
cargo run -p dict-tools -- bundle   a.dict.yaml b.tsv -o /tmp/bundled.ior --simplify --lenient --max-len 6 --min-freq 100 --max-phrase-freq 600000
scripts/build-modern-dict.sh data/dicts/core.ior
python3 scripts/dict_quality_probe.py data/dicts/core.ior
```

`compile`/`validate` 的输入自动识别两类格式：

- ior TSV：`pinyin<TAB>hanzi[<TAB>freq]`（pinyin 在前）；
- rime dict.yaml 表：存在单独一行内容恰为 `...` 即按 rime 处理，
  该行之前全部跳过，其后每行 `hanzi<TAB>pinyin[<TAB>weight]`
  （hanzi 在前；无 tab 时按空格分列）。

`validate` 的结构校验规则：pinyin 仅允许 `[a-z]` 与 `'`，不得有
连续/首尾 `'`，音节非空；hanzi 非空且不含制表/换行；`freq ≥ 1`；
重复 `(pinyin,hanzi)` 汇总求和并打印提示而非报错。违规以退出码 3
报告并带行号。`--dump-syllables` 打印去重音节清单（dict-tools 不依赖
engine-core、不内嵌 425 音节表，需人工比对）。

## 词库来源标注模板

进入仓库的每个词库源文件头部必须注明来源与许可证，模板如下
（rime luna_pinyin 导入示例）：

```tsv
# source: rime-luna-pinyin (https://github.com/rime/rime-luna-pinyin)
# license: LGPL-3.0 (词库数据部分以各自上游许可为准)
# imported: cargo run -p dict-tools -- compile luna_pinyin.dict.yaml data/dicts/core.ior

在库文件及其上游来源（含出处/许可；rime 上游原文已移出仓库，下列为其
衍生数据）：

| 文件 | 上游 | 规模 | 许可证 |
|------|------|------|--------|
| `dicts/core.ior` | [iDvel/rime-ice](https://github.com/iDvel/rime-ice) `@a324536f15d6` (`8105`+`41448`+`base`+`ext`+`others`+`tencent` 3–4 字自动注音) + 3 份 MIT 自研领域词表（由 `scripts/build-modern-dict.sh` 复现） | 1,638,462 简体词条 / 1,468,944 keys（43.98 MiB） | GPL-3.0（衍生数据） |
| `dicts/domain-it-ai.tsv/.ior` | 本项目自研标准 IT/AI/云原生/系统开发术语表 | 481 词条 / 14.7 KB | MIT |
| `dicts/domain-office.tsv/.ior` | 本项目自研标准办公/产品/财经/新能源与硬件术语表 | 293 词条 / 8.8 KB | MIT |
| `dicts/domain-daily.tsv/.ior` | 本项目自研日常口语/互联网/餐饮/出行/文娱术语表 | 313 词条 / 7.6 KB | MIT |
| `dicts/modern-corpus.txt` | 本项目自研现代中文句式语料 | 105 句现代文本 | MIT |
| `dicts/core.gram` | 由 `core.ior` + 3 套领域词包 + `modern-corpus.txt` 经 `scripts/build-domains-and-gram.sh` 重训 | 37,491 / 309,749 / 338,518 n-gram（6.61 MiB） | GPL-3.0（衍生自 `core.ior`） |
| `opencc/TSCharacters.txt` | OpenCC ver.1.4.2 | 单字表 104,516 B | Apache-2.0 |
| `opencc/TSPhrases.txt` | OpenCC ver.1.4.2 | 短语表 8,786 B | Apache-2.0 |
```

## 二期模型清单

语音与 LLM 模型不进入本仓库（`data/models/`、`*.onnx`、`*.gguf` 均已
在 `.gitignore` 中忽略）。语音清单由 `crates/voice` 的
`default_model_manifest()` 与 `scripts/download_models.sh --list` 维护；
V1.5 仅 `--sensevoice` 提供真实下载，其余为 V2+ 路线图：

### 语音模型（manifest 共 5 个）

| 模型 | 用途 | 大小（约） | 下载 |
|------|------|-----------:|------|
| sensevoice-small | 本地 ASR（CPU int8） | 230 MB | V1.5 `--sensevoice` |
| silero-vad | 语音活动检测（VAD） | 2 MB | V2+ |
| sherpa-onnx zipformer 中英双语流式 | 流式 ASR | 100 MB | V2+ |
| whisper-small | 离线精解码 | 460 MB | V2+ |
| whisper-turbo | 离线快速解码 | 750 MB | V2+ |

### LLM（独立路线图，尚未实现下载）

| 模型 | 用途 | 大小（约） |
|------|------|-----------:|
| qwen2.5-1.5b/3b/7b-instruct（Q4_K_M） | 本地润色/标点 | 1-4.5 GB |

## 数据版权与来源（重要）

- **搜狗细胞词库（`.scel`/`.ssf`）不可分发**：转换自搜狗词库的数据
  不得提交到本仓库或随发布包分发。
- 可用来源：
  - [iDvel/rime-ice（雾凇拼音）](https://github.com/iDvel/rime-ice)：GPL-3.0 现代简体词库（当前 `core.ior` 来源）；
  - [rime luna_pinyin](https://github.com/rime/rime-luna-pinyin)：LGPL-3.0 开源词库；
  - [CC-CEDICT](https://cc-cedict.org/)：CC-BY-SA 4.0，需署名并以相同
    协议共享衍生词库；
  - 维基百科/维基词典语料自建词库：注意遵循各自许可与署名要求。
- 任何进入本仓库的词库文件必须在其头部注释中注明来源与许可证。
