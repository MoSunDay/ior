#!/usr/bin/env python3
"""Modern Chinese vocabulary quality probe for `.ior` v2 dictionaries.

Reads `.ior` v2 binary directly (zero external dependencies, pure functions)
and measures coverage + top-1 hit rate across 210 modern terms spanning daily
life, internet, AI/tech, software engineering, finance, hardware, office, and
modern public services.
"""

from __future__ import annotations

import struct
import sys
import time
from pathlib import Path

MODERN_PROBE_SET: tuple[tuple[str, str, str], ...] = (
    # Daily life & internet (55)
    ("LIFE", "wei'xin", "微信"),
    ("LIFE", "zhi'fu'bao", "支付宝"),
    ("LIFE", "dou'yin", "抖音"),
    ("LIFE", "xiao'hong'shu", "小红书"),
    ("LIFE", "mei'tuan", "美团"),
    ("LIFE", "pin'duo'duo", "拼多多"),
    ("LIFE", "gao'tie", "高铁"),
    ("LIFE", "wai'mai", "外卖"),
    ("LIFE", "er'wei'ma", "二维码"),
    ("LIFE", "xin'neng'yuan", "新能源"),
    ("LIFE", "duan'shi'pin", "短视频"),
    ("LIFE", "zhi'bo'dai'huo", "直播带货"),
    ("LIFE", "wang'hong", "网红"),
    ("LIFE", "kuai'di", "快递"),
    ("LIFE", "wang'yue'che", "网约车"),
    ("LIFE", "zhi'neng'jia'ju", "智能家居"),
    ("LIFE", "yi'dong'zhi'fu", "移动支付"),
    ("LIFE", "xiao'cheng'xu", "小程序"),
    ("LIFE", "gong'zhong'hao", "公众号"),
    ("LIFE", "peng'you'quan", "朋友圈"),
    ("LIFE", "biao'qing'bao", "表情包"),
    ("LIFE", "dan'mu", "弹幕"),
    ("LIFE", "chong'dian'bao", "充电宝"),
    ("LIFE", "chong'dian'zhuang", "充电桩"),
    ("LIFE", "zi'dong'jia'shi", "自动驾驶"),
    ("LIFE", "wu'ren'ji", "无人机"),
    ("LIFE", "dian'dong'che", "电动车"),
    ("LIFE", "sao'ma", "扫码"),
    ("LIFE", "wang'gou", "网购"),
    ("LIFE", "dian'shang", "电商"),
    ("LIFE", "shuang'shi'yi", "双十一"),
    ("LIFE", "tou'ping", "投屏"),
    ("LIFE", "shua'lian", "刷脸"),
    ("LIFE", "sheng'xian", "生鲜"),
    ("LIFE", "ji'su", "极速"),
    ("LIFE", "tuan'gou", "团购"),
    ("LIFE", "da'ka", "打卡"),
    ("LIFE", "zhong'cao", "种草"),
    ("LIFE", "ba'cao", "拔草"),
    ("LIFE", "nei'juan", "内卷"),
    ("LIFE", "tang'ping", "躺平"),
    ("LIFE", "po'fang", "破防"),
    ("LIFE", "chu'quan", "出圈"),
    ("LIFE", "zi'mei'ti", "自媒体"),
    ("LIFE", "bo'zhu", "博主"),
    ("LIFE", "fen'si", "粉丝"),
    ("LIFE", "dian'zan", "点赞"),
    ("LIFE", "zhuan'fa", "转发"),
    ("LIFE", "ping'lun'qu", "评论区"),
    ("LIFE", "re'sou", "热搜"),
    ("LIFE", "tou'tiao", "头条"),
    ("LIFE", "yun'pan", "云盘"),
    ("LIFE", "wang'pan", "网盘"),
    ("LIFE", "jie'tu", "截图"),
    ("LIFE", "lu'ping", "录屏"),
    # AI & modern tech (35)
    ("AI", "da'mo'xing", "大模型"),
    ("AI", "ren'gong'zhi'neng", "人工智能"),
    ("AI", "ji'qi'xue'xi", "机器学习"),
    ("AI", "shen'du'xue'xi", "深度学习"),
    ("AI", "zhi'neng'ti", "智能体"),
    ("AI", "ti'shi'ci", "提示词"),
    ("AI", "yu'yin'shi'bie", "语音识别"),
    ("AI", "shang'xia'wen", "上下文"),
    ("AI", "wei'tiao", "微调"),
    ("AI", "liang'hua", "量化"),
    ("AI", "suan'li", "算力"),
    ("AI", "xian'cun", "显存"),
    ("AI", "duo'mo'tai", "多模态"),
    ("AI", "zhi'shi'ku", "知识库"),
    ("AI", "shen'jing'wang'luo", "神经网络"),
    ("AI", "yu'xun'lian", "预训练"),
    ("AI", "zhao'hui'lv", "召回率"),
    ("AI", "huan'jue", "幻觉"),
    ("AI", "suan'fa", "算法"),
    ("AI", "mo'xing", "模型"),
    ("AI", "tui'li", "推理"),
    ("AI", "yu'liao", "语料"),
    ("AI", "ci'xiang'liang", "词向量"),
    ("AI", "zhu'yi'li", "注意力"),
    ("AI", "zi'ran'yu'yan", "自然语言"),
    ("AI", "tu'xiang'shi'bie", "图像识别"),
    ("AI", "yu'yin'he'cheng", "语音合成"),
    ("AI", "ji'qi'ren", "机器人"),
    ("AI", "wu'lian'wang", "物联网"),
    ("AI", "yun'ji'suan", "云计算"),
    ("AI", "da'shu'ju", "大数据"),
    ("AI", "qu'kuai'lian", "区块链"),
    ("AI", "yuan'yu'zhou", "元宇宙"),
    ("AI", "shu'zi'ren", "数字人"),
    ("AI", "sheng'cheng'shi", "生成式"),
    # Software engineering (40)
    ("DEV", "wei'fu'wu", "微服务"),
    ("DEV", "kua'ping'tai", "跨平台"),
    ("DEV", "kai'yuan", "开源"),
    ("DEV", "dai'ma'cang'ku", "代码仓库"),
    ("DEV", "bu'shu", "部署"),
    ("DEV", "hui'gun", "回滚"),
    ("DEV", "jian'kong", "监控"),
    ("DEV", "ya'ce", "压测"),
    ("DEV", "bian'yi'qi", "编译器"),
    ("DEV", "shu'ru'fa", "输入法"),
    ("DEV", "jie'kou", "接口"),
    ("DEV", "huan'cun", "缓存"),
    ("DEV", "bing'fa", "并发"),
    ("DEV", "yi'bu", "异步"),
    ("DEV", "jin'cheng", "进程"),
    ("DEV", "xian'cheng", "线程"),
    ("DEV", "nei'he", "内核"),
    ("DEV", "jia'gou", "架构"),
    ("DEV", "chong'gou", "重构"),
    ("DEV", "dan'ce", "单测"),
    ("DEV", "ji'cheng'ce'shi", "集成测试"),
    ("DEV", "quan'zhan", "全栈"),
    ("DEV", "qian'duan", "前端"),
    ("DEV", "hou'duan", "后端"),
    ("DEV", "shu'ju'ku", "数据库"),
    ("DEV", "fen'bu'shi", "分布式"),
    ("DEV", "gao'ke'yong", "高可用"),
    ("DEV", "fu'zai'jun'heng", "负载均衡"),
    ("DEV", "rong'qi", "容器"),
    ("DEV", "jing'xiang", "镜像"),
    ("DEV", "wang'guan", "网关"),
    ("DEV", "dai'li", "代理"),
    ("DEV", "jia'mi", "加密"),
    ("DEV", "jian'quan", "鉴权"),
    ("DEV", "ri'zhi", "日志"),
    ("DEV", "tiao'shi", "调试"),
    ("DEV", "fa'bu", "发布"),
    ("DEV", "ban'ben", "版本"),
    ("DEV", "fen'zhi", "分支"),
    ("DEV", "he'bing", "合并"),
    # Finance & economy (30)
    ("FIN", "hu'lian'wang", "互联网"),
    ("FIN", "ji'jin", "基金"),
    ("FIN", "gu'piao", "股票"),
    ("FIN", "zhai'quan", "债券"),
    ("FIN", "li'cai", "理财"),
    ("FIN", "fang'dai", "房贷"),
    ("FIN", "gong'ji'jin", "公积金"),
    ("FIN", "she'bao", "社保"),
    ("FIN", "yi'bao", "医保"),
    ("FIN", "ge'shui", "个税"),
    ("FIN", "fa'piao", "发票"),
    ("FIN", "bao'xiao", "报销"),
    ("FIN", "zhuan'zhang", "转账"),
    ("FIN", "ti'xian", "提现"),
    ("FIN", "li'lv", "利率"),
    ("FIN", "hui'lv", "汇率"),
    ("FIN", "tong'zhang", "通胀"),
    ("FIN", "rong'zi", "融资"),
    ("FIN", "gu'zhi", "估值"),
    ("FIN", "shang'shi", "上市"),
    ("FIN", "cai'bao", "财报"),
    ("FIN", "ying'shou", "营收"),
    ("FIN", "li'run", "利润"),
    ("FIN", "xian'jin'liu", "现金流"),
    ("FIN", "gong'ying'lian", "供应链"),
    ("FIN", "kua'jing'dian'shang", "跨境电商"),
    ("FIN", "shu'zi'jing'ji", "数字经济"),
    ("FIN", "tan'zhong'he", "碳中和"),
    ("FIN", "xin'zhi'sheng'chan'li", "新质生产力"),
    ("FIN", "zhu'ce'zhi", "注册制"),
    # Hardware & devices (20)
    ("TECH", "xin'pian", "芯片"),
    ("TECH", "ban'dao'ti", "半导体"),
    ("TECH", "guang'ke'ji", "光刻机"),
    ("TECH", "gu'tai'ying'pan", "固态硬盘"),
    ("TECH", "xian'shi'qi", "显示器"),
    ("TECH", "ji'xie'jian'pan", "机械键盘"),
    ("TECH", "lan'ya'er'ji", "蓝牙耳机"),
    ("TECH", "kuai'chong", "快充"),
    ("TECH", "san're", "散热"),
    ("TECH", "chu'mo'ping", "触摸屏"),
    ("TECH", "quan'mian'ping", "全面屏"),
    ("TECH", "shua'xin'lv", "刷新率"),
    ("TECH", "fen'bian'lv", "分辨率"),
    ("TECH", "wu'xian'chong'dian", "无线充电"),
    ("TECH", "zhi'wen'shi'bie", "指纹识别"),
    ("TECH", "ren'lian'shi'bie", "人脸识别"),
    ("TECH", "lu'you'qi", "路由器"),
    ("TECH", "kuan'dai", "宽带"),
    ("TECH", "guang'xian", "光纤"),
    ("TECH", "zhi'neng'shou'biao", "智能手表"),
    # Office, product & everyday work (30)
    ("WORK", "li'cheng'bei", "里程碑"),
    ("WORK", "pai'qi", "排期"),
    ("WORK", "fu'pan", "复盘"),
    ("WORK", "dui'qi", "对齐"),
    ("WORK", "bi'huan", "闭环"),
    ("WORK", "luo'di", "落地"),
    ("WORK", "zhua'shou", "抓手"),
    ("WORK", "xie'tong", "协同"),
    ("WORK", "yuan'cheng'ban'gong", "远程办公"),
    ("WORK", "shi'pin'hui'yi", "视频会议"),
    ("WORK", "chan'pin'jing'li", "产品经理"),
    ("WORK", "xiang'mu'jing'li", "项目经理"),
    ("WORK", "ji'xiao", "绩效"),
    ("WORK", "kao'qin", "考勤"),
    ("WORK", "shen'pi", "审批"),
    ("WORK", "liu'cheng", "流程"),
    ("WORK", "fang'an", "方案"),
    ("WORK", "hui'bao", "汇报"),
    ("WORK", "zhou'bao", "周报"),
    ("WORK", "nian'zhong'jiang", "年终奖"),
    ("WORK", "tiao'xiu", "调休"),
    ("WORK", "jia'ban", "加班"),
    ("WORK", "chu'chai", "出差"),
    ("WORK", "mian'shi", "面试"),
    ("WORK", "jian'li", "简历"),
    ("WORK", "ru'zhi", "入职"),
    ("WORK", "li'zhi", "离职"),
    ("WORK", "zhuan'zheng", "转正"),
    ("WORK", "pei'xun", "培训"),
    ("WORK", "tong'bu", "同步"),
)


