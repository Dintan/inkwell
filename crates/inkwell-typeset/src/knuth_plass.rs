//! Knuth-Plass optimal paragraph line-breaking algorithm with TeX hyphenation (EN / ES / DE).
//!
//! Uses dynamic programming over boxes, glues, and penalties to minimize total line demerits
//! across an entire paragraph, eliminating uneven inter-word spacing and typographic rivers.

use hyphenation::{Hyphenator, Language, Load, Standard};

/// Infinity penalty (disallows breaking at this point).
pub const INF_PENALTY: f32 = 10_000.0;
/// Forced line break penalty (e.g. end of paragraph or `<br>`).
pub const FORCED_BREAK_PENALTY: f32 = -10_000.0;
/// Standard hyphenation penalty.
pub const HYPHEN_PENALTY: f32 = 50.0;
/// Demerits added when two consecutive lines end with a flagged penalty (hyphen).
const FLAGGED_DEMERITS: f32 = 3000.0;
/// Demerits added when adjacent lines differ by more than 1 fitness class.
const FITNESS_DEMERITS: f32 = 3000.0;

/// An atomic item in a Knuth-Plass paragraph stream.
#[derive(Debug, Clone)]
pub enum KpItem {
    /// Non-breakable content box (word or syllable fragment).
    Box {
        width: f32,
        fragment_idx: usize,
    },
    /// Stretchable/shrinkable inter-word space.
    Glue {
        width: f32,
        stretch: f32,
        shrink: f32,
    },
    /// Potential or forced line break point (e.g. hyphenation point or paragraph end).
    Penalty {
        width: f32,
        penalty: f32,
        flagged: bool,
        /// Optional hyphen fragment index to append if this break is taken.
        hyphen_fragment_idx: Option<usize>,
    },
}

/// A chosen line break in the `KpItem` stream.
#[derive(Debug, Clone)]
pub struct LineBreak {
    /// Inclusive start index into `items`.
    pub start_item: usize,
    /// Inclusive end index into `items` (the break item itself, or last box on line).
    pub end_item: usize,
    /// Glue adjustment ratio `r` for this line (0.0 for ragged/unjustified or exact fit).
    pub adjustment_ratio: f32,
    /// If the line broke at a hyphenation penalty, the hyphen fragment index to render.
    pub hyphen_fragment_idx: Option<usize>,
}

/// Language-aware TeX hyphenator wrapper.
pub struct ParagraphHyphenator {
    dict: Option<Standard>,
}

impl ParagraphHyphenator {
    /// Load an embedded TeX hyphenation dictionary for English, Spanish, or German.
    pub fn for_language(lang: &str) -> Self {
        let lower = lang.trim().to_ascii_lowercase();
        let target = if lower.starts_with("es") {
            Language::Spanish
        } else if lower.starts_with("de") {
            Language::German1996
        } else {
            Language::EnglishUS
        };
        let dict = Standard::from_embedded(target).ok();
        Self { dict }
    }

    /// Return byte indices within `word` where a hyphen break is permitted.
    /// Only hyphenates alphabetic words of at least 5 characters.
    pub fn break_indices(&self, word: &str) -> Vec<usize> {
        let Some(ref dict) = self.dict else {
            return Vec::new();
        };
        if word.chars().count() < 5 {
            return Vec::new();
        }
        // Only hyphenate clean alphabetic slices (avoid splitting punctuation or URLs)
        let leading_trim = word
            .char_indices()
            .find(|(_, c)| c.is_alphabetic())
            .map(|(i, _)| i);
        let trailing_trim = word
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_alphabetic())
            .map(|(i, c)| i + c.len_utf8());

        let (Some(start), Some(end)) = (leading_trim, trailing_trim) else {
            return Vec::new();
        };
        if end <= start {
            return Vec::new();
        }
        let core = &word[start..end];
        if core.chars().count() < 5 || !core.chars().all(|c| c.is_alphabetic()) {
            return Vec::new();
        }

