package com.openfox.idea

import com.intellij.lang.annotation.AnnotationHolder
import com.intellij.lang.annotation.ExternalAnnotator
import com.intellij.lang.annotation.HighlightSeverity
import com.intellij.openapi.editor.Document
import com.intellij.openapi.editor.Editor
import com.intellij.openapi.util.TextRange
import com.intellij.psi.PsiFile

/**
 * Thin external annotator: maps stored findings to IDE annotations.
 * No review logic; presentation only.
 */
class OpenFoxAnnotator : ExternalAnnotator<List<FindingAnnotation>, List<FindingAnnotation>>() {
    override fun collectInformation(file: PsiFile, editor: Editor, hasErrors: Boolean): List<FindingAnnotation>? {
        val project = file.project
        val service = project.getService(OpenFoxService::class.java) ?: return null
        val base = project.basePath ?: return null
        val vf = file.virtualFile ?: return null
        val rel = vf.path.removePrefix(base).removePrefix("/")
        val matches = service.lastFindings.filter { it.file == rel || it.file == vf.path || vf.path.endsWith(it.file) }
        return FindingAnnotationMapper.mapAll(matches)
    }

    override fun doAnnotate(collectedInfo: List<FindingAnnotation>?): List<FindingAnnotation>? = collectedInfo

    override fun apply(file: PsiFile, annotationResult: List<FindingAnnotation>?, holder: AnnotationHolder) {
        val result = annotationResult ?: return
        val doc = file.viewProvider.document ?: return
        for (ann in result) {
            val range = safeRange(doc, ann.range) ?: continue
            holder.newAnnotation(toSeverity(ann.severity), ann.message)
                .range(range)
                .create()
        }
    }

    internal fun safeRange(doc: Document, range: AnnotationRange): TextRange? {
        if (doc.lineCount == 0) return null
        val startLine = range.startLine.coerceIn(0, doc.lineCount - 1)
        val endLine = range.endLine.coerceIn(startLine, doc.lineCount - 1)
        val startOffset = doc.getLineStartOffset(startLine)
        val endOffset = doc.getLineEndOffset(endLine)
        if (startOffset > endOffset || endOffset > doc.textLength) return null
        return TextRange(startOffset, endOffset)
    }

    internal fun toSeverity(severity: String): HighlightSeverity = when (severity.lowercase()) {
        "critical", "high", "error" -> HighlightSeverity.ERROR
        "warning", "medium" -> HighlightSeverity.WARNING
        "info", "low" -> HighlightSeverity.WEAK_WARNING
        else -> HighlightSeverity.INFORMATION
    }
}