def read_varint(buf: memoryview, pos: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        byte = buf[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if (byte & 0x80) == 0:
            return result, pos
        shift += 7


def load_ior_v2(path: Path) -> dict[str, list[tuple[str, int]]]:
    raw = path.read_bytes()
    if raw[:4] != b"IORD" or raw[4] != 2:
        raise ValueError(f"{path}: expected .ior v2")
    _entry_count, key_count = struct.unpack_from("<II", raw, 5)
    mv = memoryview(raw)
    pos = 13
    keys: list[tuple[str, int]] = []
    for _ in range(key_count):
        klen, pos = read_varint(mv, pos)
        key = bytes(mv[pos : pos + klen]).decode("utf-8")
        pos += klen
        vlen, pos = read_varint(mv, pos)
        keys.append((key, vlen))
    table: dict[str, list[tuple[str, int]]] = {}
    for key, vlen in keys:
        vals: list[tuple[str, int]] = []
        for _ in range(vlen):
            hlen, pos = read_varint(mv, pos)
            hanzi = bytes(mv[pos : pos + hlen]).decode("utf-8")
            pos += hlen
            freq, pos = read_varint(mv, pos)
            vals.append((hanzi, freq))
        table[key] = vals
    return table


def probe_dict(path: Path) -> int:
    t0 = time.monotonic()
    table = load_ior_v2(path)
    load_ms = (time.monotonic() - t0) * 1000.0
    total_entries = sum(len(v) for v in table.values())
    hit = 0
    top1 = 0
    missed: list[str] = []
    for domain, py, hz in MODERN_PROBE_SET:
        cands = [x[0] for x in table.get(py, ())]
        if hz in cands:
            hit += 1
            if cands[0] == hz:
                top1 += 1
        else:
            missed.append(f"[{domain}]{hz}({py})")
    n = len(MODERN_PROBE_SET)
    size_mb = path.stat().st_size / (1024 * 1024)
    print(
        f"file:    {path} ({size_mb:.2f} MiB, {len(table)} keys, "
        f"{total_entries} entries, py-load {load_ms:.0f} ms)"
    )
    print(f"hit:     {hit}/{n} ({hit * 100.0 / n:.1f}%)")
    print(f"top-1:   {top1}/{n} ({top1 * 100.0 / n:.1f}%)")
    if missed:
        print(f"missed ({len(missed)}): " + ", ".join(missed))
    return 0


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: dict_quality_probe.py <dict.ior> [more.ior ...]", file=sys.stderr)
        return 1
    for arg in sys.argv[1:]:
        probe_dict(Path(arg))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
