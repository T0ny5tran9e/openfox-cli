package com.openfox.idea

import java.io.BufferedReader
import java.io.BufferedWriter
import java.io.File
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.time.Duration
import java.util.concurrent.TimeUnit

/**
 * Minimal process manager for `openfox mcp` stdio.
 *
 * Constraints:
 * - argv array only (no shell)
 * - env-only secrets (never argv)
 * - no review logic in Kotlin
 */
class OpenFoxMcpClient(
    private val binary: String = "openfox",
    private val workDir: File? = null,
    private val env: Map<String, String> = emptyMap(),
) {
    data class ProcessResult(
        val exitCode: Int,
        val stdout: String,
        val stderr: String,
        val timedOut: Boolean = false,
    )

    /** Spawns `openfox mcp` and returns the running process handle. Caller owns lifecycle. */
    fun startMcpProcess(): Process {
        val cmd = listOf(binary, "mcp") // argv array, no shell, no --auto
        val pb = ProcessBuilder(cmd)
        if (workDir != null) pb.directory(workDir)
        // Env-only secrets: inherit process env; optionally overlay explicit env (never secrets from argv).
        if (env.isNotEmpty()) {
            val merged = pb.environment()
            for ((k, v) in env) merged[k] = v
        }
        pb.redirectErrorStream(false)
        return pb.start()
    }

    /**
     * One-shot JSON-RPC exchange (newline-delimited), for simple callers.
     * Sends `messages` (each a JSON line) and collects stdout until timeout/EOF.
     */
    fun runJsonRpc(messages: List<String>, timeout: Duration = Duration.ofSeconds(10)): ProcessResult {
        val proc = startMcpProcess()
        BufferedWriter(OutputStreamWriter(proc.outputStream)).use { w ->
            for (m in messages) {
                w.write(m)
                w.newLine()
            }
            w.flush()
        }
        val finished = proc.waitFor(timeout.toMillis(), TimeUnit.MILLISECONDS)
        if (!finished) {
            proc.destroyForcibly()
            return ProcessResult(
                exitCode = -1,
                stdout = readStream(proc.inputStream),
                stderr = readStream(proc.errorStream),
                timedOut = true,
            )
        }
        return ProcessResult(
            exitCode = proc.exitValue(),
            stdout = readStream(proc.inputStream),
            stderr = readStream(proc.errorStream),
            timedOut = false,
        )
    }

    private fun readStream(stream: java.io.InputStream): String {
        return BufferedReader(InputStreamReader(stream)).use { it.readText() }
    }
}
