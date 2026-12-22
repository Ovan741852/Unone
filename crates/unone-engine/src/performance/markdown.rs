//! A performance report as Markdown.
use super::*;

/// Span lines printed per slow frame in Markdown; JSON keeps `MAX_FRAME_SPANS`.
const MARKDOWN_FRAME_SPANS: usize = 12;

/// A slow frame's spans as a tree, each under the span open around its
/// longest call; one whose parent is not listed starts a branch of its own.
fn push_frame_spans(out: &mut String, frame: &SlowestFrame) {
    struct Tree<'a> {
        spans: &'a [FrameSpan],
        shown: Vec<bool>,
        lines: usize,
    }
    impl Tree<'_> {
        fn line(&mut self, out: &mut String, at: usize, indent: usize, orphan: bool) {
            let spans = self.spans;
            let span = &spans[at];
            let calls = if span.calls == 1 { String::new() } else { format!(", {} calls, max {:.3}", span.calls, span.max_ms) };
            let within = match (&span.parent, orphan) {
                (Some(parent), true) => format!(" (in {parent})"),
                _ => String::new(),
            };
            out.push_str(&format!("{}- {} {:.3}{calls}{within}\n", "  ".repeat(indent), span.name, span.total_ms));
            self.shown[at] = true;
            self.lines += 1;
            for child in 0..self.spans.len() {
                if !self.shown[child]
                    && self.lines < MARKDOWN_FRAME_SPANS
                    && self.spans[child].parent.as_deref() == Some(span.name.as_str())
                {
                    self.line(out, child, indent + 1, false);
                }
            }
        }
    }
    let mut tree = Tree { spans: &frame.spans, shown: vec![false; frame.spans.len()], lines: 0 };
    // Roots, then branches whose parent is not listed, then anything left.
    let listed = |name: &str| frame.spans.iter().any(|span| span.name == name);
    for pass in 0..3 {
        for at in 0..frame.spans.len() {
            let parent = frame.spans[at].parent.as_deref();
            let starts = match pass {
                0 => parent.is_none(),
                1 => parent.is_some_and(|p| !listed(p)),
                _ => true,
            };
            if starts && !tree.shown[at] && tree.lines < MARKDOWN_FRAME_SPANS {
                tree.line(out, at, 1, pass > 0);
            }
        }
    }
    let hidden = frame.spans.len() - tree.lines + frame.spans_omitted;
    if hidden > 0 {
        out.push_str(&format!("  - ... {hidden} more span name(s)\n"));
    }
}

/// Render the report the way an author reads it before deciding what to fix.
pub fn to_markdown(report: &PerformanceReport) -> String {
    let mut out = String::new();
    push_summary(&mut out, report);
    out.push_str(&format!(
        "\nPer frame: {} entities ({} with rigidbodies), {} UI nodes, {} effects, {} tweens, {} observations\n",
        report.counts.entities,
        report.counts.rigidbodies,
        report.counts.ui_nodes,
        report.counts.effects,
        report.counts.tweens,
        report.counts.observations
    ));
    if let Some(startup) = &report.startup {
        out.push_str(&format!(
            "\nStartup: imports {:.3} ms, project {:.3} ms, script {:.3} ms, Game.start {:.3} ms; Luau heap after start {} bytes\n",
            startup.imports_ms, startup.project_ms, startup.script_ms, startup.start_ms, startup.luau_heap_after_start_bytes
        ));
    }
    if let Some(presentation) = &report.presentation {
        push_ui_churn(&mut out, &presentation.ui);
        if !presentation.meshes_rewritten.is_empty() {
            out.push_str("\nWorld meshes rewritten with the same topology:\n");
            for mesh in &presentation.meshes_rewritten {
                out.push_str(&format!(
                    "- {}: {} of {} frames, {:.0} bytes a frame\n",
                    mesh.id, mesh.frames, presentation.ui.ticks, mesh.bytes_per_tick
                ));
            }
        }
    }
    push_script_profile(&mut out, report);
    for note in &report.notes {
        out.push_str(&format!("\n> {note}\n"));
    }
    out
}

