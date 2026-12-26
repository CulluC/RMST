use crate::types::{OcrTextBlock, RawOcrLine, RmstColor, RmstRect};

const MIN_CONFIDENCE: f32 = 0.30;

/// Dispatches OCR line grouping by writing direction.
pub fn group_lines_directed(raw_lines: &[RawOcrLine], vertical_text: bool) -> Vec<OcrTextBlock> {
    if vertical_text {
        group_vertical_columns(raw_lines)
    } else {
        group_lines(raw_lines)
    }
}

/// Horizontal text grouper:
/// 1. Same-line horizontal merge (fragments on one visual row).
/// 2. Multi-line paragraph grouping (adjacent rows with compatible alignment & line height).
pub fn group_lines(raw_lines: &[RawOcrLine]) -> Vec<OcrTextBlock> {
    let mut lines: Vec<RawOcrLine> = raw_lines
        .iter()
        .filter(|line| {
            !line.text.trim().is_empty()
                && line.bounds.is_valid()
                && line.confidence >= MIN_CONFIDENCE
        })
        .cloned()
        .collect();

    if lines.is_empty() {
        return Vec::new();
    }

    lines.sort_by(|a, b| {
        a.bounds
            .top()
            .total_cmp(&b.bounds.top())
            .then_with(|| a.bounds.left().total_cmp(&b.bounds.left()))
    });

    let same_line = merge_same_line(lines);

    let mut groups: Vec<Vec<RawOcrLine>> = Vec::new();
    for line in same_line {
        if let Some(target_idx) = find_continuation_group(&groups, &line) {
            groups[target_idx].push(line);
        } else {
            groups.push(vec![line]);
        }
    }

    let mut result: Vec<OcrTextBlock> = groups.into_iter().map(build_horizontal_block).collect();
    result.sort_by(|a, b| {
        a.bounds
            .top()
            .total_cmp(&b.bounds.top())
            .then_with(|| a.bounds.left().total_cmp(&b.bounds.left()))
    });
    result
}

/// Vertical Japanese/CJK manga grouper:
/// 1. Separates clearly wide horizontal captions from vertical columns.
/// 2. Merges vertically split fragments belonging to the same column (top -> bottom).
/// 3. Groups adjacent columns right-to-left using column width as the character size basis.
pub fn group_vertical_columns(raw_lines: &[RawOcrLine]) -> Vec<OcrTextBlock> {
    let valid: Vec<RawOcrLine> = raw_lines
        .iter()
        .filter(|line| {
            !line.text.trim().is_empty()
                && line.bounds.is_valid()
                && line.confidence >= MIN_CONFIDENCE
        })
        .cloned()
        .collect();

    if valid.is_empty() {
        return Vec::new();
    }

    let mut vertical_raw = Vec::new();
    let mut across_raw = Vec::new();
    for line in valid {
        let char_count = line.text.trim().chars().count();
        // Clearly wide multi-character horizontal line on a vertical page (e.g. sign / chapter title).
        if char_count >= 3 && line.bounds.width > line.bounds.height * 2.1 {
            across_raw.push(line);
        } else {
            vertical_raw.push(line);
        }
    }

    let merged_cols = merge_same_column(vertical_raw);

    // Sort right-to-left (largest center_x first), then top-to-bottom.
    let mut cols = merged_cols;
    cols.sort_by(|a, b| {
        b.bounds
            .center_x()
            .total_cmp(&a.bounds.center_x())
            .then_with(|| a.bounds.top().total_cmp(&b.bounds.top()))
    });

    let mut col_groups: Vec<Vec<RawOcrLine>> = Vec::new();
    for col in cols {
        if let Some(target_idx) = find_vertical_continuation_group(&col_groups, &col) {
            col_groups[target_idx].push(col);
        } else {
            col_groups.push(vec![col]);
        }
    }

    let mut result: Vec<OcrTextBlock> = col_groups
        .into_iter()
        .map(build_vertical_block)
        .collect();

    if !across_raw.is_empty() {
        result.extend(group_lines(&across_raw));
    }

    // Order final vertical page blocks roughly right-to-left, top-to-bottom.
    result.sort_by(|a, b| {
        a.bounds
            .top()
            .total_cmp(&b.bounds.top())
            .then_with(|| b.bounds.right().total_cmp(&a.bounds.right()))
    });
    result
}

