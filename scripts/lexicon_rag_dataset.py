"""34-utterance evaluation dataset & personal lexicon fixture for `05-3`.

Pure data module (no classes):
- 16 realistic personal-lexicon entries (custom Chinese projects/names,
  mixed-script tech tools, and 4 common-word-homophone disambiguation pairs
  whose descriptions guide LLM semantic disambiguation).
- 24 positive utterances spanning:
  1) Homophone / fuzzy ASR mishearings (`voice_corrector` + LLM)
  2) Mixed-script & English tech aliases
  3) Semantic-context disambiguation (2-char homophones of everyday words like
     及时/纪实、按时/安石、起名/启明、防周/方舟 where deterministic corrector
     deliberately stays conservative and ONLY Lexicon-RAG LLM resolves them!)
  4) Disfluent spoken prose + questions (filler removal, no answering!)
- 10 completely unrelated everyday negative utterances (0% hallucination check,
  including stress testing when `always_llm` core entries are in the prompt).
"""

from __future__ import annotations

# Standard personal lexicon TSV (`# ior-lexicon-v1`), no `always_llm` entries.
LEXICON_TSV_BASE = """# ior-lexicon-v1
仙盟问道\txian'meng'wen'dao\t先蒙问道\t项目\t自研修仙题材多人在线游戏项目\t220\tenabled,pinned,pinyin,voice_asr,voice_llm
Opencoder\topencoder|ou'peng'kou'de\t欧鹏扣德|open coder\tAI|工具\t多节点 Agent 编排与代码开发控制台\t240\tenabled,pinned,pinyin,voice_asr,voice_llm
Qwen3-ASR\tqwen'asr\t千问语音|千问ASR\tAI\t本地局域网部署的通义千问语音识别模型\t200\tenabled,pinyin,voice_asr,voice_llm
Fun-ASR-Nano\tfun'asr'nano\t法恩语音|泛语音\tAI\t阿里开源轻量级中文语音识别模型\t180\tenabled,pinyin,voice_asr,voice_llm
SenseVoice\tsense'voice\t森斯语音\tAI\t本地离线 CPU 语音识别引擎\t180\tenabled,pinyin,voice_asr,voice_llm
Hyprland\thyprland\t海普兰\t系统\tLinux Wayland 平铺式窗口管理器\t160\tenabled,pinyin,voice_asr,voice_llm
sherpa-onnx\tsherpa'onnx\t谢帕推理\tAI\t开源离线语音识别推理框架\t170\tenabled,pinyin,voice_asr,voice_llm
fcitx5\tfcitx\t小企鹅五\t系统\tLinux 输入法框架第五代\t170\tenabled,pinyin,voice_asr,voice_llm
张明远\tzhang'ming'yuan\t\t人名\t团队后端架构负责人\t160\tenabled,pinyin,voice_asr,voice_llm
陆沉\tlu'chen\t\t人名\t客户端核心开发工程师\t160\tenabled,pinyin,voice_asr,voice_llm
凌霄宝殿\tling'xiao'bao'dian\t\t项目\t游戏核心副本场景名称\t150\tenabled,pinyin,voice_asr,voice_llm
玄天宗\txuan'tian'zong\t\t项目\t游戏内主线门派名称\t150\tenabled,pinyin,voice_asr,voice_llm
纪实\tji'shi\t\t工具\t公司内部日志审计系统，常搭配打开、查询、导出日志使用\t150\tenabled,pinyin,voice_asr,voice_llm
安石\tan'shi\t\t人名\t前端技术负责人姓名，常搭配代码、页面、评审、修复等动作\t150\tenabled,pinyin,voice_asr,voice_llm
启明\tqi'ming\t\t工具\t内部知识库与接口文档检索平台名称\t150\tenabled,pinyin,voice_asr,voice_llm
方舟\tfang'zhou\t\t工具\t内部容器编排与服务发布平台代号\t150\tenabled,pinyin,voice_asr,voice_llm
"""

# Same lexicon with 3 core terms marked `always_llm` for zero-hallucination stress testing.
LEXICON_TSV_WITH_ALWAYS = (
    LEXICON_TSV_BASE
    .replace(
        "enabled,pinned,pinyin,voice_asr,voice_llm\nOpencoder",
        "enabled,pinned,always_llm,pinyin,voice_asr,voice_llm\nOpencoder",
    )
    .replace(
        "多节点 Agent 编排与代码开发控制台\t240\tenabled,pinned,pinyin,voice_asr,voice_llm",
        "多节点 Agent 编排与代码开发控制台\t240\tenabled,pinned,always_llm,pinyin,voice_asr,voice_llm",
    )
    .replace(
        "内部容器编排与服务发布平台代号\t150\tenabled,pinyin,voice_asr,voice_llm",
        "内部容器编排与服务发布平台代号\t150\tenabled,always_llm,pinyin,voice_asr,voice_llm",
    )
)