        let hyphenated = dict.hyphenate(core);
        hyphenated
            .breaks
            .into_iter()
            .map(|b| start + b)
            .filter(|&idx| idx > start + 1 && idx + 1 < end)
            .collect()
    }
}

/// Run the Knuth-Plass optimal line-breaking algorithm on `items`.
///
/// `line_width_for(line_index)` returns the available pixel width for each line
/// (allowing first-line indent to reduce line 0 width cleanly).
pub fn break_lines<F>(items: &[KpItem], line_width_for: F, justify: bool) -> Vec<LineBreak>
where
    F: Fn(usize) -> f32,
{
    if items.is_empty() {
        return Vec::new();
    }

    // Multi-pass tolerance: tight -> normal -> loose -> emergency
    for &tolerance in &[1.5_f32, 3.0_f32, 8.0_f32, 24.0_f32] {
        if let Some(breaks) = knuth_plass_pass(items, &line_width_for, tolerance, justify) {
            return breaks;
        }
    }

    // Emergency greedy fallback (handles extremely narrow columns or unbreakable long words)
    greedy_fallback(items, &line_width_for)
}

#[derive(Debug, Clone)]
struct ActiveNode {
    /// Index of the break item (`0` represents the virtual start of the paragraph).
    item_idx: usize,
    /// Line number ended by this breakpoint (0 for virtual start).
    line: usize,
    /// Fitness class 0..=3 (0=tight, 1=normal, 2=loose, 3=very loose).
    fitness: u8,
    /// Total cumulative demerits up to this node.
    demerits: f64,
    /// Adjustment ratio used on the line ending at this node.
    ratio: f32,
    /// Cumulative sums at the start of the NEXT line (after skipping trailing glue/penalties).
    next_start_item: usize,
    cum_w: f32,
    cum_y: f32,
    cum_z: f32,
    /// Index into `nodes` arena of the previous breakpoint.
    prev: Option<usize>,
    /// Whether this breakpoint was a flagged penalty.
    flagged: bool,
    /// Hyphen fragment index if broken at a hyphen penalty.
    hyphen_fragment_idx: Option<usize>,
}

