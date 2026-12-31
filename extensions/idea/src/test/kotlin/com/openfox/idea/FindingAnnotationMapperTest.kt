package com.openfox.idea

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class FindingAnnotationMapperTest {

    @Test
    fun `maps finding to 0-based annotation range`() {
        val finding = OpenFoxFinding(
            id = "f1",
            severity = "warning",
            category = "bug",
            title = "Null check missing",
            file = "src/Main.kt",
            startLine = 10,
            endLine = 12,
            demoted = false,
        )

        val ann = FindingAnnotationMapper.mapOne(finding)

        requireNotNull(ann)
        assertEquals(9, ann.range.startLine)
        assertEquals(11, ann.range.endLine)
        assertEquals("warning", ann.severity)
        assertTrue(ann.message.contains("[warning/bug]"))
        assertTrue(ann.message.contains("Null check missing"))
    }

    @Test
    fun `demoted findings are excluded`() {
        val demoted = OpenFoxFinding(
            id = "f-demoted",
            severity = "error",
            category = "security",
            title = "Should not show",
            file = "src/Secure.kt",
            startLine = 3,
            endLine = 4,
            demoted = true,
        )
        val visible = demoted.copy(id = "f-visible", demoted = false)

        assertNull("demoted finding must be excluded", FindingAnnotationMapper.mapOne(demoted))

        val mapped = FindingAnnotationMapper.mapAll(listOf(demoted, visible))
        assertEquals(1, mapped.size)
        assertEquals("f-visible", mapped[0].finding.id)
    }

    @Test
    fun `invalid or unanchorable findings are excluded`() {
        val noFile = OpenFoxFinding(id = "nofile", file = "", startLine = 1, endLine = 1)
        val badLine = OpenFoxFinding(id = "badline", file = "A.kt", startLine = 0, endLine = 0)

        assertNull(FindingAnnotationMapper.mapOne(noFile))
        assertNull(FindingAnnotationMapper.mapOne(badLine))
        assertTrue(FindingAnnotationMapper.mapAll(listOf(noFile, badLine)).isEmpty())
    }

    @Test
    fun `end line is clamped to start line`() {
        val finding = OpenFoxFinding(
            id = "f2",
            file = "src/A.kt",
            startLine = 5,
            endLine = 2, // malformed / inverted
            demoted = false,
        )
        val ann = FindingAnnotationMapper.mapOne(finding)
        requireNotNull(ann)
        assertEquals(4, ann.range.startLine)
        assertEquals(4, ann.range.endLine)
    }
}