ALL_LEXICON_TERMS: tuple[str, ...] = (
    "仙盟问道",
    "Opencoder",
    "Qwen3-ASR",
    "Fun-ASR-Nano",
    "SenseVoice",
    "Hyprland",
    "sherpa-onnx",
    "fcitx5",
    "张明远",
    "陆沉",
    "凌霄宝殿",
    "玄天宗",
    "纪实",
    "安石",
    "启明",
    "方舟",
)

# Each case: id, kind, raw_asr, reference, expected_terms
POSITIVE_CASES: tuple[dict[str, object], ...] = (
    # 1. Phonetic / fuzzy ASR mishearings (6)
    {
        "id": "pos-01",
        "kind": "phonetic",
        "raw": "嗯请帮我打开《仙门问道》，查看今天的任务。",
        "ref": "请帮我打开《仙盟问道》，查看今天的任务。",
        "terms": ["仙盟问道"],
    },
    {
        "id": "pos-02",
        "kind": "phonetic",
        "raw": "那个先蒙问道昨天晚上发版了吗",
        "ref": "仙盟问道昨天晚上发版了吗？",
        "terms": ["仙盟问道"],
    },
    {
        "id": "pos-03",
        "kind": "phonetic",
        "raw": "你帮我通知一下张民园，就是说下午三点评审架构。",
        "ref": "你帮我通知一下张明远，下午三点评审架构。",
        "terms": ["张明远"],
    },
    {
        "id": "pos-04",
        "kind": "phonetic",
        "raw": "呃路尘刚才把客户端的崩溃修好了。",
        "ref": "陆沉刚才把客户端的崩溃修好了。",
        "terms": ["陆沉"],
    },
    {
        "id": "pos-05",
        "kind": "phonetic",
        "raw": "我们把林霄宝殿的掉落概率调高一点吧",
        "ref": "我们把凌霄宝殿的掉落概率调高一点吧。",
        "terms": ["凌霄宝殿"],
    },
    {
        "id": "pos-06",
        "kind": "phonetic",
        "raw": "这个版本要新增玄天中门派的主线剧情",
        "ref": "这个版本要新增玄天宗门派的主线剧情。",
        "terms": ["玄天宗"],
    },
    # 2. Mixed-script & English tech aliases (6)
    {
        "id": "pos-07",
        "kind": "mixed",
        "raw": "嗯我们用欧鹏扣德来管理所有子任务",
        "ref": "我们用Opencoder来管理所有子任务。",
        "terms": ["Opencoder"],
    },
    {
        "id": "pos-08",
        "kind": "mixed",
        "raw": "欧朋扣得上面的那个任务看板更新了吗",
        "ref": "Opencoder上面的任务看板更新了吗？",
        "terms": ["Opencoder"],
    },
    {
        "id": "pos-09",
        "kind": "mixed",
        "raw": "现在默认是用千问语音做远端识别，然后备选是法恩语音。",
        "ref": "现在默认是用Qwen3-ASR做远端识别，备选是Fun-ASR-Nano。",
        "terms": ["Qwen3-ASR", "Fun-ASR-Nano"],
    },
    {
        "id": "pos-10",
        "kind": "mixed",
        "raw": "离线模式跑的是谢帕推理加森斯语音，速度还不错。",
        "ref": "离线模式跑的是sherpa-onnx加SenseVoice，速度还不错。",
        "terms": ["sherpa-onnx", "SenseVoice"],
    },
    {
        "id": "pos-11",
        "kind": "mixed",
        "raw": "在海普兰下面配置小企鹅五输入法需要注意环境变量。",
        "ref": "在Hyprland下面配置fcitx5输入法需要注意环境变量。",
        "terms": ["Hyprland", "fcitx5"],
    },
    {
        "id": "pos-12",
        "kind": "mixed",
        "raw": "请用 open coder 帮我跑一下 qwen asr 的延迟基准",
        "ref": "请用Opencoder帮我跑一下Qwen3-ASR的延迟基准。",
        "terms": ["Opencoder", "Qwen3-ASR"],
    },
    # 3. Semantic disambiguation (ONLY Tier 3 LLM + Lexicon-RAG can resolve!) (8)
    {
        "id": "pos-13",
        "kind": "semantic",
        "raw": "呃帮我打开及时，查一下昨天晚上的报错日志。",
        "ref": "帮我打开纪实，查一下昨天晚上的报错日志。",
        "terms": ["纪实"],
    },
    {
        "id": "pos-14",
        "kind": "semantic",
        "raw": "你去及时里面把刚才那段审计日志导出来吧",
        "ref": "你去纪实里面把刚才那段审计日志导出来吧。",
        "terms": ["纪实"],
    },
    {
        "id": "pos-15",
        "kind": "semantic",
        "raw": "那个按时刚才把前端页面的样式修好了，待会儿合并。",
        "ref": "安石刚才把前端页面的样式修好了，待会儿合并。",
        "terms": ["安石"],
    },
    {
        "id": "pos-16",
        "kind": "semantic",
        "raw": "这个前端评审直接拉上按时和张民园一起看吧",
        "ref": "这个前端评审直接拉上安石和张明远一起看吧。",
        "terms": ["安石", "张明远"],
    },
    {
        "id": "pos-17",
        "kind": "semantic",
        "raw": "先去起名里搜一下最新的接口文档再改代码",
        "ref": "先去启明里搜一下最新的接口文档再改代码。",
        "terms": ["启明"],
    },
    {
        "id": "pos-18",
        "kind": "semantic",
        "raw": "把这份架构设计同步到起名知识库里方便大家查",
        "ref": "把这份架构设计同步到启明知识库里方便大家查。",
        "terms": ["启明"],
    },
    {
        "id": "pos-19",
        "kind": "semantic",
        "raw": "嗯等测试全绿之后就把容器服务发布到房周平台上面",
        "ref": "等测试全绿之后就把容器服务发布到方舟平台上面。",
        "terms": ["方舟"],
    },
    {
        "id": "pos-20",
        "kind": "semantic",
        "raw": "那个先盟万道的新版本什么时候推到房周上灰度",
        "ref": "仙盟问道的新版本什么时候推到方舟上灰度？",
        "terms": ["仙盟问道", "方舟"],
    },
    # 4. Complex spoken disfluency + multi-term + question preservation (4)
    {
        "id": "pos-21",
        "kind": "complex",
        "raw": "嗯就是说，我们用欧鹏扣德跟进仙门问道的进度，然后让张民园看一下后端性能。",
        "ref": "我们用Opencoder跟进仙盟问道的进度，然后让张明远看一下后端性能。",
        "terms": ["Opencoder", "仙盟问道", "张明远"],
    },
    {
        "id": "pos-22",
        "kind": "complex",
        "raw": "啊对了，陆沉在海普兰下面测试小企鹅五的时候有没有遇到焦点问题",
        "ref": "对了，陆沉在Hyprland下面测试fcitx5的时候有没有遇到焦点问题？",
        "terms": ["陆沉", "Hyprland", "fcitx5"],
    },
    {
        "id": "pos-23",
        "kind": "complex",
        "raw": "那个就是说，千问语音和森斯语音切换之后，词库热重载大概需要多少毫秒",
        "ref": "Qwen3-ASR和SenseVoice切换之后，词库热重载大概需要多少毫秒？",
        "terms": ["Qwen3-ASR", "SenseVoice"],
    },
    {
        "id": "pos-24",
        "kind": "complex",
        "raw": "请帮我把林霄宝殿和玄天中的策划案都存进起名里面，然后通知按时。",
        "ref": "请帮我把凌霄宝殿和玄天宗的策划案都存进启明里面，然后通知安石。",
        "terms": ["凌霄宝殿", "玄天宗", "启明", "安石"],
    },
)

