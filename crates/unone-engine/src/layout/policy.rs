//! Exact per-screen overlap policy: art an author declares may sit beneath
//! a later node.
use super::*;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    behind: String,
    front: String,
    reason: String,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    version: u32,
    screens: std::collections::BTreeMap<String, Vec<Pair>>,
}

/// Explicit per-screen art layering. Never permits a button to hide another
/// interactive node: the earlier/background node must be an image or panel.
/// Repeated ordered pairs share one evidence entry, retaining the first reason.
/// Declared-background groups and external pairs share the same output limit;
/// errors leave the entire report unchanged.
pub fn apply_overlap_policy(
    report: &mut LayoutReport,
    policy: &serde_json::Value,
) -> Result<(), String> {
    let policy: Policy = serde_json::from_value(policy.clone()).map_err(|e| e.to_string())?;
    if policy.version != 1 {
        return Err("UI_OVERLAP_POLICY_VERSION: expected 1".into());
    }
    let Some(pairs) = policy.screens.get(&report.screen) else {
        return Ok(());
    };
    let evidence_limit = crate::ui::ui_contract().max_layout_findings;
    let existing_evidence = report.evidence_len();
    if existing_evidence > evidence_limit {
        return Err(format!(
            "UI_LAYOUT_WORK_LIMIT: background groups, world-label groups and allowed-overlap evidence already exceed max_layout_findings={evidence_limit}; the report was not changed"
        ));
    }
    let mut approved = Vec::new();
    let mut seen_pairs = std::collections::BTreeSet::new();
    for pair in pairs {
        if pair.reason.trim().is_empty() {
            return Err("UI_OVERLAP_REASON_REQUIRED".into());
        }
        // Every occurrence must have a reason. The remaining validation is the
        // same for repeated IDs because report mutation happens only at commit.
        if !seen_pairs.insert((&pair.behind, &pair.front)) {
            continue;
        }
        let finding = approved_finding(report, pair)?;
        if existing_evidence + approved.len() >= evidence_limit {
            return Err(format!(
                "UI_LAYOUT_WORK_LIMIT: declared background groups, world-label groups and external policy overlap evidence would exceed max_layout_findings={evidence_limit}; the report was not changed"
            ));
        }
        approved.push(finding);
    }
    report.findings.retain(|f| {
        !approved
            .iter()
            .any(|a| a.nodes == f.nodes && f.code == "UI_NODES_OVERLAP")
    });
    report.allowed_overlaps.extend(approved);
    report.readable = report.findings.is_empty();
    Ok(())
}

/// The finding `pair` waives, as intentional art carrying the pair's reason.
/// Fails when a node is unknown, the pair is unsafe to waive, or the pair no
/// longer overlaps as a finding.
fn approved_finding(report: &LayoutReport, pair: &Pair) -> Result<LayoutFinding, String> {
    let behind = report
        .nodes
        .iter()
        .position(|n| n.id == pair.behind)
        .ok_or_else(|| format!("UI_OVERLAP_UNKNOWN_NODE: {}", pair.behind))?;
    let front = report
        .nodes
        .iter()
        .position(|n| n.id == pair.front)
        .ok_or_else(|| format!("UI_OVERLAP_UNKNOWN_NODE: {}", pair.front))?;
    if behind >= front || !matches!(report.nodes[behind].kind.as_str(), "image" | "image_batch" | "panel") {
        return Err("UI_OVERLAP_POLICY_UNSAFE: behind must be an earlier image, image_batch or panel; interactive/text pairs and later occluding backgrounds cannot be exempted".into());
    }
    let ids = vec![pair.behind.clone(), pair.front.clone()];
    let Some(finding) = report
        .findings
        .iter()
        .find(|f| f.code == "UI_NODES_OVERLAP" && f.nodes == ids)
    else {
        if let (Some(a), Some(b)) = (&report.nodes[behind].world_label, &report.nodes[front].world_label)
            && a != b
        {
            return Err(format!(
                "UI_OVERLAP_POLICY_STALE: '{}' and '{}' are in different world labels ('{a}', '{b}'); their overlap is reported under world_label_overlaps, not as a finding, so remove the pair",
                pair.behind, pair.front
            ));
        }
        return Err("UI_OVERLAP_POLICY_STALE: pair does not currently overlap".into());
    };
    let mut finding = finding.clone();
    finding.code = "UI_INTENTIONAL_ART_OVERLAP".into();
    finding.resolution = pair.reason.clone();
    Ok(finding)
}
