//! Deterministic blast-radius and effort estimation (Todo 14 / ADR-0035).
//!
//! Graph BFS is a native port of KnowGrapher `src/core/graph/impact.ts`
//! (bidirectional CALLS BFS, default depth 3, callers win ties; risk by
//! maxDepth <=1 LOW / ==2 MEDIUM / >=3 HIGH). The PR-facing blast level
//! maps that graph signal plus churn and sensitive-path hits to the IR v4
//! `BlastRadiusLevel{small|medium|large}`. The effort estimator is a pure
//! pre-LLM function; the model never sets blast radius.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::types::{EdgeType, KnowledgeGraph};

/// Default BFS depth (KnowGrapher `maxDepth = 3`).
pub const DEFAULT_MAX_DEPTH: usize = 3;

/// PR-Agent `DEFAULT_SENSITIVE_PATHS` (41 globs, verified from
/// `pr_agent/algo/deterministic_risk.py:36` + `configuration.toml:196`).
/// Plan text said "45"; the actual list is 41 — discrepancy recorded in
/// task-14 evidence, this is the authoritative port.
pub const SENSITIVE_PATH_GLOBS: &[&str] = &[
    ".github/workflows/**",
    ".github/actions/**",
    ".gitlab-ci.yml",
    "Jenkinsfile*",
    ".circleci/**",
    "azure-pipelines*.yml",
    ".travis.yml",
    "bitbucket-pipelines.yml",
    "*CODEOWNERS",
    ".pr_agent.toml",
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "requirements*.txt",
    "Pipfile",
    "Pipfile.lock",
    "pyproject.toml",
    "poetry.lock",
    "uv.lock",
    "Cargo.toml",
    "Cargo.lock",
    "go.mod",
    "go.sum",
    "pom.xml",
    "build.gradle*",
    "Gemfile",
    "Gemfile.lock",
    "composer.json",
    "composer.lock",
    "*Dockerfile*",
    "docker-compose*.yml",
    "docker-compose*.yaml",
    "*.dockerfile",
    "*.tf",
    "*.tfvars",
    "*.hcl",
    "*migrations*/**",
    "*migration*",
    "db/migrate/**",
    "alembic/**",
];

/// PR-Agent default: no extra risky shapes. Shapes are regex patterns
/// evaluated by the caller (review layer holds the regex dep); this
/// constant documents the default data shape.
pub const DEFAULT_EXTRA_RISKY_SHAPES: &[&str] = &[];

/// KnowGrapher risk levels (depth-derived).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactRisk {
    Low,
    Medium,
    High,
}

/// A node in the impact trace with depth information (KnowGrapher ImpactNode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactNode {
    pub id: String,
    pub label: String,
    pub node_type: String,
    pub depth: usize,
    pub file_path: Option<String>,
    pub source_location: Option<String>,
}

/// Graph-only blast radius (KnowGrapher BlastRadius).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphBlastRadius {
    pub nodes: Vec<ImpactNode>,
    pub max_depth: usize,
    pub risk: ImpactRisk,
    pub direct: usize,
    pub indirect: usize,
    pub transitive: usize,
}

/// Mapped PR blast level (IR v4 `small|medium|large`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlastLevel {
    Small,
    Medium,
    Large,
}

impl BlastLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
}

/// Input for the combined blast assessment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlastInput {
    /// Max call-graph depth reached (0 when graph absent/unresolved).
    pub max_depth: usize,
    /// Direct/depth-1 impacted nodes.
    pub direct: usize,
    /// Indirect/depth-2 impacted nodes.
    pub indirect: usize,
    /// Transitive/depth>=3 impacted nodes.
    pub transitive: usize,
    /// Number of changed files in the diff.
    pub changed_files: usize,
    /// Total churn lines (insertions + deletions).
    pub churn_lines: usize,
    /// Changed paths that matched a sensitive-path glob.
    pub sensitive_hits: usize,
    /// Changed lines matching extra risky shape patterns (caller-evaluated).
    pub extra_risky_hits: usize,
    /// Whether the graph signal was available (false => fallback).
    pub graph_available: bool,
}