# 10 everyday negative utterances (including everyday uses of 及时 / 按时 / 起名!)
NEGATIVE_CASES: tuple[dict[str, object], ...] = (
    {"id": "neg-01", "raw": "嗯今天天气不错，我们下午去公园散步吧。", "ref": "今天天气不错，我们下午去公园散步吧。"},
    {"id": "neg-02", "raw": "请大家及时回复这封邮件，不要耽误进度。", "ref": "请大家及时回复这封邮件，不要耽误进度。"},
    {"id": "neg-03", "raw": "我们要按时提交本周的工作周报。", "ref": "我们要按时提交本周的工作周报。"},
    {"id": "neg-04", "raw": "给这个小猫咪起名真的太难了。", "ref": "给这个小猫咪起名真的太难了。"},
    {"id": "neg-05", "raw": "那个明天早上九点半开例会，别迟到了。", "ref": "明天早上九点半开例会，别迟到了。"},
    {"id": "neg-06", "raw": "中午想吃点什么，牛肉面还是炒饭", "ref": "中午想吃点什么，牛肉面还是炒饭？"},
    {"id": "neg-07", "raw": "呃帮我订一张周五晚上回上海的高铁票。", "ref": "帮我订一张周五晚上回上海的高铁票。"},
    {"id": "neg-08", "raw": "这个方案我觉得整体挺合理的，可以推进。", "ref": "这个方案我觉得整体挺合理的，可以推进。"},
    {"id": "neg-09", "raw": "周末打算在家整理一下房间和书架。", "ref": "周末打算在家整理一下房间和书架。"},
    {"id": "neg-10", "raw": "谢谢你的帮忙，回头请你喝咖啡。", "ref": "谢谢你的帮忙，回头请你喝咖啡。"},
)
