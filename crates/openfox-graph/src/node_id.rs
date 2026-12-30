use crate::types::NodeType;

/// Generate a stable node id: `Type:file__sanitizedName`.
///
/// Mirrors KnowGrapher `extract/node-id.ts:generateNodeId`.
pub fn generate_node_id(
    node_type: NodeType,
    name: &str,
    file: &str,
    name_max_length: Option<usize>,
) -> String {
    let mut sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if let Some(max) = name_max_length
        && sanitized.len() > max
    {
        sanitized.truncate(max);
    }
    format!("{}:{file}__{sanitized}", node_type.as_str())
}

/// Sanitize a route key: `METHOD_path_sanitized`.
///
/// Mirrors KnowGrapher `extract/node-id.ts:sanitizeRouteKey`.
pub fn sanitize_route_key(method: &str, path: &str) -> String {
    let mut path_part: String = path
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Collapse repeated underscores (TS: replace(/_+/g, '_'))
    let mut collapsed = String::with_capacity(path_part.len());
    let mut prev_underscore = false;
    for c in path_part.drain(..) {
        if c == '_' {
            if !prev_underscore {
                collapsed.push(c);
            }
            prev_underscore = true;
        } else {
            prev_underscore = false;
            collapsed.push(c);
        }
    }
    format!("{}_{}", method.to_uppercase(), collapsed)
}