fn merge_same_column(mut lines: Vec<RawOcrLine>) -> Vec<RawOcrLine> {
    if lines.len() <= 1 {
        return lines;
    }

    // Partition fragments into vertical column lanes by horizontal overlap.
    let mut lanes: Vec<Vec<RawOcrLine>> = Vec::new();
    lines.sort_by(|a, b| {
        b.bounds
            .center_x()
            .total_cmp(&a.bounds.center_x())
            .then_with(|| a.bounds.top().total_cmp(&b.bounds.top()))
    });

    for line in lines.drain(..) {
        if let Some(lane) = lanes.iter_mut().find(|lane| {
            lane.iter().any(|existing| {
                horizontal_overlap_ratio(&existing.bounds, &line.bounds) >= 0.45
            })
        }) {
            lane.push(line);
        } else {
            lanes.push(vec![line]);
        }
    }

    let mut merged = Vec::new();
    for mut lane in lanes {
        lane.sort_by(|a, b| a.bounds.top().total_cmp(&b.bounds.top()));
        let mut iter = lane.into_iter();
        let Some(mut acc) = iter.next() else {
            continue;
        };

        for next in iter {
            let v_gap = next.bounds.top() - acc.bounds.bottom();
            let avg_w = (acc.bounds.width + next.bounds.width) * 0.5;
            let width_ratio = acc.bounds.width.max(next.bounds.width)
                / acc.bounds.width.min(next.bounds.width).max(1.0);

            if v_gap >= -avg_w * 0.45 && v_gap <= avg_w * 1.8 && width_ratio <= 1.85 {
                acc.text = join_inline(&acc.text, &next.text);
                acc.bounds = acc.bounds.union(&next.bounds);
                acc.confidence = (acc.confidence + next.confidence) * 0.5;
            } else {
                merged.push(acc);
                acc = next;
            }
        }
        merged.push(acc);
    }

    merged
}

fn find_vertical_continuation_group(
    groups: &[Vec<RawOcrLine>],
    candidate: &RawOcrLine,
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;

    for (idx, group) in groups.iter().enumerate() {
        let prev = group.last()?;
        let avg_w = (prev.bounds.width + candidate.bounds.width) * 0.5;
        if avg_w <= 0.0 {
            continue;
        }

        let width_ratio = prev.bounds.width.max(candidate.bounds.width)
            / prev.bounds.width.min(candidate.bounds.width).max(1.0);
        if width_ratio > 1.85 {
            continue;
        }

        // Reading right-to-left: `candidate` sits immediately to the left of `prev`.
        let h_gap = prev.bounds.left() - candidate.bounds.right();
        if h_gap < -avg_w * 0.45 || h_gap > avg_w * 1.45 {
            continue;
        }

        let v_overlap_r = vertical_overlap_ratio(&prev.bounds, &candidate.bounds);
        let top_delta = (prev.bounds.top() - candidate.bounds.top()).abs();
        let center_y_delta = (prev.bounds.center_y() - candidate.bounds.center_y()).abs();
        let best_v_align = top_delta.min(center_y_delta);

        let aligned = v_overlap_r >= 0.30 || best_v_align <= avg_w * 2.2;
        if !aligned {
            continue;
        }

        let score = h_gap.max(0.0) + best_v_align * 0.25;
        if best.map_or(true, |(_, best_score)| score < best_score) {
            best = Some((idx, score));
        }
    }

    best.map(|(idx, _)| idx)
}

fn build_vertical_block(group: Vec<RawOcrLine>) -> OcrTextBlock {
    let line_count = group.len() as u32;
    let mut bounds = group[0].bounds;
    let mut text = String::new();
    let mut conf_sum = 0.0f32;
    let mut char_size_sum = 0.0f32;

    for (i, col) in group.iter().enumerate() {
        bounds = bounds.union(&col.bounds);
        conf_sum += col.confidence;
        // For vertical CJK columns, each glyph is roughly square (~column width), not column height.
        let est_char = col.bounds.width.min(col.bounds.height);
        char_size_sum += est_char;
        if i == 0 {
            text.push_str(col.text.trim());
        } else {
            text = join_lines(&text, col.text.trim());
        }
    }

    OcrTextBlock {
        text,
        bounds,
        line_count,
        glyph_height: (char_size_sum / line_count as f32).max(10.0),
        confidence: conf_sum / line_count as f32,
        bg_color: RmstColor::DARK_BG,
        text_color: RmstColor::LIGHT_TEXT,
        patch: None,
    }
}

