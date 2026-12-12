// Pure value types and C ABI bridge for macOS personal lexicon & dictionary pack
// management (06-2). Uses structs, enums, closures, and free functions only (no
// classes) and calls the exact `ior_engine.h` symbols shared with Linux.

import Foundation

struct LexiconEntryRow {
    let term: String
    let pinyins: String
    let aliases: String
    let tags: String
    let description: String
    let priority: UInt32
    let flags: String
    let enabled: Bool
    let pinned: Bool
    let alwaysLlm: Bool
}

struct LexiconEntryDraft {
    let term: String
    let pinyins: String
    let aliases: String
    let tags: String
    let description: String
    let priority: UInt32
    let flags: String
}

struct DictPackRow {
    let name: String
    let sizeBytes: UInt64
    let enabled: Bool
    let path: String
}

struct LexiconStatsSnapshot {
    let total: Int
    let enabled: Int
    let pinyin: Int
    let voiceAsr: Int
    let voiceLlm: Int
    let pinned: Int
}

struct RecommendationRow {
    let term: String
    let pinyin: String
    let freq: Int
}

struct LexiconActions {
    let path: () -> String
    let lastError: () -> String
    let stats: () -> LexiconStatsSnapshot
    let tags: () -> [String]
    let list: (String, String) -> [LexiconEntryRow]
    let exportTsv: () -> String
    let annotate: (String) -> [String]
    let upsert: (LexiconEntryDraft) -> Int32
    let update: (String, LexiconEntryDraft) -> Int32
    let remove: (String) -> Int32
    let setEnabled: (String, Bool) -> Int32
    let registerMisheard: (String, String, String) -> Int32
    let importText: (String, String, String, Bool) -> String
    let recommendations: (UInt32) -> [RecommendationRow]
    let dictLayers: () -> [String]
    let dictPacks: () -> [DictPackRow]
    let saveDictLayers: ([String]) -> Int32
    let reload: () -> Int32
}

enum LexiconBridge {
    private static func copyCString(_ ptr: UnsafePointer<CChar>?) -> String {
        guard let ptr = ptr else { return "" }
        return String(cString: ptr)
    }

