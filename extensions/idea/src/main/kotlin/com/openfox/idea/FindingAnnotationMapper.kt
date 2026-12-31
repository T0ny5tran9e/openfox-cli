package com.openfox.idea

/**
 * Pure mapping from OpenFox findings to IDE annotation data.
 *
 * Rules (presentation only, no review logic):
 * - demoted findings are excluded
 * - line numbers are clamped to >= 0 (IDE is 0-based; OpenFox lines are 1-based)
 * - endLine is clamped to >= startLine
 * - missing/blank file is excluded (cannot anchor annotation)
 */
object FindingAnnotationMapper {
    fun mapAll(findings: List<OpenFoxFinding>): List<FindingAnnotation> {
        return findings.mapNotNull { mapOne(it) }
    }

    fun mapOne(finding: OpenFoxFinding): FindingAnnotation? {
        if (finding.demoted) return null
        if (finding.file.isBlank()) return null
        val range = toRange(finding.startLine, finding.endLine) ?: return null
        val message = buildMessage(finding)
        return FindingAnnotation(
            finding = finding,
            range = range,
            severity = finding.severity.ifBlank { "info" },
            message = message,
        )
    }

    internal fun toRange(startLine1Based: Int, endLine1Based: Int): AnnotationRange? {
        // 1-based input; reject non-positive starts as un-anchorable.
        if (startLine1Based <= 0) return null
        val start = startLine1Based - 1
        val rawEnd = if (endLine1Based <= 0) startLine1Based else endLine1Based
        val end = (rawEnd - 1).coerceAtLeast(start)
        return AnnotationRange(startLine = start, endLine = end)
    }

    internal fun buildMessage(finding: OpenFoxFinding): String {
        val sev = finding.severity.ifBlank { "info" }
        val cat = finding.category.ifBlank { "other" }
        val title = finding.title.ifBlank { finding.message.ifBlank { finding.id.ifBlank { "finding" } } }
        return "[$sev/$cat] $title"
    }
}