fn merge_same_line(mut lines: Vec<RawOcrLine>) -> Vec<RawOcrLine> {
    if lines.len() <= 1 {
        return lines;
    }

    let mut rows: Vec<Vec<RawOcrLine>> = Vec::new();
    for line in lines.drain(..) {
        if let Some(row) = rows.iter_mut().find(|row| {
            row.iter()
                .any(|existing| vertical_overlap_ratio(&existing.bounds, &line.bounds) >= 0.55)
        }) {
            row.push(line);
        } else {
            rows.push(vec![line]);
        }
    }

    let mut merged = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.bounds.left().total_cmp(&b.bounds.left()));
        let mut iter = row.into_iter();
        let Some(mut acc) = iter.next() else {
            continue;
        };

        for next in iter {
            let gap = next.bounds.left() - acc.bounds.right();
            let avg_h = (acc.bounds.height + next.bounds.height) * 0.5;
            let height_ratio = acc.bounds.height.max(next.bounds.height)
                / acc.bounds.height.min(next.bounds.height).max(1.0);

            if gap >= -avg_h * 0.35 && gap <= avg_h * 1.45 && height_ratio <= 1.65 {
                acc.text = join_inline(&acc.text, &next.text);
                acc.bounds = acc.bounds.union(&next.bounds);
                acc.confidence = (acc.confidence + next.confidence) * 0.5;
            } else {
                merged.push(acc);
                acc = next;
            }
        }
        merged.push(acc);
    }

    merged.sort_by(|a, b| {
        a.bounds
            .top()
            .total_cmp(&b.bounds.top())
            .then_with(|| a.bounds.left().total_cmp(&b.bounds.left()))
    });
    merged
}

fn find_continuation_group(groups: &[Vec<RawOcrLine>], candidate: &RawOcrLine) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;

    for (idx, group) in groups.iter().enumerate() {
        let prev = group.last()?;
        let avg_h = (prev.bounds.height + candidate.bounds.height) * 0.5;
        if avg_h <= 0.0 {
            continue;
        }

        let height_ratio = prev.bounds.height.max(candidate.bounds.height)
            / prev.bounds.height.min(candidate.bounds.height).max(1.0);
        if height_ratio > 1.45 {
            continue;
        }

        let v_gap = candidate.bounds.top() - prev.bounds.bottom();
        if v_gap < -avg_h * 0.35 || v_gap > avg_h * 0.95 {
            continue;
        }

        let h_overlap = horizontal_overlap(&prev.bounds, &candidate.bounds);
        let min_w = prev.bounds.width.min(candidate.bounds.width).max(1.0);
        let left_delta = (prev.bounds.left() - candidate.bounds.left()).abs();
        let center_delta = (prev.bounds.center_x() - candidate.bounds.center_x()).abs();
        let right_delta = (prev.bounds.right() - candidate.bounds.right()).abs();
        let best_align = left_delta.min(center_delta).min(right_delta);

        let aligned = best_align <= avg_h * 1.8 || (h_overlap / min_w) >= 0.45;
        if !aligned {
            continue;
        }

        let score = v_gap.max(0.0) + best_align * 0.25;
        if best.map_or(true, |(_, best_score)| score < best_score) {
            best = Some((idx, score));
        }
    }

    best.map(|(idx, _)| idx)
}

fn build_horizontal_block(group: Vec<RawOcrLine>) -> OcrTextBlock {
    let line_count = group.len() as u32;
    let mut bounds = group[0].bounds;
    let mut text = String::new();
    let mut conf_sum = 0.0f32;
    let mut height_sum = 0.0f32;

    for (i, line) in group.iter().enumerate() {
        bounds = bounds.union(&line.bounds);
        conf_sum += line.confidence;
        height_sum += line.bounds.height;
        if i == 0 {
            text.push_str(line.text.trim());
        } else {
            text = join_lines(&text, line.text.trim());
        }
    }

    OcrTextBlock {
        text,
        bounds,
        line_count,
        glyph_height: height_sum / line_count as f32,
        confidence: conf_sum / line_count as f32,
        bg_color: RmstColor::DARK_BG,
        text_color: RmstColor::LIGHT_TEXT,
        patch: None,
    }
}

fn vertical_overlap_ratio(a: &RmstRect, b: &RmstRect) -> f32 {
    let top = a.top().max(b.top());
    let bottom = a.bottom().min(b.bottom());
    let overlap = (bottom - top).max(0.0);
    let min_h = a.height.min(b.height).max(1.0);
    overlap / min_h
}