fn knuth_plass_pass<F>(
    items: &[KpItem],
    line_width_for: &F,
    tolerance: f32,
    justify: bool,
) -> Option<Vec<LineBreak>>
where
    F: Fn(usize) -> f32,
{
    let n = items.len();
    // Precompute prefix sums of width (w), stretch (y), shrink (z)
    let mut prefix_w = vec![0.0_f32; n + 1];
    let mut prefix_y = vec![0.0_f32; n + 1];
    let mut prefix_z = vec![0.0_f32; n + 1];

    for (i, item) in items.iter().enumerate() {
        prefix_w[i + 1] = prefix_w[i];
        prefix_y[i + 1] = prefix_y[i];
        prefix_z[i + 1] = prefix_z[i];
        match *item {
            KpItem::Box { width, .. } => prefix_w[i + 1] += width,
            KpItem::Glue {
                width,
                stretch,
                shrink,
            } => {
                prefix_w[i + 1] += width;
                prefix_y[i + 1] += stretch;
                prefix_z[i + 1] += shrink;
            }
            KpItem::Penalty { .. } => {}
        }
    }

    let mut nodes: Vec<ActiveNode> = Vec::with_capacity(64);
    nodes.push(ActiveNode {
        item_idx: 0,
        line: 0,
        fitness: 1,
        demerits: 0.0,
        ratio: 0.0,
        next_start_item: 0,
        cum_w: 0.0,
        cum_y: 0.0,
        cum_z: 0.0,
        prev: None,
        flagged: false,
        hyphen_fragment_idx: None,
    });
    let mut active: Vec<usize> = vec![0];

    for i in 0..n {
        let is_legal_break = match items[i] {
            KpItem::Box { .. } => false,
            KpItem::Glue { .. } => i > 0 && matches!(items[i - 1], KpItem::Box { .. }),
            KpItem::Penalty { penalty, .. } => penalty < INF_PENALTY,
        };

        if !is_legal_break {
            continue;
        }

        let (pen_width, pen_val, pen_flagged, pen_hyphen) = match items[i] {
            KpItem::Penalty {
                width,
                penalty,
                flagged,
                hyphen_fragment_idx,
            } => (width, penalty, flagged, hyphen_fragment_idx),
            _ => (0.0, 0.0, false, None),
        };

        let mut next_active = Vec::with_capacity(active.len());
        // Best candidate per fitness class (0..4) for this breakpoint `i`
        let mut best_for_class: [Option<(f64, usize, f32, usize)>; 4] = [None; 4];

        for &a_idx in &active {
            let a = &nodes[a_idx];
            let line_w = line_width_for(a.line);
            let actual_w = (prefix_w[i] - a.cum_w) + pen_width;
            let actual_y = prefix_y[i] - a.cum_y;
            let actual_z = prefix_z[i] - a.cum_z;

            let ratio = if actual_w < line_w {
                if actual_y > 0.0001 {
                    (line_w - actual_w) / actual_y
                } else {
                    10_000.0
                }
            } else if actual_w > line_w {
                if actual_z > 0.0001 {
                    (line_w - actual_w) / actual_z
                } else {
                    -10_000.0
                }
            } else {
                0.0
            };

            // Deactivate if line is already too tight or this is a forced break
            if ratio >= -1.0 && pen_val > FORCED_BREAK_PENALTY {
                next_active.push(a_idx);
            }

            // Check feasibility
            let feasible = (ratio >= -1.0 && ratio <= tolerance)
                || (pen_val <= FORCED_BREAK_PENALTY && ratio >= -1.0 && actual_w <= line_w + actual_z + 1.0);

            if feasible {
                let badness = 100.0 * ratio.abs().powi(3);
                let mut d: f64 = if pen_val >= 0.0 {
                    let t = 1.0 + badness as f64 + pen_val as f64;
                    t * t
                } else if pen_val > FORCED_BREAK_PENALTY {
                    let t = 1.0 + badness as f64;
                    t * t - (pen_val as f64) * (pen_val as f64)
                } else {
                    let t = 1.0 + badness as f64;
                    t * t
                };

                if pen_flagged && a.flagged {
                    d += FLAGGED_DEMERITS as f64;
                }

                let fitness: u8 = if ratio < -0.5 {
                    0
                } else if ratio <= 0.5 {
                    1
                } else if ratio <= 1.0 {
                    2
                } else {
                    3
                };

                if (fitness as i16 - a.fitness as i16).abs() > 1 {
                    d += FITNESS_DEMERITS as f64;
                }

                let total_d = a.demerits + d;
                let slot = &mut best_for_class[fitness as usize];
                if slot.is_none() || total_d < slot.unwrap().0 {
                    let effective_ratio = if justify && pen_val > FORCED_BREAK_PENALTY {
                        ratio.clamp(-1.0, tolerance)
                    } else {
                        0.0
                    };
                    *slot = Some((total_d, a_idx, effective_ratio, a.line + 1));
                }
            }
        }

        // Compute start of next line after break `i` (skip subsequent glue and non-forced penalties)
        let mut next_start = i + 1;
        while next_start < n {
            match items[next_start] {
                KpItem::Glue { .. } => next_start += 1,
                KpItem::Penalty { penalty, .. } if penalty > FORCED_BREAK_PENALTY => {
                    next_start += 1;
                }
                _ => break,
            }
        }

        for (fitness, cand) in best_for_class.into_iter().enumerate() {
            if let Some((total_d, prev_idx, ratio, line_num)) = cand {
                let new_idx = nodes.len();
                nodes.push(ActiveNode {
                    item_idx: i,
                    line: line_num,
                    fitness: fitness as u8,
                    demerits: total_d,
                    ratio,
                    next_start_item: next_start,
                    cum_w: prefix_w[next_start],
                    cum_y: prefix_y[next_start],
                    cum_z: prefix_z[next_start],
                    prev: Some(prev_idx),
                    flagged: pen_flagged,
                    hyphen_fragment_idx: pen_hyphen,
                });
                next_active.push(new_idx);
            }
        }

        active = next_active;
        if active.is_empty() {
            return None;
        }
    }

    // Pick the active node at the end with lowest total demerits
    let best_end = active
        .into_iter()
        .filter(|&idx| nodes[idx].item_idx == n - 1)
        .min_by(|&a, &b| {
            nodes[a]
                .demerits
                .partial_cmp(&nodes[b].demerits)
                .unwrap_or(std::cmp::Ordering::Equal)
        })?;

    // Reconstruct breakpoints backwards
    let mut chain = Vec::new();
    let mut cur = best_end;
    while let Some(prev_idx) = nodes[cur].prev {
        let node = &nodes[cur];
        let prev = &nodes[prev_idx];
        chain.push(LineBreak {
            start_item: prev.next_start_item,
            end_item: node.item_idx,
            adjustment_ratio: node.ratio,
            hyphen_fragment_idx: node.hyphen_fragment_idx,
        });
        cur = prev_idx;
    }
    chain.reverse();
    Some(chain)
}

