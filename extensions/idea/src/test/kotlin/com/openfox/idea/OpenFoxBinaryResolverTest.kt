package com.openfox.idea

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class OpenFoxBinaryResolverTest {

    @Test
    fun `missing binary returns actionable error notification message and never throws`() {
        val resolution = try {
            OpenFoxBinaryResolver.resolve(
                binaryName = "openfox",
                pathEnv = "/definitely/missing/path:/also/missing",
                isExecutable = { false },
            )
        } catch (t: Throwable) {
            throw AssertionError("resolver must not throw / no stack-trace dialog path; got ${t::class.java.name}: ${t.message}", t)
        }

        assertFalse("binary should not be found", resolution.found)
        val msg = resolution.actionableMessage ?: ""
        assertTrue("message should be actionable", msg.contains("not found on PATH"))
        assertTrue("message should mention binary name", msg.contains("openfox"))
        assertTrue("message should give next step", msg.contains("Install openfox") || msg.contains("set the OpenFox binary path"))
    }

    @Test
    fun `present executable resolves path`() {
        val fake = File("/usr/bin/openfox")
        val resolution = OpenFoxBinaryResolver.resolve(
            binaryName = "openfox",
            pathEnv = "/usr/bin:/bin",
            isExecutable = { it == fake },
        )
        assertTrue(resolution.found)
        assertEquals(fake.absolutePath, resolution.path)
    }

    @Test
    fun `actionable message is stable and user-facing`() {
        val msg = OpenFoxBinaryResolver.actionableMissingBinaryMessage("openfox")
        assertTrue(msg.contains("OpenFox binary 'openfox' was not found on PATH."))
        assertTrue(msg.contains("No review was run."))
    }
}