fn horizontal_overlap(a: &RmstRect, b: &RmstRect) -> f32 {
    (a.right().min(b.right()) - a.left().max(b.left())).max(0.0)
}

fn horizontal_overlap_ratio(a: &RmstRect, b: &RmstRect) -> f32 {
    let overlap = horizontal_overlap(a, b);
    let min_w = a.width.min(b.width).max(1.0);
    overlap / min_w
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xAC00..=0xD7AF
    )
}

fn join_inline(left: &str, right: &str) -> String {
    let l = left.trim_end();
    let r = right.trim_start();
    if l.is_empty() {
        return r.to_string();
    }
    if r.is_empty() {
        return l.to_string();
    }
    let last_cjk = l.chars().last().is_some_and(is_cjk);
    let first_cjk = r.chars().next().is_some_and(is_cjk);
    if last_cjk && first_cjk {
        format!("{l}{r}")
    } else {
        format!("{l} {r}")
    }
}

fn join_lines(above: &str, below: &str) -> String {
    let a = above.trim_end();
    let b = below.trim_start();
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }
    let last_cjk = a.chars().last().is_some_and(is_cjk);
    let first_cjk = b.chars().next().is_some_and(is_cjk);
    if last_cjk && first_cjk {
        format!("{a}{b}")
    } else {
        format!("{a} {b}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_same_row_and_paragraph_lines() {
        let raw = vec![
            RawOcrLine {
                text: "Hello".into(),
                bounds: RmstRect::new(10.0, 10.0, 60.0, 24.0),
                confidence: 0.95,
            },
            RawOcrLine {
                text: "world,".into(),
                bounds: RmstRect::new(80.0, 11.0, 65.0, 24.0),
                confidence: 0.92,
            },
            RawOcrLine {
                text: "how are you?".into(),
                bounds: RmstRect::new(12.0, 42.0, 130.0, 24.0),
                confidence: 0.90,
            },
            RawOcrLine {
                text: "OK".into(),
                bounds: RmstRect::new(12.0, 160.0, 40.0, 24.0),
                confidence: 0.99,
            },
        ];

        let blocks = group_lines(&raw);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "Hello world, how are you?");
        assert_eq!(blocks[0].line_count, 2);
        assert_eq!(blocks[1].text, "OK");
    }

    #[test]
    fn joins_cjk_lines_without_extra_spaces() {
        let raw = vec![
            RawOcrLine {
                text: "これは".into(),
                bounds: RmstRect::new(20.0, 20.0, 90.0, 28.0),
                confidence: 0.95,
            },
            RawOcrLine {
                text: "テストです。".into(),
                bounds: RmstRect::new(20.0, 56.0, 140.0, 28.0),
                confidence: 0.94,
            },
        ];

        let blocks = group_lines(&raw);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text, "これはテストです。");
    }

    #[test]
    fn groups_japanese_vertical_columns_right_to_left_and_separates_distant_text() {
        let raw = vec![
            // Leftmost column of narration box
            RawOcrLine {
                text: "もう二年。".into(),
                bounds: RmstRect::new(320.0, 520.0, 26.0, 120.0),
                confidence: 0.95,
            },
            // Middle column split into 2 vertical fragments
            RawOcrLine {
                text: "一人暮らし".into(),
                bounds: RmstRect::new(360.0, 520.0, 26.0, 120.0),
                confidence: 0.95,
            },
            RawOcrLine {
                text: "を始めて".into(),
                bounds: RmstRect::new(361.0, 646.0, 25.0, 100.0),
                confidence: 0.94,
            },
            // Rightmost column of narration box
            RawOcrLine {
                text: "実家を出て".into(),
                bounds: RmstRect::new(400.0, 520.0, 26.0, 130.0),
                confidence: 0.96,
            },
            // Distant separate vertical line far to the left/top
            RawOcrLine {
                text: "はずかしーっ".into(),
                bounds: RmstRect::new(60.0, 120.0, 24.0, 140.0),
                confidence: 0.85,
            },
        ];

        let blocks = group_vertical_columns(&raw);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].text, "はずかしーっ");
        assert_eq!(blocks[1].text, "実家を出て一人暮らしを始めてもう二年。");
        assert_eq!(blocks[1].line_count, 3);
        assert!(blocks[1].glyph_height < 35.0);
    }
}