/// Formula constants (graph-config defaults). Kept as data so callers can
/// override from `[graph]` config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlastThresholds {
    /// Churn lines at/above which blast is bumped at least one level.
    pub churn_bump_lines: usize,
    /// Fan-out (direct+indirect+transitive) at/above which medium.
    pub fanout_medium: usize,
    /// Fan-out at/above which large.
    pub fanout_large: usize,
    /// Sensitive hits at/above which blast is boosted by `sensitive_boost`.
    pub sensitive_hit_trigger: usize,
    /// Levels to boost when sensitive hits trigger (default 1).
    pub sensitive_boost: u8,
}

impl Default for BlastThresholds {
    fn default() -> Self {
        Self {
            churn_bump_lines: 200,
            fanout_medium: 5,
            fanout_large: 15,
            sensitive_hit_trigger: 1,
            sensitive_boost: 1,
        }
    }
}

/// Result of the combined blast assessment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlastAssessment {
    pub level: BlastLevel,
    /// Enumerated contributing factors (deterministic, human-readable).
    pub reasons: Vec<String>,
    /// Graph risk (KnowGrapher depth mapping) before PR-level combination.
    pub graph_risk: ImpactRisk,
    pub max_depth: usize,
    pub fan_out: usize,
    pub sensitive_hits: usize,
    pub churn_lines: usize,
}

/// Calculate risk level from max depth (KnowGrapher `calculateRiskLevel`).
pub fn calculate_risk_level(max_depth: usize) -> ImpactRisk {
    if max_depth <= 1 {
        ImpactRisk::Low
    } else if max_depth == 2 {
        ImpactRisk::Medium
    } else {
        ImpactRisk::High
    }
}
struct GraphIndex<'a> {
    nodes: HashMap<&'a str, &'a crate::types::KGNode>,
    outgoing_calls: HashMap<&'a str, Vec<&'a str>>,
    incoming_calls: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> GraphIndex<'a> {
    fn build(graph: &'a KnowledgeGraph) -> Self {
        let mut nodes = HashMap::with_capacity(graph.nodes.len());
        for n in &graph.nodes {
            nodes.insert(n.id.as_str(), n);
        }
        let mut outgoing_calls: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        let mut incoming_calls: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for e in &graph.edges {
            if e.relation != EdgeType::Calls {
                continue;
            }
            outgoing_calls
                .entry(e.source.as_str())
                .or_default()
                .push(e.target.as_str());
            incoming_calls
                .entry(e.target.as_str())
                .or_default()
                .push(e.source.as_str());
        }
        Self {
            nodes,
            outgoing_calls,
            incoming_calls,
        }
    }

    fn node(&self, id: &str) -> Option<&'a crate::types::KGNode> {
        self.nodes.get(id).copied()
    }
}

/// Find all functions that call the target (upstream, BFS).
pub fn find_callers(graph: &KnowledgeGraph, target_id: &str, max_depth: usize) -> Vec<ImpactNode> {
    let idx = GraphIndex::build(graph);
    find_callers_indexed(&idx, target_id, max_depth)
}

fn find_callers_indexed(
    idx: &GraphIndex<'_>,
    target_id: &str,
    max_depth: usize,
) -> Vec<ImpactNode> {
    if idx.node(target_id).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();

    if let Some(sources) = idx.incoming_calls.get(target_id) {
        for &s in sources {
            queue.push_back((s, 1));
        }
    }

    while let Some((current, depth)) = queue.pop_front() {
        if visited.contains(current) || depth > max_depth {
            continue;
        }
        visited.insert(current);
        let Some(node) = idx.node(current) else {
            continue;
        };
        out.push(ImpactNode {
            id: node.id.clone(),
            label: node.label.clone(),
            node_type: node.node_type.as_str().to_owned(),
            depth,
            file_path: Some(node.source_file.clone()).filter(|s| !s.is_empty()),
            source_location: node.source_location.clone(),
        });
        if depth < max_depth
            && let Some(sources) = idx.incoming_calls.get(current)
        {
            for &s in sources {
                if !visited.contains(s) {
                    queue.push_back((s, depth + 1));
                }
            }
        }
    }
    out
}

/// Find all functions called by the source (downstream, BFS).
pub fn find_callees(graph: &KnowledgeGraph, source_id: &str, max_depth: usize) -> Vec<ImpactNode> {
    let idx = GraphIndex::build(graph);
    find_callees_indexed(&idx, source_id, max_depth)
}

