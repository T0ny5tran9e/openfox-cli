package com.openfox.idea

/**
 * Thin DTO mirroring OpenFox review finding fields the IDE needs.
 * No review logic: this is presentation data only.
 */
data class OpenFoxFinding(
    val id: String = "",
    val severity: String = "info",
    val category: String = "other",
    val title: String = "",
    val message: String = "",
    val file: String = "",
    val startLine: Int = 1,
    val endLine: Int = startLine,
    /** When true, the finding was demoted (e.g. invalid/suppressed for inline) and must not be shown as an annotation. */
    val demoted: Boolean = false,
)

/** IDE annotation range (0-based line indices, inclusive start, inclusive end). */
data class AnnotationRange(
    val startLine: Int,
    val endLine: Int,
)

data class FindingAnnotation(
    val finding: OpenFoxFinding,
    val range: AnnotationRange,
    val severity: String,
    val message: String,
)
