//! Declarative layout computation and pure geometric hit-testing for
//! Candidate, Voice Dictation, and OpenCoder Full-Duplex CUI overlays.

use crate::canvas::{rect, rect_contains, RectF};
use crate::color::rgb8;
use crate::layout_voice::layout_voice;
use crate::model::{CandidateModel, CuiPanelModel, HitTarget};
use crate::text::{ellipsize_end_px, ellipsize_start_px, measure_line, text_style, FontWeight};
use crate::theme::SiriPhase;

/// Outer transparent margin around the glass card (`0.0` so compositor
/// rounded-rect Dual-Kawase blur aligns pixel-for-pixel with the card edges
/// without creating a frosted halo outside the card).
pub const SHADOW_PAD_X: f32 = 0.0;
pub const SHADOW_PAD_TOP: f32 = 0.0;
pub const SHADOW_PAD_BOTTOM: f32 = 0.0;

pub(crate) const CARD_PAD_X: f32 = 15.0;
pub(crate) const CARD_PAD_Y: f32 = 12.0;
const MAX_CAND_CARD_W: f32 = 760.0;

#[derive(Debug, Clone, PartialEq)]
pub struct CandidateItemBox {
    pub index: u32,
    pub pill: RectF,
    pub num_pos: (f32, f32),
    pub num_box: RectF,
    pub word_pos: (f32, f32),
    pub word: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CandidateScene {
    pub card: RectF,
    pub preedit: String,
    pub preedit_pos: (f32, f32),
    pub preedit_w: f32,
    pub mode_tag: String,
    pub mode_pill: Option<RectF>,
    pub mode_pos: (f32, f32),
    pub aux: String,
    pub aux_banner: Option<RectF>,
    pub aux_pos: (f32, f32),
    pub divider_y: Option<f32>,
    pub items: Vec<CandidateItemBox>,
    pub page_text: String,
    pub page_pos: (f32, f32),
    pub prev_rect: Option<RectF>,
    pub next_rect: Option<RectF>,
    pub delete_mode: bool,
    pub pin_mode: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HintChipBox {
    pub rect: RectF,
    pub keycap: Option<(RectF, String, (f32, f32))>,
    pub text: String,
    pub text_pos: (f32, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceBlockBox {
    pub card: RectF,
    pub label: String,
    pub label_pos: (f32, f32),
    pub lines: Vec<(String, f32, f32)>,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceScene {
    pub card: RectF,
    pub phase: SiriPhase,
    pub is_error: bool,
    pub siri_orb: bool,
    pub orb_center: (f32, f32),
    pub orb_radius: f32,
    pub badge: String,
    pub badge_rect: RectF,
    pub badge_pos: (f32, f32),
    pub chips: Vec<HintChipBox>,
    pub wave_rect: Option<RectF>,
    pub blocks: Vec<VoiceBlockBox>,
}

/// Complete laid-out scene ready for rasterization and pointer hit-testing.
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutKind {
    Empty,
    Candidate(CandidateScene),
    Voice(VoiceScene),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutScene {
    pub logical_w: u32,
    pub logical_h: u32,
    pub card_rect: RectF,
    pub kind: LayoutKind,
}

/// Computes the exact logical layout for `model`.
pub fn compute_layout(model: &CuiPanelModel) -> LayoutScene {
    match model {
        CuiPanelModel::Hidden => LayoutScene {
            logical_w: 1,
            logical_h: 1,
            card_rect: RectF::default(),
            kind: LayoutKind::Empty,
        },
        CuiPanelModel::Candidate(c) => layout_candidate(c),
        CuiPanelModel::Voice(v) => layout_voice(v),
    }
}

/// Pure geometric hit-test in logical canvas coordinates.
pub fn hit_test(scene: &LayoutScene, x: f32, y: f32) -> HitTarget {
    let LayoutKind::Candidate(ref cand) = scene.kind else {
        return HitTarget::None;
    };
    if let Some(prev) = cand.prev_rect {
        if rect_contains(prev, x, y) {
            return HitTarget::PagePrev;
        }
    }
    if let Some(next) = cand.next_rect {
        if rect_contains(next, x, y) {
            return HitTarget::PageNext;
        }
    }
    for item in &cand.items {
        if rect_contains(item.pill, x, y) {
            return HitTarget::Candidate(item.index);
        }
    }
    HitTarget::None
}

fn layout_candidate(m: &CandidateModel) -> LayoutScene {
    let dummy = rgb8(255, 255, 255);
    let preedit_st = text_style(15.0, FontWeight::SemiBold, dummy);
    let aux_st = text_style(12.0, FontWeight::Medium, dummy);
    let word_st = text_style(15.0, FontWeight::Regular, dummy);
    let num_st = text_style(11.5, FontWeight::SemiBold, dummy);
    let page_st = text_style(11.5, FontWeight::Medium, dummy);
    let tag_st = text_style(11.0, FontWeight::SemiBold, dummy);

    let card_x = SHADOW_PAD_X;
    let card_y = SHADOW_PAD_TOP;
    let mut cur_y = card_y + CARD_PAD_Y;
    let mut content_w: f32 = 160.0;

    let mode_tag = if m.delete_mode {
        "删词"
    } else if m.pin_mode {
        "固定"
    } else if m.full_width {
        "全角"
    } else if m.ascii_mode {
        "EN"
    } else {
        "中"
    }
    .to_string();
    let mode_sz = measure_line(&mode_tag, tag_st);
    let mode_w = (mode_sz.width + 14.0).max(26.0);
    let mode_h = 20.0;

    let max_inner_w = MAX_CAND_CARD_W - CARD_PAD_X * 2.0;
    let has_preedit = !m.preedit.is_empty();
    let mut preedit_text = String::new();
    let mut preedit_pos = (card_x + CARD_PAD_X, cur_y);
    let mut preedit_w = 0.0_f32;
    if has_preedit {
        let max_preedit_w = (max_inner_w - mode_w - 16.0).max(80.0);
        let (fitted, psz) = ellipsize_start_px(&m.preedit, preedit_st, max_preedit_w);
        preedit_text = fitted;
        preedit_w = psz.width;
        preedit_pos = (card_x + CARD_PAD_X, cur_y);
        content_w = content_w.max(psz.width + 16.0 + mode_w);
        cur_y += psz.height.max(mode_h) + 8.0;
    }

    let mut aux_text = String::new();
    let mut aux_banner = None;
    let mut aux_pos = (card_x + CARD_PAD_X, cur_y);
    if !m.aux.is_empty() {
        let pad_x = if m.delete_mode || m.pin_mode {
            8.0
        } else {
            0.0
        };
        let pad_y = if m.delete_mode || m.pin_mode {
            4.0
        } else {
            0.0
        };
        let max_aux_w =
            (max_inner_w - pad_x * 2.0 - if !has_preedit { mode_w + 12.0 } else { 0.0 }).max(80.0);
        let (fitted, asz) = ellipsize_end_px(&m.aux, aux_st, max_aux_w);
        aux_text = fitted;
        let row_h = asz.height + pad_y * 2.0;
        let needed_w = asz.width + pad_x * 2.0 + if !has_preedit { mode_w + 12.0 } else { 0.0 };
        content_w = content_w.max(needed_w);
        aux_pos = (card_x + CARD_PAD_X + pad_x, cur_y + pad_y);
        if m.delete_mode || m.pin_mode {
            aux_banner = Some(rect(
                card_x + CARD_PAD_X,
                cur_y,
                asz.width + pad_x * 2.0,
                row_h,
            ));
        }
        cur_y += row_h + 8.0;
    }

    let mut divider_y = None;
    let mut items = Vec::with_capacity(m.candidates.len());
    let mut page_text = String::new();
    let mut page_pos = (0.0, 0.0);
    let mut prev_rect = None;
    let mut next_rect = None;

    if !m.candidates.is_empty() {
        if has_preedit || !m.aux.is_empty() {
            divider_y = Some(cur_y - 4.0);
            cur_y += 4.0;
        }
        let pager_reserve = if m.page_total > 1 {
            page_text = format!("{}/{}", m.page_current.max(1), m.page_total);
            let psz = measure_line(&page_text, page_st);
            10.0 + 18.0 + 4.0 + psz.width + 4.0 + 18.0
        } else {
            0.0
        };
        let pill_h = 30.0;
        let pill_gap = 6.0;
        let cand_budget = (max_inner_w - pager_reserve).max(96.0);
        let count = m.candidates.len();
        let gaps_w = pill_gap * count.saturating_sub(1) as f32;

        // First measure natural pill widths; only cap individual words when total exceeds budget.
        let mut measured: Vec<(String, f32, f32, f32, f32, f32)> = Vec::with_capacity(count);
        let mut natural_sum = gaps_w;
        for (i, word) in m.candidates.iter().enumerate() {
            let num_txt = format!("{}", (i + 1) % 10);
            let nsz = measure_line(&num_txt, num_st);
            let wsz = measure_line(word, word_st);
            let badge_w = (nsz.width + 8.0).max(18.0);
            let chrome_w = 8.0 + badge_w + 6.0 + 10.0;
            natural_sum += chrome_w + wsz.width;
            measured.push((
                word.clone(),
                nsz.width,
                nsz.height,
                badge_w,
                wsz.width,
                wsz.height,
            ));
        }

        let overflow = natural_sum > cand_budget;
        let chrome_total: f32 = measured.iter().map(|m| 8.0 + m.3 + 6.0 + 10.0).sum();
        let fair_word_max = ((cand_budget - gaps_w - chrome_total) / (count as f32)).max(34.0);

        let mut x = card_x + CARD_PAD_X;
        let badge_h = 18.0;
        for (i, (raw_word, nw, nh, badge_w, ww, wh)) in measured.into_iter().enumerate() {
            let (word, word_w, word_h) = if overflow && ww > fair_word_max {
                let (clipped, csz) = ellipsize_end_px(&raw_word, word_st, fair_word_max);
                (clipped, csz.width, csz.height)
            } else {
                (raw_word, ww, wh)
            };
            let pill_w = 8.0 + badge_w + 6.0 + word_w + 10.0;
            let pill = rect(x, cur_y, pill_w, pill_h);
            let num_box = rect(x + 7.0, cur_y + (pill_h - badge_h) * 0.5, badge_w, badge_h);
            let num_pos = (
                num_box.x + (badge_w - nw) * 0.5,
                num_box.y + (badge_h - nh) * 0.5,
            );
            let word_pos = (num_box.x + badge_w + 6.0, cur_y + (pill_h - word_h) * 0.5);
            items.push(CandidateItemBox {
                index: i as u32,
                pill,
                num_pos,
                num_box,
                word_pos,
                word,
            });
            x += pill_w + pill_gap;
        }
        let row_w = (x - pill_gap - (card_x + CARD_PAD_X)) + pager_reserve;
        content_w = content_w.max(row_w);
        cur_y += pill_h;
    } else if cur_y > card_y + CARD_PAD_Y {
        cur_y -= 8.0;
    }

    let card_w = (content_w + CARD_PAD_X * 2.0)
        .clamp(168.0, MAX_CAND_CARD_W)
        .ceil();
    let card_h = (cur_y + CARD_PAD_Y - card_y).max(44.0).ceil();
    let card = rect(card_x, card_y, card_w, card_h);

    let mode_y = card_y + CARD_PAD_Y + 1.0;
    let mode_pill = Some(rect(
        card.x + card.w - CARD_PAD_X - mode_w,
        mode_y,
        mode_w,
        mode_h,
    ));
    let mode_pos = (
        card.x + card.w - CARD_PAD_X - mode_w + (mode_w - mode_sz.width) * 0.5,
        mode_y + (mode_h - mode_sz.height) * 0.5,
    );

    if !items.is_empty() && m.page_total > 1 {
        let psz = measure_line(&page_text, page_st);
        let row_y = items[0].pill.y;
        let row_h = items[0].pill.h;
        let btn_w = 18.0;
        let next_x = card.x + card.w - CARD_PAD_X - btn_w;
        let txt_x = next_x - 4.0 - psz.width;
        let prev_x = txt_x - 4.0 - btn_w;
        prev_rect = Some(rect(prev_x, row_y + 4.0, btn_w, row_h - 8.0));
        next_rect = Some(rect(next_x, row_y + 4.0, btn_w, row_h - 8.0));
        page_pos = (txt_x, row_y + (row_h - psz.height) * 0.5);
    }

    if let Some(ref mut b) = aux_banner {
        b.w = (card.w - CARD_PAD_X * 2.0 - if has_preedit { 0.0 } else { mode_w + 10.0 }).max(b.w);
    }

    let logical_w = (card.w + SHADOW_PAD_X * 2.0).ceil() as u32;
    let logical_h = (card.h + SHADOW_PAD_TOP + SHADOW_PAD_BOTTOM).ceil() as u32;
    LayoutScene {
        logical_w,
        logical_h,
        card_rect: card,
        kind: LayoutKind::Candidate(CandidateScene {
            card,
            preedit: preedit_text,
            preedit_pos,
            preedit_w,
            mode_tag,
            mode_pill,
            mode_pos,
            aux: aux_text,
            aux_banner,
            aux_pos,
            divider_y,
            items,
            page_text,
            page_pos,
            prev_rect,
            next_rect,
            delete_mode: m.delete_mode,
            pin_mode: m.pin_mode,
        }),
    }
}