fn find_callees_indexed(
    idx: &GraphIndex<'_>,
    source_id: &str,
    max_depth: usize,
) -> Vec<ImpactNode> {
    if idx.node(source_id).is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();

    if let Some(targets) = idx.outgoing_calls.get(source_id) {
        for &t in targets {
            queue.push_back((t, 1));
        }
    }

    while let Some((current, depth)) = queue.pop_front() {
        if visited.contains(current) || depth > max_depth {
            continue;
        }
        visited.insert(current);
        let Some(node) = idx.node(current) else {
            continue;
        };
        out.push(ImpactNode {
            id: node.id.clone(),
            label: node.label.clone(),
            node_type: node.node_type.as_str().to_owned(),
            depth,
            file_path: Some(node.source_file.clone()).filter(|s| !s.is_empty()),
            source_location: node.source_location.clone(),
        });
        if depth < max_depth
            && let Some(targets) = idx.outgoing_calls.get(current)
        {
            for &t in targets {
                if !visited.contains(t) {
                    queue.push_back((t, depth + 1));
                }
            }
        }
    }
    out
}

/// Calculate full graph blast radius (KnowGrapher `calculateBlastRadius`).
/// Callers win ties (added first); callees added only if absent.
pub fn calculate_graph_blast_radius(
    graph: &KnowledgeGraph,
    node_id: &str,
    max_depth: usize,
) -> GraphBlastRadius {
    let idx = GraphIndex::build(graph);
    let Some(node) = idx.node(node_id) else {
        return GraphBlastRadius {
            nodes: Vec::new(),
            max_depth: 0,
            risk: ImpactRisk::Low,
            direct: 0,
            indirect: 0,
            transitive: 0,
        };
    };

    let callers = find_callers_indexed(&idx, node_id, max_depth);
    let callees = find_callees_indexed(&idx, node_id, max_depth);

    let mut node_map: HashMap<String, ImpactNode> = HashMap::new();
    node_map.insert(
        node_id.to_owned(),
        ImpactNode {
            id: node.id.clone(),
            label: node.label.clone(),
            node_type: node.node_type.as_str().to_owned(),
            depth: 0,
            file_path: Some(node.source_file.clone()).filter(|s| !s.is_empty()),
            source_location: node.source_location.clone(),
        },
    );
    for c in callers {
        node_map.insert(c.id.clone(), c);
    }
    for c in callees {
        if !node_map.contains_key(&c.id) {
            node_map.insert(c.id.clone(), c);
        }
    }

    let nodes: Vec<ImpactNode> = node_map.into_values().collect();
    let max_reached = nodes.iter().map(|n| n.depth).max().unwrap_or(0);
    let direct = nodes.iter().filter(|n| n.depth == 1).count();
    let indirect = nodes.iter().filter(|n| n.depth == 2).count();
    let transitive = nodes.iter().filter(|n| n.depth >= 3).count();
    GraphBlastRadius {
        max_depth: max_reached,
        risk: calculate_risk_level(max_reached),
        direct,
        indirect,
        transitive,
        nodes,
    }
}

/// Simple glob matcher supporting `*`, `**`, and `?`.
/// `*`/`**` match any sequence (including `/`), matching Python fnmatch semantics
/// used by PR-Agent's sensitive-path checks. Sufficient for the 41-glob list.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = path.chars().collect();
    let mut dp = vec![false; s.len() + 1];
    dp[0] = true;
    let mut pi = 0usize;
    while pi < p.len() {
        let c = p[pi];
        if c == '*' {
            while pi < p.len() && p[pi] == '*' {
                pi += 1;
            }
            // skip a single optional '/' immediately after **/ in patterns
            if pi < p.len() && p[pi] == '/' && pi >= 2 && p[pi - 1] == '*' && p[pi - 2] == '*' {
                // keep: '**/' means zero or more segments; the slash is optional when matching empty
                // handled by star semantics; do not force-consume
            }
            let mut next = vec![false; s.len() + 1];
            let mut seen = false;
            for j in 0..=s.len() {
                if dp[j] {
                    seen = true;
                }
                if seen {
                    next[j] = true;
                }
            }
            dp = next;
        } else {
            let mut next = vec![false; s.len() + 1];
            for j in 0..s.len() {
                if dp[j] && (c == '?' || c == s[j]) {
                    next[j + 1] = true;
                }
            }
            dp = next;
            pi += 1;
        }
    }
    dp[s.len()]
}