/// Simple greedy line breaker used only if Knuth-Plass cannot find a feasible pass
/// (for instance, a single word wider than the entire page width).
fn greedy_fallback<F>(items: &[KpItem], line_width_for: &F) -> Vec<LineBreak>
where
    F: Fn(usize) -> f32,
{
    let n = items.len();
    let mut breaks = Vec::new();
    let mut line_start = 0;
    let mut line_idx = 0;

    while line_start < n {
        // Skip leading glue
        while line_start < n && matches!(items[line_start], KpItem::Glue { .. }) {
            line_start += 1;
        }
        if line_start >= n {
            break;
        }

        let max_w = line_width_for(line_idx);
        let mut cur_w = 0.0_f32;
        let mut last_legal_break: Option<(usize, Option<usize>)> = None;
        let mut i = line_start;
        let mut broke = false;

        while i < n {
            match items[i] {
                KpItem::Box { width, .. } => {
                    if cur_w + width > max_w && last_legal_break.is_some() {
                        let (b_idx, hyp) = last_legal_break.unwrap();
                        breaks.push(LineBreak {
                            start_item: line_start,
                            end_item: b_idx,
                            adjustment_ratio: 0.0,
                            hyphen_fragment_idx: hyp,
                        });
                        line_start = b_idx + 1;
                        line_idx += 1;
                        broke = true;
                        break;
                    }
                    cur_w += width;
                }
                KpItem::Glue { width, .. } => {
                    if i > line_start && matches!(items[i - 1], KpItem::Box { .. }) {
                        last_legal_break = Some((i, None));
                    }
                    cur_w += width;
                }
                KpItem::Penalty {
                    width,
                    penalty,
                    hyphen_fragment_idx,
                    ..
                } => {
                    if penalty <= FORCED_BREAK_PENALTY {
                        breaks.push(LineBreak {
                            start_item: line_start,
                            end_item: i,
                            adjustment_ratio: 0.0,
                            hyphen_fragment_idx,
                        });
                        line_start = i + 1;
                        line_idx += 1;
                        broke = true;
                        break;
                    } else if penalty < INF_PENALTY && cur_w + width <= max_w {
                        last_legal_break = Some((i, hyphen_fragment_idx));
                    }
                }
            }
            i += 1;
        }

        if !broke {
            breaks.push(LineBreak {
                start_item: line_start,
                end_item: n - 1,
                adjustment_ratio: 0.0,
                hyphen_fragment_idx: None,
            });
            break;
        }
    }

    breaks
}