    static func makeActions(raw: OpaquePointer, onChanged: @escaping () -> Void) -> LexiconActions {
        LexiconActions(
            path: { copyCString(ior_engine_lexicon_path(raw)) },
            lastError: { copyCString(ior_engine_lexicon_last_error(raw)) },
            stats: { parseStats(copyCString(ior_engine_lexicon_stats(raw))) },
            tags: {
                copyCString(ior_engine_lexicon_tags(raw))
                    .split(separator: "|")
                    .map(String.init)
                    .filter { !$0.isEmpty }
            },
            list: { query, tag in
                let rawTsv = query.withCString { qPtr in
                    tag.withCString { tPtr in
                        copyCString(ior_engine_lexicon_list_tsv(raw, qPtr, tPtr))
                    }
                }
                return parseLexiconTsv(rawTsv)
            },
            exportTsv: {
                "".withCString { empty in
                    copyCString(ior_engine_lexicon_list_tsv(raw, empty, empty))
                }
            },
            annotate: { term in
                let pipe = term.withCString { tPtr in
                    copyCString(ior_engine_lexicon_annotate(raw, tPtr))
                }
                return pipe.split(separator: "|").map(String.init).filter { !$0.isEmpty }
            },
            upsert: { draft in
                let rc = draft.term.withCString { termPtr in
                    draft.pinyins.withCString { pyPtr in
                        draft.aliases.withCString { alPtr in
                            draft.tags.withCString { tgPtr in
                                draft.description.withCString { dPtr in
                                    draft.flags.withCString { flPtr in
                                        ior_engine_lexicon_upsert(
                                            raw, termPtr, pyPtr, alPtr, tgPtr, dPtr, draft.priority, flPtr
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                if rc == 0 { onChanged() }
                return rc
            },
            update: { oldTerm, draft in
                let rc = oldTerm.withCString { oldPtr in
                    draft.term.withCString { newPtr in
                        draft.pinyins.withCString { pyPtr in
                            draft.aliases.withCString { alPtr in
                                draft.tags.withCString { tgPtr in
                                    draft.description.withCString { dPtr in
                                        draft.flags.withCString { flPtr in
                                            ior_engine_lexicon_update(
                                                raw, oldPtr, newPtr, pyPtr, alPtr, tgPtr, dPtr, draft.priority, flPtr
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if rc == 0 { onChanged() }
                return rc
            },
            remove: { term in
                let rc = term.withCString { ior_engine_lexicon_remove(raw, $0) }
                if rc == 0 { onChanged() }
                return rc
            },
            setEnabled: { term, enabled in
                let rc = term.withCString {
                    ior_engine_lexicon_set_enabled(raw, $0, enabled ? 1 : 0)
                }
                if rc == 0 { onChanged() }
                return rc
            },
            registerMisheard: { term, misheard, desc in
                let rc = term.withCString { tPtr in
                    misheard.withCString { mPtr in
                        desc.withCString { dPtr in
                            ior_engine_lexicon_register_misheard(raw, tPtr, mPtr, dPtr)
                        }
                    }
                }
                if rc == 0 { onChanged() }
                return rc
            },
            importText: { text, strategy, tag, dryRun in
                let report = text.withCString { textPtr in
                    strategy.withCString { stratPtr in
                        tag.withCString { tagPtr in
                            copyCString(
                                ior_engine_lexicon_import_text(
                                    raw, textPtr, stratPtr, tagPtr, 100, dryRun ? 1 : 0
                                )
                            )
                        }
                    }
                }
                if !dryRun && !report.isEmpty { onChanged() }
                return report
            },
            recommendations: { minFreq in
                parseRecommendations(copyCString(ior_engine_lexicon_recommendations(raw, minFreq)))
            },
            dictLayers: {
                copyCString(ior_engine_config_dict_layers(raw))
                    .split(separator: "|")
                    .map(String.init)
                    .filter { !$0.isEmpty }
            },
            dictPacks: {
                parseDictPacks(copyCString(ior_engine_available_dict_packs(raw)))
            },
            saveDictLayers: { layers in
                let joined = layers.map { $0.trimmingCharacters(in: .whitespaces) }
                    .filter { !$0.isEmpty }
                    .joined(separator: "|")
                let rc = joined.withCString { ior_engine_set_dict_layers(raw, $0) }
                if rc == 0 { onChanged() }
                return rc
            },
            reload: {
                let rc = ior_engine_reload_lexicon(raw)
                if rc == 0 { onChanged() }
                return rc
            }
        )
    }

    static func parseLexiconTsv(_ raw: String) -> [LexiconEntryRow] {
        var rows: [LexiconEntryRow] = []
        for line in raw.split(whereSeparator: \.isNewline) {
            let s = String(line)
            if s.trimmingCharacters(in: .whitespaces).isEmpty || s.hasPrefix("#") { continue }
            let cols = s.components(separatedBy: "\t")
            guard cols.count >= 7 else { continue }
            let flags = parseFlagsSet(cols[6])
            rows.append(
                LexiconEntryRow(
                    term: cols[0],
                    pinyins: cols[1],
                    aliases: cols[2],
                    tags: cols[3],
                    description: cols[4],
                    priority: UInt32(cols[5]) ?? 100,
                    flags: cols[6],
                    enabled: flags.contains("enabled"),
                    pinned: flags.contains("pinned"),
                    alwaysLlm: flags.contains("always_llm")
                )
            )
        }
        return rows
    }

    static func parseStats(_ raw: String) -> LexiconStatsSnapshot {
        var map: [String: Int] = [:]
        for pair in raw.split(separator: "\t") {
            let kv = pair.split(separator: "=", maxSplits: 1)
            if kv.count == 2, let num = Int(kv[1]) {
                map[String(kv[0])] = num
            }
        }
        return LexiconStatsSnapshot(
            total: map["total"] ?? 0,
            enabled: map["enabled"] ?? 0,
            pinyin: map["pinyin"] ?? 0,
            voiceAsr: map["voice_asr"] ?? 0,
            voiceLlm: map["voice_llm"] ?? 0,
            pinned: map["pinned"] ?? 0
        )
    }

    static func parseDictPacks(_ raw: String) -> [DictPackRow] {
        raw.split(whereSeparator: \.isNewline).compactMap { line in
            let cols = String(line).components(separatedBy: "\t")
            guard cols.count >= 4 else { return nil }
            return DictPackRow(
                name: cols[0],
                sizeBytes: UInt64(cols[1]) ?? 0,
                enabled: cols[2] == "1",
                path: cols[3]
            )
        }
    }

    static func parseRecommendations(_ raw: String) -> [RecommendationRow] {
        raw.split(whereSeparator: \.isNewline).compactMap { line in
            let cols = String(line).components(separatedBy: "\t")
            guard cols.count >= 3, let freq = Int(cols[2]) else { return nil }
            return RecommendationRow(term: cols[0], pinyin: cols[1], freq: freq)
        }
    }

    static func parseFlagsSet(_ csv: String) -> Set<String> {
        Set(csv.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty })
    }

    static func buildFlags(
        enabled: Bool, pinned: Bool, alwaysLlm: Bool,
        pinyin: Bool, voiceAsr: Bool, voiceLlm: Bool
    ) -> String {
        var out: [String] = []
        if enabled { out.append("enabled") }
        if pinned { out.append("pinned") }
        if pinyin { out.append("pinyin") }
        if voiceAsr { out.append("voice_asr") }
        if voiceLlm { out.append("voice_llm") }
        if alwaysLlm { out.append("always_llm") }
        return out.isEmpty ? "none" : out.joined(separator: ",")
    }

    static func scopeBadges(_ flagsCsv: String) -> String {
        let f = parseFlagsSet(flagsCsv)
        var badges: [String] = []
        if f.contains("pinyin") { badges.append("拼") }
        if f.contains("voice_asr") { badges.append("语") }
        if f.contains("voice_llm") { badges.append("润") }
        if f.contains("always_llm") { badges.append("常驻") }
        return badges.isEmpty ? "停用" : badges.joined(separator: "·")
    }

    static func normalizePipe(_ raw: String) -> String {
        raw.replacingOccurrences(of: "，", with: "|")
            .replacingOccurrences(of: "｜", with: "|")
            .replacingOccurrences(of: ",", with: "|")
            .split(separator: "|")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
            .joined(separator: "|")
    }

    static func togglePackLayer(_ current: [String], name: String, enabled: Bool) -> [String] {
        var out = current.filter { $0 != name }
        if enabled {
            if name == "core.ior" { out.insert(name, at: 0) } else { out.append(name) }
        }
        return out
    }

    static func formatSize(_ bytes: UInt64) -> String {
        if bytes == 0 { return "未安装" }
        if bytes >= 1024 * 1024 {
            return String(format: "%.1f MB", Double(bytes) / 1_048_576.0)
        }
        if bytes >= 1024 {
            return String(format: "%.1f KB", Double(bytes) / 1024.0)
        }
        return "\(bytes) B"
    }
}
