//! A layout as text: the character grid and the Markdown report.
use super::*;

/// Draw the tree onto a character grid.
///
/// The design space has y pointing up, so row 0 is the top of the screen. A
/// cell covered by more than one node is drawn as `#`, which is the whole point
/// of the picture.
pub fn draw(tree: &UiTree, cols: usize, rows: usize) -> String {
    let cols = cols.clamp(16, 400);
    let rows = rows.clamp(8, 200);
    let mut cells = vec![vec![' '; cols]; rows];
    let mut owners: Vec<Vec<usize>> = vec![vec![0; cols]; rows];

    let mut leaves = Vec::new();
    for node in &tree.children {
        node.leaf_nodes(&mut leaves);
    }
    for node in &leaves {
        paint(&mut cells, &mut owners, node, cols, rows);
    }

    framed(cells, cols)
}

/// Paints one leaf's box onto the grid; a cell covered twice becomes `#`, and
/// the box's first row carries its text.
fn paint(cells: &mut [Vec<char>], owners: &mut [Vec<usize>], node: &UiNode, cols: usize, rows: usize) {
    let (kind, _, rect, text, _, _) = node_parts(node);
    if rect.x + rect.width <= 0.0 || rect.y + rect.height <= 0.0 || rect.x >= 100.0 || rect.y >= 100.0 {
        return; // waits outside the stage
    }
    let left = ((rect.x / 100.0) * cols as f64).round().max(0.0) as usize;
    let right = (((rect.x + rect.width) / 100.0) * cols as f64).round() as usize;
    // y is measured up from the bottom; rows are counted down from the top.
    let top = (((100.0 - rect.y - rect.height) / 100.0) * rows as f64).round() as usize;
    let bottom = (((100.0 - rect.y) / 100.0) * rows as f64).round() as usize;
    let right = right.min(cols).max(left + 1).min(cols);
    let bottom = bottom.min(rows).max(top + 1).min(rows);
    if top >= rows || left >= cols {
        return;
    }
    let fill = match kind {
        "button" => '=',
        "image" | "image_batch" => '@',
        _ => '-',
    };
    for row in top..bottom {
        for col in left..right {
            owners[row][col] += 1;
            cells[row][col] = if owners[row][col] > 1 { '#' } else { fill };
        }
    }
    // Label the first row of the box, leaving overlap marks visible.
    let label: Vec<char> = text.chars().collect();
    let width = right.saturating_sub(left);
    for (offset, character) in label.iter().take(width).enumerate() {
        let col = left + offset;
        if owners[top][col] > 1 {
            continue;
        }
        cells[top][col] = if character.is_whitespace() { fill } else { *character };
    }
}

/// The grid inside a `+---+` frame.
fn framed(cells: Vec<Vec<char>>, cols: usize) -> String {
    let mut out = String::with_capacity((cols + 3) * (cells.len() + 2));
    out.push('+');
    out.push_str(&"-".repeat(cols));
    out.push_str("+\n");
    for row in cells {
        out.push('|');
        out.extend(row);
        out.push_str("|\n");
    }
    out.push('+');
    out.push_str(&"-".repeat(cols));
    out.push('+');
    out
}

/// Render the report the way an AI or a reviewer reads it.
pub fn to_markdown(report: &LayoutReport) -> String {
    let mut out = String::new();
    push_nodes(&mut out, report);
    if report.findings.is_empty() {
        out.push_str("\nNo structural layout problems found.\n");
    } else {
        out.push_str(&format!("\n### {} findings\n\n", report.findings.len()));
        for finding in &report.findings {
            out.push_str(&format!("- **{}** {} → {}\n", finding.code, finding.detail, finding.resolution));
        }
    }
    push_evidence(&mut out, report);
    for assumption in &report.assumptions {
        out.push_str(&format!("\n> {assumption}\n"));
    }
    out
}

/// The grid and a table of every node.
fn push_nodes(out: &mut String, report: &LayoutReport) {
    out.push_str(&format!(
        "## UI layout: {} ({} nodes, {}x{} cells)\n\n```\n{}\n```\n\n",
        report.screen,
        report.nodes.len(),
        report.cols,
        report.rows,
        report.ascii
    ));
    out.push_str("| id | kind | x | y | w | h | text | asset |\n|---|---|---|---|---|---|---|---|\n");
    for node in &report.nodes {
        out.push_str(&format!(
            "| {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {} | {} |\n",
            node.id,
            node.kind,
            node.rect.x,
            node.rect.y,
            node.rect.width,
            node.rect.height,
            node.text.replace('|', "\\|"),
            node.asset.as_deref().unwrap_or("")
        ));
    }
}

/// The declared backgrounds and overlays, world-label crossings and waived
/// pairs, each section only when it has entries.
fn push_evidence(out: &mut String, report: &LayoutReport) {
    if !report.declared_backgrounds.is_empty() {
        let pairs: usize = report.declared_backgrounds.iter().map(|group| group.pair_count).sum();
        out.push_str(&format!("\n### {} declared background groups ({pairs} proven overlaps)\n\n", report.declared_backgrounds.len()));
        for group in &report.declared_backgrounds {
            let scope = match &group.scope {
                UiBackgroundScope::Screen { .. } => "screen".to_string(),
                UiBackgroundScope::Component { component } => format!("component '{component}'"),
            };
            out.push_str(&format!("- **UI_DECLARED_BACKGROUND** '{}' (node {}) uses background_for {scope}: {} later contained overlaps; example leaf IDs: {}.\n", group.background, group.background_node_index, group.pair_count, group.examples.join(", ")));
        }
    }
    if !report.declared_overlays.is_empty() {
        out.push_str(&format!("\n### {} declared decorative overlays\n\n", report.declared_overlays.len()));
        for group in &report.declared_overlays {
            out.push_str(&format!(
                "- **UI_DECLARED_OVERLAY** '{}' (node {}): {} explicit transient image overlaps; paint/input order unchanged.\n",
                group.overlay, group.overlay_node_index, group.pair_count
            ));
        }
    }
    if !report.world_label_overlaps.is_empty() {
        let pairs: usize = report.world_label_overlaps.iter().map(|group| group.pair_count).sum();
        out.push_str(&format!("\n### {} world-label overlaps ({pairs} leaf pairs, not findings)\n\n", report.world_label_overlaps.len()));
        for group in &report.world_label_overlaps {
            let examples = group.examples.iter().map(|[a, b]| format!("{a} / {b}")).collect::<Vec<_>>().join(", ");
            out.push_str(&format!(
                "- **{}** '{}' (follows '{}') and '{}' (follows '{}'): {} overlapping leaf pairs; examples: {examples}.\n",
                group.code, group.components[0], group.entities[0], group.components[1], group.entities[1], group.pair_count
            ));
        }
    }
    if !report.allowed_overlaps.is_empty() {
        out.push_str(&format!("\n### {} exact-policy intentional art overlaps\n\n", report.allowed_overlaps.len()));
        for finding in &report.allowed_overlaps {
            out.push_str(&format!("- **{}** {} → {}\n", finding.code, finding.detail, finding.resolution));
        }
    }
}
