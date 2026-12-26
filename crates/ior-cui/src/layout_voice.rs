//! Voice dictation and OpenCoder full-duplex glass card layout computation.

use crate::canvas::rect;
use crate::color::rgb8;
use crate::layout::{
    HintChipBox, LayoutKind, LayoutScene, VoiceBlockBox, VoiceScene, CARD_PAD_X, CARD_PAD_Y,
    SHADOW_PAD_BOTTOM, SHADOW_PAD_TOP, SHADOW_PAD_X,
};
use crate::model::VoiceCardModel;
use crate::text::{
    ellipsize_end_px, measure_line, text_display_cols, text_style, wrap_text_lines, FontWeight,
    TextSize,
};

const VOICE_WRAP_COLS: usize = 50;
const VOICE_MIN_CARD_W: f32 = 340.0;
const VOICE_MAX_CARD_W: f32 = 520.0;

fn format_keycap_label(raw: &str) -> String {
    raw.split('+')
        .map(|part| {
            let mut chs = part.chars();
            match chs.next() {
                Some(first) if first.is_ascii_alphabetic() => {
                    format!("{}{}", first.to_ascii_uppercase(), chs.as_str())
                }
                _ => part.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn split_keycap_hint(hint: &str) -> (Option<String>, String) {
    let trimmed = hint.trim();
    if let Some((head, tail)) = trimmed.split_once(' ') {
        let rest = tail.trim();
        if !head.is_empty()
            && !rest.is_empty()
            && head.bytes().all(|b| b.is_ascii_graphic())
            && head.chars().any(|c| c.is_ascii_alphabetic())
        {
            return (Some(format_keycap_label(head)), rest.to_string());
        }
    }
    (None, trimmed.to_string())
}

pub(crate) fn layout_voice(m: &VoiceCardModel) -> LayoutScene {
    let dummy = rgb8(255, 255, 255);
    let badge_st = text_style(13.0, FontWeight::SemiBold, dummy);
    let chip_st = text_style(11.0, FontWeight::Medium, dummy);
    let label_st = text_style(13.0, FontWeight::SemiBold, dummy);
    let body_st = text_style(14.0, FontWeight::Regular, dummy);

    let card_x = SHADOW_PAD_X;
    let card_y = SHADOW_PAD_TOP;
    let orb_radius = if m.siri_orb { 22.0 } else { 0.0 };
    let header_left = card_x
        + CARD_PAD_X
        + if m.siri_orb {
            orb_radius * 2.0 + 14.0
        } else {
            0.0
        };

    let max_header_right = card_x + VOICE_MAX_CARD_W - CARD_PAD_X;
    let max_badge_w = (max_header_right - header_left).max(120.0);
    let (badge_text, badge_sz) = ellipsize_end_px(&m.badge, badge_st, max_badge_w - 18.0);
    let badge_h = 24.0;
    let badge_w = badge_sz.width + 18.0;
    let badge_rect = rect(header_left, card_y + CARD_PAD_Y, badge_w, badge_h);
    let badge_pos = (
        badge_rect.x + 9.0,
        badge_rect.y + (badge_h - badge_sz.height) * 0.5,
    );

    let mut key_st = text_style(10.5, FontWeight::SemiBold, dummy);
    key_st.mono_digits = true;
    let mut chips = Vec::with_capacity(m.hints.len());
    let mut chip_x = header_left;
    let mut chip_y = badge_rect.y + badge_h + 7.0;
    let mut max_chip_right = header_left;
    let chip_h = 20.0;
    for hint in &m.hints {
        if hint.trim().is_empty() {
            continue;
        }
        let (key_opt, label_text) = split_keycap_hint(hint);
        if let Some(key_text) = key_opt {
            let ksz = measure_line(&key_text, key_st);
            let lsz = measure_line(&label_text, chip_st);
            let kw = ksz.width + 10.0;
            let kh = 18.0;
            let total_w = kw + 5.0 + lsz.width;
            if chip_x > header_left && chip_x + total_w > max_header_right {
                chip_x = header_left;
                chip_y += chip_h + 6.0;
            }
            let krect = rect(chip_x, chip_y + (chip_h - kh) * 0.5, kw, kh);
            let kpos = (krect.x + 5.0, krect.y + (kh - ksz.height) * 0.5);
            let tpos = (chip_x + kw + 5.0, chip_y + (chip_h - lsz.height) * 0.5);
            chips.push(HintChipBox {
                rect: rect(chip_x, chip_y, total_w, chip_h),
                keycap: Some((krect, key_text, kpos)),
                text: label_text,
                text_pos: tpos,
            });
            chip_x += total_w + 10.0;
            max_chip_right = max_chip_right.max(chip_x - 10.0);
        } else {
            let hsz = measure_line(&label_text, chip_st);
            let cw = hsz.width + 14.0;
            if chip_x > header_left && chip_x + cw > max_header_right {
                chip_x = header_left;
                chip_y += chip_h + 6.0;
            }
            chips.push(HintChipBox {
                rect: rect(chip_x, chip_y, cw, chip_h),
                keycap: None,
                text: label_text,
                text_pos: (chip_x + 7.0, chip_y + (chip_h - hsz.height) * 0.5),
            });
            chip_x += cw + 7.0;
            max_chip_right = max_chip_right.max(chip_x - 7.0);
        }
    }

    let header_right = (badge_rect.x + badge_rect.w).max(max_chip_right);
    let mut needed_w = (header_right - card_x) + CARD_PAD_X;
    let header_bottom = (chip_y + if chips.is_empty() { 0.0 } else { chip_h })
        .max(card_y + CARD_PAD_Y + orb_radius * 2.0);
    let orb_center = (
        card_x + CARD_PAD_X + orb_radius,
        card_y + CARD_PAD_Y + (header_bottom - (card_y + CARD_PAD_Y)) * 0.5,
    );

    let mut cur_y = header_bottom + 10.0;
    let wave_rect = if m.siri_orb && !m.is_error {
        let wr = rect(card_x + CARD_PAD_X, cur_y, 260.0, 26.0);
        cur_y += wr.h + 10.0;
        Some(wr)
    } else {
        None
    };

    let mut blocks = Vec::with_capacity(m.blocks.len());
    let sub_pad_x = 11.0;
    let sub_pad_y = 8.0;
    let line_gap = 3.0;
    for blk in &m.blocks {
        let prefix_cols = text_display_cols(&blk.label);
        let wrapped = wrap_text_lines(
            &blk.body,
            VOICE_WRAP_COLS,
            prefix_cols,
            blk.max_lines,
            blk.keep_tail,
        );
        if wrapped.is_empty() {
            continue;
        }
        let lsz = if blk.label.is_empty() {
            TextSize::default()
        } else {
            measure_line(&blk.label, label_st)
        };
        let max_text_w = VOICE_MAX_CARD_W - CARD_PAD_X * 2.0 - sub_pad_x * 2.0;
        let mut label_pos = (card_x + CARD_PAD_X + sub_pad_x, cur_y + sub_pad_y);
        let mut line_y = cur_y + sub_pad_y;
        let mut block_max_w = 0.0_f32;
        let mut laid_lines = Vec::with_capacity(wrapped.len());
        for (idx, raw_line) in wrapped.into_iter().enumerate() {
            let prefix_w = if idx == 0 && !blk.label.is_empty() {
                lsz.width + 3.0
            } else {
                0.0
            };
            let avail_w = (max_text_w - prefix_w).max(60.0);
            let (line, bsz) = ellipsize_end_px(&raw_line, body_st, avail_w);
            let lx = card_x + CARD_PAD_X + sub_pad_x + prefix_w;
            let row_w = prefix_w + bsz.width;
            block_max_w = block_max_w.max(row_w);
            let row_h = bsz.height.max(if idx == 0 { lsz.height } else { 0.0 });
            if idx == 0 {
                label_pos.1 = line_y + (row_h - lsz.height) * 0.5;
            }
            laid_lines.push((line, lx, line_y + (row_h - bsz.height) * 0.5));
            line_y += row_h + line_gap;
        }
        let box_h = (line_y - line_gap - cur_y) + sub_pad_y;
        let box_w = block_max_w + sub_pad_x * 2.0;
        needed_w = needed_w.max(box_w + CARD_PAD_X * 2.0);
        blocks.push(VoiceBlockBox {
            card: rect(card_x + CARD_PAD_X, cur_y, box_w, box_h),
            label: blk.label.clone(),
            label_pos,
            lines: laid_lines,
            primary: blk.primary,
        });
        cur_y += box_h + 8.0;
    }

    cur_y -= if !blocks.is_empty() { 8.0 } else { 10.0 };

    let card_w = needed_w.clamp(VOICE_MIN_CARD_W, VOICE_MAX_CARD_W).ceil();
    let card_h = (cur_y + CARD_PAD_Y - card_y).max(72.0).ceil();
    let card = rect(card_x, card_y, card_w, card_h);
    let inner_w = card_w - CARD_PAD_X * 2.0;

    let wave_rect = wave_rect.map(|mut wr| {
        wr.w = inner_w;
        wr
    });
    for blk in &mut blocks {
        blk.card.w = inner_w;
    }

    let logical_w = (card.w + SHADOW_PAD_X * 2.0).ceil() as u32;
    let logical_h = (card.h + SHADOW_PAD_TOP + SHADOW_PAD_BOTTOM).ceil() as u32;
    LayoutScene {
        logical_w,
        logical_h,
        card_rect: card,
        kind: LayoutKind::Voice(VoiceScene {
            card,
            phase: m.phase,
            is_error: m.is_error,
            siri_orb: m.siri_orb,
            orb_center,
            orb_radius,
            badge: badge_text,
            badge_rect,
            badge_pos,
            chips,
            wave_rect,
            blocks,
        }),
    }
}