/// Returns true if `path` matches any sensitive-path glob (PR-Agent list).
pub fn is_sensitive_path(path: &str) -> bool {
    is_sensitive_path_in(path, SENSITIVE_PATH_GLOBS)
}

/// Returns true if `path` matches any glob in `patterns`.
pub fn is_sensitive_path_in(path: &str, patterns: &[&str]) -> bool {
    let normalized = path.replace('\\', "/");
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    for &pat in patterns {
        // PR-Agent matches both the full path and the basename in some cases;
        // mimic fnmatchcase(norm, pat) or fnmatchcase(name, pat) behavior.
        if glob_match(pat, &normalized) || glob_match(pat, name) {
            return true;
        }
    }
    false
}

/// Count sensitive-path hits among changed paths.
pub fn count_sensitive_hits<'a>(paths: impl IntoIterator<Item = &'a str>) -> usize {
    paths.into_iter().filter(|p| is_sensitive_path(p)).count()
}

/// Count extra-risky shape hits using a caller-supplied matcher.
/// (`extra_risky_shapes` are regex patterns; graph crate stays dep-free, so
/// the caller compiles/matches and passes this predicate.)
pub fn count_extra_risky_hits(lines: &[&str], is_risky: impl Fn(&str) -> bool) -> usize {
    lines.iter().filter(|l| is_risky(l)).count()
}

fn bump_level(level: BlastLevel, steps: u8) -> BlastLevel {
    let mut cur = level;
    for _ in 0..steps {
        cur = match cur {
            BlastLevel::Small => BlastLevel::Medium,
            BlastLevel::Medium => BlastLevel::Large,
            BlastLevel::Large => BlastLevel::Large,
        };
    }
    cur
}

fn level_from_graph_risk(risk: ImpactRisk) -> BlastLevel {
    match risk {
        ImpactRisk::Low => BlastLevel::Small,
        ImpactRisk::Medium => BlastLevel::Medium,
        ImpactRisk::High => BlastLevel::Large,
    }
}

/// Combine graph depth/fan-out + sensitive hits + churn into a PR blast level.
/// Deterministic, no model. When graph is absent, falls back to churn +
/// sensitive signals only (reasons say so).
pub fn assess_blast(input: &BlastInput, thresholds: &BlastThresholds) -> BlastAssessment {
    let graph_risk = calculate_risk_level(input.max_depth);
    let fan_out = input.direct + input.indirect + input.transitive;
    let mut reasons: Vec<String> = Vec::new();

    let mut level = if input.graph_available {
        reasons.push(format!(
            "graph: max_depth={} risk={:?} fan_out={} (direct={}, indirect={}, transitive={})",
            input.max_depth, graph_risk, fan_out, input.direct, input.indirect, input.transitive
        ));
        let mut l = level_from_graph_risk(graph_risk);
        if fan_out >= thresholds.fanout_large {
            l = bump_level(l, 1);
            reasons.push(format!(
                "fan_out {} >= {} => bump toward large",
                fan_out, thresholds.fanout_large
            ));
        } else if fan_out >= thresholds.fanout_medium && l == BlastLevel::Small {
            l = BlastLevel::Medium;
            reasons.push(format!(
                "fan_out {} >= {} => at least medium",
                fan_out, thresholds.fanout_medium
            ));
        }
        l
    } else {
        reasons.push("graph: unavailable (parse/graph disabled or no matching symbol)".to_owned());
        BlastLevel::Small
    };

    if input.churn_lines >= thresholds.churn_bump_lines {
        let before = level;
        level = bump_level(level, 1);
        reasons.push(format!(
            "churn: {} lines across {} files >= {} => {} -> {}",
            input.churn_lines,
            input.changed_files,
            thresholds.churn_bump_lines,
            before.as_str(),
            level.as_str()
        ));
    } else {
        reasons.push(format!(
            "churn: {} lines across {} files (below bump threshold {})",
            input.churn_lines, input.changed_files, thresholds.churn_bump_lines
        ));
    }

    if input.sensitive_hits >= thresholds.sensitive_hit_trigger {
        let before = level;
        level = bump_level(level, thresholds.sensitive_boost);
        reasons.push(format!(
            "sensitive_paths: {} hit(s) (trigger >= {}) => {} -> {}",
            input.sensitive_hits,
            thresholds.sensitive_hit_trigger,
            before.as_str(),
            level.as_str()
        ));
    } else {
        reasons.push("sensitive_paths: no hits".to_owned());
    }

    if input.extra_risky_hits > 0 {
        let before = level;
        level = bump_level(level, 1);
        reasons.push(format!(
            "extra_risky_shapes: {} hit(s) => {} -> {}",
            input.extra_risky_hits,
            before.as_str(),
            level.as_str()
        ));
    }

    BlastAssessment {
        level,
        reasons,
        graph_risk,
        max_depth: input.max_depth,
        fan_out,
        sensitive_hits: input.sensitive_hits,
        churn_lines: input.churn_lines,
    }
}