/// The headline numbers, the phase table and the slowest frames.
fn push_summary(out: &mut String, report: &PerformanceReport) {
    out.push_str(&format!("## Performance: {} frames in {:.3} ms\n\n", report.frames, report.total_ms));
    out.push_str(&format!(
        "- mean {:.3} ms/frame, median {:.3}, p95 {:.3}\n",
        report.mean_frame_ms, report.median_frame_ms, report.p95_frame_ms
    ));
    out.push_str(&format!(
        "- sustained {:.1} fps against a {:.3} ms fixed timestep budget\n",
        report.sustained_fps, report.frame_budget_ms
    ));
    out.push_str(&format!("- {} frame(s) over budget\n", report.frames_over_budget));
    out.push_str(&format!("- Luau heap {} bytes\n\n", report.luau_memory_bytes));
    out.push_str("| phase | total ms | mean ms | share |\n|---|---|---|---|\n");
    for phase in &report.phases {
        out.push_str(&format!("| {} | {:.3} | {:.3} | {:.1}% |\n", phase.name, phase.total_ms, phase.mean_ms, phase.share * 100.0));
    }
    if let Some(slowest) = &report.slowest_frame {
        out.push_str(&format!(
            "\nSlowest frame {}: {:.3} ms (script {:.3}, physics {:.3}, observe {:.3})\n",
            slowest.frame, slowest.total_ms, slowest.script_ms, slowest.physics_ms, slowest.observe_ms
        ));
    }
    if report.slowest_frames.iter().any(|frame| !frame.spans.is_empty()) {
        out.push_str("\nSlowest frames with their spans (inclusive ms, each under the span it ran in):\n");
        for frame in &report.slowest_frames {
            out.push_str(&format!("- frame {}: {:.3} ms (script {:.3})\n", frame.frame, frame.total_ms, frame.script_ms));
            push_frame_spans(out, frame);
        }
    }
}

/// What the UI republished, and the groups that republished most unchanged.
fn push_ui_churn(out: &mut String, ui: &UiChurnReport) {
    let per_tick = |value: Option<f64>| value.map_or("-".to_string(), |value| format!("{value:.1}"));
    out.push_str(&format!(
        "\nUI publication: {} publications ({} skipped republishes) over {} frames; {} nodes a frame, {} unchanged, {} changed, {} new; {} parsed, {} reused\n",
        ui.publications,
        ui.skipped_republishes,
        ui.ticks,
        per_tick(ui.nodes_published_per_tick),
        per_tick(ui.nodes_unchanged_per_tick),
        per_tick(ui.nodes_changed_per_tick),
        per_tick(ui.nodes_new_per_tick),
        per_tick(ui.nodes_parsed_per_tick),
        per_tick(ui.nodes_reused_per_tick)
    ));
    if !ui.top_unchanged.is_empty() {
        out.push_str("\n| top-level group | example | instances | unchanged a frame |\n|---|---|---|---|\n");
        for group in &ui.top_unchanged {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                group.group,
                group.example,
                group.instances,
                per_tick(group.nodes_unchanged_per_tick)
            ));
        }
    }
}

/// The tables of what the game measured with `api.profile`: spans, counters
/// and marks, each only when it has rows.
fn push_script_profile(out: &mut String, report: &PerformanceReport) {
    if !report.spans.is_empty() {
        out.push_str("\n| span | calls | total ms | mean ms | p95 ms | max ms | heap growth |\n|---|---|---|---|---|---|---|\n");
        for span in &report.spans {
            out.push_str(&format!(
                "| {} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {} |\n",
                span.name, span.calls, span.total_ms, span.mean_ms, span.p95_ms, span.max_ms, span.heap_growth_bytes
            ));
        }
    }
    if !report.counters.is_empty() {
        out.push_str("\n| counter | total | per frame mean | per frame max |\n|---|---|---|---|\n");
        for counter in &report.counters {
            out.push_str(&format!(
                "| {} | {} | {:.3} | {} |\n",
                counter.name, counter.total, counter.per_frame_mean, counter.per_frame_max
            ));
        }
    }
    if !report.marks.is_empty() {
        out.push_str("\n| mark | frame |\n|---|---|\n");
        for mark in &report.marks {
            out.push_str(&format!("| {} | {} |\n", mark.name, mark.frame));
        }
    }
}