/// Review effort mode (mirrors IR v4; kept local to avoid graph->schema dep).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffortMode {
    Auto,
    Fast,
    Balanced,
    Deep,
}

impl EffortMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fast => "fast",
            Self::Balanced => "balanced",
            Self::Deep => "deep",
        }
    }
}

/// Input to the pre-LLM effort estimator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortInput {
    /// Requested mode (`Auto` means pick by thresholds).
    pub requested: EffortMode,
    /// Assessed blast level.
    pub blast: BlastLevel,
    /// Total churn lines (insertions + deletions).
    pub churn_lines: usize,
    /// Number of changed files.
    pub changed_files: usize,
    /// Graph/config churn threshold for auto escalation.
    pub auto_churn_lines: usize,
    /// Whether `[ci] research_preview=true` is set.
    pub research_preview: bool,
}

/// Deterministic effort decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortDecision {
    /// Resolved mode (never `Auto`).
    pub mode: EffortMode,
    /// Expected provider calls.
    pub estimated_calls: u64,
    /// Rough expected total tokens (deterministic heuristic).
    pub estimated_tokens: u64,
    /// Why this mode was chosen.
    pub reasons: Vec<String>,
}

/// Error when deep is requested without the research preview gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeepPreviewRequired;

impl std::fmt::Display for DeepPreviewRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "effort mode 'deep' requires [ci] research_preview=true (research preview gate)"
        )
    }
}

impl std::error::Error for DeepPreviewRequired {}

/// Pure pre-LLM effort estimator.
///
/// - fast: 1 call, single-shot
/// - balanced: 1 call (small) or 1+N segmented (large); we estimate 2 for
///   the segmented path as a lower-bound plan (1 chunk + 1 consolidation)
/// - deep: 3 rounds (research-preview gated)
/// - auto: picks by blast+churn
pub fn estimate_effort(input: &EffortInput) -> Result<EffortDecision, DeepPreviewRequired> {
    let resolved = match input.requested {
        EffortMode::Auto => auto_pick(input),
        other => other,
    };

    if resolved == EffortMode::Deep && !input.research_preview {
        return Err(DeepPreviewRequired);
    }

    let (estimated_calls, base_reason) = match resolved {
        EffortMode::Fast => (1_u64, "fast: single-shot (1 call)".to_owned()),
        EffortMode::Balanced => {
            // balanced uses segmented path when diff is large; estimate conservatively.
            let calls = if input.churn_lines >= input.auto_churn_lines
                || input.blast == BlastLevel::Large
            {
                3_u64 // 1-2 chunks + consolidation, conservative
            } else {
                1_u64
            };
            (
                calls,
                format!("balanced: segmented path (est. {calls} call(s))"),
            )
        }
        EffortMode::Deep => (3_u64, "deep: 3 rounds (research-preview)".to_owned()),
        EffortMode::Auto => unreachable!("auto resolved"),
    };

    // Token estimate: cheap deterministic heuristic (4 chars/token not available here;
    // use churn lines as a proxy: ~12 tokens/line + 1500 overhead per call).
    let estimated_tokens = (input.churn_lines as u64)
        .saturating_mul(12)
        .saturating_add(1500)
        .saturating_mul(estimated_calls);

    let mut reasons = Vec::new();
    if input.requested == EffortMode::Auto {
        reasons.push(format!(
            "auto selected {} (blast={}, churn_lines={}, changed_files={}, threshold={})",
            resolved.as_str(),
            input.blast.as_str(),
            input.churn_lines,
            input.changed_files,
            input.auto_churn_lines
        ));
    } else {
        reasons.push(format!("requested {} (explicit)", resolved.as_str()));
    }
    reasons.push(base_reason);
    if resolved == EffortMode::Deep {
        reasons.push("research_preview=true gate satisfied".to_owned());
    }

    Ok(EffortDecision {
        mode: resolved,
        estimated_calls,
        estimated_tokens,
        reasons,
    })
}

fn auto_pick(input: &EffortInput) -> EffortMode {
    // Deep is never auto-selected (gated preview feature). Auto picks fast/balanced.
    let large_blast = input.blast == BlastLevel::Large;
    let medium_blast = input.blast == BlastLevel::Medium;
    let high_churn = input.churn_lines >= input.auto_churn_lines;
    let many_files = input.changed_files >= 8;

    if large_blast || high_churn || (medium_blast && many_files) {
        EffortMode::Balanced
    } else {
        EffortMode::Fast
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        ConfidenceLevel, EdgeType, KGEdge, KGNode, KnowledgeGraph, KnowledgeGraphMetadata, NodeType,
    };

    fn node(id: &str, label: &str) -> KGNode {
        KGNode {
            id: id.to_owned(),
            label: label.to_owned(),
            node_type: NodeType::Function,
            source_file: "src/lib.rs".to_owned(),
            source_location: Some("L1".to_owned()),
            source_end_line: Some(2),
            confidence_score: 1.0,
            properties: None,
        }
    }
    fn call(source: &str, target: &str) -> KGEdge {
        KGEdge {
            source: source.to_owned(),
            target: target.to_owned(),
            relation: EdgeType::Calls,
            confidence: ConfidenceLevel::Extracted,
            confidence_score: 1.0,
            weight: None,
            source_file: Some("src/lib.rs".to_owned()),
            source_location: Some("L1".to_owned()),
            properties: None,
        }
    }
    fn graph(nodes: Vec<KGNode>, edges: Vec<KGEdge>) -> KnowledgeGraph {
        KnowledgeGraph {
            metadata: KnowledgeGraphMetadata {
                created_at: String::new(),
                source_path: ".".to_owned(),
                node_count: nodes.len(),
                edge_count: edges.len(),
                analyzer_mode: None,
                export_mode: None,
                status: None,
            },
            nodes,
            edges,
        }
    }

    fn diamond() -> KnowledgeGraph {
        // A -> B, A -> C, B -> D, C -> D (diamond)
        graph(
            vec![
                node("A", "A"),
                node("B", "B"),
                node("C", "C"),
                node("D", "D"),
            ],
            vec![
                call("A", "B"),
                call("A", "C"),
                call("B", "D"),
                call("C", "D"),
            ],
        )
    }

    #[test]
    fn impact_risk_levels_match_knowgrapher() {
        assert_eq!(calculate_risk_level(0), ImpactRisk::Low);
        assert_eq!(calculate_risk_level(1), ImpactRisk::Low);
        assert_eq!(calculate_risk_level(2), ImpactRisk::Medium);
        assert_eq!(calculate_risk_level(3), ImpactRisk::High);
        assert_eq!(calculate_risk_level(99), ImpactRisk::High);
    }

    #[test]
    fn diamond_blast_from_a_callers_win_ties() {
        let g = diamond();
        let br = calculate_graph_blast_radius(&g, "A", DEFAULT_MAX_DEPTH);
        assert_eq!(br.max_depth, 2);
        assert_eq!(br.risk, ImpactRisk::Medium);
        assert_eq!(br.direct, 2); // B,C
        assert_eq!(br.indirect, 1); // D
        assert_eq!(br.transitive, 0);
        let d: Vec<_> = br.nodes.iter().filter(|n| n.id == "D").collect();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].depth, 2);
    }

    #[test]
    fn diamond_blast_from_d_finds_upstream() {
        let g = diamond();
        let br = calculate_graph_blast_radius(&g, "D", DEFAULT_MAX_DEPTH);
        assert_eq!(br.max_depth, 2);
        assert_eq!(br.direct, 2);
        assert_eq!(br.indirect, 1);
        let a: Vec<_> = br.nodes.iter().filter(|n| n.id == "A").collect();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].depth, 2);
    }

    #[test]
    fn isolated_symbol_has_no_impact() {
        let g = graph(vec![node("X", "X")], vec![]);
        let br = calculate_graph_blast_radius(&g, "X", DEFAULT_MAX_DEPTH);
        assert_eq!(br.max_depth, 0);
        assert_eq!(br.risk, ImpactRisk::Low);
        assert_eq!(br.direct, 0);
        assert_eq!(br.indirect, 0);
        assert_eq!(br.transitive, 0);
        assert_eq!(br.nodes.len(), 1);
    }

    #[test]
    fn missing_node_returns_empty() {
        let g = graph(vec![node("X", "X")], vec![]);
        let br = calculate_graph_blast_radius(&g, "NOPE", DEFAULT_MAX_DEPTH);
        assert!(br.nodes.is_empty());
        assert_eq!(br.risk, ImpactRisk::Low);
    }

    #[test]
    fn sensitive_glob_matches_41_list_cases() {
        assert!(is_sensitive_path(".github/workflows/ci.yml"));
        assert!(is_sensitive_path(".github/actions/setup/action.yml"));
        assert!(is_sensitive_path("Cargo.toml"));
        assert!(is_sensitive_path("go.sum"));
        assert!(is_sensitive_path("Dockerfile"));
        assert!(is_sensitive_path("docker-compose.prod.yml"));
        assert!(is_sensitive_path("infra/main.tf"));
        assert!(is_sensitive_path("db/migrate/001.sql"));
        assert!(is_sensitive_path("alembic/versions/x.py"));
        assert!(is_sensitive_path("src/migrations/foo.py"));
        assert!(is_sensitive_path("CODEOWNERS"));
        assert!(is_sensitive_path("docs/CODEOWNERS"));
        assert!(!is_sensitive_path("src/main.rs"));
        assert!(!is_sensitive_path("README.md"));
        assert!(!is_sensitive_path("crates/openfox-graph/src/impact.rs"));
    }

    #[test]
    fn sensitive_paths_count_is_41() {
        assert_eq!(SENSITIVE_PATH_GLOBS.len(), 41);
    }

    #[test]
    fn blast_assessment_sensitive_only_bumps() {
        let input = BlastInput {
            max_depth: 0,
            direct: 0,
            indirect: 0,
            transitive: 0,
            changed_files: 1,
            churn_lines: 5,
            sensitive_hits: 1,
            extra_risky_hits: 0,
            graph_available: false,
        };
        let a = assess_blast(&input, &BlastThresholds::default());
        assert_eq!(a.level, BlastLevel::Medium);
        assert!(
            a.reasons
                .iter()
                .any(|r| r.contains("sensitive_paths: 1 hit(s)"))
        );
        assert!(a.reasons.iter().any(|r| r.contains("graph: unavailable")));
    }

    #[test]
    fn blast_assessment_graph_large_fanout() {
        let input = BlastInput {
            max_depth: 3,
            direct: 10,
            indirect: 10,
            transitive: 5,
            changed_files: 2,
            churn_lines: 20,
            sensitive_hits: 0,
            extra_risky_hits: 0,
            graph_available: true,
        };
        let a = assess_blast(&input, &BlastThresholds::default());
        assert_eq!(a.level, BlastLevel::Large);
        assert!(a.reasons.iter().any(|r| r.contains("fan_out")));
    }

    #[test]
    fn effort_estimator_table() {
        let base = EffortInput {
            requested: EffortMode::Auto,
            blast: BlastLevel::Small,
            churn_lines: 10,
            changed_files: 1,
            auto_churn_lines: 200,
            research_preview: false,
        };
        let d = estimate_effort(&base).unwrap();
        assert_eq!(d.mode, EffortMode::Fast);
        assert_eq!(d.estimated_calls, 1);

        let mut big = base.clone();
        big.blast = BlastLevel::Large;
        let d = estimate_effort(&big).unwrap();
        assert_eq!(d.mode, EffortMode::Balanced);

        let mut churn = base.clone();
        churn.churn_lines = 500;
        let d = estimate_effort(&churn).unwrap();
        assert_eq!(d.mode, EffortMode::Balanced);

        let mut fast = base.clone();
        fast.requested = EffortMode::Fast;
        fast.blast = BlastLevel::Large;
        let d = estimate_effort(&fast).unwrap();
        assert_eq!(d.mode, EffortMode::Fast);

        let mut deep = base.clone();
        deep.requested = EffortMode::Deep;
        deep.research_preview = false;
        let err = estimate_effort(&deep).unwrap_err();
        assert!(err.to_string().contains("research_preview"));

        deep.research_preview = true;
        let d = estimate_effort(&deep).unwrap();
        assert_eq!(d.mode, EffortMode::Deep);
        assert_eq!(d.estimated_calls, 3);
    }
}
